//! Design tokens centralizados — paleta, spacing, radius, fonts.
//!
//! Regla: ningún módulo debe definir colores/sizes ad-hoc. Todo sale de aquí
//! para mantener armonía visual. Si falta un valor, añádelo aquí primero.

#![allow(dead_code)]

use egui::Color32;

// === Paleta de fondos (Obsidian-like) ===
// 4 niveles estrictos: void < activity < panel < content.
/// El fondo más oscuro, detrás de todo. Lo usa el borde exterior del popup.
pub const BG_VOID: Color32 = Color32::from_rgb(0x13, 0x13, 0x17);
pub const BG_ACTIVITY: Color32 = Color32::from_rgb(0x17, 0x17, 0x1D);
pub const BG_PANEL: Color32 = Color32::from_rgb(0x1A, 0x1A, 0x20);
pub const BG_CONTENT: Color32 = Color32::from_rgb(0x21, 0x21, 0x29);

// === Estados ===
pub const BG_HOVER: Color32 = Color32::from_rgb(0x2A, 0x2A, 0x35);
pub const BG_SELECTED: Color32 = Color32::from_rgb(0x31, 0x2F, 0x49);
pub const BORDER: Color32 = Color32::from_rgb(0x2B, 0x2B, 0x35);
pub const BORDER_SOFT: Color32 = Color32::from_rgba_premultiplied(0x26, 0x27, 0x2E, 180);

// === Texto ===
pub const TEXT: Color32 = Color32::from_rgb(0xDC, 0xDC, 0xE4);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x8E, 0x8E, 0x9C);
pub const TEXT_FAINT: Color32 = Color32::from_rgb(0x5F, 0x5F, 0x6E);

// === Accents ===
/// Violeta de la identidad. Es el del prototipo (tono 247°) subido en
/// luminosidad lo justo para pasar AA sobre el contenido: el valor original
/// (#7D6CF5) daba 4,06:1 y el mínimo para texto es 4,5.
pub const ACCENT: Color32 = Color32::from_rgb(0x88, 0x79, 0xF5);
/// Violeta al 18 % sobre el panel. Es el sombreado del estado activo, que
/// sustituye a la barra vertical de acento.
pub const ACCENT_SOFT: Color32 = Color32::from_rgb(0x2D, 0x2B, 0x46);
pub const ACCENT_SUCCESS: Color32 = Color32::from_rgb(0x6D, 0xD1, 0x96); // green
pub const ACCENT_WARNING: Color32 = Color32::from_rgb(0xE3, 0xB0, 0x6B); // amber
pub const ACCENT_DANGER: Color32 = Color32::from_rgb(0xE5, 0x8C, 0x8C); // red
pub const ACCENT_INFO: Color32 = Color32::from_rgb(0x8C, 0xC0, 0xE5); // cyan
/// Acento aclarado, para elementos que ya están resaltados y reciben hover
/// encima (nodos del grafo).
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(0xB0, 0xA4, 0xF8);

// === Paleta de etiquetas ===
// Colores para tags sin registrar. Se eligen por hash del nombre, así que
// deben distinguirse entre sí y convivir con el violeta de la identidad.
pub const TAG_VIOLET: Color32 = Color32::from_rgb(0xB4, 0x9C, 0xF0);
pub const TAG_PINK: Color32 = Color32::from_rgb(0xE5, 0x9C, 0xC8);
pub const TAG_LIME: Color32 = Color32::from_rgb(0xC8, 0xD5, 0x90);

// === Corner radius scale ===
pub const R_SM: u8 = 3; // micro (accent bars)
pub const R_MD: u8 = 4; // rows, pills small
pub const R_LG: u8 = 6; // panels, pills large
pub const R_XL: u8 = 8; // modals
pub const R_2XL: u8 = 10; // cards (el radio mayor; lo usaba theme::RADIUS_CARD)

// === Densidad por módulo (HU-001 · D4, CA28) ===
//
// Clipboard y Notas comparten paleta y tipos; lo que cambia es el aire. No es
// una hoja de estilos paralela: es esta escala, aplicada con valores
// distintos. Clipboard es compacto y tabular —se escanea—; Notas respira
// —se lee y se escribe—.
pub struct Density {
    /// Alto de una fila de lista o de árbol.
    pub row_h: f32,
    /// Cuerpo de texto base del módulo.
    pub text: f32,
    /// Separación entre bloques.
    pub gap: f32,
}

/// Compacto: prioriza ver muchos clips de un vistazo (CA16 pide ≥ 10).
pub const DENSITY_CLIPS: Density = Density {
    row_h: 32.0,
    text: 12.5,
    gap: 6.0,
};

/// Holgado: el árbol del vault se recorre despacio y la lectura manda.
pub const DENSITY_NOTES: Density = Density {
    row_h: 22.0,
    text: 12.5,
    gap: 8.0,
};

// === Padding scale ===
pub const P_XS: i8 = 4;
pub const P_SM: i8 = 8;
pub const P_MD: i8 = 12;
pub const P_LG: i8 = 16;
pub const P_XL: i8 = 22;

// === Font sizes ===
pub const F_XS: f32 = 10.0;
pub const F_SM: f32 = 11.0;
pub const F_MD: f32 = 12.0;
pub const F_BASE: f32 = 13.0;
pub const F_LG: f32 = 14.0;
pub const F_XL: f32 = 16.0;
pub const F_HEADING: f32 = 18.0;

// === Animation durations (seconds) ===
pub const ANIM_FAST: f32 = 0.10; // hover fade
pub const ANIM_MED: f32 = 0.18; // sidebar slide, tab switch
pub const ANIM_SLOW: f32 = 0.30; // toast in/out

// === Layout ===
pub const ACTIVITY_BAR_W: f32 = 42.0;
pub const STATUS_BAR_H: f32 = 26.0;
pub const ROW_H: f32 = 24.0;
pub const ROW_H_COMPACT: f32 = 22.0;
