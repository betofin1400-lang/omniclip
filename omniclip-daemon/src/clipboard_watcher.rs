//! Clipboard watcher event-driven sobre `zwlr_data_control_manager_v1`.
//!
//! Reemplaza el polling cada 500 ms por suscripción nativa: el compositor
//! notifica instantáneamente cuando el clipboard cambia. Latencia ~0,
//! CPU ~0 en reposo.
//!
//! API idéntica al `ClipboardMonitor`: `spawn()` devuelve un `Receiver<OmniItem>`
//! que se rellena cada vez que hay un nuevo clip (texto o imagen).

use omniclip_shared::{
    models::{ContentType, OmniItem},
    paths,
};
use std::collections::HashMap;
use std::io::Read;
use std::os::fd::AsFd;
use std::sync::mpsc;
use tracing::{debug, info, warn};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry, wl_seat},
};
use wayland_protocols_wlr::data_control::v1::client::{
    zwlr_data_control_device_v1::{Event as DeviceEvent, ZwlrDataControlDeviceV1},
    zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    zwlr_data_control_offer_v1::{Event as OfferEvent, ZwlrDataControlOfferV1},
    zwlr_data_control_source_v1::ZwlrDataControlSourceV1,
};

/// MIMEs que bandera clipboard como sensible (password managers).
/// Si cualquiera aparece en la lista del offer, saltamos el clip entero.
const SENSITIVE_MIMES: &[&str] = &[
    "x-kde-passwordmanagerhint",
    "org.kde.plasma.clipboard.secret",
    "application/x-confidential",
    "text/x-password",
    "x-gnome-secret-clipboard",
];

/// Preferencia de MIMEs de texto (primero el más rico en codificación).
const TEXT_MIMES: &[&str] = &[
    "text/plain;charset=utf-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
];

const IMAGE_MIMES: &[&str] = &["image/png"];

pub struct WatcherHandle {
    _thread: std::thread::JoinHandle<()>,
}

pub fn spawn(capture_images: bool) -> Result<(mpsc::Receiver<OmniItem>, WatcherHandle), String> {
    let (tx, rx) = mpsc::channel();
    let handle = std::thread::Builder::new()
        .name("clipboard-watcher".into())
        .spawn(move || {
            if let Err(e) = run_loop(tx, capture_images) {
                warn!(
                    "clipboard-watcher salió con error: {e}. El historial dejará de actualizarse."
                );
            }
        })
        .map_err(|e| e.to_string())?;
    Ok((rx, WatcherHandle { _thread: handle }))
}

fn run_loop(tx: mpsc::Sender<OmniItem>, capture_images: bool) -> Result<(), String> {
    let conn =
        Connection::connect_to_env().map_err(|e| format!("no se pudo conectar a Wayland: {e}"))?;

    let (globals, mut queue) =
        registry_queue_init::<State>(&conn).map_err(|e| format!("registry_queue_init: {e}"))?;
    let qh = queue.handle();

    // Bindings obligatorios
    let seat: wl_seat::WlSeat = globals
        .bind(&qh, 1..=7, ())
        .map_err(|e| format!("wl_seat no disponible: {e}"))?;
    let manager: ZwlrDataControlManagerV1 = globals.bind(&qh, 1..=2, ()).map_err(|e| {
        format!(
            "zwlr_data_control_manager_v1 no está expuesto por el compositor: {e}. \
                 Niri y wlroots lo soportan; KDE necesita plasma-wayland-protocols; \
                 GNOME no lo expone."
        )
    })?;

    let device = manager.get_data_device(&seat, &qh, ());

    info!("clipboard-watcher: suscrito a wlr-data-control v1");

    let mut state = State {
        tx,
        capture_images,
        offer_mimes: HashMap::new(),
        pending_selection: None,
        last_text: String::new(),
        last_image_sig: String::new(),
        _seat: seat,
        _device: device,
    };

    loop {
        queue
            .blocking_dispatch(&mut state)
            .map_err(|e| format!("blocking_dispatch: {e}"))?;

        // Procesar la selección pendiente (si la hubo) FUERA del dispatch
        // para no bloquear el event loop de wayland mientras leemos del pipe.
        if let Some(offer) = state.pending_selection.take() {
            state.process_selection(&offer);
            // Tras consumir, el offer queda destruido por el compositor en
            // la próxima selección — nosotros ya no lo tocamos.
        }
    }
}

struct State {
    tx: mpsc::Sender<OmniItem>,
    capture_images: bool,
    /// MIMEs anunciados por cada offer vivo (la clave es el proxy id).
    offer_mimes: HashMap<u32, Vec<String>>,
    /// Offer que el compositor acaba de marcar como la selección actual;
    /// se procesa fuera del dispatch.
    pending_selection: Option<ZwlrDataControlOfferV1>,
    last_text: String,
    last_image_sig: String,
    _seat: wl_seat::WlSeat,
    _device: ZwlrDataControlDeviceV1,
}

