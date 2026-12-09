//! Cache JSON de items para arranque rápido del popup.
//!
//! El daemon escribe atómicamente (`write+rename`) tras cada mutación.
//! El popup lee este archivo al arrancar en lugar de hacer un round-trip
//! IPC, lo que acelera el arranque ~10ms.

use crate::models::{ItemSource, OmniItem};

pub fn write_split(items: &[OmniItem]) -> std::io::Result<()> {
    let mut clipboard_items = Vec::new();
    let mut vault_items = Vec::new();

    for item in items {
        if item.source == ItemSource::Vault {
            vault_items.push(item.clone());
        } else {
            clipboard_items.push(item.clone());
        }
    }

    let path_items = crate::paths::items_cache_path();
    if let Some(parent) = path_items.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let tmp_items = path_items.with_extension("json.tmp");
    let json_items = serde_json::to_vec(&clipboard_items).unwrap_or_default();
    crate::paths::write_private(&tmp_items, &json_items)?;
    std::fs::rename(&tmp_items, &path_items)?;

    let path_vault = crate::paths::vault_cache_path();
    if let Some(parent) = path_vault.parent() {
        std::fs::create_dir_all(parent).ok();
    }
    let tmp_vault = path_vault.with_extension("json.tmp");
    let json_vault = serde_json::to_vec(&vault_items).unwrap_or_default();
    crate::paths::write_private(&tmp_vault, &json_vault)?;
    std::fs::rename(&tmp_vault, &path_vault)?;

    Ok(())
}

pub fn read_clipboard() -> Option<Vec<OmniItem>> {
    let path = crate::paths::items_cache_path();
    let content = std::fs::read(&path).ok()?;
    serde_json::from_slice(&content).ok()
}

pub fn read_vault() -> Option<Vec<OmniItem>> {
    let path = crate::paths::vault_cache_path();
    let content = std::fs::read(&path).ok()?;
    serde_json::from_slice(&content).ok()
}

/// Busca un item por ID en un archivo JSON-array, devolviendo su `content`.
///
/// Streaming real sobre los elementos del array:
/// - Items 1..k (k = posición del match): deserialización completa de
///   `OmniItem` (aloca `content` y se descarta si no es el target).
/// - Items k+1..N: drenados con `IgnoredAny` — solo escaneo de estructura
///   JSON, **sin alocar** los `content` siguientes.
///
/// El drenaje es necesario porque `serde_json::Deserializer::deserialize_seq`
/// exige consumir el `]` de cierre tras `visit_seq`; salir antes produce
/// `ErrorCode::TrailingCharacters` y descarta el valor capturado.
fn load_item_from_file(target_id: uuid::Uuid, path: &std::path::Path) -> Option<String> {
    use serde::de::{IgnoredAny, SeqAccess, Visitor};
    use std::io::BufReader;

    let file = std::fs::File::open(path).ok()?;
    let reader = BufReader::with_capacity(8192, file);

    struct ItemVisitor {
        target_id: uuid::Uuid,
    }
    impl<'de> Visitor<'de> for ItemVisitor {
        type Value = Option<String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("a JSON array of OmniItem")
        }
        fn visit_seq<A>(self, mut seq: A) -> Result<Self::Value, A::Error>
        where
            A: SeqAccess<'de>,
        {
            let mut found: Option<String> = None;
            loop {
                if found.is_some() {
                    // Drenar resto del array sin alocar contents.
                    if seq.next_element::<IgnoredAny>()?.is_none() {
                        break;
                    }
                } else {
                    match seq.next_element::<crate::models::OmniItem>()? {
                        Some(item) => {
                            if item.id == self.target_id {
                                found = Some(item.content);
                            }
                        }
                        None => break,
                    }
                }
            }
            Ok(found)
        }
    }

    let mut de = serde_json::Deserializer::from_reader(reader);
    serde::de::Deserializer::deserialize_seq(&mut de, ItemVisitor { target_id })
        .ok()
        .flatten()
}

/// Carga el `content` de un solo item buscando por ID, usando streaming del
/// JSON array. Prueba primero el cache del clipboard; si no encuentra, cae
/// al cache del vault.
pub fn load_item_content(target_id: uuid::Uuid) -> Option<String> {
    let path = crate::paths::items_cache_path();
    if let Some(content) = load_item_from_file(target_id, &path) {
        return Some(content);
    }
    let vault_path = crate::paths::vault_cache_path();
    load_item_from_file(target_id, &vault_path)
}
