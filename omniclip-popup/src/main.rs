mod app;
mod backlinks;
mod design;
mod global_search;
mod graph;
mod icons;
mod image_cache;
mod lector;
mod list;
mod notes;
mod palette;
mod preview;
mod search;
mod single_instance;
mod smart_views;
mod syntax;
mod tags;
mod theme;
mod toast;
mod vault_git;
mod vigia;
mod vista_md;
mod zdwl_ipc;

use smithay_client_toolkit::output::OutputState;
use smithay_client_toolkit::reexports::client::protocol::wl_output::WlOutput;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerSurface,
};
use smithay_client_toolkit::shell::xdg::window::{Window, WindowDecorations};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Instant;
use tracing_subscriber::EnvFilter;
use wayapp::{Application, DispatchToken, EguiSurfaceState, WaylandEvent};

/// Eventos que manejamos en el event-loop principal.
enum AppEvent {
    WaylandDispatch(DispatchToken),
    Show,
    /// Botón de pánico: regenerar todas las wgpu surfaces tras hotplug
    /// conflictivo. No destruye el proceso ni el historial.
    ReloadSurfaces,
    /// El compositor (niri o Hyprland) que seguíamos murió: cerrar el proceso
    /// limpiamente para no quedar como popup huérfano acaparando `popup.sock`.
    Quit,
    /// Abrir un `.md` en una ventana del lector (`--open`). Ruta absoluta.
    Abrir(PathBuf),
    /// El vigía vio cambiar en disco estos archivos abiertos en el lector.
    ArchivosCambiados(Vec<PathBuf>),
}

/// Tamaño inicial de la ventana del lector cuando el compositor deja elegir
/// (ventana flotante). En mosaico manda el compositor.
const LECTOR_ANCHO: u32 = 1200;
const LECTOR_ALTO: u32 = 820;

/// Una ventana del lector de markdown abierta.
struct VentanaLector {
    /// Dueño de la `Window` (se accede por `get_content`). No se guarda otro
    /// clon a propósito: así la swapchain se suelta antes que la superficie
    /// Wayland (ver el orden de campos en `EguiSurfaceState`).
    egui_surface: EguiSurfaceState<Window>,
    lector: lector::Lector,
    first_frame_done: bool,
    titulo: String,
}

/// Lo que pide la línea de comandos.
#[derive(Debug, PartialEq)]
enum Cli {
    /// Sin argumentos (o desconocidos, como antes): lanzar/mostrar el popup.
    Lanzar,
    Show,
    Reload,
    Ayuda,
    /// `--open <archivo>` / `--open=<archivo>`, tal cual llegó.
    Abrir(PathBuf),
    Error(&'static str),
}

const AYUDA: &str = "omniclip-popup
  (sin args)            lanzar/mostrar
  --show                señalar SHOW
  --open <archivo.md>   abrir el archivo en la ventana del lector (editor + vista)
  --reload-surface      regenerar surfaces (hotplug panic button)";

fn parse_cli(args: &[OsString]) -> Cli {
    let Some(primero) = args.first() else {
        return Cli::Lanzar;
    };
    match primero.to_str() {
        Some("--reload-surface" | "--reload-surfaces") => Cli::Reload,
        Some("--show") => Cli::Show,
        Some("--help" | "-h") => Cli::Ayuda,
        Some("--open") => match args.get(1) {
            Some(r) if !r.is_empty() => Cli::Abrir(PathBuf::from(r)),
            _ => Cli::Error("--open necesita la ruta del archivo"),
        },
        Some(a) if a.starts_with("--open=") => match &a["--open=".len()..] {
            "" => Cli::Error("--open necesita la ruta del archivo"),
            r => Cli::Abrir(PathBuf::from(r)),
        },
        _ => Cli::Lanzar,
    }
}

/// Ruta absoluta y canónica de un archivo existente. Canónica porque la
/// instancia viva tiene otro directorio de trabajo, y porque el vigía compara
/// rutas tal como las reporta inotify.
fn resolver_archivo(ruta: &Path) -> Result<PathBuf, String> {
    let abs = ruta
        .canonicalize()
        .map_err(|e| format!("no se puede abrir {}: {e}", ruta.display()))?;
    if !abs.is_file() {
        return Err(format!("{} no es un archivo", abs.display()));
    }
    Ok(abs)
}

/// Tamaño fallback cuando no podemos consultar el output (raro). Estos
/// valores son los mínimos razonables para que la UI quepa.
const POPUP_WIDTH_FALLBACK: u32 = 800;
const POPUP_HEIGHT_FALLBACK: u32 = 900;

/// Reintentos del SHOW mientras el compositor no ha anunciado los outputs.
const SHOW_MAX_RETRIES: u32 = 25;
const SHOW_RETRY_DELAY: std::time::Duration = std::time::Duration::from_millis(20);
// Los márgenes vivían aquí cableados; ahora son configurables en
// `[ui] margin_top / margin_left / margin_bottom` y sus valores por defecto
// (12 y 40) están en `config.rs`, que pasa a ser la única fuente.
// Siguen siendo cosméticos: el compositor ya descuenta la exclusive_zone de
// los layer-shell superiores.

/// Un popup cacheado asociado a un output concreto.
struct CachedPopup {
    output_name: String,
    /// El `wl_output` al que se ancló. Al desaparecer un monitor se compara
    /// con este objeto y no por nombre: cuando nos llega `OutputDestroyed`,
    /// sctk ya borró la info del output y el nombre no se puede consultar.
    output: Option<WlOutput>,
    layer: LayerSurface,
    /// Creado con `fill_height`: anclado arriba y abajo, alto lo pone el
    /// compositor. Ocultar/mostrar debe conservar los márgenes verticales.
    fill_height: bool,
    margin_top: i32,
    margin_bottom: i32,
    egui_surface: EguiSurfaceState<LayerSurface>,
    first_frame_done: bool,
}

/// Limita glibc a 2 arenas de malloc y devuelve al sistema la memoria libre
/// por encima de 128 KiB.
///
/// Por defecto glibc crea una arena por hilo que reserva (hasta 8 × núcleos), y
/// el popup tiene muchos (wayapp, wgpu, carga de imágenes de egui, observadores).
/// Lo que se libera en una arena no se devuelve al sistema mientras quede algo
/// vivo encima, así que cada imagen copiada dejaba decenas de MB retenidos.
/// Medido con la misma secuencia de 4 capturas: 184→264 MB por defecto contra
/// 117 MB estables con este ajuste. Debe llamarse antes de crear hilos.
fn limitar_arenas_malloc() {
    // SAFETY: mallopt solo ajusta parámetros del asignador; se llama al inicio
    // de main, antes de que exista ningún otro hilo.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * 1024);
    }
}

