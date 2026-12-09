use egui::{Align, Color32, CornerRadius, Layout, RichText, ScrollArea, Sense, Ui, UiBuilder};
use omniclip_shared::models::{ContentType, ItemMeta};

use crate::design as tok;
use crate::icons;
use egui::CursorIcon;

// Hover sutil: blanco al 5.5% — apenas un velo sobre la card.
const ROW_HOVER: Color32 = Color32::from_rgba_premultiplied(0x12, 0x12, 0x14, 24);
// Selected: tint del accent al ~13%. Más cálido y visible que el gris
// neutro previo, sin saturar la fila completa.
const ROW_SELECTED: Color32 = Color32::from_rgba_premultiplied(0x1D, 0x21, 0x32, 60);
const ROW_RADIUS: u8 = 6;
const TEXT_PRIMARY: Color32 = tok::TEXT;
const TEXT_PINNED: Color32 = tok::ACCENT_WARNING;
const TEXT_MUTED: Color32 = tok::TEXT_MUTED;
const ICON_COLOR: Color32 = tok::ACCENT;
const ACCENT_COLOR: Color32 = tok::ACCENT;

/// Altura uniforme de cada fila virtual en show_rows.
/// Suficiente para que quepan tanto items de texto (24px) como
/// thumbnails de imagen (32px) y separadores de fecha.
const ROW_HEIGHT: f32 = tok::DENSITY_CLIPS.row_h;

/// Una fila virtual en la lista — puede ser un header de fecha
/// (ocupa 1 slot de `ROW_HEIGHT`) o un item real.
enum DisplayRow {
    DateHeader(&'static str),
    Item(usize),
}

fn compute_display_rows(items: &[ItemMeta]) -> Vec<DisplayRow> {
    let mut rows = Vec::with_capacity(items.len() + 8);
    let mut last_bucket: Option<&'static str> = None;
    for (idx, item) in items.iter().enumerate() {
        let bucket = date_bucket(&item.created_at);
        if Some(bucket) != last_bucket {
            rows.push(DisplayRow::DateHeader(bucket));
            last_bucket = Some(bucket);
        }
        rows.push(DisplayRow::Item(idx));
    }
    rows
}

pub struct ItemList {
    selected_index: Option<usize>,
    last_scrolled_display_row: Option<usize>,
    /// Pide forzar el scroll al tope en el próximo frame. Necesario porque el
    /// popup se oculta sin destruirse y el ScrollArea conserva su offset.
    reset_scroll_requested: bool,
    commit_requested: bool,
    /// Set cuando hubo un single-click sobre un item (sin doble-click en el
    /// mismo frame). El caller lo consume para enfocar el editor inline del
    /// clip: "un click = ya estoy editando" en lugar de "un click = seleccionar".
    click_to_edit_requested: bool,
    #[allow(dead_code)]
    pub clicked_tag: Option<String>,
    #[allow(dead_code)]
    pub context_action: Option<ContextAction>,
}

#[allow(dead_code)]
pub enum ContextAction {
    Copy(uuid::Uuid),
    TogglePin(uuid::Uuid),
    Delete(uuid::Uuid),
}

impl ItemList {
    pub fn new() -> Self {
        Self {
            selected_index: None,
            last_scrolled_display_row: None,
            reset_scroll_requested: false,
            commit_requested: false,
            click_to_edit_requested: false,
            clicked_tag: None,
            context_action: None,
        }
    }

    pub fn reset_selection(&mut self) {
        self.selected_index = None;
    }

    /// Devuelve la lista al estado "recién abierta": sin selección previa y
    /// con el scroll en el tope. El popup vive oculto entre aperturas, así que
    /// sin esto reabre justo donde se dejó.
    pub fn reset_view(&mut self) {
        self.selected_index = None;
        self.last_scrolled_display_row = None;
        self.reset_scroll_requested = true;
    }

    /// Si todavía no hay selección y hay items, selecciona el primero.
    /// Útil para que al abrir el popup el usuario pueda presionar Enter
    /// directamente sobre el item más reciente.
    pub fn select_first_if_any(&mut self, items: &[ItemMeta]) {
        if self.selected_index.is_none() && !items.is_empty() {
            self.selected_index = Some(0);
        }
    }

    /// Consume y retorna `true` si hubo un doble-click pendiente (commit).
    pub fn take_commit_request(&mut self) -> bool {
        std::mem::replace(&mut self.commit_requested, false)
    }

