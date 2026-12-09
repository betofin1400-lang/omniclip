use egui::{Color32, CornerRadius, Frame, Margin, RichText, ScrollArea, Stroke, TextEdit, Ui};
use omniclip_shared::models::{ContentType, ItemMeta};
use std::time::{Duration, Instant};
use uuid::Uuid;

use crate::design as tok;
use crate::{icons, tags};

const COL_BG: Color32 = tok::BG_PANEL;
const COL_BORDER: Color32 = tok::BORDER;
const COL_TEXT: Color32 = tok::TEXT;
const COL_MUTED: Color32 = tok::TEXT_MUTED;
const COL_BLUE: Color32 = tok::ACCENT;
const COL_YELLOW: Color32 = tok::ACCENT_WARNING;
const COL_RED: Color32 = tok::ACCENT_DANGER;
const COL_GREEN: Color32 = tok::ACCENT_SUCCESS;
const COL_TOOLBAR_BG: Color32 = tok::BG_PANEL;
const COL_HOVER: Color32 = tok::BG_HOVER;

/// Cambios no guardados se descartan pasado este tiempo.
const EDIT_TIMEOUT: Duration = Duration::from_secs(300);
/// Alto de la barra de metadatos (HU-001 · CA2).
const META_BAR_H: f32 = 34.0;

pub enum DetailAction {
    None,
    /// Copiar al clipboard. Si hay buffer dirty, se usa; si no, el contenido original.
    Copy,
    /// Copiar al clipboard quitando saltos de línea (para pegar comandos
    /// sin autoejecutar al final).
    CopyNoNewline,
    TogglePin,
    Delete,
    UpdateContent {
        id: Uuid,
        content: String,
    },
    SetTags {
        id: Uuid,
        tags: Vec<String>,
    },
    /// Abrir modal con el payload del JWT decodificado (visualización).
    ShowJwtPayload {
        pretty_json: String,
    },
}

/// Por encima de este tamaño el texto no se carga en el editor: se muestra una
/// vista parcial de solo lectura. El editor (TextEdit + resaltado de sintaxis)
/// convierte cada carácter en geometría: un clip de 1,4 MB costaba 300-560 MB
/// de RAM que además glibc no devolvía. Copiar sigue usando el texto completo
/// (sin buffer, `effective_text_for` devuelve `content` tal cual).
const LIMITE_EDITOR_BYTES: usize = 64 * 1024;

/// ¿Este contenido se puede cargar en el editor?
fn cabe_en_editor(content: &str) -> bool {
    content.len() <= LIMITE_EDITOR_BYTES
}

/// Prefijo de `content` de como mucho `LIMITE_EDITOR_BYTES`, cortado en el
/// último salto de línea (o en un límite de carácter UTF-8 si no hay).
fn prefijo_visible(content: &str) -> &str {
    if content.len() <= LIMITE_EDITOR_BYTES {
        return content;
    }
    let mut fin = LIMITE_EDITOR_BYTES;
    while !content.is_char_boundary(fin) {
        fin -= 1;
    }
    match content[..fin].rfind('\n') {
        Some(nl) if nl > fin / 2 => &content[..nl],
        _ => &content[..fin],
    }
}

fn tam_legible(bytes: usize) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    } else {
        format!("{} KB", bytes / 1024)
    }
}

struct BufferState {
    item_id: Uuid,
    original: String,
    edited: String,
    started_at: Instant,
    focus_next_frame: bool,
    syntax_cache: crate::syntax::SyntaxCache,
}

impl BufferState {
    fn is_dirty(&self) -> bool {
        self.edited != self.original
    }

    fn new(item_id: Uuid, content: &str) -> Self {
        Self {
            item_id,
            original: content.to_string(),
            edited: content.to_string(),
            started_at: Instant::now(),
            focus_next_frame: false,
            syntax_cache: Default::default(),
        }
    }
}

/// Heurística barata: texto que luce como JSON/arr/obj.
fn looks_like_json(s: &str) -> bool {
    let t = s.trim_start();
    let first = t.chars().next();
    let last = s.trim_end().chars().last();
    matches!(first, Some('{') | Some('['))
        && matches!(last, Some('}') | Some(']'))
        && (t.contains("\":") || t.contains("\": "))
}

