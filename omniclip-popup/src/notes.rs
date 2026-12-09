//! Panel de notas: árbol de archivos recursivo + editor/visor markdown.

use egui;
use egui::{
    Align, Color32, CornerRadius, CursorIcon, Layout, Margin, RichText, ScrollArea, Sense, Stroke,
    StrokeKind, UiBuilder, Vec2,
};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};

use crate::backlinks::BacklinkIndex;
use std::path::{Path, PathBuf};

use crate::design as tok;
use crate::icons;

// Obsidian-like neutral palette
const COL_BG_DARK: Color32 = tok::BG_PANEL; // sidebar
// Hover sutil: velo neutro sobre la card.
const COL_HOVER: Color32 = Color32::from_rgba_premultiplied(0x12, 0x12, 0x14, 24);
// Selected: tint del accent — armonizado con list.rs.
const COL_SELECTED: Color32 = Color32::from_rgba_premultiplied(0x1D, 0x21, 0x32, 60);
const ROW_RADIUS: u8 = 6;
const COL_BORDER: Color32 = tok::BORDER;
const COL_TEXT: Color32 = tok::TEXT;
const COL_MUTED: Color32 = tok::TEXT_MUTED;
const COL_BLUE: Color32 = tok::ACCENT;
const COL_GREEN: Color32 = tok::ACCENT_SUCCESS;

const ROW_HEIGHT: f32 = tok::DENSITY_NOTES.row_h;
/// Franja del explorador cuando hay un archivo abierto (HU-001 · CA11).
const NOTES_STRIP_W: f32 = 26.0;
/// Ancho del explorador desplegado: cabe un nombre de archivo completo, que
/// es justo lo que el ancho arrastrable no lograba en una ventana de 600 px.
const NOTES_OVERLAY_W: f32 = 230.0;
/// Mismo reposo que el rail antes de desplegar.
const NOTES_HOVER_DELAY: std::time::Duration = std::time::Duration::from_millis(200);
const INDENT_STEP: f32 = 14.0;

/// Id estable del TextEdit del editor de notas. Se usa desde `app.rs` para
/// detectar si el foco está en el editor y evitar que atajos globales
/// (Enter, flechas, Ctrl+P/D) consuman eventos destinados al texto.
pub fn editor_id() -> egui::Id {
    egui::Id::new("omniclip_notes_editor")
}

pub fn notes_editor_has_focus(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused() == Some(editor_id()))
}

/// Editor de texto markdown (monoespaciado, ancho completo). Compartido con
/// la ventana del lector (`lector.rs`) para que los dos se vean igual.
pub fn editor_markdown(texto: &mut String, id: egui::Id, filas: usize) -> egui::TextEdit<'_> {
    egui::TextEdit::multiline(texto)
        .id(id)
        .font(egui::FontId::new(12.5, egui::FontFamily::Monospace))
        .desired_width(f32::INFINITY)
        .desired_rows(filas)
}

/// Vista previa markdown (tablas, código resaltado, encabezados, enlaces).
/// Compartida con la ventana del lector.
pub fn mostrar_markdown(ui: &mut egui::Ui, cache: &mut CommonMarkCache, texto: &str) {
    CommonMarkViewer::new()
        .max_image_width(Some(600))
        .show(ui, cache, texto);
}

#[derive(Debug, Clone)]
pub struct TreeNode {
    pub path: PathBuf,
    pub name: String,
    pub is_dir: bool,
    pub children: Vec<TreeNode>,
    pub expanded: bool,
}

impl TreeNode {
    fn scan(path: &Path) -> Vec<TreeNode> {
        let mut nodes = Vec::new();
        let Ok(entries) = std::fs::read_dir(path) else {
            return nodes;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            if name.starts_with('.') {
                continue;
            }
            let is_dir = p.is_dir();
            if !is_dir && p.extension().map(|e| e != "md").unwrap_or(true) {
                continue;
            }
            let children = if is_dir { Self::scan(&p) } else { Vec::new() };
            nodes.push(TreeNode {
                path: p,
                name,
                is_dir,
                children,
                expanded: false,
            });
        }
        nodes.sort_by(|a, b| match (a.is_dir, b.is_dir) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });
        nodes
    }
}

fn collect_notes_rec(nodes: &[TreeNode], out: &mut Vec<PathBuf>) {
    for n in nodes {
        if n.is_dir {
            collect_notes_rec(&n.children, out);
        } else {
            out.push(n.path.clone());
        }
    }
}

/// Una fila visible del árbol (carpetas abiertas incluidas), para moverse con el teclado.
struct VisibleRow {
    path: PathBuf,
    is_dir: bool,
    expanded: bool,
    parent: Option<PathBuf>,
}

fn visible_rows(nodes: &[TreeNode], parent: Option<&Path>, out: &mut Vec<VisibleRow>) {
    for n in nodes {
        out.push(VisibleRow {
            path: n.path.clone(),
            is_dir: n.is_dir,
            expanded: n.expanded,
            parent: parent.map(Path::to_path_buf),
        });
        if n.is_dir && n.expanded {
            visible_rows(&n.children, Some(&n.path), out);
        }
    }
}

/// Qué hace una tecla sobre el árbol: mover el cursor a una fila, o una acción.
#[derive(Debug, PartialEq)]
enum TreeKey {
    Cursor(PathBuf),
    Act(TreeAction),
}

/// ↓/↑ bajan y suben por las filas visibles; → abre una carpeta o entra a su primer hijo;
/// ← la cierra o sube a la carpeta padre; Enter abre la nota o abre/cierra la carpeta.
fn tree_key(rows: &[VisibleRow], at: Option<usize>, key: egui::Key) -> Option<TreeKey> {
    let last = rows.len().checked_sub(1)?;
    let Some(i) = at else {
        // sin cursor, cualquier flecha arranca en la primera fila
        return Some(TreeKey::Cursor(rows[0].path.clone()));
    };
    let row = &rows[i];
    match key {
        egui::Key::ArrowDown => Some(TreeKey::Cursor(rows[(i + 1).min(last)].path.clone())),
        egui::Key::ArrowUp => Some(TreeKey::Cursor(rows[i.saturating_sub(1)].path.clone())),
        egui::Key::ArrowRight if row.is_dir && !row.expanded => {
            Some(TreeKey::Act(TreeAction::Toggle(row.path.clone())))
        }
        egui::Key::ArrowRight if row.is_dir => rows
            .get(i + 1)
            .filter(|next| next.parent.as_ref() == Some(&row.path))
            .map(|child| TreeKey::Cursor(child.path.clone())),
        egui::Key::ArrowLeft if row.is_dir && row.expanded => {
            Some(TreeKey::Act(TreeAction::Toggle(row.path.clone())))
        }
        egui::Key::ArrowLeft => row.parent.clone().map(TreeKey::Cursor),
        egui::Key::Enter if row.is_dir => Some(TreeKey::Act(TreeAction::Toggle(row.path.clone()))),
        egui::Key::Enter => Some(TreeKey::Act(TreeAction::Select(row.path.clone()))),
        _ => None,
    }
}

