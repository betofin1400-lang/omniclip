use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Tipo de contenido almacenado
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContentType {
    PlainText,
    Html,
    Image,
    VaultBlock,
}

impl std::fmt::Display for ContentType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ContentType::PlainText => write!(f, "PlainText"),
            ContentType::Html => write!(f, "Html"),
            ContentType::Image => write!(f, "Image"),
            ContentType::VaultBlock => write!(f, "VaultBlock"),
        }
    }
}

/// Origen del item
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ItemSource {
    /// Historial del portapapeles
    Clipboard,
    /// Bloque de archivo Markdown del vault
    Vault,
}

/// Un item individual en el sistema
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OmniItem {
    pub id: Uuid,
    pub content_type: ContentType,
    pub source: ItemSource,
    /// Contenido textual (texto plano, HTML, o markdown del vault)
    pub content: String,
    /// Path para imágenes o archivos del vault
    pub file_path: Option<String>,
    /// Thumbnail base64 para imágenes (pequeño, para preview rápido)
    pub thumbnail: Option<String>,
    /// Título derivado del contenido (primeras palabras o heading del vault)
    pub title: String,
    /// Tags/filtros para categorización
    pub tags: Vec<String>,
    /// Fecha de captura
    pub created_at: DateTime<Utc>,
    /// Si está pinned, no se auto-elimina
    pub pinned: bool,
    /// Veces que se ha usado (para ordenar por frecuencia)
    pub usage_count: u32,
}

/// Metadatos ligeros de un item (sin el payload `content`).
/// El popup mantiene `Vec<ItemMeta>` en RAM y carga el contenido bajo demanda.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ItemMeta {
    pub id: Uuid,
    pub content_type: ContentType,
    pub source: ItemSource,
    pub file_path: Option<String>,
    pub thumbnail: Option<String>,
    pub title: String,
    pub tags: Vec<String>,
    pub created_at: DateTime<Utc>,
    pub pinned: bool,
    pub usage_count: u32,
    /// Categorías de smart view evaluadas en tiempo de carga (comandos, json, jwt, sql).
    /// Se computan una sola vez durante la conversión OmniItem → ItemMeta.
    pub smart_categories: Vec<String>,
}

impl From<OmniItem> for ItemMeta {
    fn from(item: OmniItem) -> Self {
        Self {
            id: item.id,
            content_type: item.content_type,
            source: item.source,
            file_path: item.file_path,
            thumbnail: item.thumbnail,
            title: item.title,
            tags: item.tags,
            created_at: item.created_at,
            pinned: item.pinned,
            usage_count: item.usage_count,
            smart_categories: Vec::new(),
        }
    }
}

impl From<&OmniItem> for ItemMeta {
    fn from(item: &OmniItem) -> Self {
        Self {
            id: item.id,
            content_type: item.content_type.clone(),
            source: item.source.clone(),
            file_path: item.file_path.clone(),
            thumbnail: item.thumbnail.clone(),
            title: item.title.clone(),
            tags: item.tags.clone(),
            created_at: item.created_at,
            pinned: item.pinned,
            usage_count: item.usage_count,
            smart_categories: Vec::new(),
        }
    }
}

impl OmniItem {
    pub fn new_clipboard(content: String, content_type: ContentType) -> Self {
        let title = if content_type == ContentType::Image {
            "📷 Screenshot".to_string()
        } else {
            let truncated = content.chars().take(60).collect::<String>();
            truncated.lines().next().unwrap_or(&truncated).to_string()
        };

        Self {
            id: Uuid::new_v4(),
            content_type,
            source: ItemSource::Clipboard,
            content,
            file_path: None,
            thumbnail: None,
            title,
            tags: vec!["history".to_string()],
            created_at: Utc::now(),
            pinned: false,
            usage_count: 0,
        }
    }