/// Intenta parsear `input` como JSON y devolverlo pretty-printed (2 espacios).
/// Si no parsea, devuelve None (no mutamos nada).
fn try_format_json(input: &str) -> Option<String> {
    let value: serde_json::Value = serde_json::from_str(input).ok()?;
    serde_json::to_string_pretty(&value).ok()
}

struct TagEditState {
    item_id: Uuid,
    input: String,
    focus_next_frame: bool,
}

pub struct ItemPreview {
    buffer: Option<BufferState>,
    adding_tag: Option<TagEditState>,
    /// Pendiente de enfocar el editor del próximo render. Se consume al
    /// dibujar el TextEdit. Sobrevive al reconcile (al crear un clip nuevo,
    /// el buffer se recrea pero este flag persiste).
    focus_editor_pending: bool,
    /// Acción emitida por reconcile (auto-save al cambiar de clip).
    /// Se drena en el próximo `ui()`.
    pending_action: Option<DetailAction>,
    /// IDs de clips creados manualmente con contenido vacío. Si el usuario
    /// escribe algo y cambia de selección → auto-save. Si no escribe nada
    /// en 60s → auto-delete.
    new_empty_clips: Vec<Uuid>,
}

impl ItemPreview {
    pub fn new() -> Self {
        Self {
            buffer: None,
            adding_tag: None,
            focus_editor_pending: false,
            pending_action: None,
            new_empty_clips: Vec::new(),
        }
    }

    /// Marca un id como "clip nuevo vacío" para seguir su ciclo auto-save/delete.
    pub fn track_new_empty_clip(&mut self, id: Uuid) {
        if !self.new_empty_clips.contains(&id) {
            self.new_empty_clips.push(id);
        }
    }

    /// Si el usuario editó un clip nuevo-vacío, retorna la primera línea como título sugerido.
    pub fn title_for(&self, item: &ItemMeta) -> String {
        if let Some(b) = &self.buffer {
            if b.item_id == item.id && b.edited != b.original && !b.edited.is_empty() {
                let first = b
                    .edited
                    .lines()
                    .next()
                    .unwrap_or("")
                    .chars()
                    .take(60)
                    .collect::<String>();
                return first;
            }
        }
        item.title.clone()
    }

    /// Verifica si el clip nuevo-vacío actual lleva >60s sin escribirse.
    /// Retorna Some(id) si debe borrarse.
    pub fn drain_stale_empty(&mut self, items: &[ItemMeta]) -> Option<Uuid> {
        let now = Instant::now();
        // El tracking vive en el buffer: started_at + original=="" + edited=="".
        if let Some(b) = &self.buffer {
            if self.new_empty_clips.contains(&b.item_id)
                && b.original.is_empty()
                && b.edited.is_empty()
                && now.duration_since(b.started_at) > Duration::from_secs(60)
            {
                let id = b.item_id;
                self.new_empty_clips.retain(|x| *x != id);
                return Some(id);
            }
        }
        // Limpiar IDs que ya no existen en items.
        self.new_empty_clips
            .retain(|id| items.iter().any(|it| it.id == *id));
        None
    }

    /// Pedido del panel: enfocar el editor en el próximo frame
    /// (tras crear un clip nuevo o comando Nuevo clip).
    pub fn request_editor_focus(&mut self) {
        self.focus_editor_pending = true;
    }

    pub fn editor_has_focus(&self, ctx: &egui::Context) -> bool {
        let Some(buf) = &self.buffer else {
            return false;
        };
        let id = egui::Id::new(("clip_editor", buf.item_id));
        ctx.memory(|m| m.focused() == Some(id))
    }

    /// Devuelve el contenido efectivo a copiar: buffer editado o original.
    /// Recibe meta + content por separado, sin clonar en hot path.
    pub fn effective_text_for(&self, meta: &ItemMeta, content: &str) -> String {
        match &self.buffer {
            Some(b) if b.item_id == meta.id => {
                if b.is_dirty() {
                    b.edited.clone()
                } else {
                    content.to_string()
                }
            }
            _ => content.to_string(),
        }
    }

