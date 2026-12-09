//! Miniaturas de las imágenes del historial (texturas reducidas, LRU).
//!
//! Antes se dibujaba con `egui::Image::from_uri("file://…")`: los loaders de
//! `egui_extras` guardan **tres copias por imagen a resolución completa** (los
//! bytes del PNG, la imagen decodificada y la textura), aunque la lista la
//! muestre a 36×24 y la vista previa a 460×300 como máximo. Una captura del
//! escritorio (3000×1920) dejaba ~66 MB retenidos, y como la política era
//! olvidar lo que no se dibujó en el frame, al moverse por la lista se volvía
//! a decodificar entera una y otra vez.
//!
//! Ahora cada imagen se decodifica **una vez, en un hilo aparte**, se reduce al
//! tamaño en que se va a mostrar y solo se sube esa textura a la GPU. No queda
//! ninguna copia a resolución completa. Copiar/pegar no pasa por aquí: lee el
//! PNG original del disco (`App::copy_to_clipboard`), así que no pierde calidad.
//!
//! Uso desde los sitios de dibujo (`list.rs`, `preview.rs`):
//! `thumbnail(ctx, path, max_puntos)` devuelve la textura si ya está lista; si
//! no, encola la decodificación y devuelve `None` (dibujar un marcador). Cuando
//! termina, el hilo pide repintar. El loop principal (`OmniClipApp::ui`) llama
//! `ImageTracker::sweep(ctx)` al final de cada frame para aplicar el tope LRU.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, OnceLock};

/// Las miniaturas se generan al doble de los puntos en que se muestran (por
/// píxeles/punto), para que se vean nítidas también en pantallas HiDPI.
const SOBREMUESTREO: f32 = 2.0;

const CACHE_DATA_ID: &str = "omniclip::image_cache::cache";

/// Presupuesto de texturas por contexto. Una miniatura de lista pesa ~14 KB y
/// una vista previa como mucho ~2,2 MB, así que caben de sobra las visibles más
/// las recientes (volver a una imagen ya vista no la decodifica otra vez).
const PRESUPUESTO_BYTES: usize = 24 * 1024 * 1024;

/// Clave: ruta + tamaño máximo en píxeles. La lista y la vista previa piden
/// tamaños distintos de la misma imagen y cada uno tiene su textura.
type Clave = (String, u32, u32);

enum Entrada {
    Cargando,
    /// Textura y su peso en bytes (RGBA).
    Lista(egui::TextureHandle, usize),
    Fallida,
}

#[derive(Default)]
struct Cache {
    entradas: HashMap<Clave, Entrada>,
    /// Orden de uso: front = menos reciente.
    orden: Vec<Clave>,
    /// Pedidas en el frame en curso: nunca se desalojan (evita que lo visible
    /// se expulse a sí mismo y se decodifique en bucle).
    usadas_en_frame: HashSet<Clave>,
}

impl Cache {
    fn bytes(&self) -> usize {
        self.entradas
            .values()
            .map(|e| if let Entrada::Lista(_, b) = e { *b } else { 0 })
            .sum()
    }
}

type CacheCompartido = Arc<Mutex<Cache>>;

/// Hay un `egui::Context` por superficie (una por monitor) y las texturas
/// pertenecen a su contexto, así que el caché vive dentro de cada contexto.
fn cache_de(ctx: &egui::Context) -> CacheCompartido {
    let id = egui::Id::new(CACHE_DATA_ID);
    ctx.data_mut(|d| d.get_temp_mut_or_default::<CacheCompartido>(id).clone())
}

struct Trabajo {
    ctx: egui::Context,
    cache: CacheCompartido,
    clave: Clave,
}

/// Un solo hilo decodifica, en orden: así nunca hay más de una imagen a
/// resolución completa en memoria a la vez (el pico queda acotado).
fn decodificador() -> &'static Mutex<Sender<Trabajo>> {
    static TX: OnceLock<Mutex<Sender<Trabajo>>> = OnceLock::new();
    TX.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Trabajo>();
        std::thread::Builder::new()
            .name("omniclip-miniaturas".into())
            .spawn(move || {
                for t in rx {
                    decodificar(t);
                }
            })
            .expect("no se pudo crear el hilo de miniaturas");
        Mutex::new(tx)
    })
}