impl State {
    fn process_selection(&mut self, offer: &ZwlrDataControlOfferV1) {
        let id = offer.id().protocol_id();
        let mimes = self.offer_mimes.remove(&id).unwrap_or_default();

        if mimes.is_empty() {
            debug!("selección sin mimes; ignorando");
            return;
        }

        // Password manager hint → descartar sin leer.
        let lowered: Vec<String> = mimes.iter().map(|s| s.to_ascii_lowercase()).collect();
        if SENSITIVE_MIMES
            .iter()
            .any(|needle| lowered.iter().any(|m| m.contains(needle)))
        {
            debug!("clip marcado como sensible (password manager); descartado");
            return;
        }

        // Preferir texto; si no, imagen si está habilitada.
        if let Some(mime) = TEXT_MIMES.iter().find(|m| mimes.contains(&m.to_string())) {
            match read_offer(offer, mime) {
                Ok(bytes) => self.emit_text(bytes),
                Err(e) => warn!("read text ({mime}): {e}"),
            }
            return;
        }

        if self.capture_images {
            if let Some(mime) = IMAGE_MIMES.iter().find(|m| mimes.contains(&m.to_string())) {
                match read_offer(offer, mime) {
                    Ok(bytes) => self.emit_image(bytes),
                    Err(e) => warn!("read image ({mime}): {e}"),
                }
            }
        }
    }

    fn emit_text(&mut self, bytes: Vec<u8>) {
        // Decodificación igual al antiguo path: UTF-8 estricto, fallback
        // byte→codepoint para preservar caracteres raros.
        let text = match String::from_utf8(bytes) {
            Ok(s) => s,
            Err(e) => e.into_bytes().iter().map(|&b| b as char).collect(),
        };
        let trimmed = text.trim().to_string();
        if trimmed.is_empty() || trimmed == self.last_text {
            return;
        }
        self.last_text = trimmed.clone();
        let item = OmniItem::new_clipboard(trimmed, ContentType::PlainText);
        info!("Captured text: {} chars", item.content.len());
        let _ = self.tx.send(item);
    }

    fn emit_image(&mut self, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        let sig = format!("{:x}", md5::compute(&bytes));
        if sig == self.last_image_sig {
            return;
        }
        self.last_image_sig = sig;

        let images_dir = paths::images_dir();
        let filename = format!(
            "img_{}.png",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0)
        );
        let filepath = images_dir.join(&filename);
        if let Err(e) = omniclip_shared::paths::write_private(&filepath, &bytes) {
            warn!("no se pudo escribir imagen a {}: {e}", filepath.display());
            return;
        }
        let content = format!("[image] {}", filepath.display());
        let mut item = OmniItem::new_clipboard(content, ContentType::Image);
        item.file_path = Some(filepath.to_string_lossy().to_string());
        info!("Captured image: {}", filepath.display());
        let _ = self.tx.send(item);
    }
}

/// Lee el contenido de un offer para el MIME indicado. El protocolo pide un
/// pipe; el escritor (compositor/app origen) nos envía los bytes y cierra
/// su extremo.
fn read_offer(offer: &ZwlrDataControlOfferV1, mime: &str) -> std::io::Result<Vec<u8>> {
    let (read_fd, write_fd) = rustix::pipe::pipe()?;
    // Entregamos el extremo de escritura al compositor.
    offer.receive(mime.to_string(), write_fd.as_fd());
    // CRÍTICO: tras pasar el fd, hay que hacer flush para que el compositor
    // lo reciba y empiece a escribir. El dispatch loop no lo hace aquí.
    if let Some(conn) = offer.backend().upgrade() {
        conn.flush().ok();
    }
    drop(write_fd); // cerramos nuestro extremo de escritura.

    let mut file = std::fs::File::from(read_fd);
    let mut buf = Vec::with_capacity(4096);
    file.read_to_end(&mut buf)?;
    Ok(buf)
}

// ── Dispatch wiring ──────────────────────────────────────────────────

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_registry::WlRegistry,
        _event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        // No reaccionamos a globals post-bootstrap.
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &wl_seat::WlSeat,
        _event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlManagerV1, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ZwlrDataControlManagerV1,
        _event: <ZwlrDataControlManagerV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwlrDataControlDeviceV1, ()> for State {
    fn event(
        state: &mut Self,
        _proxy: &ZwlrDataControlDeviceV1,
        event: DeviceEvent,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            DeviceEvent::DataOffer { id } => {
                state.offer_mimes.insert(id.id().protocol_id(), Vec::new());
            }
            DeviceEvent::Selection { id } => {
                if let Some(offer) = id {
                    state.pending_selection = Some(offer);
                }
            }
            DeviceEvent::PrimarySelection { .. } => {
                // No seguimos la selección primaria (middle-click) todavía.
            }
            DeviceEvent::Finished => {
                debug!("device finished");
            }
            _ => {}
        }
    }

    // El evento DataOffer (opcode 0) trae un new_id que wayland-client
    // necesita saber cómo materializar como proxy hijo.
    wayland_client::event_created_child!(State, ZwlrDataControlDeviceV1, [
        0 => (ZwlrDataControlOfferV1, ()),
    ]);
}

impl Dispatch<ZwlrDataControlOfferV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &ZwlrDataControlOfferV1,
        event: OfferEvent,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let OfferEvent::Offer { mime_type } = event {
            let id = proxy.id().protocol_id();
            state.offer_mimes.entry(id).or_default().push(mime_type);
        }
    }
}

impl Dispatch<ZwlrDataControlSourceV1, ()> for State {
    fn event(
        _state: &mut Self,
        _proxy: &ZwlrDataControlSourceV1,
        _event: <ZwlrDataControlSourceV1 as Proxy>::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
    }
}

// Wayland 0.31 también pide un impl genérico para registry events con
// `GlobalListContents`. `registry_queue_init` ya maneja eso por detrás; el
// `_` en WEnum evita imports innecesarios.
#[allow(dead_code)]
fn _wenum_marker(_: WEnum<u32>) {}
