//! Vista de Clipboard: búsqueda, filtros, lista y panel de detalle.
//!
//! Extraído de `app.rs` (HU-001 · F0.3) sin ningún cambio de comportamiento.
//! Es un submódulo de `app`, no un hermano: así conserva el acceso a los
//! campos privados de `OmniClipApp` sin tener que ampliar visibilidades.

use super::*;
use omniclip_shared::config as cfg_split;

/// Alto de la banda del separador. Suficiente para agarrarla con el ratón
/// sin robarle espacio visible a la lista ni al editor.
const SPLITTER_H: f32 = 6.0;

impl OmniClipApp {
    /// Separador arrastrable entre la lista y el editor (HU-001 · D3).
    ///
    /// La proporción se guarda en `[ui] list_split` al soltar, no en cada
    /// frame: arrastrar escribiría el TOML decenas de veces por segundo.
    /// Doble click restaura el 55/45 por defecto.
    fn ui_splitter(&mut self, ui: &mut egui::Ui, width: f32, content_h: f32) {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(width, SPLITTER_H), egui::Sense::click_and_drag());

        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
        }

        if resp.double_clicked() {
            self.config.ui.list_split = cfg_split::LIST_SPLIT_DEFAULT;
            self.config.save();
        } else if resp.dragged() && content_h > 1.0 {
            let delta = resp.drag_delta().y / content_h;
            self.config.ui.list_split = (self.config.ui.list_split + delta)
                .clamp(cfg_split::LIST_SPLIT_MIN, cfg_split::LIST_SPLIT_MAX);
        }
        // Persistimos solo al soltar.
        if resp.drag_stopped() {
            self.config.save();
        }

        // Una línea fina, más marcada cuando el ratón está encima: el
        // separador debe verse agarrable sin llamar la atención en reposo.
        let visible = if resp.hovered() || resp.dragged() {
            tok::ACCENT
        } else {
            tok::BORDER
        };
        let y = rect.center().y;
        ui.painter()
            .hline(rect.x_range(), y, egui::Stroke::new(1.0, visible));
    }

    #[allow(dead_code)]
    fn ui_placeholder(ui: &mut egui::Ui, title: &str, subtitle: &str) {
        ui.centered_and_justified(|ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(60.0);
                ui.label(
                    egui::RichText::new(title)
                        .size(20.0)
                        .strong()
                        .color(COL_TEXT),
                );
                ui.add_space(6.0);
                ui.label(egui::RichText::new(subtitle).size(13.0).color(COL_MUTED));
            });
        });
    }

    /// Único punto de entrada del módulo: lo llama `App::ui`. Las demás
    /// funciones de aquí siguen siendo privadas.
    pub(super) fn ui_single_panel(&mut self, ui: &mut egui::Ui) {
        let total_h = ui.available_height();
        let total_w = ui.available_width();
        // Mientras el overlay de búsqueda está abierto, el fondo muestra
        // clipboard (más útil como contexto que cualquier otra vista).
        let effective_view = if self.active_view == ActiveView::GlobalSearch {
            ActiveView::ClipboardOnly
        } else {
            self.active_view
        };
        match effective_view {
            ActiveView::ClipboardOnly => {
                ui.allocate_ui_with_layout(
                    Vec2::new(total_w, total_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_height(total_h);
                        egui::Frame::default()
                            .fill(COL_BG)
                            .inner_margin(Margin::symmetric(6, 4))
                            .show(ui, |ui| self.ui_clipboard_content(ui));
                    },
                );
            }
            ActiveView::NotesOnly => {
                ui.allocate_ui_with_layout(
                    Vec2::new(total_w, total_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        ui.set_max_height(total_h);
                        egui::Frame::default()
                            .fill(COL_BG)
                            .inner_margin(Margin::symmetric(6, 4))
                            .show(ui, |ui| self.notes.ui(ui));
                    },
                );
            }
            _ => {}
        }
    }

    fn ui_clipboard_content(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(icons::SEARCH)
                    .size(14.0)
                    .color(COL_MUTED),
            );
            let response = ui.add(
                egui::TextEdit::singleline(&mut self.search_query)
                    .hint_text("Search...")
                    .desired_width(ui.available_width() - 90.0),
            );
            if response.changed() {
                self.run_search(self.search_query.clone());
                self.item_list.reset_selection();
                self.item_list.select_first_if_any(&self.items);
            }
            if self.focus_search {
                response.request_focus();
                self.focus_search = false;
            }
            if ui
                .add(
                    egui::Button::new(
                        egui::RichText::new(format!("{} New", icons::PLUS))
                            .size(11.5)
                            .color(COL_TEXT),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(egui::Stroke::new(1.0, COL_HEADER_BORDER))
                    .corner_radius(egui::CornerRadius::same(4)),
                )
                .on_hover_text("Nuevo clip manual (Ctrl+N)")
                .clicked()
            {
                self.create_manual_clip();
            }
        });
        ui.add_space(2.0);

        // Chip de filtro activo (si hay)
        if let Some(tag) = self.filter_tag.clone() {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Filtrando por")
                        .size(11.5)
                        .color(COL_MUTED),
                );
                let (fg, bg) = crate::tags::colors_for(&tag);
                let frame_resp = egui::Frame::default()
                    .fill(bg)
                    .stroke(egui::Stroke::new(1.0, fg))
                    .corner_radius(egui::CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.label(egui::RichText::new(&tag).size(10.5).color(fg));
                        ui.label(egui::RichText::new("×").size(12.0).color(fg));
                    })
                    .response
                    .interact(egui::Sense::click());
                if frame_resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if frame_resp.clicked() {
                    self.filter_tag = None;
                }
            });
            ui.add_space(4.0);
        }

        // Lista filtrada: aplica filter_tag (click en pill) y smart_filter
        // (activity bar). Ambos se componen con AND.
        // Smart filter evaluado una sola vez en load_items_fast() contra el
        // contenido completo; no necesita cargar contenido en cada frame.
        let tag_filter = self.filter_tag.clone();
        let smart = self.smart_filter;
        let smart_label = smart.label();
        let items_slice = &self.items;
        let filtered_items: Vec<ItemMeta> = items_slice
            .iter()
            .filter(|it| match &tag_filter {
                Some(t) => it.tags.contains(t),
                None => true,
            })
            .filter(|it| {
                if smart == SmartFilter::None {
                    return true;
                }
                it.smart_categories.iter().any(|c| c == smart_label)
            })
            .cloned()
            .collect();

        // (El "list_hover_lock" desapareció junto con el hover que robaba la
        // selección: ya no hay nada que bloquear cuando el editor tiene foco.)

        let footer_h = 16.0;
        let content_h = (ui.available_height() - footer_h - 4.0).max(0.0);
        // Pre-load content for the selected item BEFORE any egui closure,
        // so StreamDeserializer disk I/O completes before the UI frame's
        // immutable borrows on self.
        let selected_meta = self.item_list.get_selected(&filtered_items).cloned();
        let selected_content = selected_meta.as_ref().map(|m| self.ensure_content(m.id));
        let show_preview = self.config.ui.show_preview;
        ui.allocate_ui_with_layout(
            Vec2::new(ui.available_width(), content_h),
            egui::Layout::top_down(egui::Align::Min),
            |ui| {
                ui.set_max_height(content_h);
                if show_preview {
                    let total_w = ui.available_width();
                    let split = self
                        .config
                        .ui
                        .list_split
                        .clamp(cfg_split::LIST_SPLIT_MIN, cfg_split::LIST_SPLIT_MAX);
                    let list_h = (content_h * split).max(120.0);
                    let detail_h = (content_h - list_h - SPLITTER_H).max(120.0);
                    let mut detail_action = crate::preview::DetailAction::None;

                    let preview_ref = &self.preview;
                    ui.allocate_ui_with_layout(
                        Vec2::new(total_w, list_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            self.item_list.ui_with_titles(ui, &filtered_items, |it| {
                                preview_ref.title_for(it)
                            });
                        },
                    );
                    self.ui_splitter(ui, total_w, content_h);
                    ui.allocate_ui_with_layout(
                        Vec2::new(total_w, detail_h),
                        egui::Layout::top_down(egui::Align::Min),
                        |ui| {
                            if let Some((meta, content)) =
                                selected_meta.as_ref().zip(selected_content.as_ref())
                            {
                                // Fade-in del contenido cuando cambia el clip.
                                // El Id incluye el meta.id → cada selección es
                                // una animación fresca arrancando en 0.
                                let anim_id = egui::Id::new(("clip_fade", meta.id));
                                let alpha = ui.ctx().animate_bool_with_time(anim_id, true, 0.18);
                                ui.scope(|ui| {
                                    ui.multiply_opacity(alpha);
                                    detail_action = self.preview.ui(ui, meta, content);
                                });
                            } else {
                                draw_empty_state(
                                    ui,
                                    crate::icons::CLIPBOARD,
                                    "Selecciona o crea un clip",
                                    "El contenido del portapapeles aparecerá aquí",
                                );
                            }
                        },
                    );
                    self.dispatch_detail_action(detail_action);
                } else {
                    egui::ScrollArea::vertical()
                        .id_salt("clip_list_scroll_only")
                        .auto_shrink([false, false])
                        .show(ui, |ui| self.item_list.ui(ui, &filtered_items));
                }
            },
        );

        // Drain relays: tag clicked + context menu action.
        if let Some(tag) = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<String>(egui::Id::new("clicked_tag_relay")))
        {
            self.filter_tag = Some(tag);
        }
        if let Some((kind, id)) = ui
            .ctx()
            .data_mut(|d| d.remove_temp::<(&'static str, uuid::Uuid)>(egui::Id::new("ctx_action")))
        {
            let socket = paths::ipc_socket_path();
            match kind {
                "copy" => {
                    if let Some(meta) = self.items.iter().find(|i| i.id == id) {
                        let content = self.ensure_content(meta.id);
                        Self::copy_to_clipboard(meta, &content);
                        let _ = ipc::send_command(&socket, DaemonCommand::Select { id: meta.id });
                        self.close_requested = true;
                    }
                }
                "pin" => {
                    let _ = ipc::send_command(&socket, DaemonCommand::TogglePin { id });
                    self.reload_items();
                }
                "delete" => {
                    let _ = ipc::send_command(&socket, DaemonCommand::Delete { id });
                    self.reload_items();
                }
                _ => {}
            }
        }

        ui.add_space(2.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(
                egui::RichText::new(
                    "Esc cerrar · Enter copiar · Flechas navegar · Ctrl+Shift+P pin · Ctrl+Shift+D borrar · Ctrl+P comandos",
                )
                .size(11.5)
                .color(Color32::from_gray(100)),
            );
        });
    }
}
