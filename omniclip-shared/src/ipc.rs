use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// Protocolo IPC entre daemon y popup
/// Comunicación vía Unix Domain Socket (JSON serializado)
use crate::models::{DaemonCommand, DaemonResponse};

/// Envuelve un comando con ID de request para matching
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcRequest {
    pub id: String,
    pub command: DaemonCommand,
}

/// Respuesta envuelta con ID de request
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcResponse {
    pub request_id: String,
    pub response: DaemonResponse,
}

/// Helper para enviar un comando y recibir respuesta
pub fn send_command(
    socket_path: &PathBuf,
    command: DaemonCommand,
) -> Result<DaemonResponse, String> {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    let request_id = uuid::Uuid::new_v4().to_string();
    let request = IpcRequest {
        id: request_id.clone(),
        command,
    };

    let payload = serde_json::to_string(&request).map_err(|e| e.to_string())?;

    let mut stream =
        UnixStream::connect(socket_path).map_err(|e| format!("No daemon running: {e}"))?;

    stream.set_read_timeout(Some(Duration::from_secs(5))).ok();
    stream.set_write_timeout(Some(Duration::from_secs(5))).ok();

    // Enviar tamaño del mensaje (4 bytes, big-endian) + payload
    let len = payload.len() as u32;
    stream
        .write_all(&len.to_be_bytes())
        .map_err(|e| e.to_string())?;
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;

    // Leer respuesta
    let mut len_buf = [0u8; 4];
    stream
        .read_exact(&mut len_buf)
        .map_err(|e| format!("Failed to read response: {e}"))?;
    let response_len = u32::from_be_bytes(len_buf) as usize;

    let mut response_buf = vec![0u8; response_len];
    stream
        .read_exact(&mut response_buf)
        .map_err(|e| format!("Failed to read response body: {e}"))?;

    let response: IpcResponse = serde_json::from_slice(&response_buf).map_err(|e| e.to_string())?;

    Ok(response.response)
}

/// Leer un mensaje del stream
pub fn read_message<R: std::io::Read>(reader: &mut R) -> Result<Vec<u8>, String> {
    let mut len_buf = [0u8; 4];
    reader
        .read_exact(&mut len_buf)
        .map_err(|e| format!("Failed to read length: {e}"))?;
    let len = u32::from_be_bytes(len_buf) as usize;

    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .map_err(|e| format!("Failed to read body: {e}"))?;

    Ok(buf)
}

/// Escribir un mensaje al stream
pub fn write_message<W: std::io::Write>(writer: &mut W, data: &[u8]) -> Result<(), String> {
    let len = data.len() as u32;
    writer
        .write_all(&len.to_be_bytes())
        .map_err(|e| e.to_string())?;
    writer.write_all(data).map_err(|e| e.to_string())?;
    writer.flush().map_err(|e| e.to_string())?;
    Ok(())
}

/// Serializar una respuesta JSON
pub fn serialize_response(response: &IpcResponse) -> Result<Vec<u8>, String> {
    serde_json::to_vec(response).map_err(|e| e.to_string())
}
