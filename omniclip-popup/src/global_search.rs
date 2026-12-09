//! Búsqueda global: consulta simultánea al daemon (clipboard) y al vault (notas).

use egui;
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Layout, Margin, RichText, ScrollArea, Sense, Stroke,
    Vec2,
};
use omniclip_shared::{
    ipc,
    models::{DaemonCommand, DaemonResponse, OmniItem},
    paths,
};
use std::path::{Path, PathBuf};

use crate::design as tok;
use crate::icons;

const COL_BG: Color32 = tok::BG_CONTENT;
const COL_PANEL: Color32 = tok::BG_PANEL;
const COL_HOVER: Color32 = tok::BG_HOVER;
const COL_BORDER: Color32 = tok::BORDER;
const COL_TEXT: Color32 = tok::TEXT;
const COL_MUTED: Color32 = tok::TEXT_MUTED;
const COL_BLUE: Color32 = tok::ACCENT;
const COL_YELLOW: Color32 = tok::ACCENT_WARNING;

const MAX_CLIP_RESULTS: usize = 25;
const MAX_NOTE_RESULTS: usize = 25;

#[derive(Debug, Clone)]
pub struct NoteMatch {
    pub path: PathBuf,
    pub display_name: String,
    pub line_number: usize,
    pub snippet: String,
}

pub enum GlobalSearchAction {
    None,
    OpenClipboardItem(uuid::Uuid),
    OpenNote(PathBuf),
}

pub struct GlobalSearch {
    query: String,
    clipboard_results: Vec<OmniItem>,
    note_results: Vec<NoteMatch>,
    vault_root: PathBuf,
    focus_input: bool,
    last_query: String,
    /// Índice seleccionado dentro de la lista combinada (clipboard primero,
    /// luego notes). None si no hay resultados.
    selected: Option<usize>,
    /// Si true, interpreta `query` como expresión regular (case-insensitive).
    /// Si la regex no compila, cae automáticamente a búsqueda literal.
    regex_mode: bool,
    /// Estado compilado de la regex (se recalcula al cambiar query/toggle).
    compiled_regex: Option<regex::Regex>,
    /// Marca si la última regex falló al compilar (para mostrar warning UI).
    regex_error: Option<String>,
}

impl GlobalSearch {
    pub fn new() -> Self {
        let vault_root = PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join(".local/share/omniclip/vault");
        Self {
            query: String::new(),
            clipboard_results: Vec::new(),
            note_results: Vec::new(),
            vault_root,
            focus_input: true,
            last_query: String::new(),
            selected: None,
            regex_mode: false,
            compiled_regex: None,
            regex_error: None,
        }
    }

    fn total_results(&self) -> usize {
        self.clipboard_results.len() + self.note_results.len()
    }

    fn move_selection(&mut self, delta: isize) {
        let total = self.total_results();
        if total == 0 {
            self.selected = None;
            return;
        }
        let cur = self.selected.unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(total as isize) as usize;
        self.selected = Some(next);
    }

    fn selected_action(&self) -> Option<GlobalSearchAction> {
        let idx = self.selected?;
        let clip_len = self.clipboard_results.len();
        if idx < clip_len {
            Some(GlobalSearchAction::OpenClipboardItem(
                self.clipboard_results[idx].id,
            ))
        } else {
            let note_idx = idx - clip_len;
            self.note_results
                .get(note_idx)
                .map(|n| GlobalSearchAction::OpenNote(n.path.clone()))
        }
    }

    pub fn request_focus(&mut self) {
        self.focus_input = true;
    }

