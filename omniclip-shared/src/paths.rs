use std::io;
use std::os::unix::fs::{DirBuilderExt, FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Directorio de datos de la app
fn data_dir() -> PathBuf {
    dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("omniclip")
}

/// Directorio de configuración de la app
fn config_dir() -> PathBuf {
    dirs::config_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("omniclip")
}

/// Path al archivo de config
pub fn config_path() -> PathBuf {
    config_dir().join("config.toml")
}

/// Path a la base de datos SQLite
pub fn db_path() -> PathBuf {
    data_dir().join("history.db")
}

/// Directorio para imágenes del clipboard
pub fn images_dir() -> PathBuf {
    let dir = data_dir().join("images");
    ensure_private_dir(&dir).ok();
    dir
}

/// Directorio del vault activo (resuelto desde `config.vaults`).
///
/// Caer al `vault.directory` legacy si no hay ninguna bóveda registrada
/// (caso patológico — `migrate_legacy_vault` debería evitarlo).
pub fn vault_dir() -> PathBuf {
    let config = crate::config::AppConfig::load();
    vault_dir_from_config(&config)
}

/// Igual que `vault_dir()` pero usando una config ya cargada — evita
/// re-leer y re-parsear el TOML cuando ya lo tienes en memoria.
pub fn vault_dir_from_config(config: &crate::config::AppConfig) -> PathBuf {
    let path = config
        .active_vault()
        .map(|v| v.path.clone())
        .unwrap_or_else(|| config.vault.directory.clone());
    let expanded = expand_home(path);
    std::fs::create_dir_all(&expanded).ok();
    expanded
}

/// Socket Unix para IPC entre daemon y popup
pub fn ipc_socket_path() -> PathBuf {
    let dir = data_dir();
    ensure_private_dir(&dir).ok();
    dir.join("omniclip.sock")
}

/// Cache JSON con los items más recientes. El daemon lo escribe
/// atómicamente en cada mutación; el popup lo lee al arrancar en lugar
/// de hacer un round-trip IPC.
pub fn items_cache_path() -> PathBuf {
    data_dir().join("items.cache.json")
}

/// Cache JSON exclusivo para items del vault activo (Markdown).
///
/// Se mantiene como un único archivo "vault.cache.json": al cambiar de
/// bóveda el daemon lo reescribe completo con los items de la nueva.
/// Mantenerlo único (no per-name) es deliberado — el popup arranca
/// leyendo SIEMPRE la bóveda activa y nada más; las inactivas no
/// existen en disco como cache.
pub fn vault_cache_path() -> PathBuf {
    data_dir().join("vault.cache.json")
}

/// Expande ~ al home del usuario
pub fn expand_home<P: AsRef<std::path::Path>>(path: P) -> PathBuf {
    let path = path.as_ref();
    if let Some(path_str) = path.to_str() {
        if path_str.starts_with("~/") {
            if let Some(home) = dirs::home_dir() {
                return home.join(&path_str[2..]);
            }
        }
    }
    path.to_path_buf()
}

/// Garantizar que existen los directorios necesarios.
///
/// Los del daemon se crean ya con `0700`. El directorio del vault **no** se
/// fuerza: son documentos del usuario y puede querer otro modo (por ejemplo,
/// para sincronizarlos). Solo se crea si falta.
pub fn ensure_dirs() {
    let _ = ensure_private_dir(&data_dir());
    let _ = ensure_private_dir(&data_dir().join("images"));
    let _ = std::fs::create_dir_all(vault_dir());
}

/// Crea el directorio con `0700` o corrige el modo si ya existía.
///
/// No sigue enlaces simbólicos: si el path es un symlink (por ejemplo un
/// directorio de datos apuntado a otro disco), no se tocan sus permisos, porque
/// `chmod` actuaría sobre el destino y podría modificar algo ajeno a OmniClip.
pub fn ensure_private_dir(dir: &Path) -> io::Result<()> {
    match std::fs::symlink_metadata(dir) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(true).mode(0o700);
            builder.create(dir)?;
        }
        Err(e) => return Err(e),
    }

    let meta = std::fs::symlink_metadata(dir)?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Ok(());
    }
    if meta.permissions().mode() & 0o777 != 0o700 {
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Pone `0600` a un archivo existente. Ignora lo que no sea un archivo regular.
pub fn ensure_private_file(path: &Path) -> io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Ok(());
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Pone `0600` a un socket Unix existente.
pub fn ensure_private_socket(path: &Path) -> io::Result<()> {
    let meta = match std::fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    if !meta.file_type().is_socket() {
        return Ok(());
    }
    if meta.permissions().mode() & 0o077 != 0 {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

/// Escribe un archivo con `0600` desde su creación.
///
/// Si el archivo ya existía con otro modo, se corrige después: `mode` solo se
/// aplica al crear.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write;

    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    f.write_all(bytes)?;
    drop(f);
    ensure_private_file(path)
}

/// Endurece todo lo que ya exista en disco. Idempotente; pensado para
/// ejecutarse al arrancar, antes de abrir la base de datos.
pub fn harden_permissions() {
    harden_permissions_at(&data_dir(), &config_dir());
}

/// Igual que [`harden_permissions`] pero sobre un par de directorios dado.
/// Separado para poder probarlo sin tocar el directorio real del usuario.
pub fn harden_permissions_at(data: &Path, config: &Path) {
    let _ = ensure_private_dir(data);
    let _ = ensure_private_dir(&data.join("images"));
    let _ = ensure_private_dir(config);

    let db = data.join("history.db");
    for sufijo in ["", "-wal", "-shm", "-journal"] {
        let mut ruta = db.clone().into_os_string();
        ruta.push(sufijo);
        let _ = ensure_private_file(Path::new(&ruta));
    }

    for ruta in [
        data.join("items.cache.json"),
        data.join("vault.cache.json"),
        config.join("config.toml"),
        config.join("tags.json"),
        data.join("omniclip.sock"),
    ] {
        let _ = ensure_private_file(&ruta);
    }

    let _ = ensure_private_socket(&data.join("omniclip.sock"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn temp(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("omniclip-test-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn modo(path: &Path) -> u32 {
        std::fs::symlink_metadata(path)
            .unwrap()
            .permissions()
            .mode()
            & 0o777
    }

    #[test]
    fn crea_directorio_privado() {
        let dir = temp("dir");
        ensure_private_dir(&dir).unwrap();
        assert_eq!(modo(&dir), 0o700);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrige_directorio_existente() {
        let dir = temp("dir-existente");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        ensure_private_dir(&dir).unwrap();
        assert_eq!(modo(&dir), 0o700);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrige_archivo_existente() {
        let dir = temp("file");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("history.db");
        std::fs::write(&f, b"x").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        ensure_private_file(&f).unwrap();
        assert_eq!(modo(&f), 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn write_private_crea_con_0600() {
        let dir = temp("write");
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("cache.json");
        write_private(&f, b"{}").unwrap();
        assert_eq!(modo(&f), 0o600);
        // Y corrige si ya existía con otro modo.
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&f, b"{}").unwrap();
        assert_eq!(modo(&f), 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_sigue_enlaces_simbolicos() {
        let dir = temp("symlink");
        std::fs::create_dir_all(&dir).unwrap();
        let fuera = dir.join("ajeno");
        std::fs::write(&fuera, b"no tocar").unwrap();
        std::fs::set_permissions(&fuera, std::fs::Permissions::from_mode(0o644)).unwrap();
        let enlace = dir.join("enlace");
        std::os::unix::fs::symlink(&fuera, &enlace).unwrap();

        ensure_private_file(&enlace).unwrap();
        assert_eq!(modo(&fuera), 0o644, "el destino de un symlink no se toca");

        let enlace_dir = dir.join("dir-enlace");
        std::os::unix::fs::symlink(&dir, &enlace_dir).unwrap();
        ensure_private_dir(&enlace_dir).unwrap();
        assert_eq!(
            modo(&dir),
            0o755,
            "un directorio enlazado no debe cambiar de modo"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn endurece_socket() {
        let dir = temp("socket");
        std::fs::create_dir_all(&dir).unwrap();
        let s = dir.join("omniclip.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&s).unwrap();
        ensure_private_socket(&s).unwrap();
        assert_eq!(modo(&s), 0o600);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn es_idempotente() {
        let dir = temp("idempotente");
        ensure_private_dir(&dir).unwrap();
        ensure_private_dir(&dir).unwrap();
        assert_eq!(modo(&dir), 0o700);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn endurece_una_instalacion_existente() {
        let base = temp("reinicio");
        let data = base.join("data");
        let config = base.join("config");
        std::fs::create_dir_all(data.join("images")).unwrap();
        std::fs::create_dir_all(&config).unwrap();
        for d in [&data, &config, &data.join("images")] {
            std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o755)).unwrap();
        }

        let db = data.join("history.db");
        std::fs::write(&db, b"x").unwrap();
        let wal = data.join("history.db-wal");
        std::fs::write(&wal, b"x").unwrap();
        let cache = data.join("items.cache.json");
        std::fs::write(&cache, b"{}").unwrap();
        let cfg = config.join("config.toml");
        std::fs::write(&cfg, b"x").unwrap();
        for f in [&db, &wal, &cache, &cfg] {
            std::fs::set_permissions(f, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        let sock = data.join("omniclip.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&sock).unwrap();
        std::fs::set_permissions(&sock, std::fs::Permissions::from_mode(0o755)).unwrap();

        harden_permissions_at(&data, &config);

        for d in [&data, &config, &data.join("images")] {
            assert_eq!(modo(d), 0o700, "directorio {:?}", d);
        }
        for f in [&db, &wal, &cache, &cfg] {
            assert_eq!(modo(f), 0o600, "archivo {:?}", f);
        }
        assert_eq!(modo(&sock), 0o600);

        // Segunda pasada: no falla ni cambia nada.
        harden_permissions_at(&data, &config);
        assert_eq!(modo(&data), 0o700);
        let _ = std::fs::remove_dir_all(&base);
    }
}