fn main() {
    limitar_arenas_malloc();

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    // CLI de un solo argumento: modo cliente que habla al socket y sale.
    // Útil para mapear un atajo tipo `Mod+Shift+V` que refresque todas las
    // surfaces tras hotplug sin reiniciar el proceso.
    // `args_os`: una ruta de `--open` puede no ser UTF-8.
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    let mut abrir_al_arrancar: Option<PathBuf> = None;
    match parse_cli(&args) {
        Cli::Reload => {
            let delivered = single_instance::send_command(b"RELOAD\n");
            if !delivered {
                eprintln!("omniclip-popup: no hay instancia viva a la que enviar RELOAD");
            }
            return;
        }
        Cli::Show => {
            single_instance::send_command(b"SHOW\n");
            return;
        }
        Cli::Ayuda => {
            eprintln!("{AYUDA}");
            return;
        }
        Cli::Error(m) => {
            eprintln!("omniclip-popup: {m}\n\n{AYUDA}");
            std::process::exit(2);
        }
        Cli::Abrir(ruta) => match resolver_archivo(&ruta) {
            Ok(abs) => abrir_al_arrancar = Some(abs),
            Err(m) => {
                eprintln!("omniclip-popup: {m}");
                std::process::exit(1);
            }
        },
        Cli::Lanzar => {}
    }

    // Lo que se le dice a la instancia viva si ya hay una. Con `--open` la
    // ventana se abre en ESE proceso (mismo dispositivo de GPU, misma caché
    // de syntect) y este sale enseguida.
    let saludo = match &abrir_al_arrancar {
        Some(ruta) => match single_instance::linea_open(ruta) {
            Some(l) => l,
            None => {
                eprintln!("omniclip-popup: la ruta trae un salto de línea; no se puede abrir");
                std::process::exit(1);
            }
        },
        None => b"SHOW\n".to_vec(),
    };

    let t_boot = std::time::Instant::now();

    let listener = match single_instance::acquire(&saludo) {
        single_instance::Instance::Master(l) => l,
        single_instance::Instance::AlreadyRunning => {
            tracing::info!("Otra instancia ya corría; se le pasó el pedido y este proceso sale.");
            return;
        }
    };

    let (tx, rx) = mpsc::channel::<AppEvent>();

    let tx_wayland = tx.clone();
    let mut application = Application::new(move |t| {
        let _ = tx_wayland.send(AppEvent::WaylandDispatch(t));
    });

    let tx_show = tx.clone();
    std::thread::spawn(move || {
        use std::os::unix::net::UnixListener;
        let listener: UnixListener = listener;
        for stream in listener.incoming() {
            let Ok(mut s) = stream else { continue };
            let linea = single_instance::leer_linea(&mut s);
            let ev = match single_instance::parse_comando(&linea) {
                Some(single_instance::Comando::Reload) => AppEvent::ReloadSurfaces,
                Some(single_instance::Comando::Show) => AppEvent::Show,
                Some(single_instance::Comando::Open(ruta)) => AppEvent::Abrir(ruta),
                None => continue,
            };
            let _ = tx_show.send(ev);
        }
    });

    // Observadores del foco (niri y Hyprland): sacan la consulta del camino
    // del SHOW. Además, si el compositor que siguen muere, piden cerrar el
    // proceso (evita el popup huérfano tras cerrar sesión). Cada uno termina
    // solo si su compositor no está.
    spawn_niri_focus_watcher(tx.clone());
    spawn_hyprland_focus_watcher(tx.clone());

    tracing::info!("Bootstrap listo en {:?}", t_boot.elapsed());

    let mut omni_app = app::OmniClipApp::new();

    // Cache de popups por output. Lazy: creamos cada uno la primera vez que
    // se muestra el popup en ese monitor. Tras la primera vez, subsiguientes
    // SHOW en ese monitor son ~1ms.
    let mut cached: Vec<CachedPopup> = Vec::new();
    let mut active_idx: Option<usize> = None;
    let mut hidden = true; // arrancamos sin nada visible
    let mut show_retries: u32 = 0;

    // Ventanas del lector de markdown y el vigía de sus archivos.
    let mut ventanas: Vec<VentanaLector> = Vec::new();
    let tx_vigia = tx.clone();
    let mut vigia = vigia::Vigia::new(move |rutas| {
        let _ = tx_vigia.send(AppEvent::ArchivosCambiados(rutas));
    });

    // Primer show automático al arrancar (como antes: el popup aparece al
    // invocar el binario). Programamos un SHOW inmediato. Con `--open` se
    // abre solo la ventana del lector; el popup sigue oculto hasta su atajo.
    let _ = tx.send(match abrir_al_arrancar {
        Some(ruta) => AppEvent::Abrir(ruta),
        None => AppEvent::Show,
    });

    application.run_dispatcher();

    while let Ok(event) = rx.recv() {
        match event {
            AppEvent::Quit => {
                tracing::info!("El compositor que seguíamos murió; cerrando el popup.");
                break;
            }
            AppEvent::WaylandDispatch(token) => {
                let events = application.dispatch_pending(token);

                // Invalidación de cache: si un output desaparece (cerrar
                // laptop, apagar o desconectar un monitor) o el compositor
                // cierra la layer-surface (Hyprland lo hace al quitar el
                // output), se descarta ese popup cacheado. El siguiente SHOW lo
                // recrea en el output disponible. Sin esto, al volver el
                // monitor el SHOW reutilizaba una surface ya cerrada y el popup
                // no aparecía.
                for ev in &events {
                    let descartar: Box<dyn Fn(&CachedPopup) -> bool> = match ev {
                        WaylandEvent::OutputDestroyed(o) => {
                            Box::new(move |p: &CachedPopup| p.output.as_ref() == Some(o))
                        }
                        WaylandEvent::LayerShellClosed(l) => {
                            Box::new(move |p: &CachedPopup| p.layer.wl_surface() == l.wl_surface())
                        }
                        _ => continue,
                    };
                    let was_active_name =
                        active_idx.and_then(|i| cached.get(i).map(|p| p.output_name.clone()));
                    let antes = cached.len();
                    cached.retain(|p| {
                        let fuera = descartar(p);
                        if fuera {
                            tracing::info!(
                                "Popup de '{}' descartado (output retirado o surface cerrada)",
                                p.output_name
                            );
                        }
                        !fuera
                    });
                    if cached.len() != antes {
                        // Reindexar active_idx por nombre.
                        active_idx = was_active_name
                            .and_then(|n| cached.iter().position(|p| p.output_name == n));
                        if active_idx.is_none() {
                            hidden = true;
                        }
                    }
                }

                if let Some(idx) = active_idx {
                    if let Some(popup) = cached.get_mut(idx) {
                        if !hidden {
                            let first = &mut popup.first_frame_done;
                            popup.egui_surface.handle_events(
                                &mut application,
                                &events,
                                &mut |ctx| {
                                    if !*first {
                                        apply_one_time_setup(ctx);
                                        *first = true;
                                    }
                                    omni_app.ui(ctx);
                                },
                            );

                            // Cambió la geometría en Ajustes: hay que rehacer
                            // los layer-surfaces, porque se crean una vez y
                            // sobreviven al hide. Reutiliza el mismo camino
                            // que el botón de pánico por hotplug.
                            if omni_app.take_reload_surfaces_request() {
                                let _ = tx.send(AppEvent::ReloadSurfaces);
                            }

                            if omni_app.take_close_request() {
                                let t = Instant::now();
                                hide_popup(popup);
                                application.conn.flush().ok();
                                hidden = true;
                                tracing::info!("HIDE (off-screen) en {:?}", t.elapsed());
                            }
                        } else {
                            // Mantener vivo el surface oculto sin renderizar.
                            // Drain eventos para que el protocolo siga sano.
                            popup.egui_surface.handle_events(
                                &mut application,
                                &events,
                                &mut |_ctx| {},
                            );
                        }
                    }
                }

                // Ventanas del lector. Cada una filtra sus eventos por
                // superficie; el teclado lo recibe la que tiene el foco.
                let md_cache = omni_app.md_cache_mut();
                for v in ventanas.iter_mut() {
                    let first = &mut v.first_frame_done;
                    let lector = &mut v.lector;
                    v.egui_surface
                        .handle_events(&mut application, &events, &mut |ctx| {
                            if !*first {
                                apply_one_time_setup(ctx);
                                *first = true;
                            }
                            lector.ui(ctx, md_cache);
                        });

                    // Botón de cerrar / Super+Q: con cambios sin guardar no
                    // cierra, pide confirmación (hay que repintar para verla).
                    let superficie = v.egui_surface.get_content().wl_surface().clone();
                    let pidio_cierre = events.iter().any(|ev| {
                        matches!(ev, WaylandEvent::WindowRequestClose(w) if w.wl_surface() == &superficie)
                    });
                    if pidio_cierre {
                        v.lector.pedir_cierre();
                        v.egui_surface.request_frame();
                    }

                    let titulo = v.lector.titulo();
                    if titulo != v.titulo {
                        v.egui_surface.get_content().set_title(titulo.clone());
                        v.titulo = titulo;
                    }
                }
                let antes = ventanas.len();
                ventanas.retain_mut(|v| {
                    if v.lector.take_cerrar() {
                        vigia.soltar(v.lector.ruta());
                        tracing::info!("Lector cerrado: {}", v.lector.ruta().display());
                        false
                    } else {
                        true
                    }
                });
                if ventanas.len() != antes {
                    application.conn.flush().ok();
                }
            }
            AppEvent::Abrir(ruta) => {
                if let Some(v) = ventanas.iter_mut().find(|v| v.lector.ruta() == ruta) {
                    // Ya abierta. Sin xdg-activation no se puede traer al
                    // frente; al menos queda al día con el disco.
                    tracing::info!("{} ya estaba abierto en el lector", ruta.display());
                    v.lector.releer();
                    v.egui_surface.request_frame();
                    continue;
                }
                let t = Instant::now();
                let lector = match lector::Lector::abrir(ruta.clone()) {
                    Ok(l) => l,
                    Err(e) => {
                        tracing::warn!("No se pudo abrir {}: {e}", ruta.display());
                        continue;
                    }
                };
                let window = application.xdg_shell.create_window(
                    application.compositor_state.create_surface(&application.qh),
                    WindowDecorations::ServerDefault,
                    &application.qh,
                );
                let titulo = lector.titulo();
                window.set_title(titulo.clone());
                window.set_app_id(lector::APP_ID);
                window.set_min_size(Some((420, 300)));
                window.commit();
                let mut egui_surface =
                    EguiSurfaceState::new(&application, window, LECTOR_ANCHO, LECTOR_ALTO);
                // Scroll y animaciones al ritmo del monitor (frame callbacks), no de un
                // temporizador: el temporizador se desfasaba del refresco y el scroll daba
                // tirones aunque cada frame costara ~1 ms. El popup sigue con el
                // temporizador (se oculta fuera de pantalla, donde puede no haber callbacks).
                egui_surface.set_ritmo_vsync(true);
                if let Err(e) = vigia.vigilar(&ruta) {
                    tracing::warn!("No se vigilará {} (no recargará solo): {e}", ruta.display());
                }
                ventanas.push(VentanaLector {
                    egui_surface,
                    lector,
                    first_frame_done: false,
                    titulo,
                });
                application.conn.flush().ok();
                tracing::info!("Lector abierto: {} en {:?}", ruta.display(), t.elapsed());
            }
            AppEvent::ArchivosCambiados(rutas) => {
                for v in ventanas.iter_mut() {
                    if rutas.iter().any(|r| r == v.lector.ruta()) {
                        v.lector.releer();
                        v.egui_surface.request_frame();
                    }
                }
            }
            AppEvent::ReloadSurfaces => {
                let t = Instant::now();
                // Drop todas las surfaces cacheadas. El próximo SHOW las
                // recrea contra los outputs vivos.
                for p in cached.drain(..) {
                    hide_popup(&p);
                }
                // Que las surfaces nuevas partan de un dispositivo de GPU
                // limpio, como antes de compartirlo. Las ventanas del lector
                // conservan el suyo.
                wayapp::olvidar_gpu_compartida();
                active_idx = None;
                hidden = true;
                application.conn.flush().ok();
                tracing::info!("RELOAD: surfaces regeneradas en {:?}", t.elapsed());
                // Auto-show tras reload para que el usuario vea el popup.
                let _ = tx.send(AppEvent::Show);
            }
            AppEvent::Show => {
                let t = Instant::now();

                // Decidimos en qué output mostrar según config.
                let cfg = omniclip_shared::config::AppConfig::load();
                let mode = cfg.ui.display_mode.as_str();

                let raw_target: Option<String> = if let Some(fixed) = mode.strip_prefix("output:") {
                    Some(fixed.to_string())
                } else {
                    // "focused" u otro: cascada Niri → mango/dwl (zdwl-ipc-v2)
                    focused_output()
                };

                // Validamos que el output exista en la sesión actual.
                // Si el pin apunta a un monitor desconectado o niri falla,
                // caemos al primero disponible.
                let available: Vec<String> = available_output_names(&application);
                app::set_outputs(available.clone());

                // El SHOW automático del arranque llega antes de que el
                // compositor haya anunciado los outputs (wayapp no hace
                // roundtrip). Crear la surface así la ataba al output `''`
                // (el compositor elegía dónde) y el siguiente SHOW creaba otra
                // para el monitor real: dos surfaces, dos dispositivos wgpu.
                // Se reintenta en unos ms; tras ~0,5 s se sigue igual que antes.
                if available.is_empty() && show_retries < SHOW_MAX_RETRIES {
                    show_retries += 1;
                    let tx_retry = tx.clone();
                    std::thread::spawn(move || {
                        std::thread::sleep(SHOW_RETRY_DELAY);
                        let _ = tx_retry.send(AppEvent::Show);
                    });
                    continue;
                }
                show_retries = 0;
                let target_name = raw_target
                    .filter(|n| available.iter().any(|a| a == n))
                    .or_else(|| available.first().cloned())
                    .unwrap_or_default();

                // ¿Necesitamos cambiar de popup activo?
                let need_switch = match active_idx {
                    Some(i) => cached
                        .get(i)
                        .map(|p| p.output_name != target_name)
                        .unwrap_or(true),
                    None => true,
                };

                if need_switch {
                    // Ocultar el actual (si hay).
                    if let Some(i) = active_idx {
                        if let Some(p) = cached.get(i) {
                            hide_popup(&p);
                        }
                    }

                    // ¿Ya existe cache para ese output?
                    let pos = cached.iter().position(|p| p.output_name == target_name);
                    let idx = match pos {
                        Some(i) => i,
                        None => {
                            // Crearlo ahora (una vez por monitor por sesión).
                            let t_create = Instant::now();
                            let popup = create_popup(&application, &target_name);
                            tracing::info!(
                                "Popup creado para output '{}' en {:?}",
                                target_name,
                                t_create.elapsed()
                            );
                            cached.push(popup);
                            cached.len() - 1
                        }
                    };
                    active_idx = Some(idx);
                }

                if let Some(i) = active_idx {
                    if let Some(p) = cached.get(i) {
                        show_popup(p, cfg.ui.margin_top, cfg.ui.margin_left);
                        omni_app.on_show();
                        application.conn.flush().ok();
                        hidden = false;
                        tracing::info!("SHOW en '{}' en {:?}", p.output_name, t.elapsed());
                    }
                }
            }
        }
    }

    single_instance::cleanup_socket();
}