    fn run_search(&mut self) {
        let q = self.query.trim().to_string();
        if q == self.last_query {
            return;
        }
        self.last_query = q.clone();
        if q.is_empty() {
            self.clipboard_results.clear();
            self.note_results.clear();
            self.selected = None;
            self.compiled_regex = None;
            self.regex_error = None;
            return;
        }

        // Compila regex si está el modo activado. Falla silenciosa → fallback
        // a búsqueda literal.
        self.compiled_regex = None;
        self.regex_error = None;
        if self.regex_mode {
            match regex::RegexBuilder::new(&q).case_insensitive(true).build() {
                Ok(r) => self.compiled_regex = Some(r),
                Err(e) => self.regex_error = Some(format!("{e}")),
            }
        }

        // Clipboard: si hay regex válida filtramos localmente (el daemon hace
        // fuzzy); si no, delegamos al daemon como siempre.
        let socket = paths::ipc_socket_path();
        self.clipboard_results = if let Some(re) = &self.compiled_regex {
            match ipc::send_command(&socket, DaemonCommand::GetAll) {
                Ok(DaemonResponse::Items(items)) => items
                    .into_iter()
                    .filter(|it| re.is_match(&it.content) || re.is_match(&it.title))
                    .take(MAX_CLIP_RESULTS)
                    .collect(),
                _ => Vec::new(),
            }
        } else {
            match ipc::send_command(&socket, DaemonCommand::Search { query: q.clone() }) {
                Ok(DaemonResponse::Items(items)) => {
                    items.into_iter().take(MAX_CLIP_RESULTS).collect()
                }
                _ => Vec::new(),
            }
        };

        // Notes: regex si está disponible, si no, substring case-insensitive.
        self.note_results = match &self.compiled_regex {
            Some(re) => Self::search_notes_regex(&self.vault_root, re),
            None => Self::search_notes(&self.vault_root, &q),
        };

        self.selected = if self.total_results() > 0 {
            Some(0)
        } else {
            None
        };
    }

