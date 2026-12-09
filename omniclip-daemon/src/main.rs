mod clipboard;
mod clipboard_watcher;
mod server;
mod storage;
mod vault;

use omniclip_shared::{config::AppConfig, paths};
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

/// Igual que en el popup: 2 arenas de malloc y devolver al sistema lo libre por
/// encima de 128 KiB. Con una arena por hilo de tokio, la memoria de cada
/// búsqueda sobre textos grandes quedaba retenida (medido: ~800 MB en reposo).
/// Debe ir antes de crear el runtime, que es quien lanza los hilos.
fn limitar_arenas_malloc() {
    // SAFETY: mallopt solo ajusta parámetros del asignador; aún no hay otros
    // hilos.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * 1024);
    }
}

fn main() -> anyhow::Result<()> {
    limitar_arenas_malloc();
    // Runtime de un solo hilo: tokio solo espera Ctrl+C; todo el trabajo va en
    // hilos propios (IPC, captura, vault). El multi-hilo lanzaba un worker por
    // núcleo (28 aquí) que no hacían nada.
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async_main())
}

async fn async_main() -> anyhow::Result<()> {
    // Inicializar logging
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    info!("OmniClip daemon starting...");

    // Asegurar directorios y endurecer permisos de lo que ya exista, antes
    // de abrir la base de datos o crear el socket.
    paths::ensure_dirs();
    paths::harden_permissions();

    // Cargar config
    let config = AppConfig::load();
    info!("Config loaded from {:?}", paths::config_path());

    // Inicializar storage
    let storage = storage::Storage::new(&config)?;
    info!("Storage initialized: {:?}", paths::db_path());

    // Inicializar vault watcher (multi-vault: arranca apuntando al activo).
    let (vault_rx, vault_ctrl_tx) =
        vault::VaultManager::spawn(&config).map_err(|e| anyhow::anyhow!("{e}"))?;
    if let Some(active) = config.active_vault() {
        info!(
            "Vault watcher started on '{}' ({:?})",
            active.name, active.path
        );
    }

    // Inicializar clipboard monitor. Preferimos el watcher event-driven
    // (wlr-data-control); si el compositor no lo expone (GNOME, algunas
    // versiones de KDE) caemos al poller clásico sobre wl-paste.
    let (clipboard_rx, _watcher_handle) =
        match clipboard_watcher::spawn(config.clipboard.capture_images) {
            Ok((rx, handle)) => {
                info!("Clipboard watcher (wlr-data-control) started — event-driven, 0 polling");
                (rx, Some(handle))
            }
            Err(e) => {
                tracing::warn!("wlr-data-control no disponible ({e}); fallback a polling wl-paste");
                let clipboard_monitor = clipboard::ClipboardMonitor::new(&config);
                (
                    clipboard_monitor
                        .spawn_monitor()
                        .map_err(|e| anyhow::anyhow!("{e}"))?,
                    None,
                )
            }
        };

    // Iniciar servidor IPC (blocking)
    let ipc_server = server::IpcServer::new(storage, config.clone(), vault_ctrl_tx);

    // Run IPC server in a thread so we can keep the main thread alive
    std::thread::spawn(move || {
        if let Err(e) = ipc_server.start(clipboard_rx, vault_rx) {
            error!("IPC server error: {e}");
        }
    });

    // Esperar Ctrl+C para shutdown limpio
    tokio::signal::ctrl_c().await?;
    info!("SIGINT recibido, daemon saliendo…");
    let _ = std::fs::remove_file(paths::ipc_socket_path());
    Ok(())
}
