//! Sistema simple de toasts no-intrusivos. Se renderizan en la esquina
//! inferior derecha, stack vertical, auto-fade a los 2.5s.

use crate::design as d;
use egui::{Align2, Color32, CornerRadius, Frame, Margin, RichText, Stroke};
use std::time::{Duration, Instant};

#[allow(dead_code)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Success,
    Info,
    Warning,
    Error,
}

pub struct Toast {
    pub msg: String,
    pub kind: ToastKind,
    created_at: Instant,
}

const LIFETIME: Duration = Duration::from_millis(2500);
const FADE_OUT: Duration = Duration::from_millis(400);

pub struct ToastStack {
    items: Vec<Toast>,
}

impl ToastStack {
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    pub fn push(&mut self, kind: ToastKind, msg: impl Into<String>) {
        self.items.push(Toast {
            msg: msg.into(),
            kind,
            created_at: Instant::now(),
        });
        if self.items.len() > 4 {
            self.items.remove(0);
        }
    }

    pub fn success(&mut self, msg: impl Into<String>) {
        self.push(ToastKind::Success, msg);
    }
    pub fn info(&mut self, msg: impl Into<String>) {
        self.push(ToastKind::Info, msg);
    }
    pub fn warning(&mut self, msg: impl Into<String>) {
        self.push(ToastKind::Warning, msg);
    }
    pub fn error(&mut self, msg: impl Into<String>) {
        self.push(ToastKind::Error, msg);
    }

    pub fn ui(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        self.items
            .retain(|t| now.duration_since(t.created_at) < LIFETIME);
        if self.items.is_empty() {
            return;
        }
        // Forzar repaint para que los toasts se desvanezcan suavemente.
        ctx.request_repaint_after(Duration::from_millis(60));

        let screen = ctx.content_rect();
        let mut y = screen.bottom() - 40.0;
        for t in self.items.iter().rev() {
            let elapsed = now.duration_since(t.created_at);
            let fade_start = LIFETIME - FADE_OUT;
            let alpha = if elapsed < fade_start {
                1.0
            } else {
                let remaining = LIFETIME.saturating_sub(elapsed).as_secs_f32();
                (remaining / FADE_OUT.as_secs_f32()).clamp(0.0, 1.0)
            };
            let (accent, icon) = match t.kind {
                ToastKind::Success => (d::ACCENT_SUCCESS, "✓"),
                ToastKind::Info => (d::ACCENT_INFO, "ℹ"),
                ToastKind::Warning => (d::ACCENT_WARNING, "!"),
                ToastKind::Error => (d::ACCENT_DANGER, "✕"),
            };

            egui::Area::new(egui::Id::new(("toast", t.created_at)))
                .order(egui::Order::Tooltip)
                .anchor(
                    Align2::RIGHT_BOTTOM,
                    egui::vec2(-16.0, -(screen.bottom() - y) - 16.0),
                )
                .interactable(false)
                .show(ctx, |ui| {
                    let bg = apply_alpha(d::BG_PANEL, alpha);
                    let border = apply_alpha(accent, alpha * 0.7);
                    let text_color = apply_alpha(d::TEXT, alpha);
                    let accent_stripe = apply_alpha(accent, alpha);
                    Frame::default()
                        .fill(bg)
                        .stroke(Stroke::new(1.0, border))
                        .corner_radius(CornerRadius::same(d::R_LG))
                        .inner_margin(Margin::symmetric(d::P_MD, d::P_SM))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(icon).size(d::F_BASE).color(accent_stripe));
                                ui.label(RichText::new(&t.msg).size(d::F_SM).color(text_color));
                            });
                        });
                });
            y -= 44.0;
        }
    }
}

fn apply_alpha(c: Color32, a: f32) -> Color32 {
    let a = (a.clamp(0.0, 1.0) * 255.0) as u8;
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}
