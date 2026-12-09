use crate::design as tok;
use egui::{
    Align, Align2, Color32, CornerRadius, Frame, Layout, Margin, RichText, ScrollArea, Sense,
    Stroke, TextEdit, Ui,
};
use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;

const COL_BG: Color32 = tok::BG_PANEL;
const COL_BORDER: Color32 = tok::BORDER;
const COL_TEXT: Color32 = tok::TEXT;
const COL_MUTED: Color32 = tok::TEXT_MUTED;
const COL_BLUE: Color32 = tok::ACCENT;
const COL_SELECTED: Color32 = tok::BG_SELECTED;
const COL_SCRIM: Color32 = Color32::from_rgba_premultiplied(0, 0, 0, 160);

/// Ítem presentable en la paleta. `key` es opaco — quien use la paleta sabe qué hacer con él.
// ↑/↓ mueven la selección de resultados, no el foco: sin esto egui se lleva el foco de la caja al
// siguiente widget con cada flecha, y lo que se escribe después ya no llega a la búsqueda.
pub fn keep_arrows(ui: &egui::Ui, resp: &egui::Response) {
    ui.memory_mut(|m| {
        m.set_focus_lock_filter(
            resp.id,
            egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            },
        )
    });
}

pub struct PaletteItem<K: Clone> {
    pub title: String,
    pub subtitle: Option<String>,
    pub key: K,
    pub icon: Option<&'static str>,
}

/// Resultado visible tras filtrar.
struct Scored<K: Clone> {
    item: PaletteItem<K>,
    score: i64,
}

pub struct Palette<K: Clone> {
    visible: bool,
    title: String,
    query: String,
    items: Vec<PaletteItem<K>>,
    selected: usize,
    focus_next_frame: bool,
    matcher: SkimMatcherV2,
}

pub enum PaletteResult<K> {
    None,
    Selected(K),
}

