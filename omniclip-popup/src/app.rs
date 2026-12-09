/// Vista de Clipboard, extraída a `app/clipboard_view.rs` (HU-001 · F0.3).
/// Es submódulo de `app` para conservar el acceso a los campos privados de
/// `OmniClipApp`; el rediseño de esa vista se hace allí, no aquí.
mod clipboard_view;

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

use egui;
use egui::{Color32, Margin, Vec2};
use omniclip_shared::{
    cache,
    config::AppConfig,
    ipc,
    models::{ContentType, DaemonCommand, DaemonResponse, ItemMeta},
    paths,
};
use tracing::{info, warn};

use crate::design as tok;
use crate::smart_views::SmartFilter;
use crate::{icons, list::ItemList, preview::ItemPreview, search::FuzzySearch};

const ACTIVITY_BAR_WIDTH: f32 = 42.0;
/// Ancho del rail desplegado. Se dibuja en overlay: no empuja la lista
/// ni reflowa el contenido (HU-001 · CA8).
const RAIL_FLYOUT_WIDTH: f32 = 190.0;
/// Reposo necesario sobre el rail antes de desplegarlo. Atravesarlo camino
/// de otro sitio no debe abrirlo (CA20).
const RAIL_HOVER_DELAY: std::time::Duration = std::time::Duration::from_millis(200);

// Métrica compartida entre el rail y su desplegable. Ambos la consumen para
// que cada fila caiga exactamente sobre su icono: antes cada uno usaba sus
// propios números y el error se acumulaba hacia abajo (HU-001 · CA8).
/// Alto de una entrada de navegación (Clipboard, Notas, Búsqueda).
const RAIL_NAV_H: f32 = 36.0;
/// Alto de una entrada de lista inteligente. Es menor que las de navegación.
const RAIL_SMART_H: f32 = 32.0;
/// Separación entre el grupo de navegación y el de listas inteligentes.
const RAIL_GROUP_GAP: f32 = 6.0;
/// Respiro antes de la primera entrada.
const RAIL_TOP_PAD: f32 = 2.0;
/// Alto reservado para la barra de guardado de Ajustes, que se ancla al borde
/// inferior y queda fuera del área con scroll.
const SETTINGS_BAR_H: f32 = 58.0;
/// Alto de la banda de pestañas de Ajustes.
const SETTINGS_TABS_H: f32 = 42.0;

/// Qué hace una fila del rail desplegado. Cambiar de vista o de filtro son
/// las dos únicas cosas que puede hacer: nunca toca selección ni scroll.
enum RailAction {
    View(ActiveView),
    Smart(crate::smart_views::SmartFilter),
    GlobalSearch,
}

// Paleta Obsidian-like — neutral gray, más descansada que Catppuccin Mocha
const COL_BG: Color32 = tok::BG_CONTENT; // editor
#[allow(dead_code)]
const COL_PANEL: Color32 = tok::BG_PANEL; // sidebar
const COL_ACTIVITY: Color32 = tok::BG_ACTIVITY; // activity bar (más contraste)
#[allow(dead_code)]
const COL_HEADER: Color32 = tok::BG_PANEL;
const COL_HEADER_BORDER: Color32 = tok::BORDER;
#[allow(dead_code)]
const COL_ACTIVE: Color32 = tok::BG_SELECTED;
const COL_TEXT: Color32 = tok::TEXT;
const COL_MUTED: Color32 = tok::TEXT_MUTED;
const COL_BLUE: Color32 = tok::ACCENT;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ActiveView {
    ClipboardOnly,
    NotesOnly,
    GlobalSearch,
    Graph,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SettingsSection {
    General,
    /// Geometría del popup. Nace de la auditoría: 13 campos de config no
    /// tenían interfaz, y toda la forma de la ventana estaba entre ellos.
    Window,
    Clipboard,
    /// Incluye Bóvedas: gestionar dónde viven las notas es parte de Notas.
    Notes,
    Shortcuts,
    /// Política, Contribuir y Acerca de: tres pantallas de solo lectura no
    /// justificaban tres entradas de navegación.
    Info,
}

impl SettingsSection {
    fn label(&self) -> &'static str {
        match self {
            SettingsSection::General => "General",
            SettingsSection::Window => "Ventana",
            SettingsSection::Clipboard => "Clips",
            SettingsSection::Notes => "Notas",
            SettingsSection::Shortcuts => "Teclas",
            SettingsSection::Info => "Info",
        }
    }
    fn icon(&self) -> &'static str {
        match self {
            SettingsSection::General => icons::SETTINGS,
            SettingsSection::Window => icons::PALETTE,
            SettingsSection::Clipboard => icons::CLIPBOARD,
            SettingsSection::Notes => icons::NOTES,
            SettingsSection::Shortcuts => icons::KEYBOARD,
            SettingsSection::Info => icons::INFO,
        }
    }
    fn all() -> [SettingsSection; 6] {
        [
            SettingsSection::General,
            SettingsSection::Window,
            SettingsSection::Clipboard,
            SettingsSection::Notes,
            SettingsSection::Shortcuts,
            SettingsSection::Info,
        ]
    }
}

/// Parsea "Ctrl+Shift+P" → (modifiers, key).
fn parse_binding(s: &str) -> Option<(egui::Modifiers, egui::Key)> {
    let mut ctrl = false;
    let mut shift = false;
    let mut alt = false;
    let mut key: Option<egui::Key> = None;
    for part in s.split('+').map(|p| p.trim()) {
        match part.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => ctrl = true,
            "shift" => shift = true,
            "alt" => alt = true,
            "super" | "meta" | "mod" | "cmd" => {}
            other => {
                key = egui::Key::from_name(&capitalize(other));
            }
        }
    }
    key.map(|k| {
        (
            egui::Modifiers {
                alt,
                ctrl,
                shift,
                mac_cmd: false,
                command: ctrl,
            },
            k,
        )
    })
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(first) => first.to_ascii_uppercase().to_string() + c.as_str(),
        None => String::new(),
    }
}

/// Comprueba si el input actual coincide con un binding string.
/// Usa `consume_key` para que no se propague a otros handlers.
fn consume_binding(ctx: &egui::Context, binding: &str) -> bool {
    let Some((mods, key)) = parse_binding(binding) else {
        return false;
    };
    ctx.input_mut(|i| i.consume_key(mods, key))
}

/// Ajusta escala de fuentes a partir de font_size_base. Base default = 13.0.
/// Limpia un string de zero-width chars, BOM y whitespace redundante.
/// Preserva saltos de línea (sólo trim al final y reemplaza tabs interiores
/// raros). Diseñado para "pegar sin formato" desde Shift+Enter.
pub fn sanitize_plain_text(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            // Zero-width y marcas de dirección
            '\u{200B}'
            | '\u{200C}'
            | '\u{200D}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{FEFF}' => {}
            // NBSP → espacio normal
            '\u{00A0}' => out.push(' '),
            // Separadores de línea/párrafo Unicode → \n
            '\u{2028}' | '\u{2029}' => out.push('\n'),
            _ => out.push(c),
        }
    }
    // Recortar trailing whitespace por línea y final del string.
    let trimmed: Vec<String> = out.lines().map(|l| l.trim_end().to_string()).collect();
    trimmed.join("\n").trim_end().to_string()
}

/// Outputs conectados según Wayland (`wl_output`), sin depender del compositor: antes se
/// preguntaba a `niri msg outputs`, que en Hyprland siempre daba vacío, y en cada frame de Ajustes.
/// Los publica `main` en cada SHOW, así que mientras el popup se ve están al día.
static OUTPUTS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn set_outputs(mut names: Vec<String>) {
    names.sort();
    *OUTPUTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = names;
}

pub fn detected_outputs() -> Vec<String> {
    OUTPUTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Tarjeta visual para agrupar controles en la pantalla de Settings.
/// Fondo ligeramente más claro que el panel, borde sutil, esquinas
/// redondeadas. `title` (uppercase) aparece como eyebrow sobre el
/// contenido. Si está vacío, no se dibuja.
/// Fila de ajuste numérico: etiqueta y valor en la línea de arriba, control a
/// lo ancho debajo. Evita que una etiqueta larga y su control se peleen por la
/// misma fila, que es lo que producía textos superpuestos en 600 px.
fn slider_row(
    ui: &mut egui::Ui,
    label: &str,
    unidad: &str,
    valor: &mut u32,
    rango: std::ops::RangeInclusive<u32>,
) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(12.0).color(tok::TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(format!("{valor} {unidad}"))
                    .size(11.5)
                    .color(tok::ACCENT),
            );
        });
    });
    ui.add(egui::Slider::new(valor, rango).show_value(false));
}

/// Nota explicativa bajo una fila de ajuste.
fn row_hint(ui: &mut egui::Ui, texto: &str) {
    ui.label(egui::RichText::new(texto).size(10.5).color(tok::TEXT_MUTED));
}

/// Fila con deslizador de enteros. Etiqueta y valor arriba, control a lo ancho
/// debajo: una etiqueta larga ya no compite por la misma línea que su control.
fn slider_row_i(
    ui: &mut egui::Ui,
    label: &str,
    unidad: &str,
    valor: &mut i64,
    rango: std::ops::RangeInclusive<i64>,
    paso: f64,
) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(12.0).color(tok::TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let txt = if unidad.is_empty() {
                valor.to_string()
            } else {
                format!("{valor} {unidad}")
            };
            ui.label(egui::RichText::new(txt).size(11.5).color(tok::ACCENT));
        });
    });
    ui.add(
        egui::Slider::new(valor, rango)
            .step_by(paso)
            .show_value(false),
    );
}

/// Fila con deslizador decimal.
fn slider_row_f(
    ui: &mut egui::Ui,
    label: &str,
    valor: &mut f32,
    rango: std::ops::RangeInclusive<f32>,
    paso: f64,
) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(12.0).color(tok::TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(format!("{valor:.1}"))
                    .size(11.5)
                    .color(tok::ACCENT),
            );
        });
    });
    ui.add(
        egui::Slider::new(valor, rango)
            .step_by(paso)
            .show_value(false),
    );
}

/// Fila con interruptor. Aquí sí conviven en una línea: el control es de ancho
/// fijo y pequeño, así que no puede empujar a la etiqueta.
fn toggle_row(ui: &mut egui::Ui, label: &str, valor: &mut bool) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(12.0).color(tok::TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.checkbox(valor, "");
        });
    });
}

/// Fila de elección entre dos opciones, como conmutador segmentado: ambas
/// visibles, sin desplegar nada. Devuelve el valor elegido.
fn choice_row(
    ui: &mut egui::Ui,
    label: &str,
    actual: &str,
    opciones: [(&str, &str); 2],
) -> Option<String> {
    let mut elegido = None;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(label).size(12.0).color(tok::TEXT));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            for (valor, texto) in opciones.iter().rev() {
                let on = actual == *valor;
                let btn = egui::Button::new(egui::RichText::new(*texto).size(11.0).color(if on {
                    tok::TEXT
                } else {
                    tok::TEXT_MUTED
                }))
                .fill(if on {
                    tok::ACCENT_SOFT
                } else {
                    Color32::TRANSPARENT
                })
                .corner_radius(egui::CornerRadius::same(tok::R_MD));
                if ui.add(btn).clicked() {
                    elegido = Some(valor.to_string());
                }
            }
        });
    });
    elegido
}

pub fn settings_card<F: FnOnce(&mut egui::Ui)>(ui: &mut egui::Ui, title: &str, body: F) {
    egui::Frame::default()
        .fill(tok::BG_CONTENT)
        .stroke(egui::Stroke::new(1.0, tok::BG_HOVER))
        .corner_radius(egui::CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(16, 14))
        .show(ui, |ui| {
            if !title.is_empty() {
                ui.label(
                    egui::RichText::new(title)
                        .size(10.5)
                        .strong()
                        .color(COL_MUTED),
                );
                ui.add_space(8.0);
            }
            body(ui);
        });
    ui.add_space(12.0);
}

pub fn apply_font_scale(ctx: &egui::Context, base: f32) {
    let mut style = (*ctx.style()).clone();
    let scale = (base / 13.0).clamp(0.7, 1.7);
    style.text_styles = [
        (
            egui::TextStyle::Small,
            egui::FontId::new(11.0 * scale, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Body,
            egui::FontId::new(14.0 * scale, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Monospace,
            egui::FontId::new(13.0 * scale, egui::FontFamily::Monospace),
        ),
        (
            egui::TextStyle::Button,
            egui::FontId::new(14.0 * scale, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Heading,
            egui::FontId::new(18.0 * scale, egui::FontFamily::Proportional),
        ),
    ]
    .into();
    ctx.set_style(style);
}

fn configs_equal(a: &AppConfig, b: &AppConfig) -> bool {
    // Serialización estable → comparación barata y completa.
    serde_json::to_string(a).unwrap_or_default() == serde_json::to_string(b).unwrap_or_default()
}

fn build_date() -> String {
    // Fecha de build inyectada por build.rs (si existe) o hoy-ish.
    option_env!("OMNICLIP_BUILD_DATE")
        .unwrap_or("desconocida")
        .to_string()
}

fn parse_hex_opt(hex: &str) -> Option<Color32> {
    let h = hex.trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

fn cmd_item(
    title: &str,
    sub: &str,
    icon: &'static str,
    key: Command,
) -> crate::palette::PaletteItem<Command> {
    crate::palette::PaletteItem {
        title: title.to_string(),
        subtitle: if sub.is_empty() {
            None
        } else {
            Some(sub.to_string())
        },
        key,
        icon: Some(icon),
    }
}

/// Empty-state hermoso: icono Phosphor grande con opacidad baja + titular
/// + sublínea muted, centrados absolutamente en el espacio disponible.
/// Sin barras, sin toolbars — pantalla limpia que se siente intencional.
pub fn draw_empty_state(ui: &mut egui::Ui, icon: &str, title: &str, hint: &str) {
    let rect = ui.available_rect_before_wrap();
    ui.allocate_new_ui(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::centered_and_justified(
                egui::Direction::TopDown,
            )),
        |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space((rect.height() * 0.18).max(8.0));
                let icon_color = crate::theme::COL_TEXT_MUTED.linear_multiply(0.55);
                ui.label(egui::RichText::new(icon).size(64.0).color(icon_color));
                ui.add_space(14.0);
                ui.label(
                    egui::RichText::new(title)
                        .size(14.0)
                        .color(crate::theme::COL_TEXT_MUTED),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(hint)
                        .size(11.5)
                        .color(crate::theme::COL_TEXT_MUTED.linear_multiply(0.7)),
                );
            });
        },
    );
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Command {
    SwitchToClipboard,
    SwitchToNotes,
    OpenGlobalSearch,
    OpenGraph,
    NewClip,
    NewNote,
    ToggleNotesSidebar,
    RescanVault,
    ManageTags,
    OpenSettings,
    ToggleZenMode,
    InsertTemplate,
    FileHistory,
    Hide,
}

/// Presupuesto de bytes de `ContentCache` (además de su tope de entradas).
const CONTENT_CACHE_BYTES: usize = 16 * 1024 * 1024;

/// Caché LRU con interior mutability (RefCell). Capacidad máxima 50 entradas
/// y `CONTENT_CACHE_BYTES`.
pub struct ContentCache {
    inner: RefCell<InnerCache>,
}

struct InnerCache {
    map: HashMap<uuid::Uuid, String>,
    order: VecDeque<uuid::Uuid>,
    capacity: usize,
}

impl ContentCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            inner: RefCell::new(InnerCache {
                map: HashMap::with_capacity(capacity),
                order: VecDeque::with_capacity(capacity),
                capacity,
            }),
        }
    }

    pub fn get(&self, id: &uuid::Uuid) -> Option<String> {
        let mut inner = self.inner.borrow_mut();
        if inner.map.contains_key(id) {
            if let Some(pos) = inner.order.iter().position(|k| *k == *id) {
                inner.order.remove(pos);
                inner.order.push_back(*id);
            }
        }
        inner.map.get(id).cloned()
    }

    pub fn contains(&self, id: &uuid::Uuid) -> bool {
        self.inner.borrow().map.contains_key(id)
    }

    pub fn insert(&self, id: uuid::Uuid, content: String) {
        let mut inner = self.inner.borrow_mut();
        if inner.map.contains_key(&id) {
            inner.map.insert(id, content);
            if let Some(pos) = inner.order.iter().position(|k| *k == id) {
                inner.order.remove(pos);
                inner.order.push_back(id);
            }
            return;
        }
        if inner.map.len() >= inner.capacity {
            if let Some(lru) = inner.order.pop_front() {
                inner.map.remove(&lru);
            }
        }
        // Además del tope de entradas, un presupuesto en bytes: con textos de
        // 1 MB, 50 entradas podían retener ~70 MB. Nunca se desaloja la que
        // se está insertando.
        let nuevo = content.len();
        while !inner.order.is_empty()
            && inner.map.values().map(String::len).sum::<usize>() + nuevo > CONTENT_CACHE_BYTES
        {
            if let Some(lru) = inner.order.pop_front() {
                inner.map.remove(&lru);
            }
        }
        inner.map.insert(id, content);
        inner.order.push_back(id);
    }

    pub fn clear(&self) {
        let mut inner = self.inner.borrow_mut();
        inner.map.clear();
        inner.order.clear();
    }
}