    /// Consume y retorna `true` si hubo un single-click y el caller debe
    /// enfocar el editor inline del clip seleccionado.
    pub fn take_click_to_edit_request(&mut self) -> bool {
        std::mem::replace(&mut self.click_to_edit_requested, false)
    }

    /// Scroll por "página": salta hasta `step` items arriba.
    pub fn page_up(&mut self, items: &[ItemMeta], step: usize) {
        if items.is_empty() {
            return;
        }
        let cur = self.selected_index.unwrap_or(0);
        self.selected_index = Some(cur.saturating_sub(step));
    }

    /// Scroll por "página": salta hasta `step` items abajo.
    pub fn page_down(&mut self, items: &[ItemMeta], step: usize) {
        if items.is_empty() {
            return;
        }
        let max_idx = items.len() - 1;
        let cur = self.selected_index.unwrap_or(0);
        self.selected_index = Some((cur + step).min(max_idx));
    }

    pub fn jump_first(&mut self, items: &[ItemMeta]) {
        if !items.is_empty() {
            self.selected_index = Some(0);
        }
    }

    pub fn jump_last(&mut self, items: &[ItemMeta]) {
        if !items.is_empty() {
            self.selected_index = Some(items.len() - 1);
        }
    }

    pub fn move_up(&mut self, items: &[ItemMeta]) {
        if items.is_empty() {
            return;
        }
        let new_idx = match self.selected_index {
            Some(idx) if idx > 0 => idx - 1,
            Some(_) => 0,
            None => 0,
        };
        self.selected_index = Some(new_idx);
    }

    pub fn move_down(&mut self, items: &[ItemMeta]) {
        if items.is_empty() {
            return;
        }
        let max_idx = items.len() - 1;
        let new_idx = match self.selected_index {
            Some(idx) if idx < max_idx => idx + 1,
            Some(_) => max_idx,
            None => 0,
        };
        self.selected_index = Some(new_idx);
    }