fn decodificar(t: Trabajo) {
    let (ruta, max_w, max_h) = &t.clave;

    // Si se desalojó mientras esperaba en la cola, no hace falta.
    if !matches!(
        t.cache.lock().unwrap().entradas.get(&t.clave),
        Some(Entrada::Cargando)
    ) {
        return;
    }

    let resultado = image::open(ruta).map(|img| {
        // `thumbnail` solo reduce (nunca amplía) y conserva la proporción.
        let img = if img.width() > *max_w || img.height() > *max_h {
            img.thumbnail(*max_w, *max_h)
        } else {
            img
        };
        let rgba = img.into_rgba8();
        let tam = [rgba.width() as usize, rgba.height() as usize];
        egui::ColorImage::from_rgba_unmultiplied(tam, rgba.as_raw())
    });

    let entrada = match resultado {
        Ok(color) => {
            let bytes = color.pixels.len() * 4;
            Entrada::Lista(
                t.ctx.load_texture(
                    format!("miniatura:{ruta}:{max_w}x{max_h}"),
                    color,
                    egui::TextureOptions::LINEAR,
                ),
                bytes,
            )
        }
        Err(e) => {
            tracing::warn!("No se pudo cargar la imagen {ruta}: {e}");
            Entrada::Fallida
        }
    };

    let mut cache = t.cache.lock().unwrap();
    // Solo se guarda si nadie la desalojó mientras se decodificaba; si no, la
    // textura se suelta aquí mismo al salir de ámbito.
    if let Some(e @ Entrada::Cargando) = cache.entradas.get_mut(&t.clave) {
        *e = entrada;
        drop(cache);
        t.ctx.request_repaint();
    }
}

/// Textura reducida de `ruta` para mostrarla en, como mucho, `max` puntos.
/// `None` mientras se decodifica (o si la imagen no se pudo leer).
pub fn thumbnail(
    ctx: &egui::Context,
    ruta: &str,
    max: egui::Vec2,
) -> Option<egui::load::SizedTexture> {
    let escala = ctx.pixels_per_point() * SOBREMUESTREO;
    let clave: Clave = (
        ruta.to_string(),
        (max.x * escala).round().max(1.0) as u32,
        (max.y * escala).round().max(1.0) as u32,
    );

    let cache = cache_de(ctx);
    let mut c = cache.lock().unwrap();

    // Marcar como usada (al final = más reciente).
    c.usadas_en_frame.insert(clave.clone());
    if let Some(pos) = c.orden.iter().position(|k| *k == clave) {
        let k = c.orden.remove(pos);
        c.orden.push(k);
    } else {
        c.orden.push(clave.clone());
    }

    match c.entradas.get(&clave) {
        Some(Entrada::Lista(tex, _)) => Some(egui::load::SizedTexture::from_handle(tex)),
        Some(Entrada::Cargando) | Some(Entrada::Fallida) => None,
        None => {
            c.entradas.insert(clave.clone(), Entrada::Cargando);
            drop(c);
            let _ = decodificador().lock().unwrap().send(Trabajo {
                ctx: ctx.clone(),
                cache,
                clave,
            });
            None
        }
    }
}

/// Aplica el tope de texturas por contexto: `capacity` entradas y
/// `PRESUPUESTO_BYTES`, lo que llegue antes.
pub struct ImageTracker {
    capacity: usize,
}

impl ImageTracker {
    pub fn new(capacity: usize) -> Self {
        Self { capacity }
    }

    /// Llamar al final de cada frame: desaloja las menos recientes por encima
    /// del tope, salvo las dibujadas en este frame. Al soltar el
    /// `TextureHandle` egui libera la textura.
    pub fn sweep(&mut self, ctx: &egui::Context) {
        let cache = cache_de(ctx);
        let mut c = cache.lock().unwrap();
        let mut i = 0;
        while (c.orden.len() > self.capacity || c.bytes() > PRESUPUESTO_BYTES) && i < c.orden.len()
        {
            if c.usadas_en_frame.contains(&c.orden[i]) {
                i += 1;
                continue;
            }
            let k = c.orden.remove(i);
            c.entradas.remove(&k);
        }
        c.usadas_en_frame.clear();
    }

    /// Olvida todo lo cacheado (al recargar items o cambiar de bóveda).
    pub fn forget_all(&mut self, ctx: &egui::Context) {
        let cache = cache_de(ctx);
        let mut c = cache.lock().unwrap();
        c.entradas.clear();
        c.orden.clear();
        c.usadas_en_frame.clear();
    }
}