/// Oculta el popup sin destruir el LayerSurface (preserva wgpu state).
///
/// Con `fill_height` solo se saca por la izquierda: mover el margen superior
/// cambiaría el alto que calcula el compositor (anclado arriba y abajo) y
/// forzaría a rehacer la surface de wgpu a un tamaño absurdo.
fn hide_popup(popup: &CachedPopup) {
    let layer = &popup.layer;
    layer.set_keyboard_interactivity(KeyboardInteractivity::None);
    if popup.fill_height {
        layer.set_margin(popup.margin_top, 0, popup.margin_bottom, -20000);
    } else {
        layer.set_margin(-20000, 0, 0, -20000);
    }
    layer.commit();
}

/// Los márgenes llegan como parámetro, no leídos de disco: esto está en el
/// camino caliente del SHOW y `AppConfig::load()` haría I/O en cada apertura.
/// El llamador ya tiene la config cargada.
fn show_popup(popup: &CachedPopup, margin_top: i32, margin_left: i32) {
    let layer = &popup.layer;
    let margin_bottom = if popup.fill_height {
        popup.margin_bottom
    } else {
        0
    };
    layer.set_margin(margin_top, 0, margin_bottom, margin_left);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer.commit();
}

/// Calcula el tamaño del popup a partir del output asignado y los
/// porcentajes en `config.ui`. Si no podemos leer el output (raro),
/// usamos los fallbacks. Dejamos un colchón vertical del 6 % para evitar
/// overflow contra barras superiores/inferiores que no expongan
/// exclusive_zone — salvo con `fill_height`, donde mandan los márgenes.
fn compute_popup_size(
    output_state: &OutputState,
    output: Option<&WlOutput>,
    cfg: &omniclip_shared::config::AppConfig,
) -> (u32, u32) {
    let (out_w, out_h) = output
        .and_then(|o| output_state.info(o))
        .and_then(|info| info.logical_size.map(|(w, h)| (w as u32, h as u32)))
        .unwrap_or((POPUP_WIDTH_FALLBACK + 200, POPUP_HEIGHT_FALLBACK + 200));

    // Reservamos margen vertical para no chocar con la barra superior
    // del compositor + bordes. El factor 0.94 deja ~6% libre arriba/abajo.
    let max_h = (out_h as f32 * 0.94) as u32;
    let max_w = (out_w as f32 * 0.98) as u32;

    // `fill_height`: el alto lo mandan los márgenes, no los porcentajes.
    // Es el modo "columna": alto de pantalla menos el margen de arriba y el
    // de abajo. Se salta el tope del 94 % a propósito — quien lo activa quiere
    // exactamente el alto que pidió.
    if cfg.ui.fill_height {
        let margins = (cfg.ui.margin_top.max(0) + cfg.ui.margin_bottom.max(0)) as u32;
        let h = out_h.saturating_sub(margins).max(POPUP_HEIGHT_FALLBACK / 2);
        let w = if cfg.ui.width_px > 0 {
            cfg.ui.width_px.min(max_w)
        } else {
            (((out_w as f32) * cfg.ui.width_percent.clamp(0.2, 1.0)) as u32).min(max_w)
        };
        return (w.max(POPUP_WIDTH_FALLBACK / 2), h);
    }

    // Píxeles absolutos tienen prioridad si están definidos (>0).
    // Capeamos al output disponible para no salirnos del monitor.
    if cfg.ui.width_px > 0 && cfg.ui.height_px > 0 {
        let w = cfg.ui.width_px.min(max_w).max(POPUP_WIDTH_FALLBACK / 2);
        let h = cfg.ui.height_px.min(max_h).max(POPUP_HEIGHT_FALLBACK / 2);
        return (w, h);
    }

    let w_pct = cfg.ui.width_percent.clamp(0.2, 1.0);
    let h_pct = cfg.ui.height_percent.clamp(0.2, 1.0);

    let mut w = ((out_w as f32) * w_pct) as u32;
    let mut h = ((out_h as f32) * h_pct) as u32;
    w = w.clamp(POPUP_WIDTH_FALLBACK / 2, max_w);
    h = h.clamp(POPUP_HEIGHT_FALLBACK / 2, max_h);
    (w, h)
}

