//! Garantía de única instancia del popup vía Unix Domain Socket.
//!
//! Flujo:
//! - Al arrancar, el popup intenta `bind` de su propio socket
//!   (`~/.local/share/omniclip/popup.sock`).
//! - Si el bind tiene éxito → se convierte en la instancia "maestra";
//!   `main.rs` spawnea un thread que lee `SHOW\n` de futuras conexiones
//!   y los convierte en `AppEvent::Show`.
//! - Si el bind falla por `AddrInUse`, prueba conectar al socket existente.
//!   Si responde → le manda el saludo (`SHOW\n`, o `OPEN <ruta>\n` con
//!   `--open`) a la instancia viva y el proceso actual sale limpio.
//!
//! Protocolo: una línea por conexión. `SHOW`, `RELOAD` u `OPEN <ruta>`, donde
//! la ruta es absoluta y va en bytes crudos (puede no ser UTF-8).
//! - Si conectar falla (socket huérfano de un popup que crasheó) → borra el
//!   archivo y reintenta el bind.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Tope de una línea de comando. Una ruta de Linux cabe en 4096 bytes.
const MAX_LINEA: usize = 4096 + 16;

pub fn popup_socket_path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".local/share/omniclip/popup.sock")
}

pub enum Instance {
    /// Esta es la instancia maestra. El `UnixListener` debe pasarse al
    /// thread que escucha los comandos.
    Master(UnixListener),
    /// Ya existía otra instancia; se le envió el saludo y este proceso
    /// debe salir.
    AlreadyRunning,
}

/// Comando que llega por el socket de instancia única.
#[derive(Debug, PartialEq, Eq)]
pub enum Comando {
    Show,
    Reload,
    /// Abrir un `.md` en la ventana del lector. Ruta absoluta.
    Open(PathBuf),
}

/// Línea `OPEN <ruta>\n` para una ruta absoluta. `None` si la ruta trae un
/// salto de línea (rompería el protocolo de una línea).
pub fn linea_open(ruta: &Path) -> Option<Vec<u8>> {
    let bytes = ruta.as_os_str().as_bytes();
    if bytes.contains(&b'\n') {
        return None;
    }
    let mut v = Vec::with_capacity(bytes.len() + 6);
    v.extend_from_slice(b"OPEN ");
    v.extend_from_slice(bytes);
    v.push(b'\n');
    Some(v)
}

/// Interpreta una línea recibida (con o sin `\n` final). Lo desconocido, o un
/// `OPEN` con ruta relativa, se ignora.
pub fn parse_comando(linea: &[u8]) -> Option<Comando> {
    let linea = linea.strip_suffix(b"\n").unwrap_or(linea);
    if let Some(ruta) = linea.strip_prefix(b"OPEN ") {
        let ruta = PathBuf::from(OsStr::from_bytes(ruta));
        return ruta.is_absolute().then_some(Comando::Open(ruta));
    }
    // Prefijo y no igualdad: así se aceptaba antes (`buf.starts_with`).
    if linea.starts_with(b"RELOAD") {
        Some(Comando::Reload)
    } else if linea.starts_with(b"SHOW") {
        Some(Comando::Show)
    } else {
        None
    }
}

/// Lee una línea de una conexión entrante: hasta `\n`, EOF o `MAX_LINEA`.
/// Con timeout, para que un cliente colgado no bloquee al hilo que escucha.
pub fn leer_linea(stream: &mut UnixStream) -> Vec<u8> {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let mut buf = Vec::new();
    let mut trozo = [0u8; 512];
    while buf.len() < MAX_LINEA && !buf.contains(&b'\n') {
        match stream.read(&mut trozo) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&trozo[..n]),
        }
    }
    buf
}

/// `saludo` es lo que se le manda a la instancia viva si ya hay una
/// (`SHOW\n` al lanzar normal, `OPEN <ruta>\n` con `--open`).
pub fn acquire(saludo: &[u8]) -> Instance {
    let path = popup_socket_path();
    if let Some(parent) = path.parent() {
        let _ = omniclip_shared::paths::ensure_private_dir(parent);
    }
    match UnixListener::bind(&path) {
        Ok(listener) => {
            // Solo el dueño puede hablar con la instancia viva.
            if omniclip_shared::paths::ensure_private_socket(&path).is_err() {
                let _ = std::fs::remove_file(&path);
                return Instance::AlreadyRunning;
            }
            Instance::Master(listener)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            if let Ok(mut stream) = UnixStream::connect(&path) {
                let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
                let _ = stream.write_all(saludo);
                let _ = stream.flush();
                return Instance::AlreadyRunning;
            }
            let _ = std::fs::remove_file(&path);
            match UnixListener::bind(&path) {
                Ok(listener) => {
                    if omniclip_shared::paths::ensure_private_socket(&path).is_err() {
                        let _ = std::fs::remove_file(&path);
                        return Instance::AlreadyRunning;
                    }
                    Instance::Master(listener)
                }
                Err(_) => Instance::AlreadyRunning,
            }
        }
        Err(_) => Instance::AlreadyRunning,
    }
}

pub fn cleanup_socket() {
    let _ = std::fs::remove_file(popup_socket_path());
}

/// Envía un comando corto a la instancia viva del popup y sale. Devuelve
/// `true` si se entregó; `false` si no había instancia escuchando.
/// Usado por `--reload-surface` ("botón de pánico" para regenerar las
/// wgpu surfaces tras un hotplug conflictivo).
pub fn send_command(cmd: &[u8]) -> bool {
    let path = popup_socket_path();
    match UnixStream::connect(&path) {
        Ok(mut stream) => {
            let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
            let _ = stream.write_all(cmd);
            let _ = stream.flush();
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_ida_y_vuelta() {
        let ruta = Path::new("/home/x/notas/año 2026.md");
        let linea = linea_open(ruta).unwrap();
        assert_eq!(
            parse_comando(&linea),
            Some(Comando::Open(ruta.to_path_buf()))
        );
    }

    #[test]
    fn open_rechaza_rutas_con_salto_de_linea_o_relativas() {
        assert_eq!(linea_open(Path::new("/tmp/a\nb.md")), None);
        assert_eq!(parse_comando(b"OPEN notas/a.md\n"), None);
    }

    #[test]
    fn show_y_reload_como_antes() {
        assert_eq!(parse_comando(b"SHOW\n"), Some(Comando::Show));
        assert_eq!(parse_comando(b"RELOAD\n"), Some(Comando::Reload));
        assert_eq!(parse_comando(b"OTRA\n"), None);
    }
}