    fn search_notes_regex(root: &Path, re: &regex::Regex) -> Vec<NoteMatch> {
        let mut results = Vec::new();
        Self::walk_and_grep_regex(root, root, re, &mut results);
        results.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        });
        results.truncate(MAX_NOTE_RESULTS);
        results
    }

    fn walk_and_grep_regex(root: &Path, dir: &Path, re: &regex::Regex, out: &mut Vec<NoteMatch>) {
        if out.len() >= MAX_NOTE_RESULTS * 2 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                Self::walk_and_grep_regex(root, &path, re, out);
                continue;
            }
            if path.extension().map(|e| e != "md").unwrap_or(true) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            let name_match = re.is_match(&name);
            for (idx, line) in content.lines().enumerate() {
                if re.is_match(line) {
                    let display_name = path
                        .strip_prefix(root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .into_owned();
                    out.push(NoteMatch {
                        path: path.clone(),
                        display_name,
                        line_number: idx + 1,
                        snippet: line.trim().chars().take(120).collect(),
                    });
                    if out.len() >= MAX_NOTE_RESULTS * 2 {
                        return;
                    }
                    break;
                }
            }
            if name_match && !out.iter().any(|r| r.path == path) {
                let display_name = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned();
                out.push(NoteMatch {
                    path: path.clone(),
                    display_name,
                    line_number: 0,
                    snippet: String::new(),
                });
            }
        }
    }

    fn search_notes(root: &Path, query: &str) -> Vec<NoteMatch> {
        let query_lower = query.to_lowercase();
        let mut results = Vec::new();
        Self::walk_and_grep(root, root, &query_lower, &mut results);
        results.sort_by(|a, b| {
            a.display_name
                .to_lowercase()
                .cmp(&b.display_name.to_lowercase())
        });
        results.truncate(MAX_NOTE_RESULTS);
        results
    }

    fn walk_and_grep(root: &Path, dir: &Path, query_lower: &str, out: &mut Vec<NoteMatch>) {
        if out.len() >= MAX_NOTE_RESULTS * 2 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                Self::walk_and_grep(root, &path, query_lower, out);
                continue;
            }
            if path.extension().map(|e| e != "md").unwrap_or(true) {
                continue;
            }
            let Ok(content) = std::fs::read_to_string(&path) else {
                continue;
            };
            // Match en el nombre de archivo también
            let name_match = name.to_lowercase().contains(query_lower);
            for (idx, line) in content.lines().enumerate() {
                if line.to_lowercase().contains(query_lower) {
                    let display_name = path
                        .strip_prefix(root)
                        .unwrap_or(&path)
                        .to_string_lossy()
                        .into_owned();
                    out.push(NoteMatch {
                        path: path.clone(),
                        display_name,
                        line_number: idx + 1,
                        snippet: line.trim().chars().take(120).collect(),
                    });
                    if out.len() >= MAX_NOTE_RESULTS * 2 {
                        return;
                    }
                    break; // un match por archivo
                }
            }
            // Si no hubo match en contenido pero sí en nombre, registrar
            if name_match && !out.iter().any(|r| r.path == path) {
                let display_name = path
                    .strip_prefix(root)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .into_owned();
                out.push(NoteMatch {
                    path: path.clone(),
                    display_name,
                    line_number: 0,
                    snippet: String::new(),
                });
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) -> GlobalSearchAction {
        let mut action = GlobalSearchAction::None;

        // Atajos: flechas mueven selección, Enter activa, incluso mientras
        // el input de búsqueda tiene foco.
        let total = self.total_results();
        if total > 0 {
            ui.ctx().input(|i| {
                if i.key_pressed(egui::Key::ArrowDown) {
                    self.move_selection(1);
                }
                if i.key_pressed(egui::Key::ArrowUp) {
                    self.move_selection(-1);
                }
            });
            if ui.ctx().input(|i| i.key_pressed(egui::Key::Enter)) {
                if let Some(a) = self.selected_action() {
                    action = a;
                }
            }
        }

        egui::Frame::default()
            .fill(COL_BG)
            .inner_margin(Margin::same(12))
            .show(ui, |ui| {
                ui.set_min_height(ui.available_height());

                // Search input
                egui::Frame::default()
                    .fill(COL_PANEL)
                    .stroke(Stroke::new(1.0, COL_BORDER))
                    .corner_radius(6)
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(icons::SEARCH).size(14.0).color(COL_MUTED));
                            ui.add_space(4.0);
                            let hint = if self.regex_mode {
                                "Regex… (ej. TODO\\(.+\\))"
                            } else {
                                "Buscar en clipboard y notas…"
                            };
                            let resp = ui.add(
                                egui::TextEdit::singleline(&mut self.query)
                                    .frame(false)
                                    .hint_text(hint)
                                    .desired_width(ui.available_width() - 60.0),
                            );
                            crate::palette::keep_arrows(ui, &resp);
                            if self.focus_input {
                                resp.request_focus();
                                self.focus_input = false;
                            }
                            if resp.changed() {
                                self.run_search();
                            }
                            // Toggle .* → modo regex
                            let re_color = if self.regex_mode { COL_BLUE } else { COL_MUTED };
                            let re_btn = ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(".*").size(12.0).monospace().color(re_color),
                                    )
                                    .fill(if self.regex_mode {
                                        tok::BORDER
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::new(
                                        1.0,
                                        if self.regex_mode {
                                            COL_BLUE
                                        } else {
                                            COL_BORDER
                                        },
                                    ))
                                    .corner_radius(4),
                                )
                                .on_hover_text("Modo regex (case-insensitive)");
                            if re_btn.clicked() {
                                self.regex_mode = !self.regex_mode;
                                self.last_query.clear();
                                self.run_search();
                            }
                        });
                        if let Some(err) = &self.regex_error {
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(format!("Regex inválida: {err}"))
                                    .size(10.5)
                                    .color(COL_YELLOW),
                            );
                        }
                    });

                ui.add_space(10.0);

                ScrollArea::vertical()
                    .id_salt("global_search_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.query.trim().is_empty() {
                            Self::empty_state(ui);
                            return;
                        }
                        if self.clipboard_results.is_empty() && self.note_results.is_empty() {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(format!("Sin resultados para «{}»", self.query))
                                        .size(12.0)
                                        .color(COL_MUTED),
                                );
                            });
                            return;
                        }

                        let clip_len = self.clipboard_results.len();

                        if !self.clipboard_results.is_empty() {
                            Self::section_header(
                                ui,
                                icons::CLIPBOARD,
                                "CLIPBOARD",
                                self.clipboard_results.len(),
                            );
                            ui.add_space(4.0);
                            let results = self.clipboard_results.clone();
                            for (i, item) in results.into_iter().enumerate() {
                                let is_sel = self.selected == Some(i);
                                if Self::render_clip_row(ui, &item, is_sel) {
                                    action = GlobalSearchAction::OpenClipboardItem(item.id);
                                }
                            }
                            ui.add_space(8.0);
                        }

                        if !self.note_results.is_empty() {
                            Self::section_header(
                                ui,
                                icons::NOTES,
                                "NOTES",
                                self.note_results.len(),
                            );
                            ui.add_space(4.0);
                            let results = self.note_results.clone();
                            for (i, note) in results.into_iter().enumerate() {
                                let is_sel = self.selected == Some(clip_len + i);
                                if Self::render_note_row(ui, &note, is_sel) {
                                    action = GlobalSearchAction::OpenNote(note.path);
                                }
                            }
                        }
                    });
            });

        action
    }

    fn empty_state(ui: &mut egui::Ui) {
        ui.add_space(40.0);
        ui.vertical_centered(|ui| {
            ui.label(
                RichText::new(icons::SEARCH)
                    .size(40.0)
                    .color(COL_MUTED),
            );
            ui.add_space(8.0);
            ui.label(
                RichText::new("Búsqueda Global")
                    .size(16.0)
                    .strong()
                    .color(COL_TEXT),
            );
            ui.add_space(4.0);
            ui.label(
                RichText::new("Escribe para buscar simultáneamente en tu historial del portapapeles y en todas tus notas markdown del vault.")
                    .size(11.5)
                    .color(COL_MUTED),
            );
        });
    }

    fn section_header(ui: &mut egui::Ui, icon: &str, label: &str, count: usize) {
        ui.horizontal(|ui| {
            ui.label(RichText::new(icon).size(12.0).color(COL_BLUE));
            ui.add_space(4.0);
            ui.label(RichText::new(label).size(10.5).strong().color(COL_MUTED));
            ui.add_space(4.0);
            ui.label(
                RichText::new(format!("{count}"))
                    .size(10.0)
                    .color(COL_MUTED),
            );
        });
    }

    fn render_clip_row(ui: &mut egui::Ui, item: &OmniItem, selected: bool) -> bool {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::click());
        let fill = if selected {
            tok::BG_SELECTED
        } else if resp.hovered() {
            COL_HOVER
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::same(3), fill);
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        let inner = rect.shrink2(Vec2::new(8.0, 3.0));
        let builder = egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(builder, |ui| {
            let icon = match item.content_type {
                omniclip_shared::models::ContentType::PlainText => icons::TEXT,
                omniclip_shared::models::ContentType::Html => icons::HTML,
                omniclip_shared::models::ContentType::Image => icons::IMAGE,
                omniclip_shared::models::ContentType::VaultBlock => icons::CODE,
            };
            ui.label(RichText::new(icon).size(13.0).color(COL_BLUE));
            ui.add_space(6.0);
            if item.pinned {
                ui.label(RichText::new(icons::PIN).size(11.0).color(COL_YELLOW));
                ui.add_space(4.0);
            }
            let title = if item.title.chars().count() > 80 {
                let t: String = item.title.chars().take(79).collect();
                format!("{t}…")
            } else {
                item.title.clone()
            };
            ui.add(egui::Label::new(RichText::new(title).size(12.0).color(COL_TEXT)).truncate());
        });
        resp.clicked()
    }

    fn render_note_row(ui: &mut egui::Ui, note: &NoteMatch, selected: bool) -> bool {
        let row_h = if note.snippet.is_empty() { 26.0 } else { 40.0 };
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), row_h), Sense::click());
        let fill = if selected {
            tok::BG_SELECTED
        } else if resp.hovered() {
            COL_HOVER
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::same(3), fill);
        }
        let inner = rect.shrink2(Vec2::new(8.0, 4.0));
        let builder = egui::UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::top_down(Align::Min));
        ui.scope_builder(builder, |ui| {
            // Forzamos truncate en los labels para que snippets o paths
            // muy largos (tokens JWT, URLs gigantes) no empujen el ancho
            // del modal — quedan con `…` respetando el UI.
            ui.horizontal(|ui| {
                ui.label(RichText::new(icons::FILE).size(12.0).color(COL_MUTED));
                ui.add_space(5.0);
                ui.add(
                    egui::Label::new(RichText::new(&note.display_name).size(12.0).color(COL_TEXT))
                        .truncate(),
                );
                if note.line_number > 0 {
                    ui.label(
                        RichText::new(format!("L{}", note.line_number))
                            .size(9.5)
                            .color(COL_MUTED),
                    );
                }
            });
            if !note.snippet.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(17.0);
                    ui.add(
                        egui::Label::new(
                            RichText::new(&note.snippet)
                                .size(10.5)
                                .color(COL_MUTED)
                                .italics(),
                        )
                        .truncate(),
                    );
                });
            }
        });
        resp.clicked()
    }
}