/// Crea un layer surface + estado egui anclado al output indicado por nombre.
/// Si `output_name` está vacío o no se encuentra, se pasa `None` al compositor
/// (comportamiento previo: el compositor elige).
fn create_popup(app: &Application, output_name: &str) -> CachedPopup {
    let surface = app.compositor_state.create_surface(&app.qh);

    let output: Option<WlOutput> = if output_name.is_empty() {
        None
    } else {
        find_output_by_name(&app.output_state, output_name)
    };

    let layer = app.layer_shell.create_layer_surface(
        &app.qh,
        surface,
        Layer::Overlay,
        Some("omniclip"),
        output.as_ref(),
    );

    // Tamaño dinámico: respeta width_percent/height_percent del config
    // y se ajusta al output real para no salirse del monitor activo.
    let cfg = omniclip_shared::config::AppConfig::load();
    let (popup_w, popup_h) = compute_popup_size(&app.output_state, output.as_ref(), &cfg);

    // `fill_height`: anclar arriba Y abajo con alto 0 y que el compositor
    // calcule el alto. Así descuenta la exclusive_zone de las barras (que el
    // cálculo propio no ve: en un monitor con barra arriba el popup se salía
    // por abajo justo el alto de la barra) además de los márgenes.
    let fill_height = cfg.ui.fill_height;
    let margin_bottom = if fill_height { cfg.ui.margin_bottom } else { 0 };
    if fill_height {
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT);
        layer.set_size(popup_w, 0);
    } else {
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        layer.set_size(popup_w, popup_h);
    }
    layer.set_margin(cfg.ui.margin_top, 0, margin_bottom, cfg.ui.margin_left);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    layer.commit();

    let egui_surface = EguiSurfaceState::new(app, layer.clone(), popup_w, popup_h);

    CachedPopup {
        output_name: output_name.to_string(),
        output,
        layer,
        fill_height,
        margin_top: cfg.ui.margin_top,
        margin_bottom,
        egui_surface,
        first_frame_done: false,
    }
}