impl<K: Clone> Palette<K> {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            visible: false,
            title: title.into(),
            query: String::new(),
            items: Vec::new(),
            selected: 0,
            focus_next_frame: false,
            matcher: SkimMatcherV2::default(),
        }
    }

    #[allow(dead_code)]
    pub fn is_open(&self) -> bool {
        self.visible
    }

    pub fn open(&mut self, items: Vec<PaletteItem<K>>) {
        self.visible = true;
        self.query.clear();
        self.items = items;
        self.selected = 0;
        self.focus_next_frame = true;
    }

    pub fn close(&mut self) {
        self.visible = false;
        self.query.clear();
    }

    fn filtered(&self) -> Vec<Scored<K>> {
        let q = self.query.trim();
        let mut scored: Vec<Scored<K>> = self
            .items
            .iter()
            .filter_map(|it| {
                if q.is_empty() {
                    Some(Scored {
                        item: PaletteItem {
                            title: it.title.clone(),
                            subtitle: it.subtitle.clone(),
                            key: it.key.clone(),
                            icon: it.icon,
                        },
                        score: 0,
                    })
                } else {
                    let target = if let Some(sub) = &it.subtitle {
                        format!("{} {}", it.title, sub)
                    } else {
                        it.title.clone()
                    };
                    self.matcher.fuzzy_match(&target, q).map(|s| Scored {
                        item: PaletteItem {
                            title: it.title.clone(),
                            subtitle: it.subtitle.clone(),
                            key: it.key.clone(),
                            icon: it.icon,
                        },
                        score: s,
                    })
                }
            })
            .collect();
        scored.sort_by(|a, b| b.score.cmp(&a.score));
        scored
    }

    /// Muestra la paleta como overlay. Retorna Selected(K) si el usuario
    /// presionó Enter o clickeó un resultado.
    pub fn show(&mut self, ctx: &egui::Context) -> PaletteResult<K> {
        if !self.visible {
            return PaletteResult::None;
        }

        // Esc para cerrar (consume_key antes de que otros lo tomen)
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.close();
            return PaletteResult::None;
        }

        let results = self.filtered();
        let max_idx = results.len().saturating_sub(1);
        // Navegación con flechas — consumir para no interferir con listados
        ctx.input_mut(|i| {
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown) {
                if !results.is_empty() {
                    self.selected = (self.selected + 1).min(max_idx);
                }
            }
            if i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp) {
                self.selected = self.selected.saturating_sub(1);
            }
        });
        let enter = ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));

        // Scrim de fondo con Sense::click para "tragar" clicks del UI de fondo.
        egui::Area::new(egui::Id::new(("palette_scrim", &self.title)))
            .fixed_pos(egui::pos2(0.0, 0.0))
            .order(egui::Order::Foreground)
            .interactable(true)
            .show(ctx, |ui| {
                let screen = ui.ctx().content_rect();
                ui.painter()
                    .rect_filled(screen, CornerRadius::ZERO, COL_SCRIM);
                let _ = ui.allocate_rect(screen, Sense::click());
            });

        let mut pick: Option<K> = None;

        egui::Area::new(egui::Id::new(("palette", &self.title)))
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_TOP, egui::vec2(0.0, 80.0))
            .show(ctx, |ui| {
                Frame::default()
                    .fill(COL_BG)
                    .stroke(Stroke::new(1.0, COL_BORDER))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::same(10))
                    .show(ui, |ui| {
                        ui.set_min_width(560.0);
                        ui.set_max_width(560.0);

                        // Header
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&self.title).size(11.5).color(COL_MUTED));
                        });
                        ui.add_space(6.0);

                        // Input
                        let resp = ui.add(
                            TextEdit::singleline(&mut self.query)
                                .hint_text("Escribe para filtrar...")
                                .desired_width(f32::INFINITY),
                        );
                        keep_arrows(ui, &resp);
                        if self.focus_next_frame {
                            resp.request_focus();
                            self.focus_next_frame = false;
                        }
                        if resp.changed() {
                            self.selected = 0;
                        }
                        ui.add_space(6.0);
                        ui.separator();
                        ui.add_space(4.0);

                        // Lista
                        if enter {
                            if let Some(s) = results.get(self.selected) {
                                pick = Some(s.item.key.clone());
                            }
                        }

                        ScrollArea::vertical()
                            .id_salt(("palette_scroll", &self.title))
                            .max_height(360.0)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                if results.is_empty() {
                                    ui.add_space(8.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new("Sin resultados")
                                                .size(12.0)
                                                .color(COL_MUTED),
                                        );
                                    });
                                }
                                let mouse_moved =
                                    ui.ctx().input(|i| i.pointer.delta() != egui::Vec2::ZERO);
                                let mut hover_transfer: Option<usize> = None;
                                for (idx, s) in results.iter().enumerate() {
                                    let is_sel = idx == self.selected;
                                    let resp_before = ui.cursor();
                                    let (clicked, hovered) = render_row(ui, &s.item, is_sel);
                                    if clicked {
                                        pick = Some(s.item.key.clone());
                                    }
                                    // El hover solo roba el foco si el mouse
                                    // se está moviendo — si no, el teclado
                                    // sigue mandando.
                                    if hovered && !is_sel && mouse_moved {
                                        hover_transfer = Some(idx);
                                    }
                                    if is_sel {
                                        let row_h = if s.item.subtitle.is_some() {
                                            44.0
                                        } else {
                                            30.0
                                        };
                                        let sel_rect = egui::Rect::from_min_size(
                                            resp_before.min,
                                            egui::vec2(ui.available_width(), row_h),
                                        );
                                        ui.scroll_to_rect(sel_rect, None);
                                    }
                                }
                                if let Some(i) = hover_transfer {
                                    self.selected = i;
                                }
                            });
                    });
            });

        if let Some(k) = pick {
            self.close();
            PaletteResult::Selected(k)
        } else {
            PaletteResult::None
        }
    }
}

/// Retorna (clicked, hovered).
fn render_row<K: Clone>(ui: &mut Ui, item: &PaletteItem<K>, selected: bool) -> (bool, bool) {
    let row_h = if item.subtitle.is_some() { 44.0 } else { 30.0 };
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), Sense::click());
    // Solo el SELECTED dibuja fondo. El hover sincroniza selected desde el
    // caller, por eso no pintamos fondo extra de hover aquí.
    if selected {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), COL_SELECTED);
    }
    if selected {
        let accent = egui::Rect::from_min_size(rect.left_top(), egui::vec2(2.0, rect.height()));
        ui.painter()
            .rect_filled(accent, CornerRadius::ZERO, COL_BLUE);
    }
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let inner = rect.shrink2(egui::vec2(14.0, 6.0));
    // Icono opcional a la izquierda
    let text_x = if let Some(icon) = item.icon {
        ui.painter().text(
            egui::pos2(inner.left() + 2.0, rect.center().y),
            Align2::LEFT_CENTER,
            icon,
            egui::FontId::proportional(15.0),
            COL_MUTED,
        );
        inner.left() + 26.0
    } else {
        inner.left()
    };
    ui.painter().text(
        egui::pos2(text_x, inner.top()),
        Align2::LEFT_TOP,
        &item.title,
        egui::FontId::proportional(13.0),
        COL_TEXT,
    );
    if let Some(sub) = &item.subtitle {
        ui.painter().text(
            egui::pos2(text_x, inner.top() + 20.0),
            Align2::LEFT_TOP,
            sub,
            egui::FontId::proportional(11.0),
            COL_MUTED,
        );
    }
    ui.add_space(2.0);
    let _ = (Align::LEFT, Layout::left_to_right(Align::Center));
    (resp.clicked(), hovered)
}
