//! Syntax highlighting para contenido de clips (y potencialmente notas).
//!
//! Lazy-init global de `SyntaxSet` + `Theme`. El highlight se realiza línea
//! a línea y se traduce a un `LayoutJob` de egui con `TextFormat` por span.
//!
//! Criterio de detección: firstline (shebang / primer carácter), luego
//! fallback a "Plain Text".

use crate::design as tok;
use std::sync::OnceLock;
use syntect::easy::HighlightLines;
use syntect::highlighting::{FontStyle, Style, Theme, ThemeSet};
use syntect::parsing::{SyntaxReference, SyntaxSet};
use syntect::util::LinesWithEndings;

struct Engine {
    syntaxes: SyntaxSet,
    theme: Theme,
}

fn engine() -> &'static Engine {
    static E: OnceLock<Engine> = OnceLock::new();
    E.get_or_init(|| {
        let syntaxes = SyntaxSet::load_defaults_newlines();
        let themes = ThemeSet::load_defaults();
        // base16-ocean.dark combina bien con COL_BG (#1E1E22).
        let theme = themes
            .themes
            .get("base16-ocean.dark")
            .or_else(|| themes.themes.values().next())
            .cloned()
            .expect("syntect ship themes");
        Engine { syntaxes, theme }
    })
}

/// Heurística simple para elegir sintaxis sin metadata.
fn pick_syntax<'a>(code: &str, ss: &'a SyntaxSet) -> &'a SyntaxReference {
    let trimmed = code.trim_start();

    // JSON: empieza por { o [ y parece estructurado.
    if let Some(first) = trimmed.chars().next() {
        if (first == '{' || first == '[') && (trimmed.contains("\":") || trimmed.contains("\": ")) {
            if let Some(s) = ss.find_syntax_by_name("JSON") {
                return s;
            }
        }
        // XML / HTML
        if first == '<' {
            if let Some(s) = ss.find_syntax_by_name("XML") {
                return s;
            }
        }
    }

    // Shebang / firstline rules (cubre bash, python, perl…).
    if let Some(line) = trimmed.lines().next() {
        if let Some(s) = ss.find_syntax_by_first_line(line) {
            return s;
        }
    }

    // SQL heurístico
    let up = trimmed.to_ascii_uppercase();
    if up.starts_with("SELECT ")
        || up.starts_with("INSERT ")
        || up.starts_with("UPDATE ")
        || up.starts_with("DELETE ")
        || up.starts_with("WITH ")
    {
        if let Some(s) = ss.find_syntax_by_name("SQL") {
            return s;
        }
    }

    ss.find_syntax_plain_text()
}

/// Convierte (Style, &str) de syntect a un span de egui con `TextFormat`.
fn style_to_format(style: Style, font_size: f32) -> egui::TextFormat {
    let c = style.foreground;
    let color = egui::Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a);
    let italics = style.font_style.contains(FontStyle::ITALIC);
    let underline = if style.font_style.contains(FontStyle::UNDERLINE) {
        egui::Stroke::new(1.0, color)
    } else {
        egui::Stroke::NONE
    };
    egui::TextFormat {
        font_id: egui::FontId::monospace(font_size),
        color,
        italics,
        underline,
        ..Default::default()
    }
}

/// Render `code` con sintaxis detectada a un `LayoutJob` listo para galley.
pub fn highlight_to_job(code: &str, font_size: f32, wrap_width: f32) -> egui::text::LayoutJob {
    let eng = engine();
    let syntax = pick_syntax(code, &eng.syntaxes);
    let mut h = HighlightLines::new(syntax, &eng.theme);

    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = wrap_width;
    job.wrap.break_anywhere = false;

    for line in LinesWithEndings::from(code) {
        let regions = match h.highlight_line(line, &eng.syntaxes) {
            Ok(r) => r,
            Err(_) => {
                // Fallback al texto crudo si algo rarísimo explota.
                job.append(
                    line,
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::monospace(font_size),
                        color: tok::TEXT,
                        ..Default::default()
                    },
                );
                continue;
            }
        };
        for (style, text) in regions {
            job.append(text, 0.0, style_to_format(style, font_size));
        }
    }
    job
}

/// Caché para evitar re-parsear el mismo texto de forma continua si el
/// tamaño y contenido no cambian.
///
/// Guarda el `LayoutJob` (el resaltado de syntect, que es lo caro), NO el
/// `Galley`. Un galley lleva las coordenadas de cada glifo DENTRO del atlas de
/// fuentes, y egui reconstruye ese atlas en los primeros frames del arranque
/// (escala de pantalla, tamaño de fuente). Un galley cacheado de antes de esa
/// reconstrucción apunta al atlas viejo y el texto se pinta con trozos de otros
/// glifos: era el texto corrupto de la preview al abrir el popup por primera vez.
/// `layout_job` pasa por la caché interna de galleys de egui, que sí se invalida
/// al reconstruir el atlas y hace que maquetar cada frame sea barato.
#[derive(Default)]
pub struct SyntaxCache {
    job: Option<(String, f32, egui::text::LayoutJob)>,
}

/// Layouter para `TextEdit::layouter`. Usa un caché proporcionado
/// para no recalcular el trabajo en cada frame.
pub fn layouter<'a>(
    cache: &'a mut SyntaxCache,
    font_size: f32,
) -> impl FnMut(&egui::Ui, &dyn egui::TextBuffer, f32) -> std::sync::Arc<egui::Galley> + 'a {
    move |ui: &egui::Ui, buf: &dyn egui::TextBuffer, wrap_width: f32| {
        let text = buf.as_str();
        let vigente = matches!(
            &cache.job,
            Some((cached_text, cached_width, _)) if cached_text == text && *cached_width == wrap_width
        );
        if !vigente {
            let job = highlight_to_job(text, font_size, wrap_width);
            cache.job = Some((text.to_string(), wrap_width, job));
        }
        let (_, _, job) = cache.job.as_ref().expect("recién asignado");
        ui.painter().layout_job(job.clone())
    }
}
