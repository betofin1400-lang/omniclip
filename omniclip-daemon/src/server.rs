use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use omniclip_shared::{
    cache,
    config::{AppConfig, VaultEntry},
    ipc::{IpcRequest, IpcResponse, read_message, serialize_response, write_message},
    models::{ContentType, DaemonCommand, DaemonResponse, OmniItem, SearchResult, VaultInfo},
    paths,
};
use std::{
    collections::VecDeque,
    os::unix::net::{UnixListener, UnixStream},
    sync::{Arc, Mutex, OnceLock, mpsc},
    thread,
    time::{Duration, Instant},
};
use tracing::{info, warn};

use crate::vault::VaultControl;

/// Bytes del contenido que entran en la puntuación fuzzy de `Search`.
const FUZZY_MAX_BYTES: usize = 8 * 1024;
/// Bytes del contenido que viajan en cada resultado de `Search`.
const RESPUESTA_MAX_BYTES: usize = 512;

/// Prefijo de `s` de como mucho `max` bytes, en un límite de carácter UTF-8.
fn prefijo(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut fin = max;
    while !s.is_char_boundary(fin) {
        fin -= 1;
    }
    &s[..fin]
}

/// Lista de contenidos a ignorar si aparecen en el clipboard dentro de los
/// próximos SUPPRESS_TTL segundos. Usado para evitar que copiar un buffer
/// editado no guardado cree un nuevo item duplicado en el historial.
static SUPPRESS_LIST: OnceLock<Mutex<VecDeque<(String, Instant)>>> = OnceLock::new();
const SUPPRESS_TTL: Duration = Duration::from_secs(15);

fn suppress_list() -> &'static Mutex<VecDeque<(String, Instant)>> {
    SUPPRESS_LIST.get_or_init(|| Mutex::new(VecDeque::new()))
}

fn suppress_push(content: String) {
    let cutoff = Instant::now() - SUPPRESS_TTL;
    let mut list = suppress_list().lock().unwrap();
    list.retain(|(_, t)| *t >= cutoff);
    list.push_back((content, Instant::now()));
}

/// Retorna true si el contenido estaba en la lista (y lo remueve).
fn suppress_take(content: &str) -> bool {
    let cutoff = Instant::now() - SUPPRESS_TTL;
    let mut list = suppress_list().lock().unwrap();
    list.retain(|(_, t)| *t >= cutoff);
    if let Some(pos) = list.iter().position(|(c, _)| c == content) {
        list.remove(pos);
        true
    } else {
        false
    }
}

use crate::storage::Storage;
use crate::vault::VaultWatcher;

/// Servidor IPC que escucha conexiones del popup
pub struct IpcServer {
    #[allow(dead_code)]
    storage_path: std::path::PathBuf,
    /// Config compartida — mutable porque los comandos de vaults la
    /// editan en caliente y persisten a disco. `Arc<Mutex>` permite que
    /// los handlers en threads la modifiquen sin lock global.
    config: Arc<Mutex<AppConfig>>,
    /// Canal de control hacia el supervisor del vault watcher. Se usa
    /// para hot-swap al cambiar la bóveda activa.
    vault_ctrl: mpsc::Sender<VaultControl>,
}

impl IpcServer {
    pub fn new(
        _storage: Storage,
        config: AppConfig,
        vault_ctrl: mpsc::Sender<VaultControl>,
    ) -> Self {
        Self {
            storage_path: paths::db_path(),
            config: Arc::new(Mutex::new(config)),
            vault_ctrl,
        }
    }

    /// Iniciar el servidor IPC en un loop
    pub fn start(
        self,
        clipboard_rx: mpsc::Receiver<OmniItem>,
        vault_rx: mpsc::Receiver<Vec<OmniItem>>,
    ) -> Result<(), Box<dyn std::error::Error>> {
        let socket_path = paths::ipc_socket_path();

        // Eliminar socket previo si existe
        let _ = std::fs::remove_file(&socket_path);

        let listener = UnixListener::bind(&socket_path)?;
        // Restringir el socket a 0600 en cuanto existe. Si no se puede, se
        // aborta: servir el historial a otro usuario local es peor que no
        // arrancar.
        paths::ensure_private_socket(&socket_path)?;
        info!("IPC server listening on {:?}", socket_path);

        // Snapshot inicial — clipboard y vault receivers solo necesitan
        // los límites y extensiones, no la lista de vaults. Para no
        // sostener el Mutex en el thread, clonamos un snapshot.
        let config_snapshot = self.config.lock().unwrap().clone();

        // Thread para recibir items del clipboard
        let cfg_for_clipboard = config_snapshot.clone();
        thread::spawn(move || {
            Self::clipboard_receiver(cfg_for_clipboard, clipboard_rx);
        });

        // Thread para recibir items del vault y guardarlos
        let cfg_for_vault = config_snapshot.clone();
        thread::spawn(move || {
            Self::vault_receiver(cfg_for_vault, vault_rx);
        });

        // Main loop: aceptar conexiones
        let config_shared = self.config.clone();
        let vault_ctrl = self.vault_ctrl.clone();
        for stream in listener.incoming() {
            match stream {
                Ok(stream) => {
                    let config_shared = config_shared.clone();
                    let vault_ctrl = vault_ctrl.clone();
                    thread::spawn(move || {
                        if let Err(e) = Self::handle_connection(config_shared, vault_ctrl, stream) {
                            warn!("Connection error: {e}");
                        }
                    });
                }
                Err(e) => {
                    warn!("Failed to accept connection: {e}");
                }
            }
        }

        Ok(())
    }

