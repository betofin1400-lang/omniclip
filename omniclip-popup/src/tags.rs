use crate::design as tok;
use egui::{Color32, CornerRadius, Sense, Stroke, Ui};
use std::sync::{Mutex, OnceLock};

/// Config persistente de tags en `~/.config/omniclip/tags.json`.
static TAG_STORE: OnceLock<Mutex<TagStore>> = OnceLock::new();

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TagDef {
    pub name: String,
    pub color_hex: String,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct TagStore {
    tags: Vec<TagDef>,
}

impl Default for TagStore {
    fn default() -> Self {
        Self {
            tags: default_tags(),
        }
    }
}

fn default_tags() -> Vec<TagDef> {
    vec![
        TagDef {
            name: "personal".into(),
            color_hex: "#8CC0E5".into(),
        },
        TagDef {
            name: "trabajo".into(),
            color_hex: "#E5C890".into(),
        },
        TagDef {
            name: "soporte".into(),
            color_hex: "#E58C8C".into(),
        },
        TagDef {
            name: "dev".into(),
            color_hex: "#B49CF0".into(),
        },
        TagDef {
            name: "prompt".into(),
            color_hex: "#E59CC8".into(),
        },
        TagDef {
            name: "url".into(),
            color_hex: "#8EBF9C".into(),
        },
        // Tags de sistema: muted para no dominar
        TagDef {
            name: "history".into(),
            color_hex: "#888A90".into(),
        },
        TagDef {
            name: "vault".into(),
            color_hex: "#888A90".into(),
        },
        TagDef {
            name: "manual".into(),
            color_hex: "#C8D590".into(),
        },
    ]
}

fn config_path() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    std::path::PathBuf::from(home).join(".config/omniclip/tags.json")
}

fn load_or_default() -> TagStore {
    let path = config_path();
    if let Ok(s) = std::fs::read_to_string(&path) {
        if let Ok(store) = serde_json::from_str::<TagStore>(&s) {
            return store;
        }
    }
    TagStore::default()
}

fn save(store: &TagStore) {
    let path = config_path();
    if let Some(parent) = path.parent() {
        let _ = omniclip_shared::paths::ensure_private_dir(parent);
    }
    if let Ok(s) = serde_json::to_string_pretty(store) {
        let _ = omniclip_shared::paths::write_private(&path, s.as_bytes());
    }
}

fn store() -> &'static Mutex<TagStore> {
    TAG_STORE.get_or_init(|| Mutex::new(load_or_default()))
}

pub fn all_tags() -> Vec<TagDef> {
    store().lock().unwrap().tags.clone()
}

pub fn update_tags(new_tags: Vec<TagDef>) {
    let mut g = store().lock().unwrap();
    g.tags = new_tags;
    save(&g);
}

/// Tags considerados "meta" — no se muestran en la lista de items para
/// evitar ruido visual. Siempre se preservan internamente.
pub fn is_meta_tag(name: &str) -> bool {
    matches!(name, "history" | "vault")
}

fn parse_hex(hex: &str) -> Option<Color32> {
    let h = hex.trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&h[0..2], 16).ok()?;
    let g = u8::from_str_radix(&h[2..4], 16).ok()?;
    let b = u8::from_str_radix(&h[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

pub fn colors_for(tag: &str) -> (Color32, Color32) {
    // Primero: busca por nombre en el store curado.
    let fg = {
        let g = store().lock().unwrap();
        g.tags
            .iter()
            .find(|t| t.name == tag)
            .and_then(|t| parse_hex(&t.color_hex))
    };
    let fg = fg.unwrap_or_else(|| hash_color(tag));
    let bg = Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 32);
    (fg, bg)
}

/// Fallback para tags ad-hoc (usuario crea nuevo no registrado).
fn hash_color(tag: &str) -> Color32 {
    const PALETTE: &[Color32] = &[
        tok::TAG_VIOLET,
        tok::ACCENT_SUCCESS,
        tok::ACCENT_WARNING,
        tok::ACCENT_DANGER,
        tok::ACCENT_INFO,
        tok::TAG_PINK,
        tok::TAG_LIME,
    ];
    let mut h: u32 = 2166136261;
    for b in tag.as_bytes() {
        h ^= *b as u32;
        h = h.wrapping_mul(16777619);
    }
    PALETTE[(h as usize) % PALETTE.len()]
}

/// Pill compacto (para lista de clips). Clickable — retorna true si fue clicado.
pub fn pill_small(ui: &mut Ui, tag: &str) -> bool {
    let (fg, bg) = colors_for(tag);
    let galley = ui
        .painter()
        .layout_no_wrap(tag.to_string(), egui::FontId::proportional(10.0), fg);
    let padding_x = 7.0;
    let padding_y = 2.5;
    let w = galley.size().x + padding_x * 2.0;
    let h = galley.size().y + padding_y * 2.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), Sense::click());
    let hover = resp.hovered();
    let bg_final = if hover {
        Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 64)
    } else {
        bg
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(9), bg_final);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(9),
        Stroke::new(1.0, fg),
        egui::StrokeKind::Inside,
    );
    ui.painter().galley(
        egui::pos2(rect.left() + padding_x, rect.top() + padding_y),
        galley,
        fg,
    );
    if hover {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        resp.clone().on_hover_text(format!("Filtrar por: {tag}"));
    }
    resp.clicked()
}

/// Pill removable (para detail). Retorna acción si clicado o removido.
pub fn pill_removable(ui: &mut Ui, tag: &str) -> PillAction {
    let (fg, bg) = colors_for(tag);
    let galley = ui
        .painter()
        .layout_no_wrap(tag.to_string(), egui::FontId::proportional(10.5), fg);
    let x_w = 12.0;
    let padding_x = 8.0;
    let padding_y = 3.0;
    let total_w = galley.size().x + padding_x * 2.0 + x_w;
    let h = galley.size().y + padding_y * 2.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(total_w, h), Sense::click());
    ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(10),
        Stroke::new(1.0, fg),
        egui::StrokeKind::Inside,
    );
    let text_pos = egui::pos2(rect.left() + padding_x, rect.top() + padding_y);
    ui.painter().galley(text_pos, galley, fg);
    let x_center = egui::pos2(rect.right() - padding_x - x_w * 0.5, rect.center().y);
    let x_rect = egui::Rect::from_center_size(x_center, egui::vec2(x_w, h));
    let x_resp = ui.interact(x_rect, resp.id.with("x"), Sense::click());
    let x_color = if x_resp.hovered() {
        fg
    } else {
        Color32::from_rgba_unmultiplied(fg.r(), fg.g(), fg.b(), 140)
    };
    ui.painter().text(
        x_center,
        egui::Align2::CENTER_CENTER,
        "×",
        egui::FontId::proportional(12.0),
        x_color,
    );
    if x_resp.clicked() {
        PillAction::Remove
    } else if resp.clicked() {
        PillAction::Click
    } else {
        PillAction::None
    }
}

pub enum PillAction {
    None,
    Click,
    Remove,
}