/// Busca un `WlOutput` por su nombre (`eDP-1`, `DP-1`, etc.).
fn find_output_by_name(output_state: &OutputState, name: &str) -> Option<WlOutput> {
    for o in output_state.outputs() {
        if let Some(info) = output_state.info(&o) {
            if info.name.as_deref() == Some(name) {
                return Some(o);
            }
        }
    }
    None
}

fn available_output_names(app: &Application) -> Vec<String> {
    let mut v = Vec::new();
    for o in app.output_state.outputs() {
        if let Some(info) = app.output_state.info(&o) {
            if let Some(n) = info.name {
                v.push(n);
            }
        }
    }
    v
}

/// Consulta el output enfocado: primero lo que anotaron los observadores
/// (niri o Hyprland), después Niri por subproceso y por último mango/dwl.
/// Devuelve `None` si ningún backend conoce la respuesta — el llamador
/// caerá al primer output disponible.
/// Último output enfocado según el flujo de eventos del compositor (niri o
/// Hyprland). Lo mantiene al día un hilo en segundo plano, así que consultarlo
/// no cuesta nada.
static FOCUSED_OUTPUT: std::sync::OnceLock<std::sync::Arc<std::sync::Mutex<Option<String>>>> =
    std::sync::OnceLock::new();

fn focused_slot() -> std::sync::Arc<std::sync::Mutex<Option<String>>> {
    FOCUSED_OUTPUT
        .get_or_init(|| std::sync::Arc::new(std::sync::Mutex::new(None)))
        .clone()
}