    fn reconcile_with_meta(&mut self, meta: &ItemMeta, content: &str) {
        let editable = is_editable(&meta.content_type) && cabe_en_editor(content);

        // Texto demasiado grande para el editor: sin buffer (vista parcial de
        // solo lectura). Así `effective_text_for` copia siempre el contenido
        // completo y nunca la parte visible.
        if !editable
            && self
                .buffer
                .as_ref()
                .is_some_and(|b| b.item_id == meta.id && !b.is_dirty())
        {
            self.buffer = None;
        }

        if let Some(b) = &self.buffer {
            if b.is_dirty() && b.started_at.elapsed() > EDIT_TIMEOUT {
                self.buffer = None;
            }
        }

        // Defensa anti "trampa del primer frame": si el buffer ya es del item
        // actual, no está dirty, y ahora llegó contenido real distinto del
        // original cacheado (típicamente: original=="" y content="texto"),
        // sincronizamos in-place sin recrear BufferState — preserva
        // syntax_cache y started_at.
        if let Some(b) = self.buffer.as_mut() {
            if b.item_id == meta.id && !b.is_dirty() && !content.is_empty() && b.original != content
            {
                b.original = content.to_string();
                b.edited = content.to_string();
                if let Some(s) = &self.adding_tag {
                    if s.item_id != meta.id {
                        self.adding_tag = None;
                    }
                }
                return;
            }
        }

        match &self.buffer {
            None if editable => {
                self.buffer = Some(BufferState::new(meta.id, content));
            }
            Some(b) if b.item_id != meta.id => {
                if self.new_empty_clips.contains(&b.item_id)
                    && b.original.is_empty()
                    && !b.edited.is_empty()
                {
                    self.pending_action = Some(DetailAction::UpdateContent {
                        id: b.item_id,
                        content: b.edited.clone(),
                    });
                    self.new_empty_clips.retain(|x| *x != b.item_id);
                }
                if editable {
                    self.buffer = Some(BufferState::new(meta.id, content));
                } else {
                    self.buffer = None;
                }
            }
            Some(b) if !b.is_dirty() && b.original != content => {
                self.buffer = Some(BufferState::new(meta.id, content));
            }
            _ => {}
        }
        if let Some(s) = &self.adding_tag {
            if s.item_id != meta.id {
                self.adding_tag = None;
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, meta: &ItemMeta, content: &str) -> DetailAction {
        self.reconcile_with_meta(meta, content);
        if let Some(a) = self.pending_action.take() {
            self.render_shell_only(ui, meta);
            return a;
        }
        let mut action = DetailAction::None;

        Frame::default()
            .fill(COL_BG)
            .stroke(Stroke::new(1.0, COL_BORDER))
            .inner_margin(Margin::same(0))
            .corner_radius(CornerRadius::same(6))
            .show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                action = self.render(ui, meta, content);
            });

        action
    }

    fn render_shell_only(&mut self, ui: &mut Ui, meta: &ItemMeta) {
        Frame::default()
            .fill(COL_BG)
            .stroke(Stroke::new(1.0, COL_BORDER))
            .inner_margin(Margin::same(0))
            .corner_radius(CornerRadius::same(6))
            .show(ui, |ui| {
                ui.set_min_height(ui.available_height());
                self.render_header(ui, meta);
            });
    }

    fn render(&mut self, ui: &mut Ui, meta: &ItemMeta, content: &str) -> DetailAction {
        let mut action = DetailAction::None;

        // Una sola banda en lugar de toolbar + cabecera + etiquetas (CA2).
        self.render_meta_bar(ui, meta, content, &mut action);
        ui.add_space(2.0);

        Frame::default()
            .inner_margin(Margin::symmetric(10, 4))
            .show(ui, |ui| {
                if let Some(a) = self.render_body(ui, meta, content) {
                    action = a;
                }
            });

        action
    }