pub struct OmniClipApp {
    config: AppConfig,
    search: FuzzySearch,
    item_list: ItemList,
    preview: ItemPreview,
    /// Caché LRU de contenidos cargados bajo demanda (50 entradas).
    content_cache: ContentCache,
    items: Vec<ItemMeta>,
    search_query: String,
    focus_search: bool,
    last_activity: std::time::Instant,
    last_refresh: std::time::Instant,
    active_view: ActiveView,
    notes: crate::notes::NotesPanel,
    global_search: crate::global_search::GlobalSearch,
    quick_switcher: crate::palette::Palette<std::path::PathBuf>,
    command_palette: crate::palette::Palette<Command>,
    graph: crate::graph::GraphView,
    tag_manager_open: bool,
    tag_manager_buffer: Vec<crate::tags::TagDef>,
    settings_tag_buffer: Vec<crate::tags::TagDef>,
    settings_section: SettingsSection,
    settings_config_buffer: Option<AppConfig>,
    toasts: crate::toast::ToastStack,
    /// Filtro activo por tag (click en pill de la lista).
    filter_tag: Option<String>,
    /// Filtro "Smart View": filtra el clipboard por heurística de contenido
    /// (comandos, JSON, JWT, SQL). Se alterna desde la activity bar.
    smart_filter: crate::smart_views::SmartFilter,
    /// Historial de comandos recientes para el command palette.
    recent_commands: std::collections::VecDeque<Command>,
    /// Seteado por `hide_window`. El runner (main.rs) consulta este flag
    /// después de cada frame y destruye el layer surface si está en `true`.
    close_requested: bool,
    /// Pide a `main.rs` regenerar los layer-surfaces. Lo activa guardar un
    /// cambio de geometría: la surface se crea una vez y sobrevive al hide,
    /// así que sin esto el tamaño nuevo no se vería hasta reiniciar.
    reload_surfaces_requested: bool,
    /// Modo Zen: oculta activity bar + status bar, el popup ocupa el 100%.
    zen_mode: bool,
    /// Instante en que el cursor entró en el rail. El desplegable espera a
    /// `RAIL_HOVER_DELAY` de reposo para no abrirse al cruzarlo de paso
    /// (HU-001 · CA20).
    rail_hover_since: Option<std::time::Instant>,
    /// Desplegable fijado con el teclado: no se cierra al salir el ratón
    /// (CA21).
    rail_pinned_open: bool,
    /// Estado del modal "Historial de archivo". None = cerrado.
    file_history: Option<FileHistoryModal>,
    /// Modal cosmético de JWT payload decodificado. `None` = cerrado.
    jwt_modal: Option<String>,
    /// Búsqueda global como overlay estilo Raycast: se renderiza flotando
    /// sobre la vista actual en vez de reemplazarla. `active_view` se
    /// mantiene intacto mientras la ventana está abierta.
    global_search_open: bool,
    /// Mtime del archivo de caché para evitar deserialización y alocación JSON redundante.
    last_cache_mtime: Option<std::time::SystemTime>,
    /// Caché de sintaxis para el modal JWT
    jwt_syntax_cache: crate::syntax::SyntaxCache,
    /// Notas de Markdown cacheadas (carga diferida)
    vault_items: Option<Vec<ItemMeta>>,
    /// Mtime del archivo de caché del vault
    vault_cache_mtime: Option<std::time::SystemTime>,
    /// Lista de bóvedas registradas (refresh perezoso desde config local).
    /// Se sincroniza desde `self.config.vaults.list` — no requiere IPC.
    /// El popover del status bar la lee y la dibuja.
    vaults_popover_open: bool,
    /// Buffer del nombre + path para "Añadir bóveda" en Settings.
    new_vault_name: String,
    new_vault_path: String,
    /// LRU agresivo de texturas de imágenes. Cap = `MAX_IMAGE_TEXTURES`
    /// (alineado con el límite de 5 imágenes del historial).
    image_tracker: crate::image_cache::ImageTracker,
}

/// Tope de miniaturas vivas por contexto (además del presupuesto en bytes de
/// `image_cache`). Cada imagen usa hasta dos (lista y vista previa), y ahora
/// son texturas reducidas, así que el tope cubre de sobra las 5 imágenes del
/// historial sin desalojar lo visible.
const MAX_IMAGE_TEXTURES: usize = 40;

struct FileHistoryModal {
    note_path: std::path::PathBuf,
    entries: Vec<crate::vault_git::HistoryEntry>,
    selected: usize,
    preview: String,
}

const CLIPBOARD_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(700);

impl OmniClipApp {
    pub fn new() -> Self {
        let config = AppConfig::load();

        // Lee cache JSON del disco en ~1ms en lugar de hacer IPC.
        // El daemon se arranca en background si no está vivo.
        let items = Self::load_items_fast();
        std::thread::spawn(Self::ensure_daemon);

        let mut item_list = ItemList::new();
        item_list.select_first_if_any(&items);

        // Pre-cargar contenido de los primeros 20 items en la cache LRU.
        let content_cache = ContentCache::new(50);
        for meta in items.iter().take(20) {
            if let Some(content) = cache::load_item_content(meta.id) {
                content_cache.insert(meta.id, content);
            }
        }

        let autosave_secs = config.notes.autosave_seconds;
        let git_tm = config.notes.git_time_machine;
        let active_vault_path = paths::vault_dir_from_config(&config);
        Self {
            config,
            search: FuzzySearch::new(),
            item_list,
            preview: ItemPreview::new(),
            content_cache,
            items,
            search_query: String::new(),
            focus_search: true,
            last_activity: std::time::Instant::now(),
            last_refresh: std::time::Instant::now(),
            active_view: ActiveView::ClipboardOnly,
            notes: {
                let mut n = crate::notes::NotesPanel::new();
                n.set_root(active_vault_path);
                n.autosave_seconds = autosave_secs;
                n.git_time_machine = git_tm;
                n
            },
            global_search: crate::global_search::GlobalSearch::new(),
            quick_switcher: crate::palette::Palette::new("Abrir nota"),
            command_palette: crate::palette::Palette::new("Comandos"),
            graph: crate::graph::GraphView::new(),
            tag_manager_open: false,
            tag_manager_buffer: Vec::new(),
            settings_tag_buffer: Vec::new(),
            settings_section: SettingsSection::General,
            settings_config_buffer: None,
            toasts: crate::toast::ToastStack::new(),
            filter_tag: None,
            smart_filter: SmartFilter::None,
            recent_commands: std::collections::VecDeque::new(),
            close_requested: false,
            reload_surfaces_requested: false,
            zen_mode: false,
            rail_hover_since: None,
            rail_pinned_open: false,
            file_history: None,
            jwt_modal: None,
            global_search_open: false,
            last_cache_mtime: None,
            jwt_syntax_cache: Default::default(),
            vault_items: None,
            vault_cache_mtime: None,
            vaults_popover_open: false,
            new_vault_name: String::new(),
            new_vault_path: String::new(),
            image_tracker: crate::image_cache::ImageTracker::new(MAX_IMAGE_TEXTURES),
        }
    }

    /// Marca el popup para cerrarse. El runner destruye el layer surface.
    fn hide_window(&mut self, _ctx: &egui::Context) {
        self.close_requested = true;
    }

    /// El runner lo consulta tras cada frame.
    pub fn take_close_request(&mut self) -> bool {
        std::mem::replace(&mut self.close_requested, false)
    }

    /// Caché del visor markdown del panel de notas, prestada a la ventana del
    /// lector para no cargar syntect dos veces.
    pub fn md_cache_mut(&mut self) -> &mut egui_commonmark::CommonMarkCache {
        self.notes.md_cache_mut()
    }

    pub fn take_reload_surfaces_request(&mut self) -> bool {
        std::mem::replace(&mut self.reload_surfaces_requested, false)
    }

    /// Invocado por el runner cuando recibe un SHOW mientras el popup está
    /// oculto. Refresca estado al hacerse visible.
    pub fn on_show(&mut self) {
        self.focus_search = true;
        self.last_activity = std::time::Instant::now();
        // Volver al tope: el popup se oculta sin destruirse, así que la
        // selección y el offset del scroll sobreviven entre aperturas.
        self.item_list.reset_view();
        // Las paletas son de un momento: una que quedó abierta al ocultar el popup (con su texto)
        // no debe reaparecer al volver a abrirlo. La vista sí se conserva.
        self.command_palette.close();
        self.quick_switcher.close();
        self.update_items();
        self.item_list.select_first_if_any(&self.items);
        self.last_refresh = std::time::Instant::now();
        self.close_requested = false;
    }

    /// Carga rápida del cache JSON del portapapeles. Retorna `Vec<ItemMeta>`
    /// (sin el payload `content`, que se carga bajo demanda vía ContentCache).
    fn load_items_fast() -> Vec<ItemMeta> {
        if let Some(items) = cache::read_clipboard() {
            return items
                .into_iter()
                .map(|item| {
                    let content = item.content.clone();
                    let content_type = item.content_type.clone();
                    let mut meta = ItemMeta::from(item);
                    meta.smart_categories =
                        crate::smart_views::detect_categories(&content, &content_type);
                    meta
                })
                .collect();
        }
        Self::load_items()
            .into_iter()
            .filter(|i| i.source == omniclip_shared::models::ItemSource::Clipboard)
            .collect()
    }

    /// Carga diferida del Vault desde su caché local independiente.
    fn load_vault_fast() -> Vec<ItemMeta> {
        if let Some(items) = cache::read_vault() {
            return items
                .into_iter()
                .map(|item| {
                    let content = item.content.clone();
                    let content_type = item.content_type.clone();
                    let mut meta = ItemMeta::from(item);
                    meta.smart_categories =
                        crate::smart_views::detect_categories(&content, &content_type);
                    meta
                })
                .collect();
        }
        Self::load_items()
            .into_iter()
            .filter(|i| i.source == omniclip_shared::models::ItemSource::Vault)
            .collect()
    }

    fn load_items() -> Vec<ItemMeta> {
        let socket_path = paths::ipc_socket_path();
        match ipc::send_command(&socket_path, DaemonCommand::GetAll) {
            Ok(DaemonResponse::Items(items)) => items.into_iter().map(ItemMeta::from).collect(),
            Ok(_) => Vec::new(),
            Err(e) => {
                warn!("Daemon not running: {e}");
                Vec::new()
            }
        }
    }

