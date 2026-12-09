use notify::{
    Event, RecommendedWatcher, RecursiveMode, Watcher,
    event::{EventKind, ModifyKind},
};
use omniclip_shared::{
    config::AppConfig,
    models::{ContentType, OmniItem},
    paths,
};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use tracing::{info, warn};

/// Mensajes de control para el thread supervisor del watcher.
pub enum VaultControl {
    /// Cambia el directorio observado. Termina el watcher viejo y arranca
    /// uno nuevo apuntando al nuevo path. Lanza un rescan inicial sobre
    /// el nuevo path antes de empezar a escuchar eventos para que el
    /// SQLite se repueble cuanto antes.
    SwitchTo(PathBuf),
    /// Re-escanea el path actual sin reemplazar el watcher (usado por
    /// RescanVault IPC).
    Rescan,
}

/// Manager del watcher del vault.
///
/// A diferencia del diseño previo (un solo watcher de por vida), aquí el
/// watcher real corre en un thread "supervisor" que escucha:
///   - eventos de fs en el path activo (a través de un canal interno),
///   - mensajes de control desde fuera (cambio de path, rescan).
/// Cuando llega un `SwitchTo`, dropea el `notify::Watcher` viejo (lo que
/// libera los inotify watches del path anterior — coste cero al estar
/// inactivo) y crea uno nuevo. Mantenerlo en un thread dedicado evita
/// que los temporizadores de debounce o los buffers internos del watcher
/// previo interfieran con el nuevo.
pub struct VaultManager;

impl VaultManager {
    /// Spawnea el supervisor y devuelve:
    ///   - el receiver de items que el server escucha (igual que antes),
    ///   - el sender de control para cambiar de bóveda en caliente.
    pub fn spawn(
        config: &AppConfig,
    ) -> Result<(mpsc::Receiver<Vec<OmniItem>>, mpsc::Sender<VaultControl>), String> {
        let (items_tx, items_rx) = mpsc::channel::<Vec<OmniItem>>();
        let (ctrl_tx, ctrl_rx) = mpsc::channel::<VaultControl>();

        let extensions = config.vault.extensions.clone();
        let initial_path = paths::vault_dir_from_config(config);

        // Escaneo inicial sincrónico — bootstrap rápido del SQLite + cache.
        let initial_items = scan_directory(&initial_path, &extensions);
        info!(
            "Initial vault scan ({}): {} blocks",
            initial_path.display(),
            initial_items.len()
        );
        let _ = items_tx.send(initial_items);

        std::thread::spawn(move || {
            supervisor_loop(initial_path, extensions, items_tx, ctrl_rx);
        });

        Ok((items_rx, ctrl_tx))
    }

    /// Re-escaneo sincrónico a demanda (usado por RescanVault IPC, mantiene
    /// la firma anterior para no romper callsites).
    pub fn scan_now(config: &AppConfig) -> Vec<OmniItem> {
        let vault_dir = paths::vault_dir_from_config(config);
        scan_directory(&vault_dir, &config.vault.extensions)
    }
}

/// Alias para preservar el nombre histórico desde el resto del crate.
pub type VaultWatcher = VaultManager;

