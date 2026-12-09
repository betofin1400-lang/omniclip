//! Clasificadores heurísticos para las "Smart Views" del activity bar.
//!
//! Son filtros puramente derivados del contenido del clip — nada se escribe
//! en base de datos, así que alternar categorías es gratis y el usuario
//! puede apagarlas todas para volver a la vista completa.

use omniclip_shared::models::ContentType;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SmartFilter {
    None,
    Commands,
    Json,
    Jwt,
    Sql,
}

impl SmartFilter {
    pub fn matches(self, content: &str) -> bool {
        match self {
            SmartFilter::None => true,
            SmartFilter::Commands => is_command(content),
            SmartFilter::Json => is_json(content),
            SmartFilter::Jwt => is_jwt(content),
            SmartFilter::Sql => is_sql(content),
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SmartFilter::None => "",
            SmartFilter::Commands => "commands",
            SmartFilter::Json => "json",
            SmartFilter::Jwt => "jwt",
            SmartFilter::Sql => "sql",
        }
    }
}

fn is_command(s: &str) -> bool {
    if s.is_empty() || s.len() > 4096 {
        return false;
    }
    let line = s.lines().next().unwrap_or("").trim();
    if line.is_empty() {
        return false;
    }
    // Prefijos típicos en la primera línea.
    const PREFIXES: &[&str] = &[
        "$ ",
        "# ",
        "sudo ",
        "doas ",
        "rpm-ostree ",
        "dnf ",
        "apt ",
        "pacman ",
        "flatpak ",
        "brew ",
        "docker ",
        "podman ",
        "kubectl ",
        "systemctl ",
        "journalctl ",
        "git ",
        "cargo ",
        "npm ",
        "pnpm ",
        "bun ",
        "yarn ",
        "pip ",
        "pipx ",
        "python ",
        "node ",
        "curl ",
        "wget ",
        "ssh ",
        "scp ",
        "rsync ",
        "tar ",
        "unzip ",
        "make ",
        "cmake ",
        "ls ",
        "cd ",
        "cat ",
        "grep ",
        "sed ",
        "awk ",
        "find ",
        "echo ",
        "export ",
        "source ",
        "chmod ",
        "chown ",
        "pkill ",
        "kill ",
        "ps ",
        "top ",
        "htop ",
        "nix ",
        "nix-env ",
        "ollama ",
        "niri ",
        "swaymsg ",
        "hyprctl ",
    ];
    for p in PREFIXES {
        if line.starts_with(p) {
            return true;
        }
    }
    // Patrones ./foo o ~/foo
    if line.starts_with("./") || line.starts_with("~/") {
        return true;
    }
    false
}

fn is_json(s: &str) -> bool {
    let t = s.trim();
    if t.len() < 2 {
        return false;
    }
    let first = t.as_bytes()[0];
    let last = t.as_bytes()[t.len() - 1];
    if !((first == b'{' && last == b'}') || (first == b'[' && last == b']')) {
        return false;
    }
    // Validar sólo si es razonable; serde_json evita falsos positivos.
    // 200KB es un techo defensivo — JSONs gigantes no son realistas como
    // clip editable.
    if t.len() > 200_000 {
        return false;
    }
    serde_json::from_str::<serde_json::Value>(t).is_ok()
}

/// JWT: tres segmentos separados por punto, cada uno base64url, header
/// empieza típicamente por `eyJ`.
pub fn is_jwt(s: &str) -> bool {
    let t = s.trim();
    if !t.starts_with("eyJ") {
        return false;
    }
    let parts: Vec<&str> = t.split('.').collect();
    if parts.len() != 3 {
        return false;
    }
    parts
        .iter()
        .all(|p| !p.is_empty() && p.chars().all(is_b64_char))
}

fn is_b64_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '='
}

fn is_sql(s: &str) -> bool {
    let up = s.trim_start().to_ascii_uppercase();
    if up.len() > 200_000 {
        return false;
    }
    const KEYWORDS: &[&str] = &[
        "SELECT ",
        "INSERT INTO ",
        "UPDATE ",
        "DELETE FROM ",
        "CREATE TABLE ",
        "CREATE INDEX ",
        "ALTER TABLE ",
        "DROP TABLE ",
        "WITH ",
        "MERGE ",
        "TRUNCATE ",
    ];
    for k in KEYWORDS {
        if up.starts_with(k) {
            return true;
        }
    }
    // También matchea en cualquier posición para snippets tipo
    // "... FROM users WHERE ...".
    up.contains(" FROM ") && (up.contains("SELECT ") || up.contains("DELETE "))
}

/// Decodifica el payload (segundo segmento) de un JWT a JSON legible.
/// No valida firma — es puramente cosmético para ver claims.
pub fn decode_jwt_payload(s: &str) -> Option<String> {
    let parts: Vec<&str> = s.trim().split('.').collect();
    if parts.len() != 3 {
        return None;
    }
    let payload = parts[1];
    // base64url con padding restaurado.
    let mut padded = payload.replace('-', "+").replace('_', "/");
    while padded.len() % 4 != 0 {
        padded.push('=');
    }
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(padded.as_bytes())
        .ok()?;
    let txt = String::from_utf8(bytes).ok()?;
    let val: serde_json::Value = serde_json::from_str(&txt).ok()?;
    serde_json::to_string_pretty(&val).ok()
}

/// Clasificación por defecto para mostrar un icono diferente en cada fila
/// de la lista. Devuelve `None` si no cae en ninguna categoría especial.
/// Toma `content_type` y `content` por separado para no depender de `OmniItem`.
pub fn auto_category(content_type: &ContentType, content: &str) -> Option<SmartFilter> {
    if !matches!(content_type, ContentType::PlainText | ContentType::Html) {
        return None;
    }
    if is_jwt(content) {
        return Some(SmartFilter::Jwt);
    }
    if is_json(content) {
        return Some(SmartFilter::Json);
    }
    if is_sql(content) {
        return Some(SmartFilter::Sql);
    }
    if is_command(content) {
        return Some(SmartFilter::Commands);
    }
    None
}

/// Evalúa todas las categorías heurísticas contra `content` y devuelve los
/// labels de las que matchean. Se invoca una sola vez en tiempo de carga
/// (`load_items_fast`) y el resultado se guarda en `ItemMeta.smart_categories`.
/// Esto evita tener que cargar el contenido completo para filtrar en cada frame.
pub fn detect_categories(content: &str, content_type: &ContentType) -> Vec<String> {
    if !matches!(content_type, ContentType::PlainText | ContentType::Html) {
        return Vec::new();
    }
    let mut cats = Vec::with_capacity(4);
    if is_jwt(content) {
        cats.push(SmartFilter::Jwt.label().to_string());
    }
    if is_json(content) {
        cats.push(SmartFilter::Json.label().to_string());
    }
    if is_sql(content) {
        cats.push(SmartFilter::Sql.label().to_string());
    }
    if is_command(content) {
        cats.push(SmartFilter::Commands.label().to_string());
    }
    cats
}

/// Versión "sin saltos de línea" del contenido, útil al pegar comandos
/// en una terminal sin que se autoejecuten al final.
pub fn strip_newlines(s: &str) -> String {
    s.replace(['\n', '\r'], " ")
}