    /// Si el daemon no responde, intenta arrancarlo desde el mismo directorio
    /// que el popup y espera un momento a que abra el socket.
    fn ensure_daemon() {
        let socket = paths::ipc_socket_path();
        if ipc::send_command(&socket, DaemonCommand::GetAll).is_ok() {
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            warn!("No se pudo resolver current_exe para arrancar daemon");
            return;
        };
        let Some(dir) = exe.parent() else { return };
        let daemon_path = dir.join("omniclip-daemon");
        if !daemon_path.exists() {
            warn!("Daemon binary not found at {}", daemon_path.display());
            return;
        }
        info!("Arrancando daemon desde {}", daemon_path.display());
        let spawn_result = std::process::Command::new(&daemon_path)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        if spawn_result.is_err() {
            warn!("Fallo al spawn del daemon");
            return;
        }
        // Esperar a que el socket esté listo (hasta 2s, checks cada 100ms).
        for _ in 0..20 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            if ipc::send_command(&socket, DaemonCommand::GetAll).is_ok() {
                info!("Daemon arrancó correctamente");
                return;
            }
        }
        warn!("Daemon no respondió después de 2s");
    }
    fn run_search(&mut self, query: String) {
        self.search_query = query.clone();
        self.last_activity = std::time::Instant::now();
        let socket_path = paths::ipc_socket_path();
        if self.search_query.is_empty() {
            self.update_items();
            return;
        }
        match ipc::send_command(&socket_path, DaemonCommand::Search { query }) {
            Ok(DaemonResponse::Items(omnitems)) => {
                let metas: Vec<ItemMeta> = omnitems.into_iter().map(ItemMeta::from).collect();
                let results = self.search.search(&metas, &self.search_query);
                self.items = results;
            }
            Ok(_) | Err(_) => self.items = Vec::new(),
        }
    }

    /// Asegura que el contenido del item está en la cache LRU.
    /// Si no está, lo carga desde disco vía streaming JSON (O(k) donde k =
    /// posición del item en el archivo). Retorna el contenido como String.
    fn ensure_content(&self, id: uuid::Uuid) -> String {
        if let Some(content) = self.content_cache.get(&id) {
            return content;
        }
        match cache::load_item_content(id) {
            Some(content) => {
                let c = content.clone();
                self.content_cache.insert(id, content);
                c
            }
            None => {
                warn!("ensure_content: no se pudo cargar content para id={id}");
                String::new()
            }
        }
    }

    /// Copia el clip seleccionado como texto plano sanitizado: elimina
    /// zero-width chars, BOM, y normaliza whitespace. Útil cuando el origen
    /// trae basura invisible (pegado desde webs, Confluence, PDF, etc.).
    /// Abre el modal de historial para la nota activa. Si no hay nota, toast.
    fn open_file_history(&mut self) {
        let Some(path) = self.notes.selected_path().map(|p| p.to_path_buf()) else {
            self.toasts
                .warning("Abre una nota primero para ver su historial.");
            return;
        };
        let vault = self.notes.root_path().to_path_buf();
        let rel = match crate::vault_git::relative_in_vault(&vault, &path) {
            Some(r) => r,
            None => {
                self.toasts.error("La nota no está dentro del vault.");
                return;
            }
        };
        let entries = crate::vault_git::history(&vault, &rel, 50);
        if entries.is_empty() {
            self.toasts.info(
                "No hay historial todavía. Guarda la nota al menos una vez para iniciar el registro.",
            );
            return;
        }
        let preview = crate::vault_git::show_at(&vault, &rel, &entries[0].sha).unwrap_or_default();
        self.file_history = Some(FileHistoryModal {
            note_path: path,
            entries,
            selected: 0,
            preview,
        });
    }

    /// Renderiza el modal "Historial de archivo" si está abierto. Escrim +
    /// panel central con lista a la izquierda + preview a la derecha +
    /// botones Restaurar / Cancelar al pie.
    /// Overlay Raycast-style: scrim a pantalla completa + ventana flotante
    /// con **posición y tamaño absolutos** garantizados por `Area` +
    /// `allocate_exact_size`. No depende del contenido interno, así el
    /// modal no rebota al cambiar los resultados.
    fn ui_global_search_overlay(
        &mut self,
        ctx: &egui::Context,
    ) -> crate::global_search::GlobalSearchAction {
        // Scrim oscuro que tapa toda la pantalla (click fuera = cerrar).
        egui::Area::new(egui::Id::new("global_search_scrim"))
            .order(egui::Order::Foreground)
            // Mismo origen que el SidePanel del rail (su outer_margin es GAP),
            // para que cada fila caiga sobre su icono (HU-001 · CA8).
            .fixed_pos(egui::pos2(4.0, 4.0))
            .interactable(true)
            .show(ctx, |ui| {
                let screen = ctx.screen_rect();
                let (rect, resp) = ui.allocate_exact_size(screen.size(), egui::Sense::click());
                ui.painter().rect_filled(
                    rect,
                    egui::CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 160),
                );
                if resp.clicked() {
                    self.global_search_open = false;
                }
            });

        let mut action = crate::global_search::GlobalSearchAction::None;

        // Dimensiones absolutas. Calculamos una sola vez por frame a partir
        // del screen_rect; el Área las impone independientemente del
        // contenido interno.
        let screen = ctx.screen_rect();
        let win_w = (screen.width() * 0.78).clamp(460.0, 760.0);
        let win_h = (screen.height() * 0.78).clamp(420.0, 780.0);
        let top_offset = (screen.height() * 0.08).max(32.0);
        let win_x = screen.center().x - win_w * 0.5;
        let win_y = screen.top() + top_offset;
        let win_pos = egui::pos2(win_x, win_y);

        egui::Area::new(egui::Id::new("global_search_overlay"))
            .order(egui::Order::Tooltip)
            .fixed_pos(win_pos)
            .interactable(true)
            .show(ctx, |ui| {
                // Reservamos explícitamente el rect exacto. El painter pinta
                // el fondo redondeado con sombra; luego abrimos un sub-UI
                // del mismo rect (menos el margen) donde vive el search.
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(win_w, win_h), egui::Sense::hover());
                let painter = ui.painter();
                // Sombra: cuatro rects desplazados — barato y sin dependencias.
                let shadow_rect = rect.translate(egui::vec2(0.0, 6.0));
                painter.rect_filled(
                    shadow_rect.expand(6.0),
                    egui::CornerRadius::same(14),
                    Color32::from_rgba_unmultiplied(0, 0, 0, 60),
                );
                painter.rect_filled(rect, egui::CornerRadius::same(10), tok::BG_PANEL);
                painter.rect_stroke(
                    rect,
                    egui::CornerRadius::same(10),
                    egui::Stroke::new(1.0, COL_HEADER_BORDER),
                    egui::StrokeKind::Inside,
                );

                // Sub-UI con el rect exact del panel para que global_search
                // renderice adentro sin poder crecer.
                let inner_rect = rect.shrink(1.0);
                let builder = egui::UiBuilder::new()
                    .max_rect(inner_rect)
                    .layout(egui::Layout::top_down(egui::Align::Min));
                ui.scope_builder(builder, |ui| {
                    ui.set_min_size(inner_rect.size());
                    ui.set_max_size(inner_rect.size());
                    action = self.global_search.ui(ui);
                });
            });

        action
    }

    fn ui_jwt_modal(&mut self, ctx: &egui::Context) {
        let Some(pretty) = self.jwt_modal.clone() else {
            return;
        };
        // Scrim + ventana centrada con el payload formateado.
        egui::Area::new(egui::Id::new("jwt_modal_scrim"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(0.0, 0.0))
            .show(ctx, |ui| {
                let screen = ctx.screen_rect();
                ui.painter().rect_filled(
                    screen,
                    egui::CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(0, 0, 0, 140),
                );
            });
        let mut close = false;
        let mut copy = false;
        egui::Window::new("JWT Payload")
            .collapsible(false)
            .resizable(true)
            .default_size(egui::vec2(560.0, 420.0))
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("Payload decodificado (NO se validó la firma)")
                        .size(11.0)
                        .color(COL_MUTED),
                );
                ui.add_space(6.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut text = pretty.clone();
                        ui.add(
                            egui::TextEdit::multiline(&mut text)
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .desired_rows(14)
                                .layouter(&mut crate::syntax::layouter(
                                    &mut self.jwt_syntax_cache,
                                    12.5,
                                )),
                        );
                    });
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Copiar payload").clicked() {
                        copy = true;
                    }
                    if ui.button("Cerrar").clicked() {
                        close = true;
                    }
                });
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close = true;
        }
        if copy {
            let _ = std::process::Command::new("wl-copy")
                .arg("--")
                .arg(&pretty)
                .status();
            self.toasts.info("Payload copiado");
        }
        if close {
            self.jwt_modal = None;
        }
    }

    fn ui_file_history_modal(&mut self, ctx: &egui::Context) {
        let Some(modal) = self.file_history.as_mut() else {
            return;
        };

        // Esc cierra.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.file_history = None;
            return;
        }

        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("file_history_scrim"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                ui.painter().rect_filled(
                    screen,
                    egui::CornerRadius::ZERO,
                    egui::Color32::from_rgba_unmultiplied(0, 0, 0, 160),
                );
                // swallow clicks on scrim
                let _ = ui.interact(
                    screen,
                    egui::Id::new("file_history_scrim_swallow"),
                    egui::Sense::click(),
                );
            });

        let w = (screen.width() * 0.85).min(820.0);
        let h = (screen.height() * 0.78).min(640.0);
        let rect = egui::Rect::from_center_size(screen.center(), egui::vec2(w, h));

        let mut restore_requested: Option<(std::path::PathBuf, String)> = None;
        let mut close_requested = false;

        egui::Area::new(egui::Id::new("file_history_modal"))
            .order(egui::Order::Foreground)
            .fixed_pos(rect.min)
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(tok::BG_CONTENT)
                    .stroke(egui::Stroke::new(
                        1.0,
                        tok::BORDER,
                    ))
                    .corner_radius(8)
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_min_size(egui::vec2(w - 28.0, h - 28.0));
                        ui.set_max_size(egui::vec2(w - 28.0, h - 28.0));

                        // Header
                        let file_label = modal
                            .note_path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default();
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(format!("{} {}", icons::RESCAN, "Historial"))
                                    .size(14.0)
                                    .strong()
                                    .color(tok::TEXT),
                            );
                            ui.label(
                                egui::RichText::new(&file_label)
                                    .size(12.0)
                                    .color(tok::TEXT_MUTED),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.button(egui::RichText::new("✕").size(14.0)).clicked() {
                                        close_requested = true;
                                    }
                                },
                            );
                        });
                        ui.add_space(8.0);
                        ui.separator();
                        ui.add_space(8.0);

                        // Body: lista + preview
                        let body_h = ui.available_height() - 46.0;
                        let list_w = 240.0;
                        ui.horizontal_top(|ui| {
                            // Lista de commits
                            ui.allocate_ui_with_layout(
                                egui::vec2(list_w, body_h),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    egui::ScrollArea::vertical()
                                        .id_salt("fh_list_scroll")
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| {
                                            let mut new_sel: Option<usize> = None;
                                            for (i, e) in modal.entries.iter().enumerate() {
                                                let is_sel = i == modal.selected;
                                                let bg = if is_sel {
                                                    tok::BORDER
                                                } else {
                                                    egui::Color32::TRANSPARENT
                                                };
                                                let (rect, resp) = ui.allocate_exact_size(
                                                    egui::vec2(list_w - 6.0, 40.0),
                                                    egui::Sense::click(),
                                                );
                                                ui.painter().rect_filled(
                                                    rect,
                                                    egui::CornerRadius::same(4),
                                                    bg,
                                                );
                                                let inner = rect.shrink2(egui::vec2(8.0, 4.0));
                                                let builder = egui::UiBuilder::new()
                                                    .max_rect(inner)
                                                    .layout(egui::Layout::top_down(
                                                        egui::Align::Min,
                                                    ));
                                                ui.scope_builder(builder, |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            egui::RichText::new(&e.short_sha)
                                                                .monospace()
                                                                .size(10.5)
                                                                .color(tok::ACCENT),
                                                        );
                                                        ui.label(
                                                            egui::RichText::new(
                                                                crate::vault_git::human_time_ago(
                                                                    e.timestamp,
                                                                ),
                                                            )
                                                            .size(10.0)
                                                            .color(tok::TEXT_MUTED),
                                                        );
                                                    });
                                                    let msg = e
                                                        .message
                                                        .lines()
                                                        .next()
                                                        .unwrap_or("")
                                                        .chars()
                                                        .take(40)
                                                        .collect::<String>();
                                                    ui.label(
                                                        egui::RichText::new(msg)
                                                            .size(11.5)
                                                            .color(tok::TEXT),
                                                    );
                                                });
                                                if resp.clicked() {
                                                    new_sel = Some(i);
                                                }
                                                if resp.hovered() {
                                                    ui.ctx().set_cursor_icon(
                                                        egui::CursorIcon::PointingHand,
                                                    );
                                                }
                                            }
                                            if let Some(i) = new_sel {
                                                modal.selected = i;
                                            }
                                        });
                                },
                            );

                            ui.add_space(8.0);

                            // Preview
                            ui.allocate_ui_with_layout(
                                egui::vec2(ui.available_width(), body_h),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    egui::Frame::default()
                                        .fill(tok::BG_ACTIVITY)
                                        .stroke(egui::Stroke::new(
                                            1.0,
                                            tok::BORDER,
                                        ))
                                        .corner_radius(4)
                                        .inner_margin(egui::Margin::same(8))
                                        .show(ui, |ui| {
                                            egui::ScrollArea::vertical()
                                                .id_salt("fh_preview_scroll")
                                                .auto_shrink([false, false])
                                                .show(ui, |ui| {
                                                    ui.label(
                                                        egui::RichText::new(&modal.preview)
                                                            .monospace()
                                                            .size(12.0)
                                                            .color(tok::TEXT),
                                                    );
                                                });
                                        });
                                },
                            );
                        });

                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Selecciona un commit para ver su contenido; Restaurar sobrescribe la nota en disco.",
                                )
                                .size(10.5)
                                .color(tok::TEXT_MUTED),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let restore_btn = ui.add(
                                        egui::Button::new(
                                            egui::RichText::new("Restaurar esta versión")
                                                .size(12.0),
                                        )
                                        .fill(tok::ACCENT)
                                        .corner_radius(4),
                                    );
                                    if restore_btn.clicked() {
                                        restore_requested = Some((
                                            modal.note_path.clone(),
                                            modal.preview.clone(),
                                        ));
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("Cancelar").size(12.0),
                                            )
                                            .corner_radius(4),
                                        )
                                        .clicked()
                                    {
                                        close_requested = true;
                                    }
                                },
                            );
                        });
                    });
            });

        // Refrescar preview si cambió la selección.
        if let Some(m) = self.file_history.as_mut() {
            let current_sha = m.entries.get(m.selected).map(|e| e.sha.clone());
            if let Some(sha) = current_sha {
                let vault = self.notes.root_path().to_path_buf();
                if let Some(rel) = crate::vault_git::relative_in_vault(&vault, &m.note_path) {
                    if let Some(new_preview) = crate::vault_git::show_at(&vault, &rel, &sha) {
                        m.preview = new_preview;
                    }
                }
            }
        }

        if let Some((_path, content)) = restore_requested {
            if self.notes.replace_active_content(content) {
                self.toasts.success("Versión restaurada.");
            } else {
                self.toasts.error("No se pudo restaurar.");
            }
            self.file_history = None;
        }
        if close_requested {
            self.file_history = None;
        }
    }

    /// Picker nativo (rfd) que abre el directorio `_templates/` del vault.
    /// Al seleccionar un archivo, su contenido se inserta al inicio de la
    /// nota activa. Si no hay nota activa o el directorio no existe, avisa
    /// mediante toast.
    fn insert_template_from_picker(&mut self) {
        let templates_dir = self.notes.root_path().join("_templates");
        if !templates_dir.exists() {
            std::fs::create_dir_all(&templates_dir).ok();
            self.toasts.info(
                "Se creó vault/_templates/. Añade archivos .md allí para usarlos como plantillas.",
            );
            return;
        }
        let Some(file) = rfd::FileDialog::new()
            .set_directory(&templates_dir)
            .set_title("Selecciona una plantilla")
            .add_filter("Markdown / texto", &["md", "txt"])
            .pick_file()
        else {
            return;
        };
        let content = match std::fs::read_to_string(&file) {
            Ok(s) => s,
            Err(e) => {
                self.toasts
                    .error(&format!("No se pudo leer plantilla: {e}"));
                return;
            }
        };
        if self.notes.insert_at_top(&content) {
            self.set_view(ActiveView::NotesOnly);
            self.toasts.success(&format!(
                "Plantilla insertada: {}",
                file.file_name().unwrap_or_default().to_string_lossy()
            ));
        } else {
            self.toasts
                .warning("Abre una nota primero para insertar la plantilla.");
        }
    }

    fn select_item_and_close_plain(&mut self, ctx: &egui::Context, item_id: uuid::Uuid) {
        let Some(meta) = self.items.iter().find(|i| i.id == item_id).cloned() else {
            self.hide_window(ctx);
            return;
        };
        if matches!(meta.content_type, ContentType::Image) {
            self.select_item_and_close(ctx, item_id);
            return;
        }
        let content = self.ensure_content(meta.id);
        let effective = self.preview.effective_text_for(&meta, &content);
        let sanitized = sanitize_plain_text(&effective);

        if sanitized != content {
            let socket = paths::ipc_socket_path();
            let _ = ipc::send_command(
                &socket,
                DaemonCommand::SuppressNext {
                    content: sanitized.clone(),
                },
            );
        }
        Self::copy_text_or_item(&meta, sanitized);
        self.hide_window(ctx);
    }

    fn select_item_and_close(&mut self, ctx: &egui::Context, item_id: uuid::Uuid) {
        let t0 = std::time::Instant::now();

        let meta = match self.items.iter().find(|i| i.id == item_id).cloned() {
            Some(it) => it,
            None => {
                warn!("Item {item_id} no está en el cache local");
                self.hide_window(ctx);
                return;
            }
        };
        let t_lookup = t0.elapsed();

        let content = self.ensure_content(meta.id);
        let effective = self.preview.effective_text_for(&meta, &content);
        let is_dirty = effective != content;
        if is_dirty && !matches!(meta.content_type, ContentType::Image) {
            let socket = paths::ipc_socket_path();
            let _ = ipc::send_command(
                &socket,
                DaemonCommand::SuppressNext {
                    content: effective.clone(),
                },
            );
        }
        Self::copy_text_or_item(&meta, effective);
        let t_copy = t0.elapsed();

        std::thread::spawn(move || {
            let socket = paths::ipc_socket_path();
            let _ = ipc::send_command(&socket, DaemonCommand::Select { id: item_id });
        });

        info!(
            "Copied '{}' — lookup {:?}, copy spawn {:?}, total {:?}",
            meta.title,
            t_lookup,
            t_copy - t_lookup,
            t0.elapsed()
        );
        self.hide_window(ctx);
        info!("Close enviado en {:?}", t0.elapsed());
    }

    /// Copia texto arbitrario respetando el item (si es imagen, cae a raw bytes).
    fn copy_text_or_item(meta: &ItemMeta, text: String) {
        match meta.content_type {
            ContentType::Image => Self::copy_to_clipboard(meta, ""),
            _ => Self::copy_to_clipboard(meta, &text),
        }
    }

    fn copy_to_clipboard(meta: &ItemMeta, content: &str) {
        let (payload, mime): (Vec<u8>, Option<String>) = match meta.content_type {
            ContentType::Image => {
                let Some(path) = &meta.file_path else { return };
                let Ok(bytes) = std::fs::read(path) else {
                    return;
                };
                (bytes, Some("image/png".into()))
            }
            _ => (content.as_bytes().to_vec(), None),
        };

        std::thread::spawn(move || {
            use std::io::Write;
            use std::process::{Command, Stdio};

            let mut cmd = Command::new("setsid");
            cmd.arg("--fork").arg("wl-copy");
            if let Some(m) = &mime {
                cmd.arg("--type").arg(m);
            }
            cmd.stdin(Stdio::piped())
                .stdout(Stdio::null())
                .stderr(Stdio::null());

            if let Ok(mut child) = cmd.spawn() {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(&payload);
                    // drop stdin → EOF para wl-copy
                }
                // setsid --fork ya detachó; no esperamos al child.
                let _ = child.wait();
            }
        });
    }

    fn handle_palette_hotkeys(&mut self, ctx: &egui::Context) {
        // Ctrl+, → Settings (convención estándar).
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Comma)) {
            self.set_view(ActiveView::Settings);
        }
        // Ctrl+Shift+Z → toggle modo Zen.
        if ctx.input_mut(|i| {
            i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::Z)
        }) {
            self.zen_mode = !self.zen_mode;
        }
        let open_switcher = consume_binding(ctx, &self.config.keybindings.quick_switcher);
        if open_switcher {
            // Quick switcher recorre el vault aunque la vista activa siga
            // siendo Clipboard — necesita el árbol poblado.
            self.notes.ensure_loaded();
            let notes = self.notes.all_notes();
            let root = self.notes.root_path().to_path_buf();
            let items: Vec<crate::palette::PaletteItem<std::path::PathBuf>> = notes
                .into_iter()
                .map(|p| {
                    let title = p
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let subtitle = p
                        .strip_prefix(&root)
                        .ok()
                        .and_then(|r| r.parent())
                        .map(|d| d.to_string_lossy().into_owned())
                        .filter(|s| !s.is_empty());
                    crate::palette::PaletteItem {
                        title,
                        subtitle,
                        key: p,
                        icon: Some(icons::FILE),
                    }
                })
                .collect();
            self.quick_switcher.open(items);
        }

        // Command palette
        let open_palette = consume_binding(ctx, &self.config.keybindings.command_palette);
        if open_palette {
            let all = vec![
                cmd_item(
                    "Clipboard",
                    "Ver historial",
                    icons::CLIPBOARD,
                    Command::SwitchToClipboard,
                ),
                cmd_item("Notas", "Ver vault", icons::NOTES, Command::SwitchToNotes),
                cmd_item(
                    "Búsqueda global",
                    "Ctrl+Shift+F",
                    icons::SEARCH,
                    Command::OpenGlobalSearch,
                ),
                cmd_item(
                    "Vista gráfica",
                    "Grafo de links [[nota]]",
                    icons::CODE,
                    Command::OpenGraph,
                ),
                cmd_item(
                    "Nuevo clip",
                    "Crear snippet manual",
                    icons::PLUS,
                    Command::NewClip,
                ),
                cmd_item("Nueva nota", "En vault", icons::FILE_PLUS, Command::NewNote),
                cmd_item(
                    "Toggle sidebar notas",
                    "Ctrl+B",
                    icons::SIDEBAR_TOGGLE,
                    Command::ToggleNotesSidebar,
                ),
                cmd_item(
                    "Rescan vault",
                    "Recargar notas del disco",
                    icons::RESCAN,
                    Command::RescanVault,
                ),
                cmd_item(
                    "Gestionar tags",
                    "Editar nombres y colores",
                    icons::TAG,
                    Command::ManageTags,
                ),
                cmd_item("Ajustes", "Ctrl+,", icons::SETTINGS, Command::OpenSettings),
                cmd_item(
                    "Modo Zen",
                    "Ctrl+Shift+Z · ocultar barras",
                    icons::SIDEBAR_TOGGLE,
                    Command::ToggleZenMode,
                ),
                cmd_item(
                    "Insertar plantilla…",
                    "Desde vault/_templates/",
                    icons::FILE_PLUS,
                    Command::InsertTemplate,
                ),
                cmd_item(
                    "Ver historial de archivo",
                    "Commits locales de la nota activa",
                    icons::RESCAN,
                    Command::FileHistory,
                ),
                cmd_item("Ocultar", "Esc", icons::CLOSE, Command::Hide),
            ];
            // Recientes primero, luego el resto.
            let recent: Vec<Command> = self.recent_commands.iter().cloned().collect();
            let mut ordered: Vec<crate::palette::PaletteItem<Command>> = Vec::new();
            for rk in &recent {
                if let Some(it) = all.iter().find(|i| i.key == *rk) {
                    ordered.push(crate::palette::PaletteItem {
                        title: it.title.clone(),
                        subtitle: it.subtitle.clone(),
                        key: it.key.clone(),
                        icon: it.icon,
                    });
                }
            }
            for it in &all {
                if !recent.contains(&it.key) {
                    ordered.push(crate::palette::PaletteItem {
                        title: it.title.clone(),
                        subtitle: it.subtitle.clone(),
                        key: it.key.clone(),
                        icon: it.icon,
                    });
                }
            }
            self.command_palette.open(ordered);
        }
    }

    fn render_tag_manager(&mut self, ctx: &egui::Context) -> bool {
        if !self.tag_manager_open {
            return false;
        }
        let mut close = false;
        let mut save = false;
        let mut delete: Option<usize> = None;
        let mut add_new = false;

        // Scrim que bloquea clicks del fondo
        egui::Area::new(egui::Id::new("tag_mgr_scrim"))
            .fixed_pos(egui::pos2(0.0, 0.0))
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ctx, |ui| {
                let screen = ui.ctx().content_rect();
                ui.painter().rect_filled(
                    screen,
                    egui::CornerRadius::ZERO,
                    Color32::from_rgba_premultiplied(0, 0, 0, 160),
                );
                let _ = ui.allocate_rect(screen, egui::Sense::click());
            });

        egui::Area::new(egui::Id::new("tag_mgr"))
            .order(egui::Order::Tooltip)
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .show(ctx, |ui| {
                egui::Frame::default()
                    .fill(tok::BG_PANEL)
                    .stroke(egui::Stroke::new(1.0, COL_HEADER_BORDER))
                    .corner_radius(egui::CornerRadius::same(8))
                    .inner_margin(Margin::same(14))
                    .show(ui, |ui| {
                        ui.set_min_width(520.0);
                        ui.set_max_width(520.0);

                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Gestionar tags")
                                    .size(14.0)
                                    .strong()
                                    .color(COL_TEXT),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button(egui::RichText::new("×").size(14.0))
                                        .clicked()
                                    {
                                        close = true;
                                    }
                                },
                            );
                        });
                        ui.separator();
                        ui.add_space(4.0);
                        ui.label(
                            egui::RichText::new(
                                "Color en formato #RRGGBB. Los cambios aplican al guardar.",
                            )
                            .size(10.5)
                            .color(COL_MUTED),
                        );
                        ui.add_space(6.0);

                        egui::ScrollArea::vertical()
                            .id_salt("tag_mgr_scroll")
                            .max_height(360.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                for (i, t) in self.tag_manager_buffer.iter_mut().enumerate() {
                                    ui.horizontal(|ui| {
                                        // Swatch de color
                                        let color = parse_hex_opt(&t.color_hex).unwrap_or(COL_TEXT);
                                        let (rect, _) = ui.allocate_exact_size(
                                            egui::vec2(20.0, 20.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            rect,
                                            egui::CornerRadius::same(4),
                                            color,
                                        );
                                        ui.add(
                                            egui::TextEdit::singleline(&mut t.name)
                                                .desired_width(140.0),
                                        );
                                        ui.add(
                                            egui::TextEdit::singleline(&mut t.color_hex)
                                                .desired_width(90.0),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .small_button(
                                                        egui::RichText::new(icons::TRASH)
                                                            .size(12.0)
                                                            .color(tok::ACCENT_DANGER),
                                                    )
                                                    .clicked()
                                                {
                                                    delete = Some(i);
                                                }
                                            },
                                        );
                                    });
                                    ui.add_space(4.0);
                                }
                            });

                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            if ui
                                .button(
                                    egui::RichText::new(format!("{}  Añadir", icons::PLUS))
                                        .size(11.5)
                                        .color(COL_TEXT),
                                )
                                .clicked()
                            {
                                add_new = true;
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("Guardar")
                                                    .size(11.5)
                                                    .color(Color32::WHITE),
                                            )
                                            .fill(tok::ACCENT_SUCCESS.linear_multiply(0.6)),
                                        )
                                        .clicked()
                                    {
                                        save = true;
                                    }
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new("Cancelar")
                                                    .size(11.5)
                                                    .color(COL_MUTED),
                                            )
                                            .fill(Color32::TRANSPARENT),
                                        )
                                        .clicked()
                                    {
                                        close = true;
                                    }
                                },
                            );
                        });
                    });
            });

        if add_new {
            self.tag_manager_buffer.push(crate::tags::TagDef {
                name: "nuevo".to_string(),
                color_hex: "#8CA0F0".to_string(),
            });
        }
        if let Some(i) = delete {
            self.tag_manager_buffer.remove(i);
        }
        if save {
            crate::tags::update_tags(self.tag_manager_buffer.clone());
            self.tag_manager_open = false;
        }
        if close {
            self.tag_manager_open = false;
        }
        true
    }

    /// Render temprano: procesa paletas y retorna true si alguna estaba abierta.
    fn render_palettes_early(&mut self, ctx: &egui::Context) -> bool {
        use crate::palette::PaletteResult;
        let open = self.quick_switcher.is_open() || self.command_palette.is_open();
        if !open {
            return false;
        }
        match self.quick_switcher.show(ctx) {
            PaletteResult::Selected(path) => {
                self.set_view(ActiveView::NotesOnly);
                self.notes.open_path(path);
            }
            PaletteResult::None => {}
        }
        match self.command_palette.show(ctx) {
            PaletteResult::Selected(cmd) => self.execute_command(cmd),
            PaletteResult::None => {}
        }
        true
    }

    fn execute_command(&mut self, cmd: Command) {
        // Track como reciente (remueve duplicado, push front, cap 4).
        self.recent_commands.retain(|c| c != &cmd);
        self.recent_commands.push_front(cmd.clone());
        while self.recent_commands.len() > 4 {
            self.recent_commands.pop_back();
        }
        match cmd {
            Command::SwitchToClipboard => self.set_view(ActiveView::ClipboardOnly),
            Command::SwitchToNotes => self.set_view(ActiveView::NotesOnly),
            Command::OpenGlobalSearch => self.open_global_search(),
            Command::OpenGraph => {
                self.notes.ensure_loaded();
                self.graph
                    .rebuild(self.notes.root_path(), &self.notes.all_notes());
                self.set_view(ActiveView::Graph);
            }
            Command::NewClip => {
                self.set_view(ActiveView::ClipboardOnly);
                self.create_manual_clip();
            }
            Command::NewNote => {
                self.set_view(ActiveView::NotesOnly);
                self.notes.start_create_note_at_root();
            }
            Command::ToggleNotesSidebar => self.notes.toggle_sidebar(),
            Command::RescanVault => {
                self.notes.rescan();
                let _ = ipc::send_command(&paths::ipc_socket_path(), DaemonCommand::RescanVault);
            }
            Command::ManageTags => {
                self.tag_manager_buffer = crate::tags::all_tags();
                self.tag_manager_open = true;
            }
            Command::OpenSettings => self.set_view(ActiveView::Settings),
            Command::ToggleZenMode => self.zen_mode = !self.zen_mode,
            Command::InsertTemplate => self.insert_template_from_picker(),
            Command::FileHistory => self.open_file_history(),
            Command::Hide => self.close_requested = true,
        }
    }

    fn dispatch_detail_action(&mut self, action: crate::preview::DetailAction) {
        use crate::preview::DetailAction;
        let socket = paths::ipc_socket_path();
        match action {
            DetailAction::None => {}
            DetailAction::Copy => {
                if let Some(meta) = self.item_list.get_selected(&self.items).cloned() {
                    let content = self.ensure_content(meta.id);
                    let effective = self.preview.effective_text_for(&meta, &content);
                    let is_dirty = effective != content;
                    if is_dirty && !matches!(meta.content_type, ContentType::Image) {
                        let _ = ipc::send_command(
                            &socket,
                            DaemonCommand::SuppressNext {
                                content: effective.clone(),
                            },
                        );
                    }
                    Self::copy_text_or_item(&meta, effective);
                    let id = meta.id;
                    std::thread::spawn(move || {
                        let s = paths::ipc_socket_path();
                        let _ = ipc::send_command(&s, DaemonCommand::Select { id });
                    });
                    self.close_requested = true;
                }
            }
            DetailAction::TogglePin => {
                if let Some(meta) = self.item_list.get_selected(&self.items).cloned() {
                    let _ = ipc::send_command(&socket, DaemonCommand::TogglePin { id: meta.id });
                    self.reload_items();
                }
            }
            DetailAction::Delete => {
                if let Some(meta) = self.item_list.get_selected(&self.items).cloned() {
                    let _ = ipc::send_command(&socket, DaemonCommand::Delete { id: meta.id });
                    self.reload_items();
                }
            }
            DetailAction::UpdateContent { id, content } => {
                let _ = ipc::send_command(&socket, DaemonCommand::UpdateContent { id, content });
                self.content_cache.clear();
                self.reload_items();
            }
            DetailAction::SetTags { id, tags } => {
                let _ = ipc::send_command(&socket, DaemonCommand::SetTags { id, tags });
                self.reload_items();
            }
            DetailAction::CopyNoNewline => {
                if let Some(meta) = self.item_list.get_selected(&self.items).cloned() {
                    let content = self.ensure_content(meta.id);
                    let effective = self.preview.effective_text_for(&meta, &content);
                    let sanitized = crate::smart_views::strip_newlines(&effective);
                    let _ = ipc::send_command(
                        &socket,
                        DaemonCommand::SuppressNext {
                            content: sanitized.clone(),
                        },
                    );
                    Self::copy_text_or_item(&meta, sanitized);
                    self.toasts.info("Copiado sin saltos de línea");
                    self.close_requested = true;
                }
            }
            DetailAction::ShowJwtPayload { pretty_json } => {
                self.jwt_modal = Some(pretty_json);
            }
        }
    }

    fn create_manual_clip(&mut self) {
        let socket = paths::ipc_socket_path();
        let _ = ipc::send_command(
            &socket,
            DaemonCommand::CreateManual {
                content: String::new(),
                content_type: ContentType::PlainText,
            },
        );
        self.reload_items();
        self.item_list.reset_selection();
        self.item_list.select_first_if_any(&self.items);
        // El ítem recién creado está en el top (ORDER BY pinned DESC, created_at DESC).
        // Con ItemMeta no tenemos content aquí; el más reciente (primero) es el nuevo clip.
        if let Some(newest) = self.items.first() {
            self.preview.track_new_empty_clip(newest.id);
        }
        self.preview.request_editor_focus();
    }

    fn tick_preview_maintenance(&mut self) {
        if let Some(stale_id) = self.preview.drain_stale_empty(&self.items) {
            let socket = paths::ipc_socket_path();
            let _ = ipc::send_command(&socket, DaemonCommand::Delete { id: stale_id });
            self.reload_items();
        }
    }

    fn reload_items(&mut self) {
        self.update_items();
        self.last_refresh = std::time::Instant::now();
    }

    fn update_items(&mut self) {
        let mut all = Self::load_items_fast();
        if self.active_view == ActiveView::NotesOnly
            || self.global_search_open
            || self.active_view == ActiveView::GlobalSearch
        {
            if self.vault_items.is_none() {
                self.vault_items = Some(Self::load_vault_fast());
            }
            if let Some(vault) = &self.vault_items {
                all.extend(vault.clone());
            }
            // Sort to keep correct order
            all.sort_by(|a, b| {
                b.pinned
                    .cmp(&a.pinned)
                    .then(b.created_at.cmp(&a.created_at))
            });
        }
        self.items = all;
    }

    fn set_view(&mut self, view: ActiveView) {
        if self.active_view != view {
            self.active_view = view;
            // Lazy-load del vault: solo escanea disco la primera vez que el
            // usuario entra a Notes (o a vistas que dependen del árbol).
            // Si arranca y solo usa el clipboard, jamás se toca el vault.
            if matches!(
                self.active_view,
                ActiveView::NotesOnly | ActiveView::GlobalSearch | ActiveView::Graph
            ) {
                self.notes.ensure_loaded();
            }
            self.update_items();
            if self.active_view == ActiveView::ClipboardOnly {
                self.focus_search = true;
            }
            if self.active_view == ActiveView::GlobalSearch {
                self.global_search.request_focus();
            }
            self.last_activity = std::time::Instant::now();
        }
    }

    /// Abre el overlay de búsqueda global sin perder la vista actual. Si
    /// ya estaba abierto, solo re-enfoca el input.
    fn open_global_search(&mut self) {
        self.global_search_open = true;
        // El overlay de búsqueda global consulta el vault — necesita el
        // árbol poblado aunque la vista activa siga siendo Clipboard.
        self.notes.ensure_loaded();
        self.update_items();
        self.global_search.request_focus();
        self.last_activity = std::time::Instant::now();
    }

    fn close_global_search(&mut self) {
        self.global_search_open = false;
        self.update_items();
    }
}