    pub fn get_selected<'a>(&self, items: &'a [ItemMeta]) -> Option<&'a ItemMeta> {
        self.selected_index.and_then(|idx| items.get(idx))
    }

    pub fn ui_with_titles(
        &mut self,
        ui: &mut Ui,
        items: &[ItemMeta],
        title_for: impl Fn(&ItemMeta) -> String,
    ) {
        self.ui_inner(ui, items, Some(&title_for));
    }

    pub fn ui(&mut self, ui: &mut Ui, items: &[ItemMeta]) {
        self.ui_inner(ui, items, None::<&dyn Fn(&ItemMeta) -> String>);
    }

    fn ui_inner(
        &mut self,
        ui: &mut Ui,
        items: &[ItemMeta],
        title_override: Option<&dyn Fn(&ItemMeta) -> String>,
    ) {
        if items.is_empty() {
            ScrollArea::vertical()
                .id_salt("clip_list_scroll")
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(20.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new("No results. Copy something!")
                                .size(12.0)
                                .color(TEXT_MUTED),
                        );
                    });
                });
            return;
        }

        let rows = compute_display_rows(items);
        let selected_idx = self.selected_index;

        // Encontrar la display-row que contiene el item seleccionado
        let target_display_row = selected_idx.and_then(|s| {
            rows.iter()
                .position(|r| matches!(r, DisplayRow::Item(i) if *i == s))
        });
        // En el frame de reset no auto-scrolleamos: el offset se fuerza a 0
        // más abajo y `scroll_to_rect` competiría con él.
        let resetting = std::mem::take(&mut self.reset_scroll_requested);
        let need_scroll = !resetting && self.last_scrolled_display_row != target_display_row;
        // Se asigna siempre (no sólo si `need_scroll`) para que tras un reset
        // el frame siguiente no dispare un scroll fantasma.
        self.last_scrolled_display_row = target_display_row;

        let mut area = ScrollArea::vertical()
            .id_salt("clip_list_scroll")
            .auto_shrink([false, false]);
        if resetting {
            // El popup se oculta sin destruirse, así que el ScrollArea
            // conserva su offset entre aperturas. Al volver a mostrarse
            // forzamos el tope para no reabrir a mitad del listado.
            area = area.vertical_scroll_offset(0.0);
        }

        area.show_rows(ui, ROW_HEIGHT, rows.len(), |ui, row_range| {
            let mut selected_rect: Option<egui::Rect> = None;

            for row_idx in row_range.clone() {
                match &rows[row_idx] {
                    DisplayRow::DateHeader(label) => {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), ROW_HEIGHT),
                            Sense::hover(),
                        );
                        let inner = rect.shrink2(egui::vec2(8.0, 4.0));
                        let builder = UiBuilder::new()
                            .max_rect(inner)
                            .layout(Layout::left_to_right(Align::Center));
                        ui.scope_builder(builder, |ui| {
                            ui.label(RichText::new(*label).size(10.0).color(TEXT_MUTED).strong());
                        });
                    }
                    DisplayRow::Item(item_idx) => {
                        let item = &items[*item_idx];
                        let is_selected = self.selected_index == Some(*item_idx);
                        let title = title_override
                            .map(|f| f(item))
                            .unwrap_or_else(|| item.title.clone());
                        let row_top = ui.cursor().top();
                        // El hover sólo pinta realce (ver `render_item`); no
                        // mueve la selección. Mover la selección con el cursor
                        // arrastraba el scroll y hacía la lista inmanejable:
                        // se navega con flechas, rueda o barra lateral.
                        let (clicked, double_clicked, _hovered) =
                            self.render_item(ui, item, is_selected, &title);
                        if is_selected {
                            selected_rect = Some(egui::Rect::from_min_max(
                                egui::pos2(0.0, row_top),
                                egui::pos2(ui.available_width(), row_top + ROW_HEIGHT),
                            ));
                        }
                        if clicked || double_clicked {
                            self.selected_index = Some(*item_idx);
                        }
                        if double_clicked {
                            self.commit_requested = true;
                        } else if clicked {
                            self.click_to_edit_requested = true;
                        }
                    }
                }
            }

            if need_scroll {
                if let Some(rect) = selected_rect {
                    // Margen simétrico arriba y abajo de la fila elegida.
                    //
                    // Antes se apuntaba a un rect situado cuatro filas por
                    // debajo: bajando funcionaba porque iba por delante,
                    // pero subiendo ese punto ya estaba a la vista, así que
                    // no se desplazaba nada y la selección se escapaba por
                    // arriba. Con `Align::None` egui hace el mínimo scroll
                    // necesario, y un margen simétrico lo deja igual de
                    // cómodo en ambos sentidos.
                    let look = rect.expand2(egui::vec2(0.0, ROW_HEIGHT * 1.5));
                    ui.scroll_to_rect(look, None);
                }
            }
        });
    }

    fn render_item(
        &self,
        ui: &mut Ui,
        item: &ItemMeta,
        selected: bool,
        display_title: &str,
    ) -> (bool, bool, bool) {
        let available_w = ui.available_width();
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(available_w, ROW_HEIGHT), Sense::click());

        // Margen lateral para que el highlight respire (no toca los bordes
        // de la card contenedora).
        let row_rect = rect.shrink2(egui::vec2(4.0, 1.0));

        // Hover sutil cuando NO está seleccionado (cuando el hover-lock
        // impide que la selección siga al cursor).
        if !selected && response.hovered() {
            ui.painter()
                .rect_filled(row_rect, CornerRadius::same(ROW_RADIUS), ROW_HOVER);
        }
        if selected {
            ui.painter()
                .rect_filled(row_rect, CornerRadius::same(ROW_RADIUS), ROW_SELECTED);
            // Accent bar vertical a la izquierda — más visible (3px) y
            // con esquinas redondeadas al tono del fondo.
            let bar = egui::Rect::from_min_size(
                row_rect.left_top() + egui::vec2(0.0, 4.0),
                egui::vec2(3.0, row_rect.height() - 8.0),
            );
            ui.painter()
                .rect_filled(bar, CornerRadius::same(2), ACCENT_COLOR);
        }

        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let inner = rect.shrink2(egui::vec2(10.0, 2.0));
        let builder = UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(builder, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            match &item.content_type {
                ContentType::Image => {
                    let tam = egui::vec2(36.0, 24.0);
                    let miniatura = item
                        .file_path
                        .as_deref()
                        .and_then(|path| crate::image_cache::thumbnail(ui.ctx(), path, tam));
                    if let Some(tex) = miniatura {
                        ui.add(
                            egui::Image::from_texture(tex)
                                .fit_to_exact_size(tam)
                                .maintain_aspect_ratio(true)
                                .corner_radius(2),
                        );
                    } else {
                        ui.label(RichText::new(icons::IMAGE).size(14.0).color(ICON_COLOR));
                    }
                }
                ContentType::PlainText => {
                    ui.label(RichText::new(icons::TEXT).size(14.0).color(ICON_COLOR));
                }
                ContentType::Html => {
                    ui.label(RichText::new(icons::HTML).size(14.0).color(ICON_COLOR));
                }
                ContentType::VaultBlock => {
                    ui.label(RichText::new(icons::CODE).size(14.0).color(ICON_COLOR));
                }
            }
            ui.add_space(8.0);

            if item.pinned {
                ui.label(RichText::new(icons::PIN).size(12.0).color(TEXT_PINNED));
                ui.add_space(4.0);
            }

            let text_color = if item.pinned {
                TEXT_PINNED
            } else {
                TEXT_PRIMARY
            };
            let rendered = if display_title.is_empty() {
                "(vacío)".to_string()
            } else {
                truncate(display_title, 90)
            };
            let title_color = if display_title.is_empty() {
                TEXT_MUTED
            } else {
                text_color
            };
            let mut rt = RichText::new(rendered).size(12.5).color(title_color);
            ui.label(rt);

            let mut tag_clicked: Option<String> = None;
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let time_ago = format_time_ago(&item.created_at);
                ui.label(RichText::new(time_ago).size(10.5).color(TEXT_MUTED));
                ui.add_space(6.0);
                for tag in item.tags.iter().rev() {
                    if crate::tags::is_meta_tag(tag) {
                        continue;
                    }
                    if crate::tags::pill_small(ui, tag) {
                        tag_clicked = Some(tag.clone());
                    }
                    ui.add_space(3.0);
                }
            });
            if let Some(t) = tag_clicked {
                // Propaga hacia arriba
                // (se lee desde ItemList via clicked_tag)
                // Usa un marker data_mut para no romper la API del closure.
                ui.ctx().data_mut(|d| {
                    d.insert_temp::<String>(egui::Id::new("clicked_tag_relay"), t);
                });
            }
        });

        // Context menu (right-click)
        let item_id = item.id;
        let item_pinned = item.pinned;
        response.context_menu(|ui| {
            if ui.button(format!("{}  Copiar", icons::COPY)).clicked() {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(egui::Id::new("ctx_action"), ("copy", item_id));
                });
                ui.close();
            }
            let pin_label = if item_pinned { "Unpin" } else { "Pin" };
            if ui
                .button(format!("{}  {}", icons::PIN, pin_label))
                .clicked()
            {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(egui::Id::new("ctx_action"), ("pin", item_id));
                });
                ui.close();
            }
            ui.separator();
            if ui
                .button(
                    RichText::new(format!("{}  Eliminar", icons::TRASH)).color(tok::ACCENT_DANGER),
                )
                .clicked()
            {
                ui.ctx().data_mut(|d| {
                    d.insert_temp(egui::Id::new("ctx_action"), ("delete", item_id));
                });
                ui.close();
            }
        });

        (
            response.clicked(),
            response.double_clicked(),
            response.hovered(),
        )
    }
}

fn truncate(s: &str, max_chars: usize) -> String {
    if s.chars().count() <= max_chars {
        s.to_string()
    } else {
        let truncated: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{truncated}…")
    }
}

fn date_bucket(dt: &chrono::DateTime<chrono::Utc>) -> &'static str {
    let now = chrono::Utc::now();
    let d = now.signed_duration_since(*dt);
    let hours = d.num_hours();
    if hours < 24 {
        "HOY"
    } else if hours < 48 {
        "AYER"
    } else if d.num_days() < 7 {
        "ESTA SEMANA"
    } else if d.num_days() < 30 {
        "ESTE MES"
    } else {
        "ANTERIOR"
    }
}

fn format_time_ago(dt: &chrono::DateTime<chrono::Utc>) -> String {
    let now = chrono::Utc::now();
    let duration = now.signed_duration_since(*dt);

    if duration.num_seconds() < 60 {
        "now".to_string()
    } else if duration.num_minutes() < 60 {
        format!("{}m", duration.num_minutes())
    } else if duration.num_hours() < 24 {
        format!("{}h", duration.num_hours())
    } else {
        format!("{}d", duration.num_days())
    }
}