/// Loop principal del supervisor.
///
/// Mantiene un único `RecommendedWatcher` activo apuntando a `current_path`.
/// Multiplexa eventos de fs (vía `events_rx`) con mensajes de control.
/// Sobre `SwitchTo`: rotamos `current_path`, dropeamos el watcher viejo
/// (libera inotify), creamos uno nuevo, hacemos rescan inmediato.
fn supervisor_loop(
    mut current_path: PathBuf,
    extensions: Vec<String>,
    items_tx: mpsc::Sender<Vec<OmniItem>>,
    ctrl_rx: mpsc::Receiver<VaultControl>,
) {
    // Debounce compartido entre rotaciones. Reseteado al cambiar de path.
    let last_scan = Arc::new(Mutex::new(Instant::now() - Duration::from_secs(60)));

    let (mut _watcher, mut events_rx) =
        match build_watcher(&current_path, &extensions, last_scan.clone()) {
            Some(t) => t,
            None => {
                warn!("Vault watcher init failed; supervisor exiting");
                return;
            }
        };

    loop {
        // Espera no bloqueante: chequea control primero (rápido), luego
        // duerme cortito esperando eventos de fs. Esto mantiene la
        // latencia del switch < 50ms sin gastar CPU.
        match ctrl_rx.try_recv() {
            Ok(VaultControl::SwitchTo(new_path)) => {
                info!(
                    "Vault switch: {} → {}",
                    current_path.display(),
                    new_path.display()
                );
                current_path = new_path;
                // Dropear el watcher viejo libera los inotify del path saliente.
                _watcher = match build_watcher(&current_path, &extensions, last_scan.clone()) {
                    Some((w, rx)) => {
                        events_rx = rx;
                        w
                    }
                    None => {
                        warn!("Failed to re-arm watcher on switch; supervisor exiting");
                        return;
                    }
                };
                // Rescan inmediato sobre el nuevo path — repuebla SQLite/cache.
                let items = scan_directory(&current_path, &extensions);
                info!("Post-switch rescan: {} blocks", items.len());
                if items_tx.send(items).is_err() {
                    return;
                }
                continue;
            }
            Ok(VaultControl::Rescan) => {
                let items = scan_directory(&current_path, &extensions);
                if items_tx.send(items).is_err() {
                    return;
                }
                continue;
            }
            Err(mpsc::TryRecvError::Empty) => {}
            Err(mpsc::TryRecvError::Disconnected) => return,
        }

        // Drena eventos del watcher (con timeout corto para volver a
        // chequear control). Si recv_timeout no encuentra nada, sigue
        // iterando.
        match events_rx.recv_timeout(Duration::from_millis(150)) {
            Ok(items) => {
                if items_tx.send(items).is_err() {
                    return;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // El watcher murió; intenta re-armar
                warn!("Watcher channel closed, attempting rebuild");
                match build_watcher(&current_path, &extensions, last_scan.clone()) {
                    Some((w, rx)) => {
                        _watcher = w;
                        events_rx = rx;
                    }
                    None => return,
                }
            }
        }
    }
}

/// Construye un `RecommendedWatcher` apuntando a `path` y devuelve
/// también el receiver donde escupe escaneos completos (debounced).
///
/// Estrategia minimalista: el watcher dispara un rescan completo del
/// directorio cuando hay un cambio "relevante" (Create/Remove/Rename/
/// Modify::Data). Esto es lo mismo que hacía la versión anterior — los
/// vaults realistas tienen pocos cientos de notas y el rescan tarda
/// <5 ms; debouncear a 500 ms protege contra ráfagas.
fn build_watcher(
    path: &Path,
    extensions: &[String],
    last_scan: Arc<Mutex<Instant>>,
) -> Option<(RecommendedWatcher, mpsc::Receiver<Vec<OmniItem>>)> {
    let (tx, rx) = mpsc::channel::<Vec<OmniItem>>();
    let path_buf = path.to_path_buf();
    let extensions = extensions.to_vec();
    let last_scan_cb = last_scan.clone();
    let path_for_cb = path_buf.clone();
    let ext_for_cb = extensions.clone();

    let mut watcher = match RecommendedWatcher::new(
        move |res: Result<Event, notify::Error>| {
            let Ok(event) = res else { return };

            let relevant = matches!(
                event.kind,
                EventKind::Create(_)
                    | EventKind::Remove(_)
                    | EventKind::Modify(ModifyKind::Data(_))
                    | EventKind::Modify(ModifyKind::Name(_))
            );
            if !relevant {
                return;
            }

            let should_respond = event.paths.iter().any(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .map(|ext| ext == "md")
                    .unwrap_or(false)
            });
            if !should_respond {
                return;
            }

            {
                let mut last = last_scan_cb.lock().unwrap();
                if last.elapsed() < Duration::from_millis(500) {
                    return;
                }
                *last = Instant::now();
            }

            let items = scan_directory(&path_for_cb, &ext_for_cb);
            let _ = tx.send(items);
        },
        Default::default(),
    ) {
        Ok(w) => w,
        Err(e) => {
            warn!("Failed to create file watcher: {e}");
            return None;
        }
    };

    if let Err(e) = watcher.watch(&path_buf, RecursiveMode::Recursive) {
        warn!("Failed to watch {}: {e}", path_buf.display());
        // No retornamos None — un path que aún no existe es válido y se
        // creará a demanda. El supervisor seguirá recibiendo control msgs.
    }

    Some((watcher, rx))
}

/// Escaneo recursivo del directorio.
pub fn scan_directory(dir: &Path, extensions: &[String]) -> Vec<OmniItem> {
    let mut items = Vec::new();

    if !dir.exists() {
        return items;
    }

    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_file() {
            if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                if extensions.iter().any(|e| e.trim_start_matches('.') == ext) {
                    items.extend(parse_markdown_file(&path));
                }
            }
        } else if path.is_dir() {
            items.extend(scan_directory(&path, extensions));
        }
    }

    items
}

/// Parsear archivo Markdown y extraer bloques por headings.
fn parse_markdown_file(path: &Path) -> Vec<OmniItem> {
    let mut items = Vec::new();

    let content = match std::fs::read_to_string(path) {
        Ok(c) => c,
        Err(e) => {
            warn!("Failed to read {}: {e}", path.display());
            return items;
        }
    };

    let file_path = path.to_string_lossy().to_string();
    let lines: Vec<&str> = content.lines().collect();

    let mut current_heading: Option<String> = None;
    let mut current_content = String::new();

    for line in &lines {
        if line.starts_with("## ") || line.starts_with("# ") {
            if let Some(heading) = current_heading.take() {
                if !current_content.trim().is_empty() {
                    items.push(OmniItem::new_vault_block(
                        file_path.clone(),
                        heading,
                        current_content.trim().to_string(),
                        ContentType::PlainText,
                    ));
                }
            }
            current_heading = Some(line.trim_start_matches('#').trim().to_string());
            current_content.clear();
        } else {
            current_content.push_str(line);
            current_content.push('\n');
        }
    }

    if let Some(heading) = current_heading {
        if !current_content.trim().is_empty() {
            items.push(OmniItem::new_vault_block(
                file_path.clone(),
                heading,
                current_content.trim().to_string(),
                ContentType::PlainText,
            ));
        }
    }

    if items.is_empty() && !content.trim().is_empty() {
        let filename = path
            .file_stem()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_else(|| "Untitled".to_string());
        items.push(OmniItem::new_vault_block(
            file_path.clone(),
            filename,
            content.trim().to_string(),
            ContentType::PlainText,
        ));
    }

    items
}

// Compat: el resto del crate llama `VaultManager::scan_now(&config)` que
// ahora resuelve el path desde `config.active_vault()` automáticamente.
// La función libre se exporta también por si alguna call site la usaba
// directamente.
#[allow(dead_code)]
pub fn scan_dir_with_exts(dir: &PathBuf, extensions: &[String]) -> Vec<OmniItem> {
    scan_directory(dir, extensions)
}