impl OmniClipApp {
    pub fn ui(&mut self, ctx: &egui::Context) {
        // Fondo opaco sobre toda la viewport ANTES de cualquier panel.
        // wgpu limpia el framebuffer en alpha=0 (transparente); sin esto,
        // los gaps entre cards muestran el wallpaper del compositor.
        //
        // Va al mismo nivel que el rail y que `panel_fill`, no al negro de
        // COL_VOID: siendo el plano que asoma por cada junta, era lo que hacía
        // leer franjas negras entre los bloques (HU-001 · RF-R05).
        let screen = ctx.screen_rect();
        ctx.layer_painter(egui::LayerId::background()).rect_filled(
            screen,
            egui::CornerRadius::ZERO,
            crate::theme::COL_SURFACE_MUTED,
        );

        let has_input = ctx.input(|i| !i.events.is_empty() || i.pointer.is_moving());
        if has_input {
            self.last_activity = std::time::Instant::now();
        }
        if self.config.ui.auto_close_seconds > 0 {
            let elapsed = self.last_activity.elapsed().as_secs();
            if elapsed >= self.config.ui.auto_close_seconds {
                self.hide_window(ctx);
                return;
            }
        }

        // Polling del clipboard: cuando el panel está visible y no hay búsqueda
        // activa, refresca items cada ~700ms para captar copias nuevas.
        let clipboard_visible = self.active_view == ActiveView::ClipboardOnly;
        if clipboard_visible {
            if self.search_query.trim().is_empty()
                && self.last_refresh.elapsed() >= CLIPBOARD_POLL_INTERVAL
            {
                if let Ok(metadata) = std::fs::metadata(omniclip_shared::paths::items_cache_path())
                {
                    if let Ok(mtime) = metadata.modified() {
                        let should_reload = match self.last_cache_mtime {
                            Some(last) => mtime > last,
                            None => true,
                        };
                        if should_reload {
                            self.update_items();
                            self.item_list.select_first_if_any(&self.items);
                            self.last_cache_mtime = Some(mtime);
                            // Recarga de items → invalida cualquier path viejo
                            // que pueda haber sido eliminado por el daemon.
                            self.image_tracker.forget_all(ctx);
                        }
                    }
                } else {
                    // Si falla el stat, hacemos el load (ej. primera vez)
                    self.update_items();
                    self.item_list.select_first_if_any(&self.items);
                }
                self.last_refresh = std::time::Instant::now();
            }
            ctx.request_repaint_after(CLIPBOARD_POLL_INTERVAL);
            self.tick_preview_maintenance();
        }

        // Polling del Vault: cuando NotesOnly está activo
        let vault_visible = self.active_view == ActiveView::NotesOnly;
        if vault_visible {
            if self.search_query.trim().is_empty()
                && self.last_refresh.elapsed() >= CLIPBOARD_POLL_INTERVAL
            {
                if let Ok(metadata) = std::fs::metadata(omniclip_shared::paths::vault_cache_path())
                {
                    if let Ok(mtime) = metadata.modified() {
                        let should_reload = match self.vault_cache_mtime {
                            Some(last) => mtime > last,
                            None => true,
                        };
                        if should_reload {
                            self.vault_items = Some(Self::load_vault_fast());
                            self.update_items();
                            self.item_list.select_first_if_any(&self.items);
                            self.vault_cache_mtime = Some(mtime);
                        }
                    }
                }
                self.last_refresh = std::time::Instant::now();
            }
            ctx.request_repaint_after(CLIPBOARD_POLL_INTERVAL);
        }

        // Autosave de notas si está configurado.
        self.notes.tick();

        // Paletas primero: si una está abierta, procesa su Enter/Esc/flechas
        // y bloquea el handler global. Así Enter dentro de la paleta abre el
        // ítem en vez de cerrar el popup.
        let tag_mgr_open = self.render_tag_manager(ctx);
        let palette_open = self.render_palettes_early(ctx);
        let modal_open = tag_mgr_open || palette_open;
        if !modal_open {
            self.handle_palette_hotkeys(ctx);
            self.handle_global_keys(ctx);
        } else {
            // Consumir keys residuales para que no lleguen al fondo.
            ctx.input_mut(|i| {
                i.events.retain(|e| {
                    !matches!(
                        e,
                        egui::Event::Key {
                            key: egui::Key::ArrowUp
                                | egui::Key::ArrowDown
                                | egui::Key::Enter
                                | egui::Key::Escape,
                            ..
                        }
                    )
                });
            });
        }

        // Pequeño respiro alrededor de las cards. COL_VOID (panel_fill global)
        // queda visible en los huecos, dando look de "card flotante".
        const GAP: i8 = 4;

        if !self.zen_mode {
            egui::SidePanel::left("activity_bar")
                .exact_width(ACTIVITY_BAR_WIDTH)
                .resizable(false)
                .frame(
                    crate::theme::rail_frame()
                        .inner_margin(Margin::symmetric(6, 12))
                        .outer_margin(Margin {
                            left: GAP,
                            right: GAP / 2,
                            top: GAP,
                            bottom: GAP,
                        }),
                )
                .show(ctx, |ui| self.ui_activity_bar(ui));

            // El desplegable va después del panel para quedar por encima.
            self.ui_rail_flyout(ctx);
        }

        let mut open_note_path: Option<std::path::PathBuf> = None;
        let mut select_clip_id: Option<uuid::Uuid> = None;

        if !self.zen_mode {
            egui::TopBottomPanel::bottom("status_bar")
                .exact_height(34.0)
                .resizable(false)
                .frame(
                    crate::theme::rail_frame()
                        .inner_margin(Margin::symmetric(12, 6))
                        .outer_margin(Margin {
                            left: GAP,
                            right: GAP,
                            top: 0,
                            bottom: GAP,
                        }),
                )
                .show(ctx, |ui| self.ui_status_bar(ui));
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::default()
                    .fill(crate::theme::COL_SURFACE)
                    .corner_radius(egui::CornerRadius::same(crate::theme::RADIUS_CARD))
                    .inner_margin(Margin::same(0))
                    .outer_margin(Margin {
                        left: GAP / 2,
                        right: GAP,
                        top: GAP,
                        bottom: GAP,
                    }),
            )
            .show(ctx, |ui| match self.active_view {
                // `GlobalSearch` legacy: hoy es un overlay flotante que se
                // dibuja después; debajo mostramos el clipboard como fondo.
                ActiveView::ClipboardOnly | ActiveView::NotesOnly | ActiveView::GlobalSearch => {
                    self.ui_single_panel(ui)
                }
                ActiveView::Graph => {
                    let action = self.graph.ui(ui);
                    if let crate::graph::GraphAction::OpenNote(path) = action {
                        open_note_path = Some(path);
                    }
                }
                ActiveView::Settings => self.ui_settings(ui),
            });

        // Commit por doble-click en la lista del clipboard
        if self.item_list.take_commit_request() {
            if let Some(selected) = self.item_list.get_selected(&self.items) {
                let id = selected.id;
                self.select_item_and_close(ctx, id);
            }
        }

        // Single-click en un item → pasar foco al editor inline. Sólo tiene
        // sentido en la vista de clipboard; en otras vistas el preview no
        // se está dibujando.
        if self.item_list.take_click_to_edit_request()
            && self.active_view == ActiveView::ClipboardOnly
        {
            self.preview.request_editor_focus();
        }

        if let Some(id) = select_clip_id {
            self.select_item_and_close(ctx, id);
        }
        if let Some(path) = open_note_path {
            self.notes.open_path(path);
            self.set_view(ActiveView::NotesOnly);
        }

        // Señal del popup "Gestionar tags..." de preview.rs
        let open_tag_manager_signal = ctx
            .data_mut(|d| d.remove_temp::<bool>(egui::Id::new("open_tag_manager")))
            .unwrap_or(false);
        if open_tag_manager_signal {
            self.tag_manager_buffer = crate::tags::all_tags();
            self.tag_manager_open = true;
        }

        // Overlay Raycast-style para búsqueda global. Como corre después
        // del despacho de `select_clip_id`/`open_note_path`, dispatcheamos
        // las acciones inline en vez de delegarlas.
        if self.global_search_open {
            let action = self.ui_global_search_overlay(ctx);
            match action {
                crate::global_search::GlobalSearchAction::OpenClipboardItem(id) => {
                    self.close_global_search();
                    self.select_item_and_close(ctx, id);
                }
                crate::global_search::GlobalSearchAction::OpenNote(path) => {
                    self.close_global_search();
                    self.notes.open_path(path);
                    self.set_view(ActiveView::NotesOnly);
                }
                crate::global_search::GlobalSearchAction::None => {}
            }
        }

        // Modal de historial de archivo (encima del contenido normal).
        self.ui_file_history_modal(ctx);

        // Modal JWT payload.
        self.ui_jwt_modal(ctx);

        // Toasts al final → encima de todo.
        self.toasts.ui(ctx);

        // Barrido del LRU de texturas de imágenes. Se ejecuta DESPUÉS de
        // todos los draws del frame para que `touch()` ya haya registrado
        // las URIs visibles. Olvida texturas que salieron del viewport.
        self.image_tracker.sweep(ctx);
    }
}

