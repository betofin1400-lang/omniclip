use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Configuración de la aplicación
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub clipboard: ClipboardConfig,
    #[serde(default)]
    pub vault: VaultConfig,
    /// Registro de bóvedas estilo Obsidian. Si está vacío al cargar, se
    /// rellena con la entrada legacy proveniente de `vault.directory` para
    /// mantener compatibilidad con configs anteriores.
    #[serde(default)]
    pub vaults: VaultsConfig,
    #[serde(default)]
    pub ui: UiConfig,
    #[serde(default)]
    pub behavior: BehaviorConfig,
    #[serde(default)]
    pub notes: NotesConfig,
    #[serde(default)]
    pub keybindings: KeybindingsConfig,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            clipboard: ClipboardConfig::default(),
            vault: VaultConfig::default(),
            vaults: VaultsConfig::default(),
            ui: UiConfig::default(),
            behavior: BehaviorConfig::default(),
            notes: NotesConfig::default(),
            keybindings: KeybindingsConfig::default(),
        }
    }
}

impl AppConfig {
    pub fn load() -> Self {
        let path = crate::paths::config_path();
        if path.exists() {
            match std::fs::read_to_string(&path) {
                Ok(contents) => match toml::from_str::<AppConfig>(&contents) {
                    Ok(mut config) => {
                        let needed_migration = config.vaults.list.is_empty();
                        config.migrate_legacy_vault();
                        // Persistir la primera vez para que el TOML refleje
                        // la nueva sección [vaults] — así el usuario la ve
                        // y la puede editar a mano si quiere.
                        if needed_migration {
                            config.save();
                        }
                        return config;
                    }
                    Err(e) => {
                        eprintln!("Error parsing config, using defaults: {e}");
                    }
                },
                Err(e) => {
                    eprintln!("Error reading config file: {e}");
                }
            }
        }
        let mut default = Self::default();
        default.migrate_legacy_vault();
        default.save();
        default
    }

    /// Si la lista de bóvedas está vacía (config recién migrada o por
    /// defecto), seedea con la entrada legacy `[vault] directory` y la
    /// marca como activa. Idempotente: no toca nada si ya hay vaults.
    fn migrate_legacy_vault(&mut self) {
        if !self.vaults.list.is_empty() {
            return;
        }
        self.vaults.list.push(VaultEntry {
            name: "default".to_string(),
            path: self.vault.directory.clone(),
        });
        if self.vaults.active.trim().is_empty() {
            self.vaults.active = "default".to_string();
        }
    }

    /// Devuelve la entrada de la bóveda activa, cayendo al primer vault si
    /// `active` apunta a un nombre desconocido. Si la lista está vacía
    /// (estado patológico) devuelve None.
    pub fn active_vault(&self) -> Option<&VaultEntry> {
        if self.vaults.list.is_empty() {
            return None;
        }
        self.vaults
            .list
            .iter()
            .find(|v| v.name == self.vaults.active)
            .or_else(|| self.vaults.list.first())
    }