/// Escucha `niri msg --json event-stream` y va anotando qué output tiene el
/// foco.
///
/// Antes se preguntaba con `niri msg focused-output` dentro del SHOW, y eso
/// **lanza un proceso**: medido, 13–15 ms de los ~15,5 ms que tardaba abrir el
/// popup. Es decir, casi todo el coste de mostrar la ventana era esperar a un
/// subproceso. Aquí el gasto se paga una vez al arrancar y en segundo plano.
///
/// Si niri no está (otro compositor), el subproceso `niri msg` no arranca o da
/// EOF inmediato sin emitir eventos; el hilo termina solo, no cierra nada y
/// `focused_output` cae al camino de siempre.
///
/// Si el niri que **sí** estábamos siguiendo muere (cierre de sesión), el
/// event-stream llega a EOF: en ese caso pedimos cerrar el proceso vía
/// `AppEvent::Quit`, para no quedar como popup huérfano apuntando a un socket
/// muerto y acaparando `popup.sock`. La distinción "otro compositor" vs "mi
/// niri murió" la da `saw_niri`: solo cerramos si llegamos a seguir a un niri
/// vivo (≥1 evento parseado).
fn spawn_niri_focus_watcher(tx: std::sync::mpsc::Sender<AppEvent>) {
    let slot = focused_slot();

    std::thread::spawn(move || {
        use std::collections::HashMap;
        use std::io::{BufRead, BufReader};
        use std::process::{Command, Stdio};

        let Ok(mut child) = Command::new("niri")
            .args(["msg", "--json", "event-stream"])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let Some(stdout) = child.stdout.take() else {
            return;
        };

        // workspace id → output, para resolver los eventos que solo traen id.
        let mut ws_output: HashMap<u64, String> = HashMap::new();

        // ¿Llegamos a seguir a un niri vivo? Distingue "otro compositor" (EOF
        // inmediato, sin eventos) de "mi niri murió" (EOF tras seguirlo).
        let mut saw_niri = false;

        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let Ok(ev) = serde_json::from_str::<serde_json::Value>(&line) else {
                continue;
            };
            // Un evento válido prueba que hay un niri emitiendo: a partir de
            // aquí, un EOF significa que ese niri murió.
            saw_niri = true;

            if let Some(w) = ev
                .get("WorkspacesChanged")
                .and_then(|v| v.get("workspaces"))
            {
                if let Some(arr) = w.as_array() {
                    ws_output.clear();
                    for ws in arr {
                        let (Some(id), Some(out)) = (
                            ws.get("id").and_then(|v| v.as_u64()),
                            ws.get("output").and_then(|v| v.as_str()),
                        ) else {
                            continue;
                        };
                        ws_output.insert(id, out.to_string());
                        if ws.get("is_focused").and_then(|v| v.as_bool()) == Some(true) {
                            *slot.lock().unwrap() = Some(out.to_string());
                        }
                    }
                }
            }

            if let Some(a) = ev.get("WorkspaceActivated") {
                if a.get("focused").and_then(|v| v.as_bool()) == Some(true) {
                    if let Some(out) = a
                        .get("id")
                        .and_then(|v| v.as_u64())
                        .and_then(|id| ws_output.get(&id))
                    {
                        *slot.lock().unwrap() = Some(out.clone());
                    }
                }
            }
        }

        // Salimos del bucle: EOF o error de lectura del event-stream. Si
        // veníamos siguiendo a un niri vivo, es que murió (cierre de sesión):
        // pedir cierre limpio del proceso. Si nunca vimos un niri (otro
        // compositor), no tocar nada — el fallback de `focused_output` sigue.
        if saw_niri {
            let _ = tx.send(AppEvent::Quit);
        }
    });
}