impl OmniClipApp {
    fn handle_global_keys(&mut self, ctx: &egui::Context) {
        let mut select_id: Option<uuid::Uuid> = None;
        let mut select_plain_id: Option<uuid::Uuid> = None;
        let mut pin_id: Option<uuid::Uuid> = None;
        let mut delete_id: Option<uuid::Uuid> = None;

        let mut go_global_search = false;
        let mut should_hide = false;
        let mut toggle_notes_sidebar = false;
        // Si el editor de notas (multiline) tiene foco, los atajos del
        // clipboard (Enter, flechas, Ctrl+P/D) NO deben consumirse aquí:
        // Enter debe insertar un salto de línea en la nota, las flechas
        // navegar en el texto, etc.
        let notes_focused = crate::notes::notes_editor_has_focus(ctx);
        let clip_editor_focused = self.preview.editor_has_focus(ctx);

        // Bindings configurables (consume_binding para evitar conflictos).
        let kb = self.config.keybindings.clone();
        if consume_binding(ctx, &kb.global_search) {
            go_global_search = true;
        }
        if !notes_focused && consume_binding(ctx, &kb.toggle_sidebar) {
            toggle_notes_sidebar = true;
        }
        // Ctrl+Shift+E: del editor al explorador de notas, para moverse con las flechas
        if self.active_view == ActiveView::NotesOnly
            && ctx.input_mut(|i| {
                i.consume_key(egui::Modifiers::CTRL | egui::Modifiers::SHIFT, egui::Key::E)
            })
        {
            self.notes.focus_tree(ctx);
        }
        let clipboard_active = self.active_view == ActiveView::ClipboardOnly && !notes_focused;
        if clipboard_active {
            if consume_binding(ctx, &kb.pin) {
                if let Some(s) = self.item_list.get_selected(&self.items) {
                    pin_id = Some(s.id);
                }
            }
            if consume_binding(ctx, &kb.delete) {
                if let Some(s) = self.item_list.get_selected(&self.items) {
                    delete_id = Some(s.id);
                }
            }
        }

        ctx.input(|i| {
            if i.key_pressed(egui::Key::Escape) {
                should_hide = true;
            }
            // Si el overlay de búsqueda está abierto, las teclas de
            // navegación del clipboard no deben dispararse (Enter va al
            // overlay, flechas mueven resultados, Esc cierra el overlay).
            let clipboard_keys_active = self.active_view == ActiveView::ClipboardOnly
                && !notes_focused
                && !self.global_search_open;
            if clipboard_keys_active {
                // Enter global → copy+close, pero sólo si el editor del clip
                // NO tiene foco (preview ya maneja Enter allí con consume_key).
                if !clip_editor_focused && !i.modifiers.shift && i.key_pressed(egui::Key::Enter) {
                    if let Some(selected) = self.item_list.get_selected(&self.items) {
                        select_id = Some(selected.id);
                    }
                }
                // Shift+Enter → copia sanitizada (zero-width, BOM, whitespace).
                if !clip_editor_focused
                    && i.modifiers.shift
                    && !i.modifiers.ctrl
                    && !i.modifiers.alt
                    && i.key_pressed(egui::Key::Enter)
                {
                    if let Some(selected) = self.item_list.get_selected(&self.items) {
                        select_plain_id = Some(selected.id);
                    }
                }
                if !clip_editor_focused && i.key_pressed(egui::Key::ArrowUp) {
                    self.item_list.move_up(&self.items);
                    self.last_activity = std::time::Instant::now();
                }
                if !clip_editor_focused && i.key_pressed(egui::Key::ArrowDown) {
                    self.item_list.move_down(&self.items);
                    self.last_activity = std::time::Instant::now();
                }
                if !clip_editor_focused && i.key_pressed(egui::Key::PageUp) {
                    self.item_list.page_up(&self.items, 10);
                    self.last_activity = std::time::Instant::now();
                }
                if !clip_editor_focused && i.key_pressed(egui::Key::PageDown) {
                    self.item_list.page_down(&self.items, 10);
                    self.last_activity = std::time::Instant::now();
                }
                if !clip_editor_focused && i.key_pressed(egui::Key::Home) {
                    self.item_list.jump_first(&self.items);
                    self.last_activity = std::time::Instant::now();
                }
                if !clip_editor_focused && i.key_pressed(egui::Key::End) {
                    self.item_list.jump_last(&self.items);
                    self.last_activity = std::time::Instant::now();
                }
            }
        });

        if should_hide {
            // Escape con el overlay abierto cierra solo el overlay; sin
            // overlay, oculta la ventana (comportamiento previo).
            if self.global_search_open {
                self.close_global_search();
            } else {
                self.hide_window(ctx);
                return;
            }
        }
        if toggle_notes_sidebar {
            // El mismo atajo sirve para las dos vistas: en Notas alterna su
            // explorador; en Clipboard, el rail desplegable (HU-001 · CA21).
            if self.active_view == ActiveView::ClipboardOnly {
                self.rail_pinned_open = !self.rail_pinned_open;
                if self.rail_pinned_open {
                    self.rail_hover_since = Some(std::time::Instant::now() - RAIL_HOVER_DELAY);
                } else {
                    self.rail_hover_since = None;
                }
            } else {
                self.notes.toggle_sidebar();
            }
        }
        if go_global_search {
            self.open_global_search();
        }
        if let Some(id) = select_id {
            self.select_item_and_close(ctx, id);
        }
        if let Some(id) = select_plain_id {
            self.select_item_and_close_plain(ctx, id);
        }
        if let Some(id) = pin_id {
            let socket_path = paths::ipc_socket_path();
            let _ = ipc::send_command(&socket_path, DaemonCommand::TogglePin { id });
            self.items = Self::load_items();
        }
        if let Some(id) = delete_id {
            let socket_path = paths::ipc_socket_path();
            let _ = ipc::send_command(&socket_path, DaemonCommand::Delete { id });
            self.items = Self::load_items();
        }
    }