    pub fn save(&self) {
        let path = crate::paths::config_path();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).ok();
        }
        if let Ok(toml_str) = toml::to_string_pretty(self) {
            crate::paths::write_private(&path, toml_str.as_bytes()).ok();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClipboardConfig {
    /// Máximo items de texto en historial (100–5000). Defaults optimizado
    /// para velocidad: más items = más tiempo de búsqueda + más RAM.
    #[serde(default = "default_max_text")]
    pub max_text_items: usize,
    /// Máximo imágenes. PNGs pesan mucho; default muy bajo a propósito
    /// para no degradar el bootstrap del popup.
    #[serde(default = "default_max_images")]
    pub max_images: usize,
    /// Intervalo de polling del clipboard (ms). 500 por defecto.
    #[serde(default = "default_capture_interval")]
    pub capture_interval_ms: u64,
    /// Habilitar captura de imágenes.
    #[serde(default = "default_true")]
    pub capture_images: bool,
    /// Monitorear selección primaria (middle-click Wayland).
    #[serde(default = "default_false")]
    pub monitor_primary: bool,
}

fn default_max_text() -> usize {
    500
}
fn default_max_images() -> usize {
    30
}
fn default_capture_interval() -> u64 {
    500
}
fn default_true() -> bool {
    true
}
fn default_false() -> bool {
    false
}

impl Default for ClipboardConfig {
    fn default() -> Self {
        Self {
            max_text_items: default_max_text(),
            max_images: default_max_images(),
            capture_interval_ms: default_capture_interval(),
            capture_images: true,
            monitor_primary: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultConfig {
    /// Directorio del vault de Markdown
    pub directory: PathBuf,
    /// Extensiones a monitorear
    pub extensions: Vec<String>,
}

impl Default for VaultConfig {
    fn default() -> Self {
        Self {
            directory: dirs::data_local_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join("omniclip")
                .join("vault"),
            extensions: vec![".md".to_string()],
        }
    }
}

/// Registro de bóvedas multi-vault al estilo Obsidian.
///
/// Solo la bóveda referenciada por `active` se observa, escanea y carga
/// en RAM. Las demás existen como metadata pura — el daemon no abre
/// archivos suyos ni mete sus blocks en SQLite. Cambiar de bóveda es
/// reactivo: ver `DaemonCommand::SwitchVault`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct VaultsConfig {
    /// Nombre de la bóveda actualmente activa. Si no coincide con ninguna
    /// entrada en `list`, se toma la primera disponible.
    #[serde(default)]
    pub active: String,
    /// Lista de bóvedas registradas. Cada nombre debe ser único.
    #[serde(default)]
    pub list: Vec<VaultEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultEntry {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UiConfig {
    /// Ancho del popup como porcentaje del ancho de pantalla (0.0 - 1.0)
    #[serde(default = "default_width")]
    pub width_percent: f32,
    /// Alto del popup como porcentaje del alto de pantalla (0.0 - 1.0)
    #[serde(default = "default_height")]
    pub height_percent: f32,
    /// Auto-cerrar tras X segundos de inactividad (0 = desactivado)
    #[serde(default)]
    pub auto_close_seconds: u64,
    /// Mostrar preview panel
    #[serde(default = "default_true")]
    pub show_preview: bool,
    /// Tamaño base de fuente (11.0 - 16.0)
    #[serde(default = "default_font_size")]
    pub font_size_base: f32,
    /// Vista inicial al abrir: "clipboard" o "notes"
    #[serde(default = "default_initial_view")]
    pub initial_view: String,
    /// Modo de selección de monitor para mostrar el popup:
    /// - "focused": sigue al monitor activo del compositor (default).
    /// - "output:NAME": fija el popup en un output concreto (p. ej. "DP-1").
    #[serde(default = "default_display_mode")]
    pub display_mode: String,
    /// Tamaño absoluto en píxeles. Si están definidos (>0), tienen
    /// prioridad sobre `width_percent`/`height_percent`. Útil para fijar
    /// dimensiones exactas sin importar el tamaño del monitor.
    #[serde(default)]
    pub width_px: u32,
    #[serde(default)]
    pub height_px: u32,
    /// Margen entre el popup y el borde del monitor, en píxeles.
    /// Los valores por defecto son los que estaban cableados en `main.rs`,
    /// así que no cambian el aspecto de nadie que no los toque.
    #[serde(default = "default_margin_top")]
    pub margin_top: i32,
    #[serde(default = "default_margin_left")]
    pub margin_left: i32,
    /// Margen inferior. Solo se aplica cuando `fill_height = true`.
    #[serde(default = "default_margin_bottom")]
    pub margin_bottom: i32,
    /// Proporción del alto que ocupa la lista frente al editor, en el rango
    /// 0.25–0.75. Se ajusta arrastrando el separador y persiste entre
    /// sesiones. Ojo: es una *preferencia*, no una posición transitoria — el
    /// scroll y la selección sí se resetean al mostrar el popup.
    #[serde(default = "default_list_split")]
    pub list_split: f32,
    /// Si es `true`, el popup ocupa todo el alto del monitor menos
    /// `margin_top` + `margin_bottom`, ignorando `height_px`/`height_percent`.
    /// Pensado para el uso vertical: una columna alta y estrecha.
    #[serde(default)]
    pub fill_height: bool,
}

fn default_width() -> f32 {
    0.6
}
fn default_height() -> f32 {
    0.5
}
fn default_font_size() -> f32 {
    13.0
}
fn default_initial_view() -> String {
    "clipboard".to_string()
}
fn default_display_mode() -> String {
    "focused".to_string()
}
// Valores heredados de las constantes de `main.rs`, para no alterar el
// comportamiento de las instalaciones existentes.
fn default_margin_top() -> i32 {
    12
}
fn default_margin_left() -> i32 {
    40
}
fn default_margin_bottom() -> i32 {
    12
}
/// 55 % lista / 45 % editor: prioriza ver clips, que es el paso «Seleccionar»
/// del flujo. `LIST_SPLIT_MIN`/`MAX` acotan el arrastre.
pub const LIST_SPLIT_DEFAULT: f32 = 0.55;
pub const LIST_SPLIT_MIN: f32 = 0.25;
pub const LIST_SPLIT_MAX: f32 = 0.75;
fn default_list_split() -> f32 {
    LIST_SPLIT_DEFAULT
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            width_percent: default_width(),
            height_percent: default_height(),
            auto_close_seconds: 0,
            show_preview: true,
            font_size_base: default_font_size(),
            initial_view: default_initial_view(),
            display_mode: default_display_mode(),
            width_px: 0,
            height_px: 0,
            margin_top: default_margin_top(),
            margin_left: default_margin_left(),
            margin_bottom: default_margin_bottom(),
            list_split: default_list_split(),
            fill_height: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BehaviorConfig {
    /// Hotkey para abrir popup (informativo, se configura en Niri)
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
}

fn default_hotkey() -> String {
    "Super+V".to_string()
}

impl Default for BehaviorConfig {
    fn default() -> Self {
        Self {
            hotkey: default_hotkey(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotesConfig {
    /// Modo por defecto al abrir una nota: "preview" o "edit".
    #[serde(default = "default_notes_mode")]
    pub default_mode: String,
    /// Auto-guardar cada N segundos (0 = manual con Ctrl+S).
    #[serde(default)]
    pub autosave_seconds: u64,
    /// Time-machine local: cada save genera un commit silencioso en
    /// `vault/.git`. 100% local, sin red. Off por defecto.
    #[serde(default)]
    pub git_time_machine: bool,
}

fn default_notes_mode() -> String {
    "preview".to_string()
}

impl Default for NotesConfig {
    fn default() -> Self {
        Self {
            default_mode: default_notes_mode(),
            autosave_seconds: 0,
            git_time_machine: false,
        }
    }
}

/// Atajos de teclado editables desde Settings. Strings en formato
/// "Ctrl+Shift+P". Las teclas fijas de sistema (Enter, Esc, flechas) no
/// se configuran aquí.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct KeybindingsConfig {
    #[serde(default = "kb_command_palette")]
    pub command_palette: String,
    #[serde(default = "kb_quick_switcher")]
    pub quick_switcher: String,
    #[serde(default = "kb_global_search")]
    pub global_search: String,
    #[serde(default = "kb_toggle_sidebar")]
    pub toggle_sidebar: String,
    #[serde(default = "kb_pin")]
    pub pin: String,
    #[serde(default = "kb_delete")]
    pub delete: String,
    #[serde(default = "kb_save_note")]
    pub save_note: String,
}

fn kb_command_palette() -> String {
    "Ctrl+P".into()
}
fn kb_quick_switcher() -> String {
    "Ctrl+O".into()
}
fn kb_global_search() -> String {
    "Ctrl+Shift+F".into()
}
fn kb_toggle_sidebar() -> String {
    "Ctrl+B".into()
}
fn kb_pin() -> String {
    "Ctrl+Shift+P".into()
}
fn kb_delete() -> String {
    "Ctrl+Shift+D".into()
}
fn kb_save_note() -> String {
    "Ctrl+S".into()
}

impl Default for KeybindingsConfig {
    fn default() -> Self {
        Self {
            command_palette: kb_command_palette(),
            quick_switcher: kb_quick_switcher(),
            global_search: kb_global_search(),
            toggle_sidebar: kb_toggle_sidebar(),
            pin: kb_pin(),
            delete: kb_delete(),
            save_note: kb_save_note(),
        }
    }
}

impl AppConfig {
    /// Esqueleto de config para el archivo de ejemplo
    pub fn example_toml() -> String {
        r#"# OmniClip configuration
# Location: ~/.config/omniclip/config.toml

[clipboard]
# Max text items in history (100–5000 recommended). Performance:
# more items = more RAM + slower fuzzy search.
max_text_items = 500
# Max images kept. PNGs are heavy; low default preserves startup speed.
max_images = 30
# Polling interval in ms.
capture_interval_ms = 500
# Enable image capture (disable to save memory).
capture_images = true
# Monitor primary selection (middle-click). Experimental.
monitor_primary = false

[vault]
# Compatibilidad histórica. Si la sección [vaults] está vacía se usa este
# directorio como bóveda "default". Una vez que tengas [vaults] configurado
# esta sección se ignora (excepto `extensions`, que es global).
directory = "~/.local/share/omniclip/vault"
extensions = [".md"]

[vaults]
# Nombre de la bóveda activa. Sólo esta se observa, escanea y carga en RAM.
active = "default"

# Cada bóveda registrada es una entrada `[[vaults.list]]`.
# Sólo la activa consume recursos; las demás aparecen en el selector de
# bóvedas (popover en la status bar) y se cargan al cambiar a ellas.
[[vaults.list]]
name = "default"
path = "~/.local/share/omniclip/vault"

[ui]
width_percent = 0.6
height_percent = 0.5
# Auto-close after X seconds of inactivity (0 = disabled).
auto_close_seconds = 0
show_preview = true
font_size_base = 13.0
# "clipboard" or "notes"
initial_view = "clipboard"

[behavior]
hotkey = "Super+V"

[notes]
# "preview" or "edit"
default_mode = "preview"
# Auto-save every N seconds (0 = manual).
autosave_seconds = 0
"#
        .to_string()
    }
}