/// Equivalente de `spawn_niri_focus_watcher` para Hyprland, sin subprocesos:
/// pregunta una vez por `.socket.sock` (`j/monitors`) qué monitor tiene el
/// foco y luego sigue los eventos `focusedmon>>NOMBRE,WS` de `.socket2.sock`.
///
/// Sin `HYPRLAND_INSTANCE_SIGNATURE` (otro compositor) el hilo ni arranca. Si
/// el socket de eventos llega a EOF tras haberse conectado, Hyprland murió
/// (cierre de sesión): se pide `AppEvent::Quit`, igual que con niri.
fn spawn_hyprland_focus_watcher(tx: std::sync::mpsc::Sender<AppEvent>) {
    let (Some(runtime), Some(sig)) = (
        std::env::var_os("XDG_RUNTIME_DIR"),
        std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE"),
    ) else {
        return;
    };
    let dir = std::path::PathBuf::from(runtime).join("hypr").join(sig);
    let slot = focused_slot();

    std::thread::spawn(move || {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::os::unix::net::UnixStream;

        // Conectar a los eventos primero: así no se pierde un cambio de foco
        // que ocurra entre la consulta inicial y la suscripción.
        let Ok(events) = UnixStream::connect(dir.join(".socket2.sock")) else {
            return;
        };

        // Foco inicial.
        if let Ok(mut s) = UnixStream::connect(dir.join(".socket.sock")) {
            let mut buf = Vec::new();
            if s.write_all(b"j/monitors").is_ok() && s.read_to_end(&mut buf).is_ok() {
                if let Ok(serde_json::Value::Array(monitors)) =
                    serde_json::from_slice::<serde_json::Value>(&buf)
                {
                    let focused = monitors
                        .iter()
                        .find(|m| m.get("focused").and_then(|v| v.as_bool()) == Some(true));
                    if let Some(name) = focused.and_then(|m| m.get("name")?.as_str()) {
                        *slot.lock().unwrap() = Some(name.to_string());
                    }
                }
            }
        }

        for line in BufReader::new(events).lines().map_while(Result::ok) {
            // `focusedmonv2>>` también empieza por `focusedmon`, pero trae el
            // id del workspace en vez del nombre: el monitor es lo primero en
            // ambos, así que basta con la versión clásica.
            if let Some(rest) = line.strip_prefix("focusedmon>>") {
                if let Some(name) = rest.split(',').next().filter(|n| !n.is_empty()) {
                    *slot.lock().unwrap() = Some(name.to_string());
                }
            }
        }

        // EOF del socket de eventos: Hyprland murió.
        let _ = tx.send(AppEvent::Quit);
    });
}