    /// Barra de metadatos: una sola banda con tipo, fecha, tamaño, etiquetas
    /// y acciones (HU-001 · CA2).
    ///
    /// Sustituye a las tres filas apiladas que había antes (toolbar, cabecera
    /// y etiquetas), que se comían ~100 px de alto. El título no se repite
    /// aquí: ya está en la fila seleccionada de la lista, justo encima.
    fn render_meta_bar(
        &mut self,
        ui: &mut Ui,
        meta: &ItemMeta,
        content: &str,
        action: &mut DetailAction,
    ) {
        Frame::default()
            .fill(COL_TOOLBAR_BG)
            .inner_margin(Margin::symmetric(8, 0))
            .show(ui, |ui| {
                // Altura exacta, no `horizontal_centered`: ese layout se come
                // todo el alto disponible para centrar en él, lo que dejaba la
                // banda flotando a media altura y sin sitio para el contenido.
                let bar = egui::Vec2::new(ui.available_width(), META_BAR_H);
                ui.allocate_ui_with_layout(
                    bar,
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| {
                        self.meta_bar_identity(ui, meta, content);
                        // Las acciones se alinean a la derecha y consumen el
                        // espacio sobrante; las etiquetas rellenan lo que quede.
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            self.meta_bar_actions(ui, meta, content, action);
                            self.meta_bar_tags(ui, meta, action);
                        });
                    },
                );
            });
    }

    /// Bloque izquierdo: qué es el clip y cuándo llegó.
    fn meta_bar_identity(&self, ui: &mut Ui, meta: &ItemMeta, content: &str) {
        let type_icon = match meta.content_type {
            ContentType::PlainText => icons::TEXT,
            ContentType::Html => icons::HTML,
            ContentType::Image => icons::IMAGE,
            ContentType::VaultBlock => icons::CODE,
        };
        ui.label(RichText::new(type_icon).size(13.0).color(COL_BLUE));
        if meta.pinned {
            ui.label(RichText::new(icons::PIN).size(10.5).color(COL_YELLOW));
        }
        ui.label(
            RichText::new(format_meta_stamp(meta, content))
                .size(10.5)
                .color(COL_MUTED),
        );
    }

    fn meta_bar_actions(
        &mut self,
        ui: &mut Ui,
        meta: &ItemMeta,
        content: &str,
        action: &mut DetailAction,
    ) {
        let copy = ui.add(
            egui::Button::new(RichText::new(icons::COPY).size(13.0).color(Color32::WHITE))
                .fill(COL_BLUE)
                .corner_radius(CornerRadius::same(tok::R_LG)),
        );
        if copy.on_hover_text("Copiar y cerrar (Enter)").clicked() {
            *action = DetailAction::Copy;
        }

        ui.add_space(4.0);
        if tool_button_colored(ui, icons::TRASH, "Eliminar", COL_RED) {
            *action = DetailAction::Delete;
        }
        let pin_color = if meta.pinned { COL_YELLOW } else { COL_MUTED };
        if tool_button_colored(
            ui,
            icons::PIN,
            if meta.pinned { "Unpin" } else { "Pin" },
            pin_color,
        ) {
            *action = DetailAction::TogglePin;
        }

        // Acciones que solo aplican a cierto contenido. Aparecen a la
        // izquierda de las fijas para que estas no bailen de sitio.
        // Solo para textos que caben en el editor: evita clonar 1 MB por
        // frame y que "Formatear JSON" meta un texto enorme en el editor.
        let current_text: Option<String> = {
            let t: &str = self
                .buffer
                .as_ref()
                .map(|b| b.edited.as_str())
                .unwrap_or(content);
            cabe_en_editor(t).then(|| t.to_string())
        };
        if let Some(current_text) = current_text {
            if looks_like_json(&current_text) && tool_button(ui, icons::CODE, "Formatear JSON") {
                if let Some(pretty) = try_format_json(&current_text) {
                    let buf = self
                        .buffer
                        .get_or_insert_with(|| BufferState::new(meta.id, &current_text));
                    buf.edited = pretty;
                }
            }
            if crate::smart_views::is_jwt(&current_text)
                && tool_button(ui, icons::KEY, "Decodificar JWT")
            {
                if let Some(p) = crate::smart_views::decode_jwt_payload(&current_text) {
                    *action = DetailAction::ShowJwtPayload { pretty_json: p };
                }
            }
            let has_newlines = current_text.contains('\n');
            if has_newlines
                && current_text.len() < 4096
                && tool_button(ui, icons::TEXT, "Copiar sin salto de línea")
            {
                *action = DetailAction::CopyNoNewline;
            }
        }

        // Estado de edición sin guardar, en corto: el aviso completo con
        // cuenta atrás no cabe en una banda de 34 px.
        if self.buffer.as_ref().is_some_and(|b| b.is_dirty()) {
            ui.add_space(4.0);
            let tip = self
                .buffer
                .as_ref()
                .map(|b| {
                    let left = EDIT_TIMEOUT
                        .checked_sub(b.started_at.elapsed())
                        .unwrap_or_default();
                    format!(
                        "Sin guardar · se descarta en {:02}:{:02}",
                        left.as_secs() / 60,
                        left.as_secs() % 60
                    )
                })
                .unwrap_or_default();
            ui.label(RichText::new("●").size(10.0).color(COL_YELLOW))
                .on_hover_text(tip);
        }
    }

    fn render_header(&self, ui: &mut Ui, meta: &ItemMeta) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            let type_icon = match meta.content_type {
                ContentType::PlainText => icons::TEXT,
                ContentType::Html => icons::HTML,
                ContentType::Image => icons::IMAGE,
                ContentType::VaultBlock => icons::CODE,
            };
            ui.label(RichText::new(type_icon).size(14.0).color(COL_BLUE));
            ui.label(
                RichText::new(truncate(&meta.title, 80))
                    .size(13.0)
                    .strong()
                    .color(COL_TEXT),
            );
            if meta.pinned {
                ui.label(RichText::new(icons::PIN).size(11.0).color(COL_YELLOW));
            }
        });
    }

    /// Etiquetas dentro de la barra. Se pintan en orden inverso porque el
    /// layout es `right_to_left`, de modo que en pantalla se leen igual que
    /// antes. Sin `wrapped`: la banda es de una sola línea; si no caben, el
    /// gestor de tags sigue siendo la vía completa.
    fn meta_bar_tags(&mut self, ui: &mut Ui, meta: &ItemMeta, action: &mut DetailAction) {
        let mut tags_after: Option<Vec<String>> = None;

        let btn = ui
            .add(
                egui::Button::new(RichText::new(icons::PLUS).size(10.5).color(COL_MUTED))
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0, COL_BORDER))
                    .corner_radius(CornerRadius::same(10)),
            )
            .on_hover_text("Añadir etiqueta");
        let popup_id = egui::Id::new(("tag_picker", meta.id));
        if btn.clicked() {
            ui.memory_mut(|m: &mut egui::Memory| m.toggle_popup(popup_id));
        }
        egui::popup_below_widget(
            ui,
            popup_id,
            &btn,
            egui::PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_min_width(180.0);
                let available: Vec<crate::tags::TagDef> = tags::all_tags()
                    .into_iter()
                    .filter(|t| !meta.tags.contains(&t.name) && !tags::is_meta_tag(&t.name))
                    .collect();
                if available.is_empty() {
                    ui.label(
                        RichText::new("Todas las etiquetas aplicadas")
                            .size(11.0)
                            .color(COL_MUTED),
                    );
                } else {
                    for t in &available {
                        let (fg, _) = tags::colors_for(&t.name);
                        if ui
                            .add(
                                egui::Button::new(RichText::new(&t.name).size(11.5).color(fg))
                                    .fill(Color32::TRANSPARENT)
                                    .stroke(Stroke::new(1.0, fg.linear_multiply(0.3)))
                                    .corner_radius(CornerRadius::same(10)),
                            )
                            .clicked()
                        {
                            let mut new_tags = meta.tags.clone();
                            new_tags.push(t.name.clone());
                            tags_after = Some(new_tags);
                            ui.memory_mut(|m: &mut egui::Memory| m.close_popup(popup_id));
                        }
                        ui.add_space(2.0);
                    }
                }
                ui.separator();
                if ui
                    .add(
                        egui::Button::new(
                            RichText::new("Gestionar etiquetas…")
                                .size(10.5)
                                .color(COL_MUTED),
                        )
                        .fill(Color32::TRANSPARENT),
                    )
                    .clicked()
                {
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(egui::Id::new("open_tag_manager"), true));
                    ui.memory_mut(|m: &mut egui::Memory| m.close_popup(popup_id));
                }
            },
        );

        for tag in meta.tags.iter().rev() {
            ui.add_space(3.0);
            if matches!(
                tags::pill_removable(ui, tag),
                crate::tags::PillAction::Remove
            ) {
                tags_after = Some(meta.tags.iter().filter(|t| *t != tag).cloned().collect());
            }
        }

        if let Some(new_tags) = tags_after {
            *action = DetailAction::SetTags {
                id: meta.id,
                tags: new_tags,
            };
            self.adding_tag = None;
        }
    }

    fn render_body(&mut self, ui: &mut Ui, meta: &ItemMeta, content: &str) -> Option<DetailAction> {
        match meta.content_type {
            ContentType::PlainText | ContentType::Html | ContentType::VaultBlock
                if !cabe_en_editor(content) && self.buffer.is_none() =>
            {
                Self::render_parcial(ui, content);
                None
            }
            ContentType::PlainText | ContentType::Html | ContentType::VaultBlock => {
                self.render_editor(ui, meta, content)
            }
            ContentType::Image => {
                self.render_image(ui, meta);
                None
            }
        }
    }

    /// Vista de solo lectura para textos que no caben en el editor: muestra
    /// el comienzo, sin resaltado, y avisa de que Enter copia el texto entero.
    fn render_parcial(ui: &mut Ui, content: &str) {
        let visible = prefijo_visible(content);
        ui.label(
            RichText::new(format!(
                "Vista parcial: {} de {} · solo lectura · Enter copia el texto completo",
                tam_legible(visible.len()),
                tam_legible(content.len())
            ))
            .size(11.0)
            .color(COL_MUTED),
        );
        ui.add_space(4.0);
        let alto = (ui.available_height() - 6.0).max(40.0);
        ScrollArea::vertical()
            .id_salt("clip_parcial_scroll")
            .auto_shrink(false)
            .max_height(alto)
            .show(ui, |ui| {
                ui.add(
                    egui::Label::new(RichText::new(visible).monospace().size(13.0))
                        .wrap()
                        .selectable(false),
                );
            });
    }

    fn render_editor(
        &mut self,
        ui: &mut Ui,
        meta: &ItemMeta,
        _content: &str,
    ) -> Option<DetailAction> {
        let Some(buffer) = self.buffer.as_mut() else {
            return None;
        };
        let dirty = buffer.is_dirty();

        let footer_h = if dirty { 30.0 } else { 0.0 };
        let editor_h = (ui.available_height() - footer_h - 6.0).max(40.0);

        let editor_id = egui::Id::new(("clip_editor", meta.id));
        // Interceptar Enter (sin modificadores) cuando el editor tenga foco —
        // Copy+close. Shift+Enter deja pasar el salto de línea al TextEdit.
        // Defensa extra: si shift está pulsado NO consumimos Enter, aunque
        // consume_key(NONE,...) no debería matchear.
        let editor_focused = ui.ctx().memory(|m| m.focused() == Some(editor_id));
        let shift_held = ui.input(|i| i.modifiers.shift);
        let copy_shortcut = editor_focused
            && !shift_held
            && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));

        let wants_focus = self.focus_editor_pending || buffer.focus_next_frame;
        ScrollArea::vertical()
            .id_salt("clip_editor_scroll")
            .auto_shrink(false)
            .max_height(editor_h)
            .show(ui, |ui| {
                let mut layouter = crate::syntax::layouter(&mut buffer.syntax_cache, 13.0);
                let resp = ui.add(
                    TextEdit::multiline(&mut buffer.edited)
                        .id(editor_id)
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .desired_rows(10)
                        .frame(false)
                        .layouter(&mut layouter),
                );
                if wants_focus {
                    resp.request_focus();
                }
            });
        buffer.focus_next_frame = false;
        if wants_focus {
            self.focus_editor_pending = false;
        }

        if copy_shortcut {
            return Some(DetailAction::Copy);
        }

        if !dirty {
            return None;
        }

        ui.add_space(4.0);
        let mut save_clicked = false;
        let mut discard_clicked = false;
        let buffer_snapshot = buffer.edited.clone();
        let buffer_len = buffer.edited.chars().count();
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            save_clicked = ui
                .add(
                    egui::Button::new(
                        RichText::new(format!("{}  Guardar", icons::SAVE))
                            .size(11.0)
                            .color(Color32::WHITE),
                    )
                    .fill(COL_GREEN.linear_multiply(0.6))
                    .corner_radius(CornerRadius::same(4)),
                )
                .clicked();
            ui.add_space(4.0);
            discard_clicked = ui
                .add(
                    egui::Button::new(RichText::new("Descartar").size(11.0).color(COL_MUTED))
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::new(1.0, COL_BORDER))
                        .corner_radius(CornerRadius::same(4)),
                )
                .clicked();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(format!("{buffer_len} chars"))
                        .size(10.0)
                        .color(COL_MUTED),
                );
            });
        });

        if save_clicked {
            return Some(DetailAction::UpdateContent {
                id: meta.id,
                content: buffer_snapshot,
            });
        }
        if discard_clicked {
            if let Some(b) = &mut self.buffer {
                b.edited = b.original.clone();
                b.started_at = Instant::now();
            }
        }
        None
    }

    fn render_image(&mut self, ui: &mut Ui, meta: &ItemMeta) {
        ui.vertical_centered(|ui| {
            if let Some(path) = &meta.file_path {
                let max = egui::Vec2::new(460.0, 300.0);
                if let Some(tex) = crate::image_cache::thumbnail(ui.ctx(), path, max) {
                    ui.add(
                        egui::widgets::Image::from_texture(tex)
                            .max_size(max)
                            .maintain_aspect_ratio(true),
                    );
                } else {
                    // Mientras se decodifica en segundo plano.
                    ui.add_sized(max, egui::Spinner::new());
                }
                ui.add_space(6.0);
                ui.label(
                    RichText::new(format!("File: {}", path))
                        .size(10.0)
                        .color(COL_MUTED),
                );
            } else {
                ui.label(
                    RichText::new("No image path available")
                        .size(12.0)
                        .color(COL_MUTED),
                );
            }
        });
    }
}

