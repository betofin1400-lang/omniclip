use egui;
use egui::{Color32, CornerRadius, Frame, Margin, Stroke};

// ───── Paleta: alias hacia `design.rs` ─────
//
// `design.rs` es la fuente única de tokens (HU-001, CA15). Estos nombres se
// conservan porque los usan ocho módulos, pero ya no definen valores: son
// alias. Cambiar un color se hace en `design.rs` y punto.
//
// `COL_VOID` (el fondo más oscuro) ya no se reexporta: dejó de usarse al
// unificar la jerarquía de fondos en tres niveles. Sigue disponible como
// `design::BG_VOID` si alguna vez hace falta un plano más profundo.
pub use crate::design::{
    ACCENT as COL_ACCENT, BG_CONTENT as COL_SURFACE, BG_PANEL as COL_SURFACE_MUTED,
    BORDER as COL_SURFACE_HOVER, BORDER as COL_BORDER_SUBTLE, TEXT as COL_TEXT_PRIMARY,
    TEXT_MUTED as COL_TEXT_MUTED,
};

// ───── Tokens de radio ─────
// Nota: `RADIUS_CARD` (10) no existía en la escala de design.rs, cuyo máximo
// era R_XL = 8. Se conserva el valor 10 en la escala unificada como R_2XL
// para no alterar ni un píxel del aspecto actual.
// (RADIUS_PILL se retira: no lo usaba nadie. Sigue disponible como design::R_XL.)
pub use crate::design::{R_2XL as RADIUS_CARD, R_LG as RADIUS_WIDGET};

/// Aplicar el tema Obsidian-premium al contexto de egui.
pub fn apply_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();

    style.visuals.widgets.noninteractive.bg_fill = COL_SURFACE_HOVER;
    style.visuals.widgets.inactive.bg_fill = COL_SURFACE_HOVER;
    style.visuals.widgets.hovered.bg_fill = COL_SURFACE_HOVER;
    style.visuals.widgets.active.bg_fill = COL_ACCENT;
    style.visuals.widgets.open.bg_fill = COL_SURFACE_HOVER;

    style.visuals.widgets.inactive.fg_stroke.color = COL_TEXT_PRIMARY;
    style.visuals.widgets.hovered.fg_stroke.color = COL_TEXT_PRIMARY;
    style.visuals.widgets.active.fg_stroke.color = Color32::WHITE;

    // Fondo "atrás de las cards", visible por los huecos que dejan los
    // `outer_margin` de los paneles.
    //
    // Antes era COL_VOID buscando un look de "card flotante", pero el salto
    // de #121318 a #1E1E22 se leía como franjas negras entre los bloques en
    // vez de como profundidad. Ahora las juntas van al mismo nivel que el
    // rail: el chrome se funde en un plano y solo el contenido flota encima.
    // Quedan tres niveles en vez de cuatro (HU-001 · RF-R05).
    style.visuals.window_fill = COL_SURFACE_MUTED;
    style.visuals.panel_fill = COL_SURFACE_MUTED;
    style.visuals.extreme_bg_color = COL_SURFACE_MUTED;
    style.visuals.code_bg_color = COL_SURFACE_HOVER;

    style.visuals.selection.bg_fill = COL_ACCENT;
    style.visuals.selection.stroke = Stroke::new(1.0, COL_ACCENT);

    style.visuals.window_corner_radius = CornerRadius::same(12);
    style.visuals.menu_corner_radius = CornerRadius::same(10);
    style.visuals.window_stroke = Stroke::new(1.0, COL_BORDER_SUBTLE);

    for w in [
        &mut style.visuals.widgets.noninteractive,
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        w.corner_radius = CornerRadius::same(RADIUS_WIDGET);
    }

    style.text_styles = [
        (
            egui::TextStyle::Small,
            egui::FontId::new(11.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Body,
            egui::FontId::new(14.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Monospace,
            egui::FontId::new(13.0, egui::FontFamily::Monospace),
        ),
        (
            egui::TextStyle::Button,
            egui::FontId::new(14.0, egui::FontFamily::Proportional),
        ),
        (
            egui::TextStyle::Heading,
            egui::FontId::new(18.0, egui::FontFamily::Proportional),
        ),
    ]
    .into();

    // Spacing: más aire.
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
    style.spacing.menu_margin = Margin::same(8);
    style.spacing.window_margin = Margin::same(10);

    style.animation_time = 0.06;
    style.interaction.show_tooltips_only_when_still = false;
    style.interaction.tooltip_delay = 0.25;

    style.spacing.scroll.bar_width = 6.0;
    style.spacing.scroll.floating = true;
    style.spacing.scroll.floating_width = 6.0;
    style.spacing.scroll.bar_inner_margin = 2.0;
    style.spacing.scroll.bar_outer_margin = 0.0;

    ctx.set_style(style);
}

// ───── Helpers de Frame ─────

/// Frame "card": superficie principal con esquinas suaves y borde sutil.
#[allow(dead_code)]
pub fn card_frame() -> Frame {
    Frame::default()
        .fill(COL_SURFACE)
        .stroke(Stroke::new(1.0, COL_BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(RADIUS_CARD))
        .inner_margin(Margin::same(12))
}

/// Frame "rail": sidebar/activity-bar/status-bar.
pub fn rail_frame() -> Frame {
    Frame::default()
        .fill(COL_SURFACE_MUTED)
        .corner_radius(CornerRadius::same(RADIUS_CARD))
}

/// Stroke fino para separadores internos.
pub fn divider_stroke() -> Stroke {
    Stroke::new(1.0, COL_BORDER_SUBTLE)
}
