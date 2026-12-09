use omniclip_shared::cache;
use omniclip_shared::paths;

fn probe(label: &str, path: std::path::PathBuf) {
    eprintln!("\n=== {label}: {} ===", path.display());
    let raw = match std::fs::read_to_string(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("  no se pudo leer: {e}");
            return;
        }
    };
    let arr: serde_json::Value = serde_json::from_str(&raw).expect("parse array");
    let arr = arr.as_array().expect("expected array");
    eprintln!("  total items en disco = {}", arr.len());
    if arr.is_empty() {
        return;
    }
    let indices = [0usize, arr.len() / 2, arr.len() - 1];
    for &i in &indices {
        let id_str = arr[i]["id"].as_str().expect("id field");
        let id: uuid::Uuid = id_str.parse().expect("parse uuid");
        let t = std::time::Instant::now();
        match cache::load_item_content(id) {
            Some(c) => eprintln!(
                "  idx={i:3} id={id} OK len={:5} ({:?})",
                c.len(),
                t.elapsed()
            ),
            None => eprintln!("  idx={i:3} id={id} FAIL"),
        }
    }
    // ID inexistente
    let fake = uuid::Uuid::new_v4();
    let t = std::time::Instant::now();
    match cache::load_item_content(fake) {
        Some(_) => eprintln!("  inexistente {fake} INESPERADO match"),
        None => eprintln!("  inexistente {fake} → None OK ({:?})", t.elapsed()),
    }
}

fn main() {
    probe("clipboard", paths::items_cache_path());
    probe("vault", paths::vault_cache_path());
}