fn focused_output() -> Option<String> {
    // En una sesión Umbriel nativa, preguntar al compositor es la fuente más
    // exacta y no depende de que el watcher de niri esté vivo.
    if std::env::var_os("UMBRIEL_SOCKET").is_some() {
        if let Some(name) = umbriel_focused_output() {
            return Some(name);
        }
    }

    // El valor observado no cuesta nada; solo si no hay nada anotado todavía
    // se paga el subproceso.
    if let Some(name) = FOCUSED_OUTPUT
        .get()
        .and_then(|s| s.lock().ok().and_then(|g| g.clone()))
    {
        return Some(name);
    }
    niri_focused_output().or_else(zdwl_ipc::focused_output)
}

/// Consulta a Umbriel cuál es el output enfocado.
///
/// Umbriel expone `umbriel outputs --json`; cada output trae `name` y
/// `focused`. Solo se llama dentro de una sesión Umbriel (`UMBRIEL_SOCKET`).
fn umbriel_focused_output() -> Option<String> {
    use std::process::Command;

    let out = Command::new("umbriel")
        .args(["outputs", "--json"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    focused_output_from_umbriel(&json)
}

fn focused_output_from_umbriel(json: &serde_json::Value) -> Option<String> {
    json.as_array()?
        .iter()
        .find(|output| output.get("focused").and_then(serde_json::Value::as_bool) == Some(true))
        .and_then(|output| output.get("name"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

/// Consulta a Niri cuál es el output actualmente focused.
/// Retorna `Some("eDP-1")` / `Some("DP-1")` o None si Niri no está o falla.
fn niri_focused_output() -> Option<String> {
    use std::process::Command;
    let out = Command::new("niri")
        .args(["msg", "--json", "focused-output"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    json.get("name")?.as_str().map(|s| s.to_string())
}

/// Configuración one-shot que se aplica al contexto egui creado por wayapp.
fn apply_one_time_setup(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    ctx.set_fonts(fonts);

    egui_extras::install_image_loaders(ctx);
    theme::apply_theme(ctx);

    let cfg = omniclip_shared::config::AppConfig::load();
    app::apply_font_scale(ctx, cfg.ui.font_size_base);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    #[test]
    fn cli_open_con_espacio_o_igual() {
        assert_eq!(
            parse_cli(&args(&["--open", "a.md"])),
            Cli::Abrir("a.md".into())
        );
        assert_eq!(
            parse_cli(&args(&["--open=/x/b.md"])),
            Cli::Abrir("/x/b.md".into())
        );
    }

    #[test]
    fn cli_open_sin_ruta_es_error() {
        assert!(matches!(parse_cli(&args(&["--open"])), Cli::Error(_)));
        assert!(matches!(parse_cli(&args(&["--open="])), Cli::Error(_)));
    }

    #[test]
    fn cli_lo_de_siempre_sigue_igual() {
        assert_eq!(parse_cli(&args(&[])), Cli::Lanzar);
        assert_eq!(parse_cli(&args(&["--show"])), Cli::Show);
        assert_eq!(parse_cli(&args(&["--reload-surface"])), Cli::Reload);
        assert_eq!(parse_cli(&args(&["-h"])), Cli::Ayuda);
        assert_eq!(parse_cli(&args(&["--desconocido"])), Cli::Lanzar);
    }

    #[test]
    fn resolver_archivo_da_ruta_absoluta_y_rechaza_directorios() {
        let dir = std::env::temp_dir().join(format!("omniclip-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("n.md");
        std::fs::write(&f, "#").unwrap();
        let abs = resolver_archivo(&f).unwrap();
        assert!(abs.is_absolute() && abs.ends_with("n.md"));
        assert!(resolver_archivo(&dir).is_err());
        assert!(resolver_archivo(&dir.join("no-existe.md")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn umbriel_enfoca_el_output_que_dice_la_snapshot() {
        let json: serde_json::Value = serde_json::from_str(
            r#"[
                {"name":"DP-1","focused":false},
                {"name":"DP-3","focused":true}
            ]"#,
        )
        .unwrap();

        assert_eq!(focused_output_from_umbriel(&json).as_deref(), Some("DP-3"));
    }

    #[test]
    fn umbriel_sin_output_enfocado_no_inventa_uno() {
        let json: serde_json::Value =
            serde_json::from_str(r#"[{"name":"DP-1","focused":false}]"#).unwrap();

        assert_eq!(focused_output_from_umbriel(&json), None);
    }
}