    /// Desplegable del rail (HU-001 · RF-R03).
    ///
    /// Se dibuja como `Area` flotante sobre el contenido: no empuja la lista
    /// ni provoca reflow (CA8). Nunca toca la selección ni el scroll — sólo
    /// cambia de vista o de filtro, igual que los iconos del rail (CA10).
    fn ui_rail_flyout(&mut self, ctx: &egui::Context) {
        let rail_rect = egui::Rect::from_min_size(
            egui::pos2(0.0, 0.0),
            egui::vec2(ACTIVITY_BAR_WIDTH + 8.0, ctx.content_rect().height()),
        );
        let pointer = ctx.pointer_latest_pos();
        let over_rail = pointer.is_some_and(|p| rail_rect.contains(p));

        // Cronómetro de reposo: sólo cuenta mientras el cursor sigue dentro.
        if over_rail {
            if self.rail_hover_since.is_none() {
                self.rail_hover_since = Some(std::time::Instant::now());
            }
        } else if !self.rail_pinned_open {
            self.rail_hover_since = None;
        }

        let dwelled = self
            .rail_hover_since
            .is_some_and(|t| t.elapsed() >= RAIL_HOVER_DELAY);
        let open = self.rail_pinned_open || dwelled;

        // Mientras el cursor reposa pero aún no vence el retardo, pedimos
        // repintado para que el despliegue ocurra sin mover el ratón.
        if over_rail && !open {
            ctx.request_repaint_after(RAIL_HOVER_DELAY);
        }
        if !open {
            return;
        }

        let clips = self
            .items
            .iter()
            .filter(|i| i.source == omniclip_shared::models::ItemSource::Clipboard)
            .count();
        let notes = self.items.len() - clips;

        let mut hovered_flyout = false;
        egui::Area::new(egui::Id::new("rail_flyout"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(0.0, 0.0))
            .show(ctx, |ui| {
                let resp = crate::theme::rail_frame()
                    // Idénticos márgenes que `rail_frame()` en el SidePanel.
                    .inner_margin(Margin::symmetric(6, 12))
                    .shadow(egui::epaint::Shadow {
                        offset: [6, 0],
                        blur: 24,
                        spread: 0,
                        color: Color32::from_black_alpha(140),
                    })
                    .show(ui, |ui| {
                        ui.set_width(RAIL_FLYOUT_WIDTH);
                        ui.set_height(ui.ctx().content_rect().height() - 24.0);
                        // El mismo respiro que `ui_activity_bar` antes del
                        // primer botón; sin él, todas las filas suben 2 px.
                        ui.add_space(RAIL_TOP_PAD);

                        // El orden y los iconos replican el rail: el
                        // desplegable es el mismo rail con etiquetas, no otra
                        // navegación.
                        self.rail_row(
                            ui,
                            RAIL_NAV_H,
                            icons::CLIPBOARD,
                            "Clipboard",
                            Some(clips),
                            || RailAction::View(ActiveView::ClipboardOnly),
                        );
                        self.rail_row(ui, RAIL_NAV_H, icons::NOTES, "Notas", Some(notes), || {
                            RailAction::View(ActiveView::NotesOnly)
                        });
                        self.rail_row(
                            ui,
                            RAIL_NAV_H,
                            icons::SEARCH,
                            "Búsqueda global",
                            None,
                            || RailAction::GlobalSearch,
                        );

                        // Exactamente el mismo hueco que en el rail. El
                        // rótulo "LISTAS INTELIGENTES" se retira: ocupaba un
                        // alto que el rail no tiene y desplazaba todo lo de
                        // abajo. La separación la da una línea dentro del gap.
                        let (gap_rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), RAIL_GROUP_GAP),
                            egui::Sense::hover(),
                        );
                        ui.painter().hline(
                            gap_rect.x_range(),
                            gap_rect.center().y,
                            egui::Stroke::new(1.0, crate::theme::COL_BORDER_SUBTLE),
                        );
                        for (icon, label, filter) in Self::smart_entries() {
                            let n = self.count_smart(filter);
                            self.rail_row(ui, RAIL_SMART_H, icon, label, Some(n), move || {
                                RailAction::Smart(filter)
                            });
                        }

                        // Ajustes va al fondo, igual que en el rail: al
                        // desplegarse tapaba su icono y parecía desaparecer.
                        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                            ui.add_space(4.0);
                            self.rail_row(ui, RAIL_NAV_H, icons::SETTINGS, "Ajustes", None, || {
                                RailAction::View(ActiveView::Settings)
                            });
                        });
                    })
                    .response;
                hovered_flyout = resp.hovered()
                    || ui
                        .ctx()
                        .pointer_latest_pos()
                        .is_some_and(|p| resp.rect.contains(p));
            });

        // Se cierra al salir de rail y desplegable, salvo que esté fijado.
        if !over_rail && !hovered_flyout && !self.rail_pinned_open {
            self.rail_hover_since = None;
        }
    }

    /// Las cuatro smart views que también viven en el rail.
    fn smart_entries() -> [(&'static str, &'static str, crate::smart_views::SmartFilter); 4] {
        use crate::smart_views::SmartFilter;
        [
            (icons::TERMINAL, "Comandos", SmartFilter::Commands),
            (icons::JSON, "JSON", SmartFilter::Json),
            (icons::KEY, "JWT", SmartFilter::Jwt),
            (icons::DATABASE, "SQL", SmartFilter::Sql),
        ]
    }

    fn count_smart(&self, filter: crate::smart_views::SmartFilter) -> usize {
        let label = filter.label();
        self.items
            .iter()
            .filter(|i| i.smart_categories.iter().any(|c| c == label))
            .count()
    }

    /// Una fila del desplegable: icono, texto y contador.
    /// Una fila del desplegable. `row_h` llega desde las constantes del rail
    /// para que la fila mida lo mismo que el icono al que corresponde.
    fn rail_row(
        &mut self,
        ui: &mut egui::Ui,
        row_h: f32,
        icon: &str,
        label: &str,
        count: Option<usize>,
        action_fn: impl FnOnce() -> RailAction,
    ) {
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), row_h),
            egui::Sense::click(),
        );
        let hover_t = ui
            .ctx()
            .animate_bool_with_time(resp.id.with("h"), resp.hovered(), 0.12);
        if hover_t > 0.0 {
            ui.painter().rect_filled(
                rect,
                egui::CornerRadius::same(6),
                Color32::from_rgba_unmultiplied(0x25, 0x25, 0x33, (hover_t * 255.0) as u8),
            );
        }
        let text_col = if resp.hovered() { COL_TEXT } else { COL_MUTED };
        let p = ui.painter();
        p.text(
            rect.left_center() + egui::vec2(15.0, 0.0),
            egui::Align2::CENTER_CENTER,
            icon,
            egui::FontId::proportional(14.0),
            text_col,
        );
        p.text(
            rect.left_center() + egui::vec2(38.0, 0.0),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(12.5),
            text_col,
        );
        if let Some(n) = count {
            p.text(
                rect.right_center() - egui::vec2(8.0, 0.0),
                egui::Align2::RIGHT_CENTER,
                n.to_string(),
                egui::FontId::proportional(11.0),
                COL_MUTED,
            );
        }
        if resp.clicked() {
            match action_fn() {
                RailAction::View(v) => self.set_view(v),
                RailAction::GlobalSearch => self.open_global_search(),
                RailAction::Smart(f) => {
                    self.active_view = ActiveView::ClipboardOnly;
                    self.smart_filter = if self.smart_filter == f {
                        crate::smart_views::SmartFilter::None
                    } else {
                        f
                    };
                }
            }
            self.rail_pinned_open = false;
            self.rail_hover_since = None;
        }
    }

    fn ui_activity_bar(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(RAIL_TOP_PAD);
            self.activity_button(ui, icons::CLIPBOARD, "Clipboard", |s| {
                (
                    s.active_view == ActiveView::ClipboardOnly,
                    ActiveView::ClipboardOnly,
                )
            });
            self.activity_button(ui, icons::NOTES, "Notes", |s| {
                (
                    s.active_view == ActiveView::NotesOnly,
                    ActiveView::NotesOnly,
                )
            });
            // Búsqueda global: overlay flotante estilo Raycast. El botón
            // alterna su visibilidad sin cambiar la vista activa.
            self.global_search_toggle_button(ui);

            // Smart Views — sólo tienen sentido dentro de la vista de
            // clipboard. Atajan a `ClipboardOnly` y alternan `smart_filter`.
            ui.add_space(RAIL_GROUP_GAP);
            self.smart_button(
                ui,
                icons::TERMINAL,
                "Comandos",
                crate::smart_views::SmartFilter::Commands,
            );
            self.smart_button(
                ui,
                icons::JSON,
                "JSON",
                crate::smart_views::SmartFilter::Json,
            );
            self.smart_button(ui, icons::KEY, "JWT", crate::smart_views::SmartFilter::Jwt);
            self.smart_button(
                ui,
                icons::DATABASE,
                "SQL",
                crate::smart_views::SmartFilter::Sql,
            );

            ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                ui.add_space(4.0);
                self.activity_button(ui, icons::SETTINGS, "Settings", |s| {
                    (s.active_view == ActiveView::Settings, ActiveView::Settings)
                });
            });
        });
    }

    /// Botón de la activity bar para el overlay de búsqueda global.
    /// Igual a `activity_button` pero alterna `global_search_open` en vez
    /// de cambiar `active_view`.
    fn global_search_toggle_button(&mut self, ui: &mut egui::Ui) {
        let active = self.global_search_open;
        let text_color = if active { COL_BLUE } else { COL_MUTED };
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), RAIL_NAV_H),
            egui::Sense::click(),
        );
        let resp = resp.on_hover_text("Búsqueda global (Ctrl+Shift+F)");
        let hover_t = ui.ctx().animate_bool_with_time(
            resp.id.with("gs_hov"),
            resp.hovered() && !active,
            0.12,
        );
        if hover_t > 0.0 {
            let a = (hover_t * 255.0) as u8;
            ui.painter().rect_filled(
                rect,
                egui::CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(0x25, 0x25, 0x33, a),
            );
        }
        if active {
            // Estado activo: sombreado violeta sobre todo el botón en lugar
            // de la barra vertical. Ocupa la misma superficie que el hover,
            // así que el salto entre "encima" y "activo" ya no cambia de forma.
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(6), tok::ACCENT_SOFT);
        }
        let painter = ui.painter();
        let galley = painter.layout_no_wrap(
            icons::SEARCH.to_string(),
            egui::FontId::proportional(18.0),
            text_color,
        );
        let pos = rect.center() - (galley.size() * 0.5);
        painter.galley(pos, galley, text_color);
        if resp.clicked() {
            if active {
                self.close_global_search();
            } else {
                self.open_global_search();
            }
        }
    }

    /// Botón toggle de Smart View. Click:
    /// - Si el filtro ya está activo → lo apaga (vuelve a vista completa).
    /// - Si no → lo activa y fuerza la vista de clipboard.
    fn smart_button(
        &mut self,
        ui: &mut egui::Ui,
        icon: &str,
        tooltip: &str,
        filter: crate::smart_views::SmartFilter,
    ) {
        let active = self.smart_filter == filter && self.active_view == ActiveView::ClipboardOnly;
        let text_color = if active { COL_BLUE } else { COL_MUTED };
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), RAIL_SMART_H),
            egui::Sense::click(),
        );
        let resp = resp.on_hover_text(tooltip);
        let hover_t = ui.ctx().animate_bool_with_time(
            resp.id.with("smart_hov"),
            resp.hovered() && !active,
            0.12,
        );
        if hover_t > 0.0 {
            let a = (hover_t * 255.0) as u8;
            ui.painter().rect_filled(
                rect,
                egui::CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(0x25, 0x25, 0x33, a),
            );
        }
        if active {
            // Estado activo: sombreado violeta sobre todo el botón en lugar
            // de la barra vertical. Ocupa la misma superficie que el hover,
            // así que el salto entre "encima" y "activo" ya no cambia de forma.
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(6), tok::ACCENT_SOFT);
        }
        let painter = ui.painter();
        let galley = painter.layout_no_wrap(
            icon.to_string(),
            egui::FontId::proportional(16.0),
            text_color,
        );
        let pos = rect.center() - (galley.size() * 0.5);
        painter.galley(pos, galley, text_color);
        if resp.clicked() {
            if active {
                self.smart_filter = crate::smart_views::SmartFilter::None;
            } else {
                self.smart_filter = filter;
                self.set_view(ActiveView::ClipboardOnly);
            }
        }
    }

    fn activity_button(
        &mut self,
        ui: &mut egui::Ui,
        icon: &str,
        tooltip: &str,
        state_fn: impl FnOnce(&Self) -> (bool, ActiveView),
    ) {
        let (active, target) = state_fn(self);
        let text_color = if active { COL_BLUE } else { COL_MUTED };
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), RAIL_NAV_H),
            egui::Sense::click(),
        );
        let resp = resp.on_hover_text(tooltip);
        // Hover con fade suave (120ms).
        let hover_t =
            ui.ctx()
                .animate_bool_with_time(resp.id.with("hov"), resp.hovered() && !active, 0.12);
        if hover_t > 0.0 {
            let a = (hover_t * 255.0) as u8;
            ui.painter().rect_filled(
                rect,
                egui::CornerRadius::same(4),
                Color32::from_rgba_unmultiplied(0x25, 0x25, 0x33, a),
            );
        }
        if active {
            // Estado activo: sombreado violeta sobre todo el botón en lugar
            // de la barra vertical. Ocupa la misma superficie que el hover,
            // así que el salto entre "encima" y "activo" ya no cambia de forma.
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(6), tok::ACCENT_SOFT);
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            icon,
            egui::FontId::proportional(18.0),
            text_color,
        );
        if resp.clicked() {
            self.set_view(target);
        }
        ui.add_space(2.0);
    }

    fn ui_status_bar(&mut self, ui: &mut egui::Ui) {
        // Helper local — separador "·" con color consistente.
        fn sep(ui: &mut egui::Ui) {
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("·")
                    .size(13.0)
                    .color(crate::theme::COL_TEXT_MUTED.linear_multiply(0.45)),
            );
            ui.add_space(8.0);
        }

        ui.horizontal_centered(|ui| {
            // ════════════════════════════ LEFT ════════════════════════════
            // Vault selector + daemon status + clips count.
            let active_name = self
                .config
                .active_vault()
                .map(|v| v.name.clone())
                .unwrap_or_else(|| "(sin bóveda)".to_string());
            let vault_btn_label = format!("{}  {}", icons::CHEVRON_UP, active_name);
            let vault_btn = ui.add(
                egui::Button::new(
                    egui::RichText::new(vault_btn_label)
                        .size(11.5)
                        .color(crate::theme::COL_TEXT_PRIMARY),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(egui::Stroke::NONE),
            );
            let popup_id = ui.make_persistent_id("vault_popover");
            if vault_btn.clicked() {
                self.vaults_popover_open = !self.vaults_popover_open;
                ui.memory_mut(|m| m.toggle_popup(popup_id));
            }
            let mut to_activate: Option<String> = None;
            let mut go_manage = false;
            egui::popup_above_or_below_widget(
                ui,
                popup_id,
                &vault_btn,
                egui::AboveOrBelow::Above,
                egui::PopupCloseBehavior::CloseOnClickOutside,
                |ui| {
                    ui.set_min_width(220.0);
                    let active = self
                        .config
                        .active_vault()
                        .map(|v| v.name.clone())
                        .unwrap_or_default();
                    for v in &self.config.vaults.list {
                        let is_active = v.name == active;
                        let row = ui.horizontal(|ui| {
                            let resp =
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&v.name)
                                            .size(12.0)
                                            .color(if is_active { COL_BLUE } else { COL_TEXT }),
                                    )
                                    .sense(egui::Sense::click()),
                                );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if is_active {
                                        ui.label(
                                            egui::RichText::new(icons::CHECK)
                                                .size(11.0)
                                                .color(COL_BLUE),
                                        );
                                    }
                                },
                            );
                            resp
                        });
                        if row.inner.clicked() && !is_active {
                            to_activate = Some(v.name.clone());
                        }
                    }
                    ui.separator();
                    if ui
                        .add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "{}  Administrar bóvedas…",
                                    icons::FOLDER
                                ))
                                .size(11.5)
                                .color(COL_MUTED),
                            )
                            .sense(egui::Sense::click()),
                        )
                        .clicked()
                    {
                        go_manage = true;
                    }
                },
            );
            if let Some(name) = to_activate {
                ui.memory_mut(|m| m.close_popup(popup_id));
                self.vaults_popover_open = false;
                self.apply_vault_switch(&name);
            }
            if go_manage {
                ui.memory_mut(|m| m.close_popup(popup_id));
                self.vaults_popover_open = false;
                self.active_view = ActiveView::Settings;
                self.settings_section = SettingsSection::Notes;
            }

            sep(ui);

            // Estado del daemon: punto de color + label.
            let daemon_ok = !self.items.is_empty()
                || self.last_refresh.elapsed() < std::time::Duration::from_secs(5);
            let (dot_color, dot_label) = if daemon_ok {
                (tok::ACCENT_SUCCESS, "daemon")
            } else {
                (tok::ACCENT_DANGER, "offline")
            };
            ui.label(
                egui::RichText::new(icons::DOT_FILLED)
                    .size(9.0)
                    .color(dot_color),
            );
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(dot_label)
                    .size(11.5)
                    .color(crate::theme::COL_TEXT_MUTED),
            );

            sep(ui);

            // Clips count — texto primario para que se vea como "métrica".
            ui.label(
                egui::RichText::new(format!("{} clips", self.items.len()))
                    .size(11.5)
                    .color(crate::theme::COL_TEXT_PRIMARY),
            );

            // ═══════════════════════════ RIGHT ════════════════════════════
            // Vista activa (accent) + versión (muted), alineados a la derecha.
            // `right_to_left` consume el espacio restante → flex automático.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(concat!("omniclip v", env!("CARGO_PKG_VERSION")))
                        .size(11.5)
                        .color(crate::theme::COL_TEXT_MUTED),
                );
                sep(ui);
                let mode = match self.active_view {
                    ActiveView::ClipboardOnly => "Clipboard",
                    ActiveView::Graph => "Graph",
                    ActiveView::NotesOnly => "Notes",
                    ActiveView::GlobalSearch => "Search",
                    ActiveView::Settings => "Settings",
                };
                ui.label(
                    egui::RichText::new(mode)
                        .size(11.5)
                        .color(crate::theme::COL_ACCENT)
                        .strong(),
                );
            });
        });
    }

    fn ui_settings(&mut self, ui: &mut egui::Ui) {
        // Inicializa buffers al entrar por primera vez
        if self.settings_config_buffer.is_none() {
            self.settings_config_buffer = Some(self.config.clone());
        }
        if self.settings_tag_buffer.is_empty() {
            self.settings_tag_buffer = crate::tags::all_tags();
        }

        let full_h = ui.available_height();
        let full_w = ui.available_width();

        // Navegación por pestañas en una banda, no en una columna lateral.
        // Con once entradas la columna tenía sentido; con seis grupos se comía
        // 180 px de los 600 para mostrar seis palabras (HU-001 · CA41).
        ui.vertical(|ui| {
            let dirty = self.settings_dirty();
            let (bar, _) =
                ui.allocate_exact_size(Vec2::new(full_w, SETTINGS_TABS_H), egui::Sense::hover());
            ui.painter()
                .rect_filled(bar, egui::CornerRadius::ZERO, COL_PANEL);
            ui.painter().hline(
                bar.x_range(),
                bar.bottom(),
                egui::Stroke::new(1.0, COL_HEADER_BORDER),
            );

            let secciones = SettingsSection::all();
            let ancho = full_w / secciones.len() as f32;
            for (idx, section) in secciones.iter().enumerate() {
                let activa = self.settings_section == *section;
                let r = egui::Rect::from_min_size(
                    egui::pos2(bar.left() + idx as f32 * ancho, bar.top()),
                    egui::vec2(ancho, bar.height()),
                );
                let resp = ui.interact(
                    r,
                    egui::Id::new(("settings_tab", idx)),
                    egui::Sense::click(),
                );
                if activa {
                    ui.painter().rect_filled(
                        r.shrink2(egui::vec2(3.0, 5.0)),
                        egui::CornerRadius::same(6),
                        tok::ACCENT_SOFT,
                    );
                }
                let col = if activa {
                    COL_BLUE
                } else if resp.hovered() {
                    COL_TEXT
                } else {
                    COL_MUTED
                };
                // Icono sobre la etiqueta: en ~90 px por pestaña, apilar
                // ambos cabe mejor que ponerlos en línea.
                ui.painter().text(
                    r.center() - egui::vec2(0.0, 7.0),
                    egui::Align2::CENTER_CENTER,
                    section.icon(),
                    egui::FontId::proportional(13.0),
                    col,
                );
                ui.painter().text(
                    r.center() + egui::vec2(0.0, 8.0),
                    egui::Align2::CENTER_CENTER,
                    section.label(),
                    egui::FontId::proportional(10.0),
                    col,
                );
                // Punto de aviso sobre la pestaña activa cuando hay cambios:
                // el estado detallado vive en la barra de guardado.
                if activa && dirty {
                    ui.painter().circle_filled(
                        egui::pos2(r.right() - 8.0, r.top() + 9.0),
                        2.5,
                        tok::ACCENT_WARNING,
                    );
                }
                if resp.clicked() {
                    self.settings_section = *section;
                }
                if resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
            }

            // Contenido principal: llena el resto
            ui.allocate_ui_with_layout(
                // Sin columna lateral: el contenido ocupa todo el ancho,
                // menos el alto que se llevó la banda de pestañas.
                Vec2::new(full_w, full_h - SETTINGS_TABS_H),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    let content_rect = ui.available_rect_before_wrap();
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(
                            content_rect.min,
                            egui::vec2(full_w, full_h - SETTINGS_TABS_H),
                        ),
                        egui::CornerRadius::ZERO,
                        COL_BG,
                    );
                    egui::Frame::default()
                        .inner_margin(Margin::same(22))
                        .show(ui, |ui| {
                            // La barra de guardado vive fuera del scroll y
                            // pegada abajo: antes cada sub-pantalla pintaba la
                            // suya, así que al agrupar dos salían dos, y la de
                            // abajo quedaba cortada por el borde.
                            let bar_h = SETTINGS_BAR_H;
                            let content_h = (ui.available_height() - bar_h).max(80.0);
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), content_h),
                                egui::Layout::top_down(egui::Align::Min),
                                |ui| {
                                    egui::ScrollArea::vertical()
                                        .id_salt("settings_content_scroll")
                                        .auto_shrink([false, false])
                                        .show(ui, |ui| match self.settings_section {
                                            // Cada grupo encadena las pantallas que
                                            // absorbió; el contenido no se reescribe,
                                            // solo cambia dónde vive.
                                            SettingsSection::General => {
                                                self.settings_general(ui);
                                                self.settings_appearance(ui);
                                            }
                                            SettingsSection::Window => self.settings_window(ui),
                                            SettingsSection::Clipboard => {
                                                self.settings_clipboard(ui);
                                                self.settings_tags(ui);
                                            }
                                            SettingsSection::Notes => {
                                                self.settings_notes(ui);
                                                self.settings_vaults(ui);
                                            }
                                            SettingsSection::Shortcuts => {
                                                self.settings_shortcuts(ui)
                                            }
                                            SettingsSection::Info => {
                                                self.settings_policy(ui);
                                                self.settings_contribute(ui);
                                                self.settings_about(ui);
                                            }
                                        });
                                },
                            );
                            // Pegada al borde inferior, siempre entera.
                            self.settings_save_bar(ui);
                        });
                },
            );
        });
    }

    fn settings_header(&self, ui: &mut egui::Ui, title: &str, subtitle: &str) {
        ui.label(
            egui::RichText::new(title)
                .size(16.0)
                .strong()
                .color(COL_TEXT),
        );
        if !subtitle.is_empty() {
            ui.add_space(2.0);
            ui.label(egui::RichText::new(subtitle).size(11.5).color(COL_MUTED));
        }
        ui.add_space(14.0);
    }

    /// Barra de guardado, anclada al borde inferior y fuera del scroll.
    ///
    /// Antes la pintaba cada sub-pantalla, así que al agrupar dos en un mismo
    /// grupo aparecían dos barras y la de abajo quedaba recortada por el
    /// borde. Ahora se dibuja una sola vez y siempre entera.
    fn settings_save_bar(&mut self, ui: &mut egui::Ui) {
        let dirty = self.settings_dirty();
        let geom_changed = self.settings_geometry_changed();

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            // Estado real en vez de un aviso fijo: dice si hay algo que
            // guardar y qué implicará guardarlo.
            let (txt, col) = if !dirty {
                ("Sin cambios pendientes".to_string(), COL_MUTED)
            } else if geom_changed {
                (
                    "Cambios sin guardar · la ventana se recargará".to_string(),
                    tok::ACCENT_WARNING,
                )
            } else {
                ("Cambios sin guardar".to_string(), tok::ACCENT_WARNING)
            };
            ui.label(egui::RichText::new(txt).size(10.5).color(col));

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let mut save = false;
                let mut reset = false;

                // Guardar es la acción primaria: lleva el violeta de la
                // identidad, el mismo que copiar. El verde de antes sugería
                // confirmación de algo ya ocurrido.
                let btn =
                    egui::Button::new(egui::RichText::new("Guardar").size(11.5).color(if dirty {
                        Color32::WHITE
                    } else {
                        COL_MUTED
                    }))
                    .fill(if dirty { COL_BLUE } else { tok::BG_HOVER })
                    .corner_radius(egui::CornerRadius::same(tok::R_LG));
                if ui.add_enabled(dirty, btn).clicked() {
                    save = true;
                }
                ui.add_space(6.0);
                if ui
                    .add_enabled(
                        dirty,
                        egui::Button::new(
                            egui::RichText::new("Descartar").size(11.5).color(COL_MUTED),
                        )
                        .fill(Color32::TRANSPARENT),
                    )
                    .clicked()
                {
                    reset = true;
                }

                if save {
                    if let Some(buf) = &self.settings_config_buffer {
                        let font_changed =
                            (buf.ui.font_size_base - self.config.ui.font_size_base).abs() > 0.01;
                        buf.save();
                        self.config = buf.clone();
                        if font_changed {
                            apply_font_scale(ui.ctx(), self.config.ui.font_size_base);
                        }
                        self.notes.apply_config(&self.config);
                        let _ = ipc::send_command(
                            &paths::ipc_socket_path(),
                            DaemonCommand::ReloadConfig,
                        );
                        if geom_changed {
                            // La geometría vive en el layer-surface, que se
                            // crea una sola vez y sobrevive al hide. Sin
                            // regenerarla, los cambios no se verían hasta
                            // reiniciar el proceso.
                            self.reload_surfaces_requested = true;
                            self.toasts.success("Guardado · aplicando nueva ventana");
                        } else {
                            self.toasts.success("Configuración guardada");
                        }
                    }
                }
                if reset {
                    self.settings_config_buffer = Some(self.config.clone());
                    self.toasts.info("Cambios descartados");
                }
            });
        });
    }

    /// ¿Cambió algo que obligue a regenerar el layer-surface?
    fn settings_geometry_changed(&self) -> bool {
        let Some(b) = &self.settings_config_buffer else {
            return false;
        };
        let a = &self.config.ui;
        let c = &b.ui;
        a.width_px != c.width_px
            || a.height_px != c.height_px
            || a.margin_top != c.margin_top
            || a.margin_left != c.margin_left
            || a.margin_bottom != c.margin_bottom
            || a.fill_height != c.fill_height
            || (a.width_percent - c.width_percent).abs() > 0.001
            || (a.height_percent - c.height_percent).abs() > 0.001
    }

    /// Compara buffer vs config actual para indicar "dirty".
    fn settings_dirty(&self) -> bool {
        match &self.settings_config_buffer {
            Some(buf) => !configs_equal(buf, &self.config),
            None => false,
        }
    }

    /// Aplica un cambio de bóveda: IPC al daemon (que evict + reescanea),
    /// actualiza la config local del popup y reapunta el panel de notas.
    /// Si la bóveda nueva no se puede activar (e.g. no existe en config),
    /// emite un toast de error y no toca estado.
    fn apply_vault_switch(&mut self, name: &str) {
        // Optimización: si ya está activa, no-op silencioso.
        if self.config.vaults.active == name {
            return;
        }
        // 1. IPC primero — el daemon es la fuente de verdad y la operación
        //    es síncrona (responde con Ok/Error rapidísimo).
        match ipc::send_command(
            &paths::ipc_socket_path(),
            DaemonCommand::SwitchVault {
                name: name.to_string(),
            },
        ) {
            Ok(DaemonResponse::Ok) => {}
            Ok(DaemonResponse::Error(e)) => {
                self.toasts.error(format!("Switch falló: {e}"));
                return;
            }
            Ok(_) => {
                self.toasts.error("Respuesta inesperada del daemon");
                return;
            }
            Err(e) => {
                self.toasts.error(format!("Daemon no responde: {e}"));
                return;
            }
        }
        // 2. Recargar config (el daemon la persistió a disco).
        self.config = AppConfig::load();
        // 3. Reapuntar panel de notas y limpiar cache local del vault.
        let new_path = paths::vault_dir_from_config(&self.config);
        self.notes.set_root(new_path);
        self.vault_items = None;
        self.vault_cache_mtime = None;
        // Mantener el buffer de Settings sincronizado si está abierto.
        if let Some(buf) = self.settings_config_buffer.as_mut() {
            buf.vaults = self.config.vaults.clone();
        }
        let active_label = self
            .config
            .active_vault()
            .map(|v| v.name.clone())
            .unwrap_or_default();
        self.toasts
            .success(format!("Bóveda activa: {active_label}"));
    }

    fn settings_vaults(&mut self, ui: &mut egui::Ui) {
        self.settings_header(
            ui,
            "Bóvedas",
            "Registra varias carpetas de notas y cambia entre ellas sin reiniciar. \
             Solo la activa consume RAM y file watchers.",
        );

        // Listado actual de bóvedas con acción "activar / eliminar".
        let active_name = self
            .config
            .active_vault()
            .map(|v| v.name.clone())
            .unwrap_or_default();
        // Clone para iterar sin borrow conflict con acciones que mutan self.
        let vaults_snapshot = self.config.vaults.list.clone();

        let mut pending_activate: Option<String> = None;
        let mut pending_remove: Option<String> = None;
        let mut pending_rename: Option<(String, String)> = None;
        let mut pending_update_path: Option<(String, std::path::PathBuf)> = None;

        settings_card(ui, "BÓVEDAS REGISTRADAS", |ui| {
            if vaults_snapshot.is_empty() {
                ui.label(
                    egui::RichText::new("No hay bóvedas registradas.")
                        .size(11.5)
                        .color(COL_MUTED),
                );
            }
            for v in &vaults_snapshot {
                let is_active = v.name == active_name;
                let row_bg = if is_active {
                    tok::ACCENT_SOFT
                } else {
                    tok::BG_CONTENT
                };
                egui::Frame::default()
                    .fill(row_bg)
                    .stroke(egui::Stroke::new(1.0, tok::BG_HOVER))
                    .corner_radius(egui::CornerRadius::same(6))
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            // Estado: dot verde si activa.
                            ui.label(
                                egui::RichText::new(if is_active {
                                    icons::DOT_FILLED
                                } else {
                                    icons::DOT
                                })
                                .size(11.0)
                                .color(if is_active {
                                    tok::ACCENT_SUCCESS
                                } else {
                                    COL_MUTED
                                }),
                            );
                            // Nombre editable inline.
                            let mut name_buf = v.name.clone();
                            let name_resp = ui.add(
                                egui::TextEdit::singleline(&mut name_buf)
                                    .desired_width(160.0)
                                    .font(egui::TextStyle::Body),
                            );
                            if name_resp.lost_focus()
                                && name_buf != v.name
                                && !name_buf.trim().is_empty()
                            {
                                pending_rename = Some((v.name.clone(), name_buf));
                            }
                            // Path editable + picker.
                            let mut path_buf = v.path.to_string_lossy().into_owned();
                            let avail = ui.available_width();
                            let path_resp = ui.add(
                                egui::TextEdit::singleline(&mut path_buf)
                                    .desired_width(avail - 230.0)
                                    .font(egui::TextStyle::Monospace),
                            );
                            if path_resp.lost_focus() && path_buf != v.path.to_string_lossy() {
                                pending_update_path =
                                    Some((v.name.clone(), std::path::PathBuf::from(&path_buf)));
                            }
                            if ui
                                .button(
                                    egui::RichText::new(icons::FOLDER)
                                        .size(13.0)
                                        .color(COL_TEXT),
                                )
                                .on_hover_text("Examinar")
                                .clicked()
                            {
                                if let Some(p) = rfd::FileDialog::new()
                                    .set_directory(&v.path)
                                    .set_title("Carpeta de la bóveda")
                                    .pick_folder()
                                {
                                    pending_update_path = Some((v.name.clone(), p));
                                }
                            }
                            if !is_active
                                && ui
                                    .button(
                                        egui::RichText::new("Activar").size(11.0).color(COL_BLUE),
                                    )
                                    .clicked()
                            {
                                pending_activate = Some(v.name.clone());
                            }
                            if vaults_snapshot.len() > 1
                                && ui
                                    .button(
                                        egui::RichText::new(icons::TRASH)
                                            .size(13.0)
                                            .color(tok::ACCENT_DANGER),
                                    )
                                    .on_hover_text("Quitar del registro (no borra archivos)")
                                    .clicked()
                            {
                                pending_remove = Some(v.name.clone());
                            }
                        });
                    });
                ui.add_space(4.0);
            }
        });

        settings_card(ui, "AÑADIR BÓVEDA", |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Nombre").size(11.0).color(COL_MUTED));
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_vault_name)
                        .desired_width(160.0)
                        .hint_text("ej. prompts"),
                );
                ui.label(egui::RichText::new("Path").size(11.0).color(COL_MUTED));
                let avail = ui.available_width();
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_vault_path)
                        .desired_width(avail - 200.0)
                        .hint_text("~/notes/prompts"),
                );
                if ui
                    .button(
                        egui::RichText::new(icons::FOLDER)
                            .size(13.0)
                            .color(COL_TEXT),
                    )
                    .clicked()
                {
                    // $HOME como punto de partida si el campo está vacío.
                    // Evita meter `dirs` como dep extra del popup.
                    let start = if self.new_vault_path.is_empty() {
                        std::env::var("HOME")
                            .map(std::path::PathBuf::from)
                            .unwrap_or_default()
                    } else {
                        paths::expand_home(&self.new_vault_path)
                    };
                    if let Some(p) = rfd::FileDialog::new()
                        .set_directory(start)
                        .set_title("Carpeta de la nueva bóveda")
                        .pick_folder()
                    {
                        self.new_vault_path = p.to_string_lossy().into_owned();
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let add_clicked = ui
                    .button(
                        egui::RichText::new(format!("{}  Añadir", icons::PLUS))
                            .size(11.5)
                            .color(COL_TEXT),
                    )
                    .clicked();
                let add_active_clicked = ui
                    .button(
                        egui::RichText::new("Añadir y activar")
                            .size(11.5)
                            .color(COL_BLUE),
                    )
                    .clicked();
                if add_clicked || add_active_clicked {
                    let name = self.new_vault_name.trim().to_string();
                    let path_str = self.new_vault_path.trim().to_string();
                    if name.is_empty() || path_str.is_empty() {
                        self.toasts.error("Nombre y path son obligatorios");
                    } else {
                        let path = paths::expand_home(path_str);
                        let resp = ipc::send_command(
                            &paths::ipc_socket_path(),
                            DaemonCommand::AddVault {
                                name: name.clone(),
                                path,
                                set_active: add_active_clicked,
                            },
                        );
                        match resp {
                            Ok(DaemonResponse::Ok) => {
                                self.new_vault_name.clear();
                                self.new_vault_path.clear();
                                self.config = AppConfig::load();
                                if add_active_clicked {
                                    let new_path = paths::vault_dir_from_config(&self.config);
                                    self.notes.set_root(new_path);
                                    self.vault_items = None;
                                    self.vault_cache_mtime = None;
                                }
                                self.toasts.success(format!("Bóveda '{name}' añadida"));
                            }
                            Ok(DaemonResponse::Error(e)) => {
                                self.toasts.error(e);
                            }
                            Ok(_) => self.toasts.error("Respuesta inesperada"),
                            Err(e) => self.toasts.error(format!("Daemon no responde: {e}")),
                        }
                    }
                }
            });
        });

        // Aplicar acciones pendientes fuera del closure de la card.
        if let Some(name) = pending_activate {
            self.apply_vault_switch(&name);
        }
        if let Some(name) = pending_remove {
            match ipc::send_command(
                &paths::ipc_socket_path(),
                DaemonCommand::RemoveVault { name: name.clone() },
            ) {
                Ok(DaemonResponse::Ok) => {
                    self.config = AppConfig::load();
                    let new_path = paths::vault_dir_from_config(&self.config);
                    self.notes.set_root(new_path);
                    self.vault_items = None;
                    self.vault_cache_mtime = None;
                    self.toasts.success(format!("Bóveda '{name}' eliminada"));
                }
                Ok(DaemonResponse::Error(e)) => self.toasts.error(e),
                Ok(_) => self.toasts.error("Respuesta inesperada"),
                Err(e) => self.toasts.error(format!("Daemon no responde: {e}")),
            }
        }
        if let Some((old, new)) = pending_rename {
            match ipc::send_command(
                &paths::ipc_socket_path(),
                DaemonCommand::RenameVault {
                    old_name: old,
                    new_name: new,
                },
            ) {
                Ok(DaemonResponse::Ok) => {
                    self.config = AppConfig::load();
                }
                Ok(DaemonResponse::Error(e)) => self.toasts.error(e),
                Ok(_) => self.toasts.error("Respuesta inesperada"),
                Err(e) => self.toasts.error(format!("Daemon no responde: {e}")),
            }
        }
        if let Some((name, path)) = pending_update_path {
            match ipc::send_command(
                &paths::ipc_socket_path(),
                DaemonCommand::UpdateVaultPath {
                    name: name.clone(),
                    path: path.clone(),
                },
            ) {
                Ok(DaemonResponse::Ok) => {
                    self.config = AppConfig::load();
                    if self.config.vaults.active == name {
                        self.notes
                            .set_root(paths::vault_dir_from_config(&self.config));
                        self.vault_items = None;
                        self.vault_cache_mtime = None;
                    }
                }
                Ok(DaemonResponse::Error(e)) => self.toasts.error(e),
                Ok(_) => self.toasts.error("Respuesta inesperada"),
                Err(e) => self.toasts.error(format!("Daemon no responde: {e}")),
            }
        }
    }

    fn settings_general(&mut self, ui: &mut egui::Ui) {
        self.settings_header(ui, "General", "Comportamiento básico de la aplicación.");
        let Some(cfg) = self.settings_config_buffer.as_mut() else {
            return;
        };

        settings_card(ui, "COMPORTAMIENTO", |ui| {
            let mut v = cfg.ui.auto_close_seconds as i64;
            slider_row_i(
                ui,
                "Auto-cerrar tras inactividad",
                "s",
                &mut v,
                0..=600,
                5.0,
            );
            cfg.ui.auto_close_seconds = v.max(0) as u64;
            row_hint(ui, "0 = no cerrar automáticamente");

            ui.add_space(12.0);
            if let Some(v) = choice_row(
                ui,
                "Vista inicial al abrir",
                &cfg.ui.initial_view,
                [("clipboard", "Clips"), ("notes", "Notas")],
            ) {
                cfg.ui.initial_view = v;
            }
        });

        settings_card(ui, "TIPOGRAFÍA", |ui| {
            slider_row_f(
                ui,
                "Tamaño de fuente",
                &mut cfg.ui.font_size_base,
                11.0..=16.0,
                0.5,
            );
            row_hint(ui, "Se aplica al guardar");
        });
    }

    fn settings_window(&mut self, ui: &mut egui::Ui) {
        self.settings_header(
            ui,
            "Ventana",
            "Forma y tamaño del popup. Los cambios se aplican al reabrirlo.",
        );
        let Some(cfg) = self.settings_config_buffer.as_mut() else {
            return;
        };

        settings_card(ui, "FORMA", |ui| {
            ui.horizontal(|ui| {
                let pick = |ui: &mut egui::Ui, on: bool, titulo: &str, sub: &str| -> bool {
                    let (rect, resp) = ui.allocate_exact_size(
                        egui::vec2((ui.available_width() - 8.0) / 2.0, 54.0),
                        egui::Sense::click(),
                    );
                    let (bg, br, fg) = if on {
                        (tok::ACCENT_SOFT, COL_BLUE, COL_TEXT)
                    } else {
                        (Color32::TRANSPARENT, tok::BORDER, COL_MUTED)
                    };
                    ui.painter().rect(
                        rect,
                        egui::CornerRadius::same(8),
                        bg,
                        egui::Stroke::new(1.0, br),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().text(
                        rect.center() - egui::vec2(0.0, 8.0),
                        egui::Align2::CENTER_CENTER,
                        titulo,
                        egui::FontId::proportional(12.0),
                        fg,
                    );
                    ui.painter().text(
                        rect.center() + egui::vec2(0.0, 10.0),
                        egui::Align2::CENTER_CENTER,
                        sub,
                        egui::FontId::proportional(10.0),
                        COL_MUTED,
                    );
                    resp.clicked()
                };
                if pick(ui, cfg.ui.fill_height, "Columna", "alto completo") {
                    cfg.ui.fill_height = true;
                }
                ui.add_space(8.0);
                if pick(ui, !cfg.ui.fill_height, "Ventana", "tamaño fijo") {
                    cfg.ui.fill_height = false;
                }
            });
        });

        settings_card(ui, "TAMAÑO", |ui| {
            slider_row(ui, "Ancho", "px", &mut cfg.ui.width_px, 300..=1600);
            if !cfg.ui.fill_height {
                ui.add_space(8.0);
                slider_row(ui, "Alto", "px", &mut cfg.ui.height_px, 300..=1600);
            }
        });

        settings_card(ui, "MÁRGENES", |ui| {
            let mut top = cfg.ui.margin_top.max(0) as u32;
            slider_row(ui, "Superior", "px", &mut top, 0..=120);
            cfg.ui.margin_top = top as i32;

            ui.add_space(8.0);
            let mut left = cfg.ui.margin_left.max(0) as u32;
            slider_row(ui, "Izquierdo", "px", &mut left, 0..=400);
            cfg.ui.margin_left = left as i32;

            if cfg.ui.fill_height {
                ui.add_space(8.0);
                let mut bottom = cfg.ui.margin_bottom.max(0) as u32;
                slider_row(ui, "Inferior", "px", &mut bottom, 0..=120);
                cfg.ui.margin_bottom = bottom as i32;
            }
        });

        settings_card(ui, "REPARTO", |ui| {
            ui.label(
                egui::RichText::new("Lista frente a editor")
                    .size(12.0)
                    .color(COL_TEXT),
            );
            ui.horizontal(|ui| {
                let pct = (cfg.ui.list_split * 100.0).round() as i32;
                ui.label(
                    egui::RichText::new(format!("{pct} / {}", 100 - pct))
                        .size(11.5)
                        .color(COL_BLUE),
                );
            });
            ui.add(egui::Slider::new(&mut cfg.ui.list_split, 0.25..=0.75).show_value(false));
            ui.label(
                egui::RichText::new("También se ajusta arrastrando el separador")
                    .size(10.5)
                    .color(COL_MUTED),
            );
        });
    }

    fn settings_clipboard(&mut self, ui: &mut egui::Ui) {
        self.settings_header(ui, "Clips", "Historial, captura y rendimiento.");
        let Some(cfg) = self.settings_config_buffer.as_mut() else {
            return;
        };

        settings_card(ui, "HISTORIAL", |ui| {
            row_hint(
                ui,
                "Más items → más RAM y búsqueda más lenta. Las imágenes pesan especialmente (~200 KB por PNG).",
            );
            ui.add_space(10.0);

            let mut v = cfg.clipboard.max_text_items as i64;
            slider_row_i(ui, "Máx. clips de texto", "", &mut v, 100..=5000, 50.0);
            cfg.clipboard.max_text_items = v.max(10) as usize;
            row_hint(ui, "Recomendado: 500");

            ui.add_space(12.0);
            let mut v = cfg.clipboard.max_images as i64;
            slider_row_i(ui, "Máx. imágenes", "", &mut v, 0..=200, 5.0);
            cfg.clipboard.max_images = v.max(0) as usize;
            row_hint(ui, "Recomendado: 30. A 0 se desactiva");
        });

        settings_card(ui, "CAPTURA", |ui| {
            toggle_row(ui, "Capturar imágenes", &mut cfg.clipboard.capture_images);
            ui.add_space(12.0);

            let mut v = cfg.clipboard.capture_interval_ms as i64;
            slider_row_i(ui, "Intervalo de captura", "ms", &mut v, 200..=2000, 100.0);
            cfg.clipboard.capture_interval_ms = v.max(50) as u64;
            row_hint(
                ui,
                "Menor = responde más rápido, más CPU. Solo se usa si wlr-data-control no está disponible.",
            );

            ui.add_space(12.0);
            toggle_row(ui, "Selección primaria", &mut cfg.clipboard.monitor_primary);
            row_hint(ui, "Middle-click. Experimental");
        });
    }

    fn settings_notes(&mut self, ui: &mut egui::Ui) {
        self.settings_header(ui, "Notas", "Vault y editor Markdown.");
        // El banner que enviaba a «Bóvedas» desaparece: esa pantalla se
        // renderiza ahora justo debajo, dentro de este mismo grupo.
        let Some(cfg) = self.settings_config_buffer.as_mut() else {
            return;
        };

        settings_card(ui, "EDITOR", |ui| {
            if let Some(v) = choice_row(
                ui,
                "Modo al abrir una nota",
                &cfg.notes.default_mode,
                [("preview", "Vista previa"), ("edit", "Editar")],
            ) {
                cfg.notes.default_mode = v;
            }

            ui.add_space(12.0);
            let mut v = cfg.notes.autosave_seconds as i64;
            slider_row_i(ui, "Auto-guardar cada", "s", &mut v, 0..=120, 5.0);
            cfg.notes.autosave_seconds = v.max(0) as u64;
            row_hint(ui, "0 = guardar solo con Ctrl+S");

            ui.add_space(12.0);
            toggle_row(ui, "Historial de cambios", &mut cfg.notes.git_time_machine);
            row_hint(
                ui,
                "Guarda una versión por cada save, en local y sin conexión",
            );
        });
    }

    fn settings_tags(&mut self, ui: &mut egui::Ui) {
        self.settings_header(ui, "Tags", "Nombres y colores. Formato hex #RRGGBB.");
        let mut delete: Option<usize> = None;
        let mut add_new = false;
        let mut save = false;
        let mut reload = false;

        egui::ScrollArea::vertical()
            .id_salt("settings_tags_scroll_v2")
            .max_height(ui.available_height() - 80.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, t) in self.settings_tag_buffer.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        let color = parse_hex_opt(&t.color_hex).unwrap_or(COL_TEXT);
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(22.0, 22.0), egui::Sense::hover());
                        ui.painter()
                            .rect_filled(rect, egui::CornerRadius::same(4), color);
                        ui.add(egui::TextEdit::singleline(&mut t.name).desired_width(180.0));
                        ui.add(egui::TextEdit::singleline(&mut t.color_hex).desired_width(110.0));
                        if ui
                            .button(
                                egui::RichText::new(icons::TRASH)
                                    .size(12.0)
                                    .color(tok::ACCENT_DANGER),
                            )
                            .clicked()
                        {
                            delete = Some(i);
                        }
                    });
                    ui.add_space(4.0);
                }
            });

        ui.add_space(8.0);
        ui.horizontal(|ui| {
            if ui
                .button(
                    egui::RichText::new(format!("{}  Añadir tag", icons::PLUS))
                        .size(11.5)
                        .color(COL_TEXT),
                )
                .clicked()
            {
                add_new = true;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::Button::new(
                            egui::RichText::new("Guardar")
                                .size(11.5)
                                .color(Color32::WHITE),
                        )
                        .fill(tok::ACCENT_SUCCESS.linear_multiply(0.6)),
                    )
                    .clicked()
                {
                    save = true;
                }
                if ui
                    .button(egui::RichText::new("Descartar").size(11.5).color(COL_MUTED))
                    .clicked()
                {
                    reload = true;
                }
            });
        });

        if add_new {
            self.settings_tag_buffer.push(crate::tags::TagDef {
                name: "nuevo".to_string(),
                color_hex: "#8CA0F0".to_string(),
            });
        }
        if let Some(i) = delete {
            self.settings_tag_buffer.remove(i);
        }
        if save {
            crate::tags::update_tags(self.settings_tag_buffer.clone());
        }
        if reload {
            self.settings_tag_buffer = crate::tags::all_tags();
        }
    }

    fn settings_appearance(&mut self, ui: &mut egui::Ui) {
        self.settings_header(ui, "Apariencia", "Tamaño y densidad.");
        let Some(cfg) = self.settings_config_buffer.as_mut() else {
            return;
        };

        settings_card(ui, "TIPOGRAFÍA", |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Escala de fuente")
                        .size(12.5)
                        .color(COL_TEXT),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(
                        egui::Slider::new(&mut cfg.ui.font_size_base, 11.0..=18.0)
                            .step_by(0.5)
                            .suffix(" px"),
                    );
                });
            });
            ui.label(
                egui::RichText::new(
                    "Afecta al tamaño base de todo el texto. Se aplica al guardar.",
                )
                .size(11.0)
                .color(COL_MUTED),
            );
        });

        settings_card(ui, "MONITOR", |ui| {
            ui.label(
                egui::RichText::new(
                    "En qué pantalla aparece el popup. Cada monitor se cachea la primera \
                     vez que lo usas (≈60 ms); luego es instantáneo.",
                )
                .size(11.0)
                .color(COL_MUTED),
            );
            ui.add_space(8.0);

            let outputs = detected_outputs();
            let current = cfg.ui.display_mode.clone();

            let is_focused = current == "focused";
            if ui
                .radio(is_focused, "Monitor activo (sigue al compositor)")
                .clicked()
            {
                cfg.ui.display_mode = "focused".to_string();
            }

            for out in &outputs {
                let pinned = format!("output:{out}");
                let selected = current == pinned;
                if ui.radio(selected, format!("Fijar en {out}")).clicked() {
                    cfg.ui.display_mode = pinned;
                }
            }

            if outputs.is_empty() {
                ui.label(
                    egui::RichText::new(
                        "El compositor todavía no anunció los monitores. Usa 'Monitor activo'.",
                    )
                    .size(11.0)
                    .color(COL_MUTED),
                );
            }
        });
    }

    fn settings_shortcuts(&mut self, ui: &mut egui::Ui) {
        self.settings_header(
            ui,
            "Atajos",
            "Formato: Ctrl+Shift+P. Editables los marcados con lápiz. Los de sistema son fijos.",
        );
        let Some(cfg) = self.settings_config_buffer.as_mut() else {
            return;
        };

        ui.label(
            egui::RichText::new("CONFIGURABLES")
                .size(10.0)
                .color(COL_MUTED),
        );
        ui.add_space(6.0);
        let editable: [(&str, &mut String); 7] = [
            ("Command palette", &mut cfg.keybindings.command_palette),
            (
                "Quick switcher (abrir nota)",
                &mut cfg.keybindings.quick_switcher,
            ),
            ("Búsqueda global", &mut cfg.keybindings.global_search),
            ("Toggle sidebar notas", &mut cfg.keybindings.toggle_sidebar),
            ("Pin clip seleccionado", &mut cfg.keybindings.pin),
            ("Eliminar clip seleccionado", &mut cfg.keybindings.delete),
            ("Guardar nota", &mut cfg.keybindings.save_note),
        ];
        for (desc, binding) in editable {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(desc).size(12.0).color(COL_TEXT));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(binding)
                            .desired_width(140.0)
                            .font(egui::TextStyle::Monospace),
                    );
                });
            });
            ui.add_space(6.0);
        }

        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("DE SISTEMA (fijos)")
                .size(10.0)
                .color(COL_MUTED),
        );
        ui.add_space(6.0);
        let fixed = [
            (
                "Super+V",
                "Abrir / traer al frente — se configura en tu compositor (Niri/Sway/Hyprland)",
            ),
            ("Esc", "Ocultar el popup"),
            ("Enter", "Copiar clip + ocultar"),
            ("Shift+Enter", "Salto de línea dentro del editor"),
            ("↑ / ↓", "Navegar lista (si editor no tiene foco)"),
        ];
        for (k, desc) in fixed {
            ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(k)
                            .size(12.0)
                            .monospace()
                            .color(COL_BLUE),
                    )
                    .wrap_mode(egui::TextWrapMode::Extend),
                );
                ui.label(egui::RichText::new("·").size(12.0).color(COL_MUTED));
                ui.label(egui::RichText::new(desc).size(11.5).color(COL_MUTED));
            });
            ui.add_space(4.0);
        }
    }

    fn settings_policy(&mut self, ui: &mut egui::Ui) {
        self.settings_header(
            ui,
            "Política y privacidad",
            "OmniClip es 100 % local-first.",
        );
        for bullet in [
            "No recolectamos, transmitimos ni analizamos ningún dato personal.",
            "No se requiere conexión a internet para funcionar.",
            "Tus datos viven solo en ~/.local/share/omniclip/ y ~/.config/omniclip/.",
            "Ningún dato sale de tu equipo a menos que tú lo pegues en otra aplicación.",
            "Código abierto bajo licencia MIT — auditable línea por línea.",
            "Puedes borrar todo con: rm -rf ~/.local/share/omniclip/ ~/.config/omniclip/",
        ] {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("•")
                        .size(13.0)
                        .color(tok::ACCENT_SUCCESS),
                );
                ui.label(egui::RichText::new(bullet).size(12.0).color(COL_TEXT));
            });
            ui.add_space(6.0);
        }
        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("Licencia")
                .size(13.0)
                .strong()
                .color(COL_TEXT),
        );
        ui.label(
            egui::RichText::new(
                "MIT — uso libre para cualquier propósito, incluido comercial, mientras preserves el aviso de copyright.",
            )
            .size(11.5)
            .color(COL_MUTED),
        );
    }

    fn settings_contribute(&mut self, ui: &mut egui::Ui) {
        self.settings_header(
            ui,
            "Contribuir",
            "OmniClip es open-source. Toda ayuda es bienvenida.",
        );

        self.settings_link_row(
            ui,
            "Reportar un bug",
            "GitHub Issues · cuéntanos qué no funciona",
            "https://github.com/betofin1400-lang/omniclip/issues/new?template=bug.md",
        );
        self.settings_link_row(
            ui,
            "Sugerir mejora",
            "GitHub Discussions · ideas, features",
            "https://github.com/betofin1400-lang/omniclip/discussions",
        );
        self.settings_link_row(
            ui,
            "Código fuente",
            "Fork, PRs, read the code",
            "https://github.com/betofin1400-lang/omniclip",
        );
    }

    fn settings_link_row(&self, ui: &mut egui::Ui, title: &str, sub: &str, url: &str) {
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(ui.available_width(), 38.0), egui::Sense::click());
        if resp.hovered() {
            ui.painter()
                .rect_filled(rect, egui::CornerRadius::same(4), tok::BG_CONTENT);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        ui.painter().text(
            egui::pos2(rect.left() + 10.0, rect.top() + 6.0),
            egui::Align2::LEFT_TOP,
            title,
            egui::FontId::proportional(12.5),
            COL_TEXT,
        );
        ui.painter().text(
            egui::pos2(rect.left() + 10.0, rect.top() + 22.0),
            egui::Align2::LEFT_TOP,
            sub,
            egui::FontId::proportional(10.5),
            COL_MUTED,
        );
        ui.painter().text(
            egui::pos2(rect.right() - 10.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            "↗",
            egui::FontId::proportional(14.0),
            COL_BLUE,
        );
        if resp.clicked() {
            let _ = std::process::Command::new("xdg-open")
                .arg(url)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn();
        }
        ui.add_space(4.0);
    }

    fn settings_about(&mut self, ui: &mut egui::Ui) {
        self.settings_header(ui, "Acerca de", "");
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("OmniClip")
                    .size(22.0)
                    .strong()
                    .color(COL_BLUE),
            );
            ui.label(
                egui::RichText::new(concat!("v", env!("CARGO_PKG_VERSION")))
                    .size(13.0)
                    .color(COL_MUTED),
            );
        });
        ui.add_space(8.0);
        ui.label(
            egui::RichText::new(
                "Gestor de portapapeles con historial persistente + vault de notas Markdown, \
                 unificados en una ventana estilo VSCode. Escrito en Rust, nativo de Wayland.",
            )
            .size(12.0)
            .color(COL_TEXT),
        );
        ui.add_space(14.0);

        ui.label(
            egui::RichText::new("Filosofía")
                .size(13.0)
                .strong()
                .color(COL_TEXT),
        );
        for l in [
            "• Local-first — tus datos son tuyos, viven solo en tu disco.",
            "• Keyboard-first — el mouse es opcional.",
            "• Fast-first — el popup se abre en ~1 ms.",
            "• Open source — auditable, modificable, forkable.",
        ] {
            ui.label(egui::RichText::new(l).size(11.5).color(COL_MUTED));
        }
        ui.add_space(14.0);

        ui.label(
            egui::RichText::new("Autor")
                .size(13.0)
                .strong()
                .color(COL_TEXT),
        );
        ui.label(
            egui::RichText::new("Serafin Montoya · @betofin1400-lang")
                .size(11.5)
                .color(COL_MUTED),
        );
        ui.add_space(10.0);

        ui.label(
            egui::RichText::new("Stack")
                .size(13.0)
                .strong()
                .color(COL_TEXT),
        );
        for l in [
            "• Rust + Tokio + Rusqlite",
            "• egui 0.33 + wgpu sobre wayapp (wlr-layer-shell)",
            "• wl-clipboard-rs + notify + fuzzy-matcher",
        ] {
            ui.label(egui::RichText::new(l).size(11.5).color(COL_MUTED));
        }
        ui.add_space(14.0);

        ui.label(
            egui::RichText::new(format!("Build date: {}", build_date()))
                .size(10.5)
                .color(COL_MUTED),
        );
    }
}