fn toggle_expand(nodes: &mut [TreeNode], target: &Path) {
    for n in nodes.iter_mut() {
        if n.path == *target {
            n.expanded = !n.expanded;
            return;
        }
        if n.is_dir {
            toggle_expand(&mut n.children, target);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorMode {
    Edit,
    Preview,
}

#[derive(Debug, PartialEq)]
enum TreeAction {
    Select(PathBuf),
    Toggle(PathBuf),
    Move { src: PathBuf, dst_dir: PathBuf },
    CreateIn { parent: PathBuf, is_folder: bool },
    Delete(PathBuf),
    StartRename(PathBuf),
}

pub struct NoteTab {
    pub path: PathBuf,
    pub buffer: String,
    pub dirty: bool,
}

pub struct NotesPanel {
    root: PathBuf,
    tree: Vec<TreeNode>,
    /// `false` hasta que el usuario entre por primera vez a la vista Notes.
    /// Permite que arrancar OmniClip solo para el clipboard no toque disco
    /// del vault — ni un `read_dir` ni alocaciones de `TreeNode`.
    tree_loaded: bool,
    selected: Option<PathBuf>,
    /// Fila del árbol donde está el teclado (↑/↓/←/→/Enter); se mueve sin abrir nada.
    cursor: Option<PathBuf>,
    content: String,
    dirty: bool,
    tabs: Vec<NoteTab>,
    /// Instante en que el cursor entró en la franja del explorador. El
    /// desplegado espera `NOTES_HOVER_DELAY` de reposo, igual que el rail.
    explorer_hover_since: Option<std::time::Instant>,
    /// El explorador está **fijado** abierto (Ctrl+B o el botón del editor).
    /// Sin esto, con un archivo abierto vive en la franja y solo aparece
    /// mientras el ratón reposa sobre ella. Sin archivos abiertos no aplica:
    /// manda `tabs.is_empty()`.
    sidebar_visible: bool,
    mode: EditorMode,
    rename_active: bool,
    rename_buffer: String,
    focus_rename_next: bool,
    creating: Option<(PathBuf, bool)>, // (parent_dir, is_folder)
    create_buffer: String,
    focus_create_next: bool,
    focus_editor_next: bool,
    md_cache: CommonMarkCache,
    /// Instante del último cambio no guardado (para autosave + auto-discard).
    last_edit_at: Option<std::time::Instant>,
    /// Config de autosave en segundos (0 = deshabilitado).
    pub autosave_seconds: u64,
    /// Índice de backlinks [[nota]] → fuentes. Se reconstruye con TTL.
    backlinks_idx: BacklinkIndex,
    /// Time-machine local (commits silenciosos por save). Off por defecto.
    pub git_time_machine: bool,
}

impl NotesPanel {
    pub fn new() -> Self {
        let root = PathBuf::from(std::env::var("HOME").unwrap_or_default())
            .join(".local/share/omniclip/vault");
        if !root.exists() {
            std::fs::create_dir_all(&root).ok();
        }
        Self {
            root,
            tree: Vec::new(),
            tree_loaded: false,
            selected: None,
            cursor: None,
            content: String::new(),
            dirty: false,
            tabs: Vec::new(),
            explorer_hover_since: None,
            // Arranca sin fijar: con un archivo abierto el explorador vive
            // en la franja y se trae con el ratón o con Ctrl+B. Sin archivos
            // abiertos este valor es indiferente — manda `tabs.is_empty()`.
            sidebar_visible: false,
            // Por defecto abre en Preview (como Obsidian) — Edit es un toggle
            // explícito en el toolbar del editor.
            mode: EditorMode::Preview,
            rename_active: false,
            rename_buffer: String::new(),
            focus_rename_next: false,
            creating: None,
            create_buffer: String::new(),
            focus_create_next: false,
            focus_editor_next: false,
            md_cache: CommonMarkCache::default(),
            last_edit_at: None,
            autosave_seconds: 0,
            backlinks_idx: BacklinkIndex::new(),
            git_time_machine: false,
        }
    }

    pub fn tick(&mut self) {
        if self.autosave_seconds == 0 {
            return;
        }
        if let Some(t) = self.last_edit_at {
            if self.dirty && t.elapsed() >= std::time::Duration::from_secs(self.autosave_seconds) {
                self.save();
                self.last_edit_at = None;
            }
        }
    }

    pub fn apply_config(&mut self, cfg: &omniclip_shared::config::AppConfig) {
        self.autosave_seconds = cfg.notes.autosave_seconds;
        self.git_time_machine = cfg.notes.git_time_machine;
    }

    /// Devuelve el directorio donde se debe crear un nuevo archivo/carpeta:
    /// la carpeta seleccionada si hay una, el padre del archivo seleccionado,
    /// o la raíz del vault.
    fn target_dir(&self) -> PathBuf {
        if let Some(sel) = &self.selected {
            if sel.is_dir() {
                return sel.clone();
            }
            if let Some(parent) = sel.parent() {
                if parent.starts_with(&self.root) {
                    return parent.to_path_buf();
                }
            }
        }
        self.root.clone()
    }

    pub fn rescan(&mut self) {
        self.tree = TreeNode::scan(&self.root);
        self.tree_loaded = true;
    }

    /// Cambia el directorio raíz del vault (desde Settings). Cierra tabs,
    /// limpia selected y rescanea el nuevo root.
    pub fn set_root(&mut self, new_root: PathBuf) {
        if new_root == self.root {
            return;
        }
        if !new_root.exists() {
            std::fs::create_dir_all(&new_root).ok();
        }
        self.root = new_root;
        self.tabs.clear();
        self.selected = None;
        self.content.clear();
        self.dirty = false;
        // Si el árbol nunca se cargó (usuario aún no entró a Notes), no
        // escaneamos disco — esperamos a `ensure_loaded()`. Si ya estaba
        // cargado, recargamos para reflejar el cambio de bóveda.
        if self.tree_loaded {
            self.rescan();
        } else {
            self.tree.clear();
        }
    }

    /// Escanea el vault si aún no se hizo. Idempotente. Llamar al entrar a
    /// la vista Notes (y desde puntos que necesiten el árbol poblado:
    /// quick_switcher, global search, file history…).
    pub fn ensure_loaded(&mut self) {
        if !self.tree_loaded {
            self.tree = TreeNode::scan(&self.root);
            self.tree_loaded = true;
        }
    }

    /// Devuelve todas las notas (.md) del vault con su path absoluto.
    pub fn all_notes(&self) -> Vec<PathBuf> {
        let mut out = Vec::new();
        collect_notes_rec(&self.tree, &mut out);
        out
    }

    /// La caché del visor markdown. Carga los conjuntos de sintaxis y temas
    /// de syntect (varios MB); la ventana del lector la toma prestada en vez
    /// de cargar una copia propia.
    pub fn md_cache_mut(&mut self) -> &mut CommonMarkCache {
        &mut self.md_cache
    }

    pub fn root_path(&self) -> &std::path::Path {
        &self.root
    }

    /// Path absoluto de la nota activa, si hay alguna abierta.
    pub fn selected_path(&self) -> Option<&std::path::Path> {
        self.selected.as_deref()
    }

    /// Sobrescribe el contenido de la nota activa (usado por time-machine
    /// restore). Persiste a disco y marca el tab limpio.
    pub fn replace_active_content(&mut self, content: String) -> bool {
        let Some(path) = self.selected.clone() else {
            return false;
        };
        if std::fs::write(&path, &content).is_err() {
            return false;
        }
        self.content = content;
        self.dirty = false;
        self.last_edit_at = None;
        if let Some(t) = self.tabs.iter_mut().find(|t| t.path == path) {
            t.buffer = self.content.clone();
            t.dirty = false;
        }
        true
    }

    /// Si hay una nota activa, antepone `text` al contenido, marca dirty y
    /// sincroniza el tab. Devuelve true si se insertó algo.
    pub fn insert_at_top(&mut self, text: &str) -> bool {
        if self.selected.is_none() || text.is_empty() {
            return false;
        }
        let mut new_content = String::with_capacity(text.len() + self.content.len() + 2);
        new_content.push_str(text);
        if !text.ends_with('\n') {
            new_content.push('\n');
        }
        new_content.push('\n');
        new_content.push_str(&self.content);
        self.content = new_content;
        self.dirty = true;
        self.last_edit_at = Some(std::time::Instant::now());
        if let Some(p) = self.selected.clone() {
            if let Some(t) = self.tabs.iter_mut().find(|t| t.path == p) {
                t.buffer = self.content.clone();
                t.dirty = true;
            }
        }
        true
    }

    /// Lleva el teclado al explorador (Ctrl+Shift+E): lo muestra, suelta el foco del editor y
    /// pone el cursor en la nota abierta.
    pub fn focus_tree(&mut self, ctx: &egui::Context) {
        self.sidebar_visible = true;
        ctx.memory_mut(|m| m.surrender_focus(editor_id()));
        if self.cursor.is_none() {
            self.cursor = self.selected.clone();
        }
    }

    pub fn toggle_sidebar(&mut self) {
        self.sidebar_visible = !self.sidebar_visible;
    }

    /// Inicia la creación de una nueva nota en la raíz del vault. El usuario
    /// confirma el nombre en el inline input del explorer y presiona Enter.
    pub fn start_create_note_at_root(&mut self) {
        self.sidebar_visible = true;
        self.creating = Some((self.root.clone(), false));
        self.create_buffer.clear();
        self.focus_create_next = true;
    }

    /// Guarda el buffer del tab activo en memoria (sin escribir a disco).
    fn sync_active_tab_buffer(&mut self) {
        if let Some(cur_path) = &self.selected {
            if let Some(t) = self.tabs.iter_mut().find(|t| &t.path == cur_path) {
                t.buffer = self.content.clone();
                t.dirty = self.dirty;
            }
        }
    }

    /// Cierra el tab asociado a `path`. Si era el activo, selecciona el tab
    /// adyacente (siguiente o anterior). No guarda cambios no persistidos.
    pub fn close_tab(&mut self, path: &std::path::Path) {
        let Some(idx) = self.tabs.iter().position(|t| t.path == path) else {
            return;
        };
        let was_active = self.selected.as_deref() == Some(path);
        self.tabs.remove(idx);
        if was_active {
            let next_idx = if idx < self.tabs.len() {
                Some(idx)
            } else if !self.tabs.is_empty() {
                Some(self.tabs.len() - 1)
            } else {
                None
            };
            if let Some(ni) = next_idx {
                let p = self.tabs[ni].path.clone();
                self.open_path(p);
            } else {
                self.selected = None;
                self.content.clear();
                self.dirty = false;
            }
        }
    }

    /// Abre una nota específica (expande las carpetas padre necesarias).
    pub fn open_path(&mut self, path: PathBuf) {
        if !path.is_file() {
            tracing::warn!("notes.open_path: no es un archivo: {}", path.display());
            return;
        }
        // Persistir buffer del tab actual antes de cambiar.
        self.sync_active_tab_buffer();

        // Auto-cerrar el tab actual si no tenía cambios y es distinto al nuevo.
        // Mantiene abiertos solo los tabs con cambios sin guardar + el activo.
        if let Some(cur_path) = self.selected.clone() {
            if cur_path != path {
                let keep = self
                    .tabs
                    .iter()
                    .find(|t| t.path == cur_path)
                    .is_some_and(|t| t.dirty);
                if !keep {
                    self.tabs.retain(|t| t.path != cur_path);
                }
            }
        }

        // Tab ya existe pero con buffer vacío (caso simétrico a la "trampa
        // del primer frame" de preview.rs): releemos disco para llenarlo.
        let existing_empty = self
            .tabs
            .iter()
            .find(|t| t.path == path)
            .map(|t| !t.dirty && t.buffer.is_empty())
            .unwrap_or(false);

        if existing_empty {
            match std::fs::read_to_string(&path) {
                Ok(content) => {
                    if let Some(t) = self.tabs.iter_mut().find(|t| t.path == path) {
                        t.buffer = content.clone();
                        t.dirty = false;
                    }
                    self.content = content;
                    self.dirty = false;
                }
                Err(e) => {
                    tracing::error!(
                        "notes.open_path: read_to_string falló para {}: {e}",
                        path.display()
                    );
                }
            }
        } else if let Some(tab) = self.tabs.iter().find(|t| t.path == path) {
            self.content = tab.buffer.clone();
            self.dirty = tab.dirty;
        } else {
            match std::fs::read_to_string(&path) {
                Ok(content) => {
                    self.content = content.clone();
                    self.dirty = false;
                    self.tabs.push(NoteTab {
                        path: path.clone(),
                        buffer: content,
                        dirty: false,
                    });
                }
                Err(e) => {
                    tracing::error!(
                        "notes.open_path: read_to_string falló para {}: {e}",
                        path.display()
                    );
                    return;
                }
            }
        }
        // Expandir ancestros dentro del vault
        if let Ok(rel) = path.strip_prefix(&self.root) {
            let mut cur = self.root.clone();
            for component in rel.components() {
                cur = cur.join(component);
                if cur == path {
                    break;
                }
                Self::expand_path(&mut self.tree, &cur);
            }
        }
        self.selected = Some(path);
        self.rename_active = false;
        // No forzar Edit — mantener el modo actual para no interrumpir el flujo.
    }

    fn expand_path(nodes: &mut [TreeNode], target: &Path) {
        for n in nodes.iter_mut() {
            if n.path == *target && n.is_dir {
                n.expanded = true;
                return;
            }
            if n.is_dir && target.starts_with(&n.path) {
                n.expanded = true;
                Self::expand_path(&mut n.children, target);
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        let total_w = ui.available_width();
        let total_h = ui.available_height();

        // Sin nada abierto el explorador es la pantalla: es el momento de
        // elegir, así que la lista manda (HU-001 · CA33).
        if self.tabs.is_empty() {
            ui.allocate_ui_with_layout(
                Vec2::new(total_w, total_h),
                Layout::top_down(Align::Min),
                |ui| self.ui_sidebar(ui),
            );
            return;
        }

        // Con un archivo abierto el texto manda: el explorador se aparta a una
        // franja y vuelve como overlay (CA11). Ya no hay ancho arrastrable
        // (CA32): era un estado que dibujo y arrastre calculaban por separado.
        let mut strip_rect = egui::Rect::NOTHING;
        ui.horizontal_top(|ui| {
            strip_rect = self.ui_explorer_strip(ui, total_h);
            ui.allocate_ui_with_layout(
                Vec2::new((total_w - NOTES_STRIP_W).max(100.0), total_h),
                Layout::top_down(Align::Min),
                |ui| self.ui_editor(ui),
            );
        });

        // El overlay va después del layout para quedar por encima del editor.
        self.ui_explorer_overlay(ui, strip_rect, total_h);
    }

    /// Franja del explorador cuando hay un archivo abierto. Conserva los dos
    /// accesos que más se usan —nueva nota y nueva carpeta— para no obligar a
    /// desplegar nada (CA34). Devuelve su rect para anclar el overlay.
    fn ui_explorer_strip(&mut self, ui: &mut egui::Ui, height: f32) -> egui::Rect {
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(NOTES_STRIP_W, height), Sense::click());
        ui.painter()
            .rect_filled(rect, CornerRadius::ZERO, COL_BG_DARK);
        ui.painter()
            .vline(rect.right(), rect.y_range(), Stroke::new(1.0, COL_BORDER));

        // Reposo sobre la franja: mismo criterio que el rail, 200 ms.
        let hovered = resp.hovered()
            || ui
                .ctx()
                .pointer_latest_pos()
                .is_some_and(|p| rect.contains(p));
        if hovered {
            if self.explorer_hover_since.is_none() {
                self.explorer_hover_since = Some(std::time::Instant::now());
            }
            ui.ctx().request_repaint_after(NOTES_HOVER_DELAY);
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        // Los iconos se alinean con la primera fila del toolbar del overlay
        // (`Margin::symmetric(8, 6)` + media altura de botón), para que al
        // desplegarse no salten de sitio.
        let icon_x = rect.center().x;
        for (k, icon) in [icons::FILE_PLUS, icons::FOLDER_PLUS].iter().enumerate() {
            let c = egui::pos2(icon_x, rect.top() + 6.0 + 11.0 + k as f32 * 24.0);
            let hit = egui::Rect::from_center_size(c, Vec2::new(NOTES_STRIP_W, 20.0));
            let over = ui
                .ctx()
                .pointer_latest_pos()
                .is_some_and(|p| hit.contains(p));
            ui.painter().text(
                c,
                egui::Align2::CENTER_CENTER,
                *icon,
                egui::FontId::proportional(13.0),
                if over { COL_TEXT } else { COL_MUTED },
            );
            if over && ui.input(|i| i.pointer.primary_clicked()) {
                let dir = self.target_dir();
                self.creating = Some((dir, k == 1));
                self.create_buffer.clear();
                self.focus_create_next = true;
                self.sidebar_visible = true;
            }
        }
        rect
    }

    /// Explorador desplegado sobre el editor. No desplaza nada: se superpone,
    /// igual que el desplegable del rail (CA11).
    fn ui_explorer_overlay(&mut self, ui: &mut egui::Ui, strip: egui::Rect, height: f32) {
        let dwelled = self
            .explorer_hover_since
            .is_some_and(|t| t.elapsed() >= NOTES_HOVER_DELAY);
        let open = dwelled || self.sidebar_visible;

        // Crecimiento de la franja al overlay: 140 ms, dentro del tope de 180
        // que fija la norma de animación. Al cerrarse recorre el camino
        // inverso en vez de desaparecer de golpe.
        let t = ui
            .ctx()
            .animate_bool_with_time(egui::Id::new("notes_explorer_grow"), open, 0.14);
        if t <= 0.001 {
            return;
        }
        let width = NOTES_STRIP_W + (NOTES_OVERLAY_W - NOTES_STRIP_W) * t;

        let mut inside = false;
        egui::Area::new(egui::Id::new("notes_explorer_overlay"))
            .order(egui::Order::Foreground)
            .fixed_pos(strip.left_top())
            .show(ui.ctx(), |ui| {
                let resp = egui::Frame::default()
                    .fill(COL_BG_DARK)
                    .stroke(Stroke::new(1.0, COL_BORDER))
                    .inner_margin(Margin::symmetric(8, 6))
                    .shadow(egui::epaint::Shadow {
                        offset: [8, 0],
                        blur: 26,
                        spread: 0,
                        color: Color32::from_black_alpha((150.0 * t) as u8),
                    })
                    .show(ui, |ui| {
                        ui.set_width(width);
                        ui.set_height(height - 12.0);
                        // Recorte al ancho actual: sin esto el árbol se
                        // redistribuye en cada frame de la animación y el
                        // texto baila.
                        ui.set_clip_rect(ui.available_rect_before_wrap());
                        self.ui_sidebar_body(ui);
                    })
                    .response;
                inside = ui
                    .ctx()
                    .pointer_latest_pos()
                    .is_some_and(|p| resp.rect.contains(p));
            });

        // Se cierra al salir de la franja y del overlay, salvo si está fijado
        // con Ctrl+B.
        let over_strip = ui
            .ctx()
            .pointer_latest_pos()
            .is_some_and(|p| strip.contains(p));
        if !inside && !over_strip && !self.sidebar_visible {
            self.explorer_hover_since = None;
        }
    }

    fn ui_sidebar(&mut self, ui: &mut egui::Ui) {
        egui::Frame::default()
            .fill(COL_BG_DARK)
            .inner_margin(Margin::symmetric(8, 6))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(ui.available_height());
                self.ui_sidebar_body(ui);
            });
    }

    /// Contenido del explorador sin marco propio, para que lo compartan el
    /// panel completo (sin nada abierto) y el overlay (mientras escribes).
    fn ui_sidebar_body(&mut self, ui: &mut egui::Ui) {
        {
            {
                self.ui_sidebar_toolbar(ui);
                ui.add_space(6.0);

                if self.creating.is_some() {
                    self.ui_create_input_row(ui);
                    ui.add_space(2.0);
                }

                self.tree_keys(ui.ctx());

                ScrollArea::vertical()
                    .id_salt("notes_tree_scroll")
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut actions: Vec<TreeAction> = Vec::new();
                        // el cursor del teclado se marca como la fila seleccionada
                        let marked = self.cursor.clone().or_else(|| self.selected.clone());
                        Self::render_level(ui, &mut self.tree, marked.as_ref(), 0.0, &mut actions);

                        if self.tree.is_empty() && self.creating.is_none() {
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new("Vault vacío — crea una nota")
                                    .size(11.0)
                                    .color(COL_MUTED),
                            );
                        }

                        // Drop zone residual: el espacio libre debajo del
                        // tree actúa como "mover a raíz del vault". Esto
                        // permite sacar archivos de subcarpetas arrastrándolos
                        // al área vacía de la sidebar.
                        let ctx = ui.ctx().clone();
                        let dnd_active = egui::DragAndDrop::has_payload_of_type::<PathBuf>(&ctx);
                        let remaining = ui.available_height().max(80.0);
                        let (root_rect, root_resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), remaining),
                            Sense::hover(),
                        );
                        let is_root_drop = dnd_active && root_resp.hovered();
                        if is_root_drop {
                            ui.painter().rect_stroke(
                                root_rect.shrink(2.0),
                                CornerRadius::same(4),
                                Stroke::new(1.5, COL_BLUE.linear_multiply(0.6)),
                                StrokeKind::Inside,
                            );
                            ui.painter().text(
                                root_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "↓  Soltar en la raíz del vault",
                                egui::FontId::proportional(11.0),
                                COL_MUTED,
                            );
                        }
                        if is_root_drop && ctx.input(|i| i.pointer.any_released()) {
                            if let Some(payload) = egui::DragAndDrop::take_payload::<PathBuf>(&ctx)
                            {
                                let src = (*payload).clone();
                                // No mover si ya estaba en la raíz.
                                let root_ref = self.root.clone();
                                if src.parent() != Some(&root_ref) && !root_ref.starts_with(&src) {
                                    actions.push(TreeAction::Move {
                                        src,
                                        dst_dir: root_ref,
                                    });
                                }
                            }
                        }

                        for action in actions {
                            self.apply_action(action);
                        }
                    });
            }
        }
    }

    fn ui_sidebar_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let btn = |icon: &str| {
                egui::Button::new(RichText::new(icon).size(14.0).color(COL_MUTED))
                    .fill(Color32::TRANSPARENT)
                    .corner_radius(3)
            };
            if ui
                .add_sized([24.0, 22.0], btn(icons::FILE_PLUS))
                .on_hover_text("New file")
                .clicked()
            {
                self.creating = Some((self.target_dir(), false));
                self.create_buffer.clear();
                self.focus_create_next = true;
            }
            if ui
                .add_sized([24.0, 22.0], btn(icons::FOLDER_PLUS))
                .on_hover_text("New folder")
                .clicked()
            {
                self.creating = Some((self.target_dir(), true));
                self.create_buffer.clear();
                self.focus_create_next = true;
            }
            if ui
                .add_sized([24.0, 22.0], btn(icons::RESCAN))
                .on_hover_text("Rescan")
                .clicked()
            {
                self.rescan();
            }
            // Toggle del sidebar en el extremo derecho — cierra el explorer.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_sized([24.0, 22.0], btn(icons::FOLDER_OPEN))
                    .on_hover_text("Hide explorer (Ctrl+B)")
                    .clicked()
                {
                    self.sidebar_visible = false;
                }
            });
        });
    }

    fn render_level(
        ui: &mut egui::Ui,
        nodes: &mut [TreeNode],
        selected: Option<&PathBuf>,
        indent: f32,
        actions: &mut Vec<TreeAction>,
    ) {
        for node in nodes.iter_mut() {
            Self::render_node(ui, node, selected, indent, actions);
            if node.is_dir && node.expanded {
                Self::render_level(
                    ui,
                    &mut node.children,
                    selected,
                    indent + INDENT_STEP,
                    actions,
                );
            }
        }
    }

    fn render_node(
        ui: &mut egui::Ui,
        node: &mut TreeNode,
        selected: Option<&PathBuf>,
        indent: f32,
        actions: &mut Vec<TreeAction>,
    ) {
        let is_selected = selected.map(|p| p == &node.path).unwrap_or(false);
        // `click_and_drag` habilita tanto el click normal como el DND.
        let (rect, resp) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), ROW_HEIGHT),
            Sense::click_and_drag(),
        );

        // Drag & drop
        let ctx = ui.ctx().clone();
        let dnd_active = egui::DragAndDrop::has_payload_of_type::<PathBuf>(&ctx);
        let is_drop_target = node.is_dir && dnd_active && resp.hovered();

        // Margen lateral del highlight para que respire dentro de la sidebar.
        let row_rect = rect.shrink2(Vec2::new(4.0, 1.0));
        let fill = if is_drop_target {
            Color32::from_rgba_premultiplied(0x3B, 0x4B, 0x6B, 200)
        } else if is_selected {
            COL_SELECTED
        } else if resp.hovered() {
            COL_HOVER
        } else {
            Color32::TRANSPARENT
        };
        if fill != Color32::TRANSPARENT {
            ui.painter()
                .rect_filled(row_rect, CornerRadius::same(ROW_RADIUS), fill);
        }
        // Indent guides — líneas verticales sutiles por nivel (Obsidian-style).
        let levels = (indent / INDENT_STEP) as i32;
        for lvl in 0..levels {
            let x = rect.left() + (lvl as f32 * INDENT_STEP) + 10.0;
            ui.painter().line_segment(
                [egui::pos2(x, rect.top()), egui::pos2(x, rect.bottom())],
                Stroke::new(1.0, Color32::from_rgba_unmultiplied(0x88, 0x8A, 0x90, 40)),
            );
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        // Accent bar vertical a la izquierda del item seleccionado (Obsidian-style)
        if is_selected {
            let bar = egui::Rect::from_min_size(
                row_rect.left_top() + Vec2::new(0.0, 4.0),
                Vec2::new(3.0, row_rect.height() - 8.0),
            );
            ui.painter()
                .rect_filled(bar, CornerRadius::same(2), COL_BLUE);
        }
        if is_drop_target {
            ui.painter().rect_stroke(
                row_rect,
                CornerRadius::same(ROW_RADIUS),
                Stroke::new(1.5, COL_BLUE),
                StrokeKind::Inside,
            );
        }

        let inner = rect.shrink2(Vec2::new(indent + 4.0, 2.0));
        let builder = UiBuilder::new()
            .max_rect(inner)
            .layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(builder, |ui| {
            ui.style_mut().interaction.selectable_labels = false;
            if node.is_dir {
                let chev = if node.expanded {
                    icons::CHEVRON_DOWN
                } else {
                    icons::CHEVRON_RIGHT
                };
                ui.label(RichText::new(chev).size(11.0).color(COL_MUTED));
                ui.add_space(2.0);
                let folder_icon = if node.expanded {
                    icons::FOLDER_OPEN
                } else {
                    icons::FOLDER
                };
                ui.label(RichText::new(folder_icon).size(13.0).color(COL_BLUE));
            } else {
                ui.add_space(13.0);
                ui.label(RichText::new(icons::FILE).size(13.0).color(COL_MUTED));
            }
            ui.add_space(5.0);
            ui.label(RichText::new(&node.name).size(12.0).color(COL_TEXT));
        });

        // Iniciar drag — tanto archivos como carpetas.
        // Usamos `dragged()` en lugar de `drag_started()` porque en Wayland con
        // layer-shell el detector de inicio es temperamental. Si estamos
        // arrastrando y aún no hay payload, lo colocamos.
        if resp.dragged() && !dnd_active {
            egui::DragAndDrop::set_payload(&ctx, node.path.clone());
        }
        // Cursor de "agarrando" mientras se arrastra.
        if resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        }

        // Drop sobre carpeta. Evitar mover una carpeta dentro de sí misma o
        // sus descendientes.
        if is_drop_target && ctx.input(|i| i.pointer.any_released()) {
            if let Some(payload) = egui::DragAndDrop::take_payload::<PathBuf>(&ctx) {
                let src = (*payload).clone();
                let dst_ok = !node.path.starts_with(&src);
                if dst_ok && src.parent() != Some(&node.path) {
                    actions.push(TreeAction::Move {
                        src,
                        dst_dir: node.path.clone(),
                    });
                }
            }
        }

        // Click normal (no drag)
        if resp.clicked() {
            actions.push(TreeAction::Select(node.path.clone()));
            if node.is_dir {
                actions.push(TreeAction::Toggle(node.path.clone()));
            }
        }

        // Menú contextual (click derecho)
        let is_dir = node.is_dir;
        let node_path = node.path.clone();
        resp.context_menu(|ui| {
            if is_dir {
                if ui.button("📄  Nueva nota aquí").clicked() {
                    actions.push(TreeAction::CreateIn {
                        parent: node_path.clone(),
                        is_folder: false,
                    });
                    ui.close();
                }
                if ui.button("📁  Nueva carpeta aquí").clicked() {
                    actions.push(TreeAction::CreateIn {
                        parent: node_path.clone(),
                        is_folder: true,
                    });
                    ui.close();
                }
                ui.separator();
            } else {
                if ui.button("✎  Renombrar").clicked() {
                    actions.push(TreeAction::StartRename(node_path.clone()));
                    ui.close();
                }
                ui.separator();
            }
            if ui
                .button(RichText::new("🗑  Eliminar").color(tok::ACCENT_DANGER))
                .clicked()
            {
                actions.push(TreeAction::Delete(node_path.clone()));
                ui.close();
            }
        });
    }

    fn ui_create_input_row(&mut self, ui: &mut egui::Ui) {
        let Some((parent, is_folder)) = self.creating.clone() else {
            return;
        };
        let parent_name = parent
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "vault".to_string());
        ui.horizontal(|ui| {
            let icon = if is_folder {
                icons::FOLDER
            } else {
                icons::FILE
            };
            ui.label(RichText::new(icon).size(13.0).color(COL_GREEN));
            let hint = if is_folder {
                format!("nueva carpeta en {parent_name}")
            } else {
                format!("nueva_nota.md en {parent_name}")
            };
            let resp = ui.add(
                egui::TextEdit::singleline(&mut self.create_buffer)
                    .desired_width(ui.available_width() - 20.0)
                    .hint_text(hint),
            );
            if self.focus_create_next {
                resp.request_focus();
                self.focus_create_next = false;
            }
            if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.commit_create();
            } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.creating = None;
                self.create_buffer.clear();
            }
        });
    }

    fn commit_create(&mut self) {
        let Some((parent, is_folder)) = self.creating.take() else {
            return;
        };
        let name = self.create_buffer.trim().to_string();
        self.create_buffer.clear();
        if name.is_empty() {
            return;
        }
        let full = parent.join(&name);
        if is_folder {
            if std::fs::create_dir_all(&full).is_ok() {
                self.rescan();
            }
        } else {
            let final_path = if full.extension().is_none() {
                full.with_extension("md")
            } else {
                full
            };
            let initial = format!(
                "# {}\n\n",
                final_path
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default()
            );
            if std::fs::write(&final_path, &initial).is_ok() {
                self.rescan();
                self.open_path(final_path.clone());
                self.mode = EditorMode::Edit;
                self.focus_editor_next = true;
            }
        }
    }

    /// El teclado sobre el árbol, solo mientras ninguna caja de texto lo tiene (el editor de la
    /// nota, crear o renombrar): ahí las flechas son del texto.
    fn tree_keys(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() || self.creating.is_some() || self.rename_active {
            return;
        }
        let keys = [
            egui::Key::ArrowDown,
            egui::Key::ArrowUp,
            egui::Key::ArrowRight,
            egui::Key::ArrowLeft,
            egui::Key::Enter,
        ];
        let Some(key) = ctx.input_mut(|i| {
            keys.into_iter()
                .find(|k| i.consume_key(egui::Modifiers::NONE, *k))
        }) else {
            return;
        };
        let mut rows = Vec::new();
        visible_rows(&self.tree, None, &mut rows);
        let mark = self.cursor.as_ref().or(self.selected.as_ref());
        let at = mark.and_then(|p| rows.iter().position(|r| &r.path == p));
        match tree_key(&rows, at, key) {
            Some(TreeKey::Cursor(path)) => self.cursor = Some(path),
            Some(TreeKey::Act(action)) => self.apply_action(action),
            None => {}
        }
    }

    fn apply_action(&mut self, action: TreeAction) {
        match action {
            TreeAction::Toggle(path) => {
                toggle_expand(&mut self.tree, &path);
                self.cursor = Some(path);
            }
            TreeAction::Select(path) => {
                self.cursor = Some(path.clone());
                if path.is_file() {
                    self.rename_active = false;
                    self.open_path(path);
                } else {
                    self.selected = Some(path);
                }
            }
            TreeAction::Move { src, dst_dir } => {
                let Some(name) = src.file_name() else {
                    return;
                };
                let dst = dst_dir.join(name);
                if dst == src || dst.exists() {
                    return;
                }
                if std::fs::rename(&src, &dst).is_ok() {
                    if self.selected.as_ref() == Some(&src) {
                        self.selected = Some(dst);
                    }
                    self.rescan();
                }
            }
            TreeAction::CreateIn { parent, is_folder } => {
                self.creating = Some((parent, is_folder));
                self.create_buffer.clear();
                self.focus_create_next = true;
            }
            TreeAction::Delete(path) => {
                let result = if path.is_dir() {
                    std::fs::remove_dir_all(&path)
                } else {
                    std::fs::remove_file(&path)
                };
                if result.is_ok() {
                    self.tabs.retain(|t| t.path != path);
                    if self.selected.as_ref() == Some(&path) {
                        self.selected = None;
                        self.content.clear();
                        self.dirty = false;
                    }
                    self.rescan();
                }
            }
            TreeAction::StartRename(path) => {
                self.selected = Some(path.clone());
                if let Ok(content) = std::fs::read_to_string(&path) {
                    self.content = content;
                    self.dirty = false;
                }
                let filename = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.rename_buffer = filename;
                self.rename_active = true;
                self.focus_rename_next = true;
            }
        }
    }

    pub fn save(&mut self) {
        if let Some(path) = &self.selected {
            if std::fs::write(path, &self.content).is_ok() {
                self.dirty = false;
                let p = path.clone();
                if let Some(t) = self.tabs.iter_mut().find(|t| t.path == p) {
                    t.buffer = self.content.clone();
                    t.dirty = false;
                }
                // Time-machine: commit silencioso en thread aparte (gated
                // por config; off por defecto).
                if self.git_time_machine {
                    let vault = self.root.clone();
                    if let Some(rel) = crate::vault_git::relative_in_vault(&vault, &p) {
                        let msg = format!("save: {}", rel.to_string_lossy());
                        std::thread::spawn(move || {
                            if let Err(e) = crate::vault_git::commit_note(&vault, &rel, &msg) {
                                tracing::warn!(
                                    "vault_git commit falló ({e}); save en disco sí se hizo"
                                );
                            }
                        });
                    }
                }
            }
        }
    }

    fn commit_rename(&mut self) {
        let Some(old) = self.selected.clone() else {
            return;
        };
        let new_name = self.rename_buffer.trim().to_string();
        self.rename_active = false;
        if new_name.is_empty() {
            return;
        }
        let parent = old.parent().unwrap_or(&self.root);
        let new_path = parent.join(&new_name);
        if new_path == old {
            return;
        }
        if std::fs::rename(&old, &new_path).is_ok() {
            self.selected = Some(new_path);
            self.rescan();
        }
    }

    /// Barra superior fija: zona izquierda con el toggle de explorer + área
    /// de tabs con scroll horizontal propio. El toggle NUNCA se mueve
    /// (queda pegado a la izquierda); los tabs scrollean bajo su propio rect.
    fn render_top_bar(&mut self, ui: &mut egui::Ui) {
        let total_w = ui.available_width();
        let toggle_w = 42.0;

        ui.horizontal(|ui| {
            // Zona fija izquierda
            ui.allocate_ui_with_layout(
                Vec2::new(toggle_w, 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    let tooltip = if self.sidebar_visible {
                        "Ocultar explorer (Ctrl+B)"
                    } else {
                        "Mostrar explorer (Ctrl+B)"
                    };
                    let active_color = if self.sidebar_visible {
                        COL_TEXT
                    } else {
                        COL_MUTED
                    };
                    ui.add_space(8.0);
                    if ui
                        .add_sized(
                            [28.0, 24.0],
                            egui::Button::new(
                                RichText::new(icons::SIDEBAR_TOGGLE)
                                    .size(15.0)
                                    .color(active_color),
                            )
                            .fill(Color32::TRANSPARENT)
                            .corner_radius(CornerRadius::same(4)),
                        )
                        .on_hover_text(tooltip)
                        .clicked()
                    {
                        self.sidebar_visible = !self.sidebar_visible;
                    }
                },
            );

            // Zona de tabs con scroll horizontal — no afecta al toggle
            let tabs_area_w = (total_w - toggle_w - 6.0).max(100.0);
            ui.allocate_ui_with_layout(
                Vec2::new(tabs_area_w, 32.0),
                Layout::left_to_right(Align::Center),
                |ui| {
                    if self.tabs.is_empty() {
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new("Sin notas abiertas")
                                .size(11.5)
                                .color(COL_MUTED),
                        );
                        return;
                    }
                    self.render_tabs_row(ui);
                },
            );
        });
    }

    fn render_tabs_row(&mut self, ui: &mut egui::Ui) {
        let mut open_target: Option<PathBuf> = None;
        let mut close_target: Option<PathBuf> = None;
        egui::ScrollArea::horizontal()
            .id_salt("notes_tabs_scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for tab in &self.tabs {
                        let active = self.selected.as_ref() == Some(&tab.path);
                        let name = tab
                            .path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "?".to_string());
                        let text_color = if active { COL_TEXT } else { COL_MUTED };
                        let fill = if active {
                            COL_SELECTED
                        } else {
                            Color32::TRANSPARENT
                        };
                        // Tab renderizado manualmente para tener control total.
                        // Ancho = texto + dot + padding + × (si aplica).
                        let name_galley = ui.painter().layout_no_wrap(
                            name.clone(),
                            egui::FontId::proportional(12.5),
                            text_color,
                        );
                        let dot_w = if tab.dirty { 14.0 } else { 0.0 };
                        let close_w = 18.0;
                        let tab_w = name_galley.size().x + dot_w + close_w + 16.0;
                        let tab_h = 26.0;
                        let (rect, resp) = ui.allocate_exact_size(
                            egui::vec2(tab_w, tab_h),
                            egui::Sense::click_and_drag(),
                        );
                        // Fondo
                        if fill != Color32::TRANSPARENT {
                            ui.painter()
                                .rect_filled(rect, CornerRadius::same(ROW_RADIUS), fill);
                        }
                        if active {
                            ui.painter().rect_stroke(
                                rect,
                                CornerRadius::same(ROW_RADIUS),
                                Stroke::new(1.0, COL_BLUE.linear_multiply(0.35)),
                                StrokeKind::Inside,
                            );
                        }
                        if resp.hovered() && !active {
                            ui.painter().rect_filled(
                                rect,
                                CornerRadius::same(ROW_RADIUS),
                                COL_HOVER,
                            );
                        }
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        // Dot dirty (círculo pintado real, no char)
                        let mut x_cursor = rect.left() + 10.0;
                        if tab.dirty {
                            ui.painter().circle_filled(
                                egui::pos2(x_cursor + 3.5, rect.center().y),
                                3.5,
                                COL_GREEN,
                            );
                            x_cursor += 12.0;
                        }
                        // Texto
                        ui.painter().galley(
                            egui::pos2(x_cursor, rect.center().y - name_galley.size().y / 2.0),
                            name_galley,
                            text_color,
                        );
                        // × dentro del rect del tab
                        let show_close = resp.hovered() || active;
                        if show_close {
                            let x_pos = egui::pos2(rect.right() - 10.0, rect.center().y);
                            let x_rect =
                                egui::Rect::from_center_size(x_pos, egui::vec2(14.0, 14.0));
                            let x_resp =
                                ui.interact(x_rect, resp.id.with("close"), egui::Sense::click());
                            if x_resp.hovered() {
                                ui.painter().rect_filled(
                                    x_rect,
                                    CornerRadius::same(3),
                                    tok::BG_SELECTED,
                                );
                            }
                            let x_color = if x_resp.hovered() {
                                COL_TEXT
                            } else {
                                COL_MUTED
                            };
                            ui.painter().text(
                                x_pos,
                                egui::Align2::CENTER_CENTER,
                                "×",
                                egui::FontId::proportional(14.0),
                                x_color,
                            );
                            if x_resp.clicked() {
                                close_target = Some(tab.path.clone());
                            }
                        }
                        // Interacciones del rect completo
                        if resp.clicked() {
                            open_target = Some(tab.path.clone());
                        }
                        if resp.middle_clicked() {
                            close_target = Some(tab.path.clone());
                        }
                        ui.add_space(3.0);
                    }
                });
            });
        if let Some(p) = open_target {
            self.open_path(p);
        }
        if let Some(p) = close_target {
            self.close_tab(&p);
        }
    }

    fn render_breadcrumbs(&self, ui: &mut egui::Ui) {
        let Some(sel) = &self.selected else {
            return;
        };
        let rel = sel.strip_prefix(&self.root).unwrap_or(sel);
        // Solo las carpetas: el último componente es el nombre del archivo y
        // ya está en su pestaña (CA12). La ruta sí aporta algo que la pestaña
        // no da —dónde vive la nota—, así que se conserva.
        let mut parts: Vec<String> = rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect();
        parts.pop();
        if parts.is_empty() {
            // Nota en la raíz del vault: no hay ruta que enseñar.
            return;
        }
        ui.horizontal(|ui| {
            for (i, p) in parts.iter().enumerate() {
                if i > 0 {
                    ui.label(RichText::new(" / ").size(11.0).color(COL_MUTED));
                }
                ui.label(RichText::new(p).size(11.0).color(COL_MUTED));
            }
        });
    }

    fn ui_editor(&mut self, ui: &mut egui::Ui) {
        egui::Frame::default()
            .fill(COL_BG_DARK)
            .inner_margin(Margin::symmetric(12, 8))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(ui.available_height());

                // Empty state: sin nota seleccionada → render limpio.
                // Solo top-bar (con tabs / +nota) + estado vacío centrado.
                // Ocultamos toolbar de editor + breadcrumbs para no contaminar.
                if self.selected.is_none() {
                    self.render_top_bar(ui);
                    ui.add_space(8.0);
                    crate::app::draw_empty_state(
                        ui,
                        crate::icons::NOTES,
                        "Selecciona o crea una nota",
                        "Tus notas Markdown del vault se abrirán aquí",
                    );
                    return;
                }

                self.render_top_bar(ui);
                if !self.tabs.is_empty() {
                    ui.add_space(2.0);
                }
                self.ui_editor_toolbar(ui);
                ui.add_space(4.0);
                self.render_breadcrumbs(ui);
                ui.add_space(4.0);

                // Fade-in del editor cuando cambia la nota activa.
                let anim_id =
                    egui::Id::new(("note_fade", self.selected.as_ref().map(|p| p.as_path())));
                let alpha = ui.ctx().animate_bool_with_time(anim_id, true, 0.18);
                ui.scope(|ui| {
                    ui.multiply_opacity(alpha);
                    match self.mode {
                        EditorMode::Edit => self.ui_edit_body(ui),
                        EditorMode::Preview => self.ui_preview_body(ui),
                    }
                });
            });
    }

    fn ui_editor_toolbar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let tb_btn = |icon: &str, color: Color32| {
                egui::Button::new(RichText::new(icon).size(13.0).color(color))
                    .fill(Color32::TRANSPARENT)
                    .corner_radius(3)
            };

            // Mostrar explorer si está oculto
            if !self.sidebar_visible {
                if ui
                    .add_sized([26.0, 22.0], tb_btn(icons::FOLDER_OPEN, COL_MUTED))
                    .on_hover_text("Show explorer (Ctrl+B)")
                    .clicked()
                {
                    self.sidebar_visible = true;
                }
            }

            // Save
            let save_color = if self.dirty { COL_GREEN } else { COL_MUTED };
            if ui
                .add_sized([26.0, 22.0], tb_btn(icons::SAVE, save_color))
                .on_hover_text("Save (Ctrl+S)")
                .clicked()
            {
                self.save();
            }

            // Conmutador Editar / Vista previa: los dos estados a la vista,
            // no un botón que alterna y obliga a deducir en cuál estás
            // (HU-001 · CA13).
            for (m, icon, tip) in [
                (EditorMode::Edit, icons::EDIT, "Editar"),
                (EditorMode::Preview, icons::PREVIEW, "Vista previa"),
            ] {
                let on = self.mode == m;
                let btn = egui::Button::new(RichText::new(icon).size(13.0).color(if on {
                    COL_TEXT
                } else {
                    COL_MUTED
                }))
                .fill(if on {
                    COL_SELECTED
                } else {
                    Color32::TRANSPARENT
                })
                .corner_radius(3);
                if ui.add_sized([26.0, 22.0], btn).on_hover_text(tip).clicked() {
                    self.mode = m;
                }
            }

            ui.add_space(8.0);

            // El nombre del archivo vive en su pestaña y en ningún otro sitio
            // (CA12): antes se repetía aquí y otra vez en la ruta. Solo se
            // muestra mientras se renombra, que es cuando hay que verlo.
            if self.rename_active {
                let resp = ui.add(
                    egui::TextEdit::singleline(&mut self.rename_buffer)
                        .desired_width(ui.available_width() - 80.0),
                );
                if self.focus_rename_next {
                    resp.request_focus();
                    self.focus_rename_next = false;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    self.commit_rename();
                } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.rename_active = false;
                }
            } else if self.dirty {
                // Sin nombre, pero sí el aviso de cambios sin guardar: es
                // estado, no identidad.
                ui.label(RichText::new("● sin guardar").size(11.0).color(COL_GREEN));
            }

            // Delete (right-aligned)
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .add_sized(
                        [26.0, 22.0],
                        egui::Button::new(
                            RichText::new(icons::DELETE)
                                .size(13.0)
                                .color(tok::ACCENT_DANGER),
                        ),
                    )
                    .on_hover_text("Delete file")
                    .clicked()
                {
                    if let Some(path) = self.selected.clone() {
                        if std::fs::remove_file(&path).is_ok() {
                            self.selected = None;
                            self.content.clear();
                            self.dirty = false;
                            self.rescan();
                        }
                    }
                }
            });
        });
    }

    fn ui_edit_body(&mut self, ui: &mut egui::Ui) {
        let avail_h = ui.available_height();
        // ~16px per row con font 12.5 mono. Aseguramos que el editor llene
        // toda la altura disponible, no solo los 20 rows por defecto.
        let rows = ((avail_h / 16.0) as usize).max(18);
        ScrollArea::vertical()
            .id_salt("notes_editor_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_height(avail_h);
                let before = self.content.clone();
                let resp = ui.add_sized(
                    [ui.available_width(), avail_h],
                    editor_markdown(&mut self.content, editor_id(), rows),
                );
                if self.focus_editor_next {
                    resp.request_focus();
                    self.focus_editor_next = false;
                }
                if resp.changed() && before != self.content {
                    self.dirty = true;
                    self.last_edit_at = Some(std::time::Instant::now());
                    if let Some(p) = self.selected.clone() {
                        if let Some(t) = self.tabs.iter_mut().find(|t| t.path == p) {
                            t.buffer = self.content.clone();
                            t.dirty = true;
                        }
                    }
                }
                // Ctrl+S
                if resp.has_focus() && ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::S))
                {
                    self.save();
                }
            });
    }

    fn ui_preview_body(&mut self, ui: &mut egui::Ui) {
        ScrollArea::vertical()
            .id_salt("notes_preview_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                mostrar_markdown(ui, &mut self.md_cache, &self.content);
                self.ui_backlinks(ui);
            });
    }

    fn ui_backlinks(&mut self, ui: &mut egui::Ui) {
        let Some(current) = self.selected.clone() else {
            return;
        };
        // TTL 5s — barato y suficiente para vaults medianos.
        self.backlinks_idx.ensure_fresh(&self.root, 5);
        let sources = self.backlinks_idx.for_path(&current);
        if sources.is_empty() {
            return;
        }

        ui.add_space(14.0);
        ui.separator();
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(format!(
                "{} {}",
                crate::icons::LINK,
                if sources.len() == 1 {
                    "1 mención".to_string()
                } else {
                    format!("{} menciones", sources.len())
                }
            ))
            .size(11.5)
            .strong()
            .color(tok::TEXT_MUTED),
        );
        ui.add_space(4.0);

        let mut to_open: Option<PathBuf> = None;
        for src in &sources {
            let title = egui::RichText::new(format!(" {} {}", crate::icons::FILE, src.display))
                .size(12.0)
                .color(tok::TEXT);
            let line_hint = egui::RichText::new(format!("L{}", src.line_number))
                .size(10.0)
                .color(tok::TEXT_MUTED);
            let resp = ui.horizontal(|ui| {
                let link = ui.add(egui::Label::new(title).sense(egui::Sense::click()));
                ui.label(line_hint);
                link
            });
            if resp.inner.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.inner.clicked() {
                to_open = Some(src.source.clone());
            }
            if !src.snippet.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(18.0);
                    ui.label(
                        egui::RichText::new(&src.snippet)
                            .size(10.5)
                            .italics()
                            .color(tok::TEXT_MUTED),
                    );
                });
            }
            ui.add_space(3.0);
        }
        if let Some(path) = to_open {
            self.open_path(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<VisibleRow> {
        let row = |p: &str, is_dir: bool, expanded: bool, parent: Option<&str>| VisibleRow {
            path: PathBuf::from(p),
            is_dir,
            expanded,
            parent: parent.map(PathBuf::from),
        };
        vec![
            row("/v/docs", true, true, None),
            row("/v/docs/a.md", false, false, Some("/v/docs")),
            row("/v/docs/b.md", false, false, Some("/v/docs")),
            row("/v/prompts", true, false, None),
            row("/v/z.md", false, false, None),
        ]
    }

    fn cursor(p: &str) -> Option<TreeKey> {
        Some(TreeKey::Cursor(PathBuf::from(p)))
    }

    #[test]
    fn las_flechas_recorren_las_filas_visibles_sin_salirse() {
        let r = rows();
        assert_eq!(tree_key(&r, None, egui::Key::ArrowDown), cursor("/v/docs"));
        assert_eq!(
            tree_key(&r, Some(0), egui::Key::ArrowDown),
            cursor("/v/docs/a.md")
        );
        assert_eq!(
            tree_key(&r, Some(4), egui::Key::ArrowDown),
            cursor("/v/z.md")
        );
        assert_eq!(tree_key(&r, Some(0), egui::Key::ArrowUp), cursor("/v/docs"));
    }

    #[test]
    fn derecha_abre_o_entra_e_izquierda_cierra_o_sube() {
        let r = rows();
        let toggle = |p: &str| Some(TreeKey::Act(TreeAction::Toggle(PathBuf::from(p))));
        // carpeta cerrada: → la abre; abierta: → entra al primer hijo
        assert_eq!(
            tree_key(&r, Some(3), egui::Key::ArrowRight),
            toggle("/v/prompts")
        );
        assert_eq!(
            tree_key(&r, Some(0), egui::Key::ArrowRight),
            cursor("/v/docs/a.md")
        );
        // carpeta abierta: ← la cierra; una nota: ← sube a su carpeta; en la raíz no hace nada
        assert_eq!(
            tree_key(&r, Some(0), egui::Key::ArrowLeft),
            toggle("/v/docs")
        );
        assert_eq!(
            tree_key(&r, Some(2), egui::Key::ArrowLeft),
            cursor("/v/docs")
        );
        assert_eq!(tree_key(&r, Some(4), egui::Key::ArrowLeft), None);
    }

    #[test]
    fn enter_abre_la_nota_o_alterna_la_carpeta() {
        let r = rows();
        assert_eq!(
            tree_key(&r, Some(1), egui::Key::Enter),
            Some(TreeKey::Act(TreeAction::Select(PathBuf::from(
                "/v/docs/a.md"
            ))))
        );
        assert_eq!(
            tree_key(&r, Some(3), egui::Key::Enter),
            Some(TreeKey::Act(TreeAction::Toggle(PathBuf::from(
                "/v/prompts"
            ))))
        );
        assert_eq!(tree_key(&[], None, egui::Key::ArrowDown), None);
    }

    /// Todo el texto dibujado en un frame: cada galería con el rectángulo de sus renglones (sin
    /// la sangría con que arranca un texto que sigue a otro en el mismo renglón).
    fn textos(salida: &egui::FullOutput) -> Vec<(String, Vec<egui::Rect>)> {
        salida
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) if !t.galley.text().trim().is_empty() => Some((
                    t.galley.text().to_string(),
                    t.galley
                        .rows
                        .iter()
                        .filter(|r| !r.row.glyphs.is_empty())
                        .map(|r| r.rect_without_leading_space().translate(t.pos.to_vec2()))
                        .collect(),
                )),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn las_filas_altas_de_una_tabla_no_se_montan_sobre_la_siguiente() {
        // como "Especificaciones del equipo" de SETUP.md: una celda que se parte en varias líneas
        let largo = "16 GB DDR4 2133 MT/s **non-ECC** (2× 8 GB) en **DUAL CHANNEL** — slots `DIMM_B1` y `DIMM_D1`. La plataforma es **quad channel** (canales A/B/C/D): quedan libres `DIMM_A1` y `DIMM_C1`.";
        let md = format!(
            "| Componente | Detalle |\n|---|---|\n| **CPU** | Xeon |\n| **RAM** | {largo} |\n| **GPU** | RX 580 |\n| **Audio** | {largo} |\n| **Red** | r8169 |\n"
        );
        let ctx = egui::Context::default();
        let mut cache = CommonMarkCache::default();
        let entrada = || egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(420.0, 900.0),
            )),
            ..Default::default()
        };
        // desde el primer frame, y también cuando ya se asentó
        for _ in 0..3 {
            let salida = ctx.run(entrada(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    crate::notes::mostrar_markdown(ui, &mut cache, &md);
                });
            });
            let textos = textos(&salida);
            let pos = |nombre: &str| {
                textos
                    .iter()
                    .position(|(t, _)| t == nombre)
                    .unwrap_or_else(|| panic!("no se dibujó {nombre}"))
            };
            let (ram, gpu) = (pos("RAM"), pos("GPU"));
            let caja = |rs: &[egui::Rect]| rs.iter().fold(egui::Rect::NOTHING, |a, b| a.union(*b));
            // la celda larga (lo dibujado entre RAM y GPU) sí se partió en varias líneas…
            let celda = textos[ram + 1..gpu]
                .iter()
                .fold(egui::Rect::NOTHING, |r, (_, t)| r.union(caja(t)));
            let renglon = caja(&textos[ram].1).height();
            assert!(celda.height() > renglon * 2.0, "{celda:?}");
            // …y la fila siguiente empieza debajo de ella
            let fila_gpu = caja(&textos[gpu].1);
            assert!(
                fila_gpu.top() >= celda.bottom() - 0.5,
                "GPU {fila_gpu:?} sobre la celda de RAM {celda:?}"
            );
            // y ningún renglón de texto se pisa con otro (más allá del redondeo entre vecinos)
            let renglones: Vec<_> = textos
                .iter()
                .flat_map(|(t, rs)| rs.iter().map(move |r| (t, *r)))
                .collect();
            for (i, (ta, a)) in renglones.iter().enumerate() {
                for (tb, b) in &renglones[i + 1..] {
                    let cruce = a.intersect(*b);
                    assert!(
                        cruce.width() <= 1.5 || cruce.height() <= 1.5,
                        "«{ta}» {a:?} se monta sobre «{tb}» {b:?}"
                    );
                }
            }
        }
    }
}
