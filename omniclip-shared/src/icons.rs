/// Design System de Iconos para OmniClip
/// Inspirado en el estilo Lucide/Obsidian: limpio, funcional, consistente.
///
/// Fase 1: Unicode symbols + emoji (zero dependencies)
/// Fase 2: Integrar Lucide icon font (.ttf) si se necesita más fidelidad

/// Iconos usados en la UI
pub struct Icons;

impl Icons {
    // --- Navegación (Activity Bar, tamaño grande) ---
    pub const SEARCH: &str = "⌕";
    pub const CLIPBOARD: &str = "❐";
    pub const FOLDER: &str = "▸";
    pub const FILE: &str = "＋";

    // --- Acciones ---
    pub const COPY: &str = "⎘";
    pub const PIN: &str = "★";
    pub const PIN_FILLED: &str = "★";
    pub const DELETE: &str = "×";
    pub const RESCAN: &str = "↻";

    // --- Contenido ---
    pub const TEXT: &str = "≡";
    pub const HTML: &str = "<>";
    pub const IMAGE: &str = "◨";
    pub const CODE: &str = "¶";
    pub const HEADING: &str = "§";

    // --- UI ---
    pub const CLOSE: &str = "×";
    pub const CHEVRON_DOWN: &str = "▼";
    pub const CHEVRON_RIGHT: &str = "▸";
    pub const SETTINGS: &str = "⚙";
    pub const INFO: &str = "ⓘ";

    // --- Tags visuales ---
    pub const TAG_HISTORY: &str = "·";
    pub const TAG_VAULT: &str = "¶";
    pub const TAG_PINNED: &str = "★";

    /// Retorna el icono según tipo de contenido
    pub fn for_content_type(content_type: &str) -> &'static str {
        match content_type {
            "text/plain" | "PlainText" => Self::TEXT,
            "text/html" | "Html" => Self::HTML,
            "image" | "Image" => Self::IMAGE,
            "vault" | "VaultBlock" => Self::CODE,
            _ => Self::TEXT,
        }
    }

    /// Retorna el icono de fuente
    pub fn for_source(source: &str) -> &'static str {
        match source {
            "clipboard" | "Clipboard" => Self::CLIPBOARD,
            "vault" | "Vault" => Self::FOLDER,
            _ => Self::FILE,
        }
    }
}

/// Colores Catppuccin Frappé
/// Referencia: https://github.com/catppuccin/catppuccin
/// Valores como u32 directamente (evitar llamadas a función en const)
pub mod catppuccin {
    /// Un color en formato RRGGBB como u32
    pub type Color = u32;

    // --- Paleta Frappé (valores hex directos) ---
    pub const ROSEWATER: Color = 0xF2D5CF;
    pub const FLAMINGO: Color = 0xEEBEBE;
    pub const PINK: Color = 0xF4B8E4;
    pub const MAUVE: Color = 0xCA9EE6;
    pub const RED: Color = 0xE78284;
    pub const MAROON: Color = 0xEA999C;
    pub const PEACH: Color = 0xEF9F76;
    pub const YELLOW: Color = 0xE5C890;
    pub const GREEN: Color = 0xA6D189;
    pub const TEAL: Color = 0x81C8BE;
    pub const SKY: Color = 0x99D1DB;
    pub const SAPPHIRE: Color = 0x85C1DC;
    pub const BLUE: Color = 0x8CAAEE;
    pub const LAVENDER: Color = 0xBABBF1;

    // --- Fondos ---
    pub const BASE: Color = 0x303446;
    pub const MANTLE: Color = 0x292C3C;
    pub const CRUST: Color = 0x232634;

    // --- Superficies ---
    pub const SURFACE_0: Color = 0x414559;
    pub const SURFACE_1: Color = 0x51576D;
    pub const SURFACE_2: Color = 0x626880;

    // --- Texto ---
    pub const TEXT: Color = 0xC6D0F5;
    pub const SUBTEXT_0: Color = 0xA5ADCE;
    pub const SUBTEXT_1: Color = 0xB5BFE2;

    // --- Utilidades ---
    pub const OVERLAY_0: Color = 0x737994;
    pub const OVERLAY_1: Color = 0x838BA7;
    pub const OVERLAY_2: Color = 0x949CAB;
}

/// Estilos predefinidos para componentes de egui
pub mod styles {
    use super::catppuccin::Color;
    use super::catppuccin::*;

    pub struct Theme {
        // Fondos
        pub bg_primary: Color,
        pub bg_secondary: Color,
        pub bg_tertiary: Color,
        pub bg_surface: Color,
        pub bg_hover: Color,

        // Texto
        pub text_primary: Color,
        pub text_secondary: Color,
        pub text_muted: Color,

        // Acentos
        pub accent: Color,
        pub accent_hover: Color,
        pub danger: Color,
        pub success: Color,
        pub warning: Color,

        // Bordes
        pub border: Color,
        pub border_focus: Color,
    }

    impl Theme {
        /// Catppuccin Frappé Blue (tema por defecto)
        pub fn frappe() -> Self {
            Self {
                bg_primary: BASE,
                bg_secondary: MANTLE,
                bg_tertiary: CRUST,
                bg_surface: SURFACE_0,
                bg_hover: SURFACE_1,

                text_primary: TEXT,
                text_secondary: SUBTEXT_1,
                text_muted: SUBTEXT_0,

                accent: BLUE,
                accent_hover: SAPPHIRE,
                danger: RED,
                success: GREEN,
                warning: YELLOW,

                border: SURFACE_1,
                border_focus: BLUE,
            }
        }
    }
}