fn is_editable(ct: &ContentType) -> bool {
    matches!(
        ct,
        ContentType::PlainText | ContentType::Html | ContentType::VaultBlock
    )
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let t: String = s.chars().take(max.saturating_sub(1)).collect();
        format!("{t}…")
    }
}

/// "Hoy 09:45 · 214 car." — fecha en corto más el tamaño del contenido.
/// Para imágenes el número de caracteres no dice nada, así que se omite.
fn format_meta_stamp(meta: &ItemMeta, content: &str) -> String {
    use chrono::{Datelike, Local};
    let local = meta.created_at.with_timezone(&Local);
    let now = Local::now();
    let day = if local.date_naive() == now.date_naive() {
        "Hoy".to_string()
    } else if (now.date_naive() - local.date_naive()).num_days() == 1 {
        "Ayer".to_string()
    } else {
        format!("{:02}/{:02}", local.day(), local.month())
    };
    let when = format!("{} {}", day, local.format("%H:%M"));
    match meta.content_type {
        ContentType::Image => when,
        _ => {
            let n = content.chars().count();
            if n >= 1000 {
                format!("{when} · {:.1}k car.", n as f32 / 1000.0)
            } else {
                format!("{when} · {n} car.")
            }
        }
    }
}

fn tool_button(ui: &mut Ui, icon: &str, tip: &str) -> bool {
    tool_button_colored(ui, icon, tip, COL_TEXT)
}

fn tool_button_colored(ui: &mut Ui, icon: &str, tip: &str, color: Color32) -> bool {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(26.0, 22.0), egui::Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), COL_HOVER);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        icon,
        egui::FontId::proportional(14.0),
        color,
    );
    resp.on_hover_text(tip).clicked()
}