    pub fn new_vault_block(
        file_path: String,
        heading: String,
        content: String,
        content_type: ContentType,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            content_type,
            source: ItemSource::Vault,
            content,
            file_path: Some(file_path),
            thumbnail: None,
            title: heading,
            tags: vec!["vault".to_string()],
            created_at: Utc::now(),
            pinned: false,
            usage_count: 0,
        }
    }

    pub fn increment_usage(&mut self) {
        self.usage_count += 1;
    }

    pub fn toggle_pinned(&mut self) {
        self.pinned = !self.pinned;
    }

    pub fn is_image(&self) -> bool {
        self.content_type == ContentType::Image
    }

    pub fn is_pinned(&self) -> bool {
        self.pinned
    }
}

/// Resultado de búsqueda con score de relevancia
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResult {
    pub item: OmniItem,
    pub score: i64,
}

/// Tipo de selección de clipboard en Wayland
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionType {
    Clipboard,
    Primary,
}

/// Comandos que el popup envía al daemon
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DaemonCommand {
    /// Obtener todos los items para mostrar
    GetAll,
    /// Buscar en items
    Search { query: String },
    /// Seleccionar un item (copiar al clipboard)
    Select { id: Uuid },
    /// Pin/unpin un item
    TogglePin { id: Uuid },
    /// Eliminar un item del historial
    Delete { id: Uuid },
    /// Actualizar contenido de un item existente (edit clip)
    UpdateContent { id: Uuid, content: String },
    /// Reemplazar tags de un item
    SetTags { id: Uuid, tags: Vec<String> },
    /// Crear manualmente un clip (snippet)
    CreateManual {
        content: String,
        content_type: ContentType,
    },
    /// Indica al daemon que ignore el próximo texto con este contenido
    /// (para evitar duplicar en el historial cuando el popup copia un
    /// buffer editado sin querer persistirlo como nuevo clip).
    SuppressNext { content: String },
    /// Recargar config desde disco y re-aplicar lo que sea reaplicable
    /// (limites de historial). El intervalo de captura y el watcher del
    /// vault requieren reiniciar el daemon, este comando no los toca.
    ReloadConfig,
    /// Forzar re-scan del vault
    RescanVault,
    /// Listar las bóvedas registradas + nombre de la activa.
    ListVaults,
    /// Cambiar la bóveda activa. El daemon:
    ///   1. Borra los items con `source = Vault` del SQLite.
    ///   2. Reemplaza el watcher por uno apuntando al nuevo path.
    ///   3. Reescanea en background y reescribe el cache.
    /// La operación retorna `Ok` inmediatamente — el rescan corre async.
    SwitchVault { name: String },
    /// Añadir una bóveda nueva al registro. Si `set_active` es true, se
    /// activa inmediatamente (equivalente a AddVault + SwitchVault).
    AddVault {
        name: String,
        path: std::path::PathBuf,
        #[serde(default)]
        set_active: bool,
    },
    /// Quitar una bóveda del registro. No borra archivos en disco. Si la
    /// bóveda quitada era la activa, se cambia a la primera disponible.
    RemoveVault { name: String },
    /// Renombrar una bóveda existente. Conserva el path y, si era la
    /// activa, actualiza `active` al nuevo nombre.
    RenameVault { old_name: String, new_name: String },
    /// Actualizar el path de una bóveda existente. Si es la activa,
    /// se aplica el mismo flujo que SwitchVault.
    UpdateVaultPath {
        name: String,
        path: std::path::PathBuf,
    },
}

/// Información reducida de una bóveda enviada al popup.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VaultInfo {
    pub name: String,
    pub path: std::path::PathBuf,
    pub active: bool,
}

/// Respuestas del daemon al popup
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum DaemonResponse {
    /// Lista de items
    Items(Vec<OmniItem>),
    /// Resultados de búsqueda
    SearchResults(Vec<SearchResult>),
    /// Item seleccionado con contenido para copiar
    SelectedItem { item: OmniItem },
    /// Confirmación de operación
    Ok,
    /// Lista de bóvedas registradas (respuesta a ListVaults).
    Vaults(Vec<VaultInfo>),
    /// Error
    Error(String),
}
