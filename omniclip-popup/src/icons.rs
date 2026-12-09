//! Re-export de íconos Phosphor con nombres semánticos para OmniClip.
//! La fuente phosphor se carga en `main.rs` vía `egui_phosphor::add_to_fonts`.

#![allow(dead_code)]

use egui_phosphor::regular as ph;

// --- Navegación / Activity Bar ---
pub const CLIPBOARD: &str = ph::CLIPBOARD_TEXT;
pub const NOTES: &str = ph::NOTEBOOK;
pub const SEARCH: &str = ph::MAGNIFYING_GLASS;
pub const SETTINGS: &str = ph::GEAR;

// --- File explorer ---
pub const FOLDER: &str = ph::FOLDER;
pub const FOLDER_OPEN: &str = ph::FOLDER_OPEN;
pub const FILE: &str = ph::FILE_TEXT;
pub const FILE_PLUS: &str = ph::FILE_PLUS;
pub const FOLDER_PLUS: &str = ph::FOLDER_PLUS;

// --- Acciones ---
pub const PIN: &str = ph::PUSH_PIN;
pub const PIN_FILLED: &str = ph::PUSH_PIN_SIMPLE_SLASH; // placeholder; fill requires fill variant
pub const DELETE: &str = ph::TRASH;
pub const TRASH: &str = ph::TRASH;
pub const COPY: &str = ph::COPY;
pub const RESCAN: &str = ph::ARROWS_CLOCKWISE;
pub const SAVE: &str = ph::FLOPPY_DISK;
pub const CLOSE: &str = ph::X;
pub const PLUS: &str = ph::PLUS;
pub const CHECK: &str = ph::CHECK;

// --- Content types ---
pub const TEXT: &str = ph::TEXT_ALIGN_LEFT;
pub const HTML: &str = ph::CODE;
pub const IMAGE: &str = ph::IMAGE;
pub const CODE: &str = ph::BRACKETS_CURLY;

// --- Chevron ---
pub const CHEVRON_UP: &str = ph::CARET_UP;
pub const CHEVRON_DOWN: &str = ph::CARET_DOWN;
pub const CHEVRON_RIGHT: &str = ph::CARET_RIGHT;

// --- Editor ---
pub const EDIT: &str = ph::PENCIL_SIMPLE;
pub const PREVIEW: &str = ph::EYE;

// --- Status / separadores ---
pub const DOT: &str = ph::CIRCLE;
pub const DOT_FILLED: &str = ph::CIRCLE;
pub const ARROW_UP: &str = ph::ARROW_UP;
pub const ARROW_DOWN: &str = ph::ARROW_DOWN;

// --- Settings sections ---
pub const TAG: &str = ph::TAG;
pub const PALETTE: &str = ph::PAINT_BRUSH;
pub const KEYBOARD: &str = ph::KEYBOARD;
pub const SHIELD: &str = ph::SHIELD;
pub const HEART: &str = ph::HEART;
pub const INFO: &str = ph::INFO;
pub const CHEVRON_LEFT: &str = ph::CARET_LEFT;

// Sidebar toggle (estilo Obsidian — icono SIDEBAR_SIMPLE)
pub const SIDEBAR_TOGGLE: &str = ph::SIDEBAR_SIMPLE;
pub const LINK: &str = ph::LINK;

// --- Smart Views (filtros rápidos por tipo de contenido) ---
pub const TERMINAL: &str = ph::TERMINAL;
pub const JSON: &str = ph::BRACKETS_CURLY;
pub const DATABASE: &str = ph::DATABASE;
pub const KEY: &str = ph::KEY;