    /// Manejar una conexión individual
    fn handle_connection(
        config: Arc<Mutex<AppConfig>>,
        vault_ctrl: mpsc::Sender<VaultControl>,
        mut stream: UnixStream,
    ) -> Result<(), String> {
        let buf = read_message(&mut stream)?;
        let request: IpcRequest = serde_json::from_slice(&buf).map_err(|e| e.to_string())?;

        info!("Handling command: {:?}", request.command);

        // Snapshot estable para esta operación. Los comandos que mutan
        // (Add/Remove/Switch/...) toman el lock explícitamente.
        let cfg_snapshot = config.lock().unwrap().clone();
        let mut storage = Storage::new(&cfg_snapshot).map_err(|e| e.to_string())?;
        let response = Self::process_command(
            &config,
            &cfg_snapshot,
            &vault_ctrl,
            &mut storage,
            &request.command,
        );
        drop(storage);

        let ipc_response = IpcResponse {
            request_id: request.id,
            response,
        };

        let response_bytes = serialize_response(&ipc_response)?;
        write_message(&mut stream, &response_bytes)?;

        Ok(())
    }

    /// Procesar un comando del popup
    fn process_command(
        config_shared: &Arc<Mutex<AppConfig>>,
        config: &AppConfig,
        vault_ctrl: &mpsc::Sender<VaultControl>,
        storage: &mut Storage,
        command: &DaemonCommand,
    ) -> DaemonResponse {
        match command {
            DaemonCommand::GetAll => match storage.get_all() {
                Ok(items) => DaemonResponse::Items(items),
                Err(e) => DaemonResponse::Error(format!("DB error: {e}")),
            },
            DaemonCommand::Search { query } => {
                // Pipeline híbrido:
                // 1) FTS5 pre-filtra candidatos (rapidísimo incluso con 50k+
                //    items). Si trae >= 1 resultado, aplicamos skim fuzzy
                //    encima para ranking consistente con la UX previa.
                // 2) Si FTS no encuentra nada (p. ej. patrón con símbolos,
                //    o subsecuencia de letras sueltas tipo "ntvrf"), caemos
                //    al fuzzy full-scan sobre todos los items.
                let matcher = SkimMatcherV2::default();
                let fts_candidates = storage.search(query).ok().unwrap_or_default();
                let pool: Vec<OmniItem> = if !fts_candidates.is_empty() {
                    fts_candidates
                } else {
                    match storage.get_all() {
                        Ok(items) => items,
                        Err(e) => {
                            return DaemonResponse::Error(format!("DB error: {e}"));
                        }
                    }
                };

                // El fuzzy (skim) reserva una matriz de largo(texto) × largo(query)
                // y la conserva por hilo: sobre clips de 1 MB eran cientos de MB
                // por búsqueda. Se puntúa con el título y el comienzo del texto;
                // las coincidencias por palabra en todo el contenido ya las da FTS5.
                let mut results: Vec<SearchResult> = pool
                    .into_iter()
                    .filter_map(|item| {
                        let haystack =
                            format!("{} {}", item.title, prefijo(&item.content, FUZZY_MAX_BYTES));
                        matcher
                            .fuzzy_match(&haystack, query)
                            .map(|score| SearchResult { item, score })
                    })
                    .collect();

                // Orden: pinned primero, luego score descendente, luego
                // usage, luego fecha — preserva la jerarquía del usuario.
                results.sort_by(|a, b| {
                    b.item
                        .pinned
                        .cmp(&a.item.pinned)
                        .then(b.score.cmp(&a.score))
                        .then(b.item.usage_count.cmp(&a.item.usage_count))
                        .then(b.item.created_at.cmp(&a.item.created_at))
                });
                // El popup solo usa los metadatos de los resultados (el texto lo
                // lee de items.cache.json al mostrarlo o copiarlo), así que no se
                // manda el contenido completo: con clips grandes eran varios MB
                // de JSON por cada tecla pulsada.
                DaemonResponse::Items(
                    results
                        .into_iter()
                        .map(|r| {
                            let mut item = r.item;
                            if item.content.len() > RESPUESTA_MAX_BYTES {
                                item.content =
                                    prefijo(&item.content, RESPUESTA_MAX_BYTES).to_string();
                            }
                            item
                        })
                        .collect(),
                )
            }
            DaemonCommand::Select { id } => {
                if let Err(e) = storage.increment_usage(id) {
                    return DaemonResponse::Error(format!("DB error: {e}"));
                }
                match storage.get_by_id(id) {
                    Ok(Some(item)) => DaemonResponse::SelectedItem { item },
                    Ok(None) => DaemonResponse::Error("Item not found".to_string()),
                    Err(e) => DaemonResponse::Error(format!("DB error: {e}")),
                }
            }
            DaemonCommand::TogglePin { id } => match storage.toggle_pin(id) {
                Ok(_pinned) => {
                    Self::refresh_cache(storage);
                    DaemonResponse::Ok
                }
                Err(e) => DaemonResponse::Error(format!("DB error: {e}")),
            },
            DaemonCommand::Delete { id } => {
                // Si es imagen, borrar archivo también
                if let Ok(Some(item)) = storage.get_by_id(id) {
                    if item.is_image() {
                        if let Some(path) = &item.file_path {
                            let _ = std::fs::remove_file(path);
                        }
                    }
                }
                match storage.delete(id) {
                    Ok(()) => {
                        Self::refresh_cache(storage);
                        DaemonResponse::Ok
                    }
                    Err(e) => DaemonResponse::Error(format!("DB error: {e}")),
                }
            }
            DaemonCommand::UpdateContent { id, content } => match storage.get_by_id(&id) {
                Ok(Some(mut item)) => {
                    item.content = content.clone();
                    let truncated = content.chars().take(60).collect::<String>();
                    item.title = truncated.lines().next().unwrap_or(&truncated).to_string();
                    match storage.insert(&item) {
                        Ok(()) => {
                            Self::refresh_cache(storage);
                            DaemonResponse::Ok
                        }
                        Err(e) => DaemonResponse::Error(format!("DB error: {e}")),
                    }
                }
                Ok(None) => DaemonResponse::Error("Item not found".to_string()),
                Err(e) => DaemonResponse::Error(format!("DB error: {e}")),
            },
            DaemonCommand::SetTags { id, tags } => match storage.get_by_id(&id) {
                Ok(Some(mut item)) => {
                    item.tags = tags.clone();
                    match storage.insert(&item) {
                        Ok(()) => {
                            Self::refresh_cache(storage);
                            DaemonResponse::Ok
                        }
                        Err(e) => DaemonResponse::Error(format!("DB error: {e}")),
                    }
                }
                Ok(None) => DaemonResponse::Error("Item not found".to_string()),
                Err(e) => DaemonResponse::Error(format!("DB error: {e}")),
            },
            DaemonCommand::CreateManual {
                content,
                content_type,
            } => {
                if *content_type == ContentType::Image {
                    DaemonResponse::Error("Images cannot be created manually".to_string())
                } else {
                    let mut item = OmniItem::new_clipboard(content.clone(), content_type.clone());
                    item.tags = vec!["manual".to_string()];
                    match storage.insert(&item) {
                        Ok(()) => {
                            Self::refresh_cache(storage);
                            DaemonResponse::Ok
                        }
                        Err(e) => DaemonResponse::Error(format!("DB error: {e}")),
                    }
                }
            }
            DaemonCommand::SuppressNext { content } => {
                suppress_push(content.clone());
                DaemonResponse::Ok
            }
            DaemonCommand::ReloadConfig => {
                let fresh = AppConfig::load();
                // Reflejar el TOML editado a mano en el estado del server.
                let prev_active = config_shared
                    .lock()
                    .unwrap()
                    .active_vault()
                    .map(|v| (v.name.clone(), v.path.clone()));
                {
                    let mut guard = config_shared.lock().unwrap();
                    *guard = fresh.clone();
                }
                // Si el active vault cambió (path o nombre), hot-swap.
                let new_active = fresh
                    .active_vault()
                    .map(|v| (v.name.clone(), v.path.clone()));
                if prev_active != new_active {
                    if let Some((_, new_path)) = new_active {
                        let _ =
                            vault_ctrl.send(VaultControl::SwitchTo(paths::expand_home(new_path)));
                        if let Err(e) = storage.delete_vault_items() {
                            warn!("delete_vault_items failed: {e}");
                        }
                    }
                }
                storage.set_config(&fresh);
                if let Ok(mut s) = Storage::new(&fresh) {
                    let _ = s.enforce_limits();
                    Self::refresh_cache(&mut s);
                }
                info!("Config reloaded");
                DaemonResponse::Ok
            }
            DaemonCommand::RescanVault => {
                let items = VaultWatcher::scan_now(config);
                info!("RescanVault: {} items encontrados", items.len());
                let mut count = 0;
                for item in &items {
                    if storage.insert_unique(item).is_ok() {
                        count += 1;
                    }
                }
                info!("RescanVault: {count} items insertados");
                if let Err(e) = storage.enforce_limits() {
                    warn!("Failed to enforce limits: {e}");
                }
                Self::refresh_cache(storage);
                DaemonResponse::Ok
            }
            DaemonCommand::ListVaults => {
                let cfg = config_shared.lock().unwrap();
                let active_name = cfg
                    .active_vault()
                    .map(|v| v.name.clone())
                    .unwrap_or_default();
                let vaults: Vec<VaultInfo> = cfg
                    .vaults
                    .list
                    .iter()
                    .map(|v| VaultInfo {
                        name: v.name.clone(),
                        path: v.path.clone(),
                        active: v.name == active_name,
                    })
                    .collect();
                DaemonResponse::Vaults(vaults)
            }
            DaemonCommand::SwitchVault { name } => {
                let mut cfg = config_shared.lock().unwrap();
                if !cfg.vaults.list.iter().any(|v| &v.name == name) {
                    return DaemonResponse::Error(format!("Bóveda '{name}' no registrada"));
                }
                if cfg.vaults.active == *name {
                    return DaemonResponse::Ok;
                }
                cfg.vaults.active = name.clone();
                cfg.save();
                let new_path = paths::vault_dir_from_config(&cfg);
                drop(cfg);
                // 1. Drop watcher viejo + arrancar uno nuevo apuntando al
                //    nuevo path. El supervisor también hace rescan inicial.
                if let Err(e) = vault_ctrl.send(VaultControl::SwitchTo(new_path)) {
                    warn!("Vault supervisor unreachable: {e}");
                }
                // 2. Evict del SQLite los blocks del vault saliente.
                //    Hacerlo después de arrancar el watcher minimiza
                //    huecos perceptibles en el popup.
                if let Err(e) = storage.delete_vault_items() {
                    warn!("delete_vault_items failed: {e}");
                }
                // 3. Reescribir cache JSON con solo los clipboard items
                //    (el watcher repoblará vault items en milisegundos).
                Self::refresh_cache(storage);
                DaemonResponse::Ok
            }
            DaemonCommand::AddVault {
                name,
                path,
                set_active,
            } => {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    return DaemonResponse::Error("Nombre vacío".to_string());
                }
                let mut cfg = config_shared.lock().unwrap();
                if cfg.vaults.list.iter().any(|v| v.name == trimmed) {
                    return DaemonResponse::Error(format!("Ya existe una bóveda '{trimmed}'"));
                }
                cfg.vaults.list.push(VaultEntry {
                    name: trimmed.to_string(),
                    path: path.clone(),
                });
                let activate = *set_active;
                if activate {
                    cfg.vaults.active = trimmed.to_string();
                }
                cfg.save();
                if activate {
                    let new_path = paths::vault_dir_from_config(&cfg);
                    drop(cfg);
                    if let Err(e) = vault_ctrl.send(VaultControl::SwitchTo(new_path)) {
                        warn!("Vault supervisor unreachable: {e}");
                    }
                    if let Err(e) = storage.delete_vault_items() {
                        warn!("delete_vault_items failed: {e}");
                    }
                    Self::refresh_cache(storage);
                }
                DaemonResponse::Ok
            }
            DaemonCommand::RemoveVault { name } => {
                let mut cfg = config_shared.lock().unwrap();
                let was_active = cfg.vaults.active == *name;
                let before = cfg.vaults.list.len();
                cfg.vaults.list.retain(|v| v.name != *name);
                if cfg.vaults.list.len() == before {
                    return DaemonResponse::Error(format!("Bóveda '{name}' no existe"));
                }
                if cfg.vaults.list.is_empty() {
                    return DaemonResponse::Error(
                        "No puedes eliminar la última bóveda".to_string(),
                    );
                }
                if was_active {
                    cfg.vaults.active = cfg.vaults.list[0].name.clone();
                }
                cfg.save();
                if was_active {
                    let new_path = paths::vault_dir_from_config(&cfg);
                    drop(cfg);
                    if let Err(e) = vault_ctrl.send(VaultControl::SwitchTo(new_path)) {
                        warn!("Vault supervisor unreachable: {e}");
                    }
                    if let Err(e) = storage.delete_vault_items() {
                        warn!("delete_vault_items failed: {e}");
                    }
                    Self::refresh_cache(storage);
                }
                DaemonResponse::Ok
            }
            DaemonCommand::RenameVault { old_name, new_name } => {
                let trimmed = new_name.trim();
                if trimmed.is_empty() {
                    return DaemonResponse::Error("Nombre vacío".to_string());
                }
                let mut cfg = config_shared.lock().unwrap();
                if cfg
                    .vaults
                    .list
                    .iter()
                    .any(|v| v.name == trimmed && v.name != *old_name)
                {
                    return DaemonResponse::Error(format!("Ya existe '{trimmed}'"));
                }
                let mut found = false;
                for v in cfg.vaults.list.iter_mut() {
                    if v.name == *old_name {
                        v.name = trimmed.to_string();
                        found = true;
                        break;
                    }
                }
                if !found {
                    return DaemonResponse::Error(format!("Bóveda '{old_name}' no existe"));
                }
                if cfg.vaults.active == *old_name {
                    cfg.vaults.active = trimmed.to_string();
                }
                cfg.save();
                DaemonResponse::Ok
            }
            DaemonCommand::UpdateVaultPath { name, path } => {
                let mut cfg = config_shared.lock().unwrap();
                let mut was_active = false;
                let mut found = false;
                for v in cfg.vaults.list.iter_mut() {
                    if v.name == *name {
                        v.path = path.clone();
                        found = true;
                        was_active = cfg.vaults.active == *name;
                        break;
                    }
                }
                if !found {
                    return DaemonResponse::Error(format!("Bóveda '{name}' no existe"));
                }
                cfg.save();
                if was_active {
                    let new_path = paths::vault_dir_from_config(&cfg);
                    drop(cfg);
                    if let Err(e) = vault_ctrl.send(VaultControl::SwitchTo(new_path)) {
                        warn!("Vault supervisor unreachable: {e}");
                    }
                    if let Err(e) = storage.delete_vault_items() {
                        warn!("delete_vault_items failed: {e}");
                    }
                    Self::refresh_cache(storage);
                }
                DaemonResponse::Ok
            }
        }
    }

    /// Thread para recibir items del clipboard y guardarlos
    fn clipboard_receiver(config: AppConfig, rx: mpsc::Receiver<OmniItem>) {
        info!("Clipboard receiver thread started");
        while let Ok(item) = rx.recv() {
            // Si el popup pidió suprimir este contenido, saltar sin persistir.
            if suppress_take(&item.content) {
                info!("Suppressed clipboard item (matched popup edit-copy)");
                continue;
            }
            info!("New clipboard item: {}", item.title);
            if let Ok(mut storage) = Storage::new(&config) {
                if let Err(e) = storage.insert_unique(&item) {
                    warn!("Failed to insert item: {e}");
                }
                if let Err(e) = storage.enforce_limits() {
                    warn!("Failed to enforce limits: {e}");
                }
                Self::refresh_cache(&mut storage);
            }
        }
        info!("Clipboard receiver stopped");
    }

    /// Thread para recibir items del vault y guardarlos
    fn vault_receiver(config: AppConfig, rx: mpsc::Receiver<Vec<OmniItem>>) {
        info!("Vault receiver thread started");
        while let Ok(items) = rx.recv() {
            info!("Vault update: {} items", items.len());
            if let Ok(mut storage) = Storage::new(&config) {
                for item in &items {
                    if let Err(e) = storage.insert_unique(item) {
                        warn!("Failed to insert vault item: {e}");
                    }
                }
                if let Err(e) = storage.enforce_limits() {
                    warn!("Failed to enforce limits: {e}");
                }
                Self::refresh_cache(&mut storage);
            }
        }
        info!("Vault receiver stopped");
    }

    /// Reescribe el archivo de cache JSON con el estado actual del storage.
    /// Permite al popup arrancar sin hacer IPC.
    fn refresh_cache(storage: &mut Storage) {
        if let Ok(items) = storage.get_all() {
            if let Err(e) = cache::write_split(&items) {
                warn!("Failed to write items cache: {e}");
            }
        }
    }
}
