//! Índice de backlinks entre notas del vault.
//!
//! Parseo de patrones `[[nota]]` y `[[folder/nota]]` en los `.md` y expone
//! las menciones entrantes para la nota activa.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

#[derive(Debug, Clone)]
pub struct BacklinkSource {
    /// Ruta absoluta del archivo fuente que contiene el `[[target]]`.
    pub source: PathBuf,
    /// Nombre a mostrar (relativo al root del vault, sin .md).
    pub display: String,
    /// Línea en la que aparece la mención (1-indexed).
    pub line_number: usize,
    /// Texto de la línea, recortado a ~140 chars.
    pub snippet: String,
}

pub struct BacklinkIndex {
    /// Clave: stem normalizado del target (lowercase, sin extensión, sin
    /// carpetas). Ej. `mi-nota` tras parsear `[[Mi-nota]]` o `[[sub/Mi-nota]]`.
    map: HashMap<String, Vec<BacklinkSource>>,
    /// Última reconstrucción; usamos un TTL pequeño para no reescanar en
    /// cada frame.
    last_build: Option<Instant>,
    /// Marca de última mtime conocida del dir raíz (best-effort invalidation).
    last_root_mtime: Option<SystemTime>,
}

impl BacklinkIndex {
    pub fn new() -> Self {
        Self {
            map: HashMap::new(),
            last_build: None,
            last_root_mtime: None,
        }
    }

    /// Reconstruye el índice si:
    /// - No está construido todavía.
    /// - Han pasado más de `max_age` desde la última reconstrucción.
    /// - El mtime del directorio raíz cambió.
    pub fn ensure_fresh(&mut self, root: &Path, max_age_secs: u64) {
        let root_mtime = std::fs::metadata(root).and_then(|m| m.modified()).ok();
        let expired = self
            .last_build
            .map(|t| t.elapsed().as_secs() >= max_age_secs)
            .unwrap_or(true);
        let changed = root_mtime != self.last_root_mtime;
        if expired || changed {
            self.rebuild(root);
            self.last_root_mtime = root_mtime;
            self.last_build = Some(Instant::now());
        }
    }

    pub fn rebuild(&mut self, root: &Path) {
        self.map.clear();
        walk_and_index(root, root, &mut self.map);
    }

    /// Devuelve las menciones a la nota en `path`. La comparación es por
    /// stem (nombre sin `.md`, case-insensitive), que es como escribes
    /// `[[nota]]` en la práctica.
    pub fn for_path(&self, path: &Path) -> Vec<BacklinkSource> {
        let Some(stem) = path
            .file_stem()
            .and_then(|s| s.to_str())
            .map(|s| s.to_lowercase())
        else {
            return Vec::new();
        };
        // Filtramos auto-referencias (una nota que linkea a sí misma).
        self.map
            .get(&stem)
            .map(|v| {
                v.iter()
                    .filter(|src| src.source.as_path() != path)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }
}

fn walk_and_index(root: &Path, dir: &Path, out: &mut HashMap<String, Vec<BacklinkSource>>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        if path.is_dir() {
            walk_and_index(root, &path, out);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        let Ok(content) = std::fs::read_to_string(&path) else {
            continue;
        };
        let display = path
            .strip_prefix(root)
            .unwrap_or(&path)
            .with_extension("")
            .to_string_lossy()
            .into_owned();
        for (idx, line) in content.lines().enumerate() {
            for target in extract_wikilinks(line) {
                let key = target.rsplit('/').next().unwrap_or(&target).to_lowercase();
                let snippet: String = line.trim().chars().take(140).collect();
                out.entry(key).or_default().push(BacklinkSource {
                    source: path.clone(),
                    display: display.clone(),
                    line_number: idx + 1,
                    snippet,
                });
            }
        }
    }
}

/// Extrae los targets de todos los `[[...]]` de una línea. Soporta display
/// alternativo `[[target|alias]]` — devolvemos sólo el target.
fn extract_wikilinks(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'[' && bytes[i + 1] == b'[' {
            let start = i + 2;
            let mut j = start;
            while j + 1 < bytes.len() {
                if bytes[j] == b']' && bytes[j + 1] == b']' {
                    break;
                }
                // Cortamos en newline raros por si aparecen
                if bytes[j] == b'\n' {
                    break;
                }
                j += 1;
            }
            if j + 1 < bytes.len() && bytes[j] == b']' && bytes[j + 1] == b']' && j > start {
                let inner = &line[start..j];
                // Soporte alias: `target|display`
                let target = inner.split('|').next().unwrap_or(inner).trim();
                if !target.is_empty() {
                    out.push(target.to_string());
                }
                i = j + 2;
                continue;
            }
        }
        i += 1;
    }
    out
}
