use crate::design as tok;
use egui::{Color32, CornerRadius, Frame, Margin, Pos2, Rect, RichText, Sense, Stroke, Ui, Vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const COL_BG: Color32 = tok::BG_PANEL;
const COL_NODE: Color32 = tok::ACCENT;
const COL_NODE_HOVER: Color32 = tok::ACCENT_HOVER;
const COL_EDGE: Color32 = Color32::from_rgba_premultiplied(0x50, 0x55, 0x70, 0);
const COL_TEXT: Color32 = tok::TEXT;
const COL_MUTED: Color32 = tok::TEXT_MUTED;

pub struct GraphNode {
    pub path: PathBuf,
    pub title: String,
    pub pos: Pos2,
}

pub struct GraphView {
    nodes: Vec<GraphNode>,
    edges: Vec<(usize, usize)>,
    dragging: Option<usize>,
    drag_offset: Vec2,
    built: bool,
}

pub enum GraphAction {
    None,
    OpenNote(PathBuf),
}

impl GraphView {
    pub fn new() -> Self {
        Self {
            nodes: Vec::new(),
            edges: Vec::new(),
            dragging: None,
            drag_offset: Vec2::ZERO,
            built: false,
        }
    }

    /// Construye el grafo: cada nota es un nodo; cada `[[link]]` dentro
    /// apuntando a otra nota del vault es una arista.
    /// Luego ejecuta 200 iteraciones de force-directed para layout estable.
    pub fn rebuild(&mut self, root: &Path, note_paths: &[PathBuf]) {
        let mut stem_to_idx: HashMap<String, usize> = HashMap::new();
        self.nodes.clear();
        for p in note_paths {
            let stem = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let idx = self.nodes.len();
            stem_to_idx.insert(stem.clone(), idx);
            self.nodes.push(GraphNode {
                path: p.clone(),
                title: stem,
                pos: Pos2::ZERO,
            });
        }

        // Layout inicial: circular
        let n = self.nodes.len().max(1);
        let radius = 180.0;
        let center = Pos2::new(0.0, 0.0);
        for (i, node) in self.nodes.iter_mut().enumerate() {
            let angle = (i as f32) / (n as f32) * std::f32::consts::TAU;
            node.pos = Pos2::new(
                center.x + radius * angle.cos(),
                center.y + radius * angle.sin(),
            );
        }

        // Construir edges parseando `[[link]]` en el contenido
        self.edges.clear();
        let mut seen: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
        for (src_idx, node) in self.nodes.iter().enumerate() {
            let Ok(content) = std::fs::read_to_string(&node.path) else {
                continue;
            };
            let mut i = 0;
            let bytes = content.as_bytes();
            while i + 1 < bytes.len() {
                if bytes[i] == b'[' && bytes[i + 1] == b'[' {
                    let start = i + 2;
                    let Some(end) = find_close_double_bracket(&bytes[start..]) else {
                        break;
                    };
                    let link = &content[start..start + end];
                    // Soportar [[nombre|alias]] → nombre
                    let target = link.split('|').next().unwrap_or(link).trim();
                    if let Some(&tgt_idx) = stem_to_idx.get(target) {
                        if tgt_idx != src_idx {
                            let e = (src_idx.min(tgt_idx), src_idx.max(tgt_idx));
                            if seen.insert(e) {
                                self.edges.push((src_idx, tgt_idx));
                            }
                        }
                    }
                    i = start + end + 2;
                } else {
                    i += 1;
                }
            }
        }
        let _ = root;

        // Force-directed relaxation (200 iteraciones)
        if self.nodes.len() > 1 {
            self.relax(200);
        }
        self.built = true;
    }

    fn relax(&mut self, iterations: usize) {
        let n = self.nodes.len();
        let k_repulse = 8000.0;
        let k_attract = 0.04;
        let rest_len = 120.0;
        let damping = 0.85;
        let mut velocities = vec![Vec2::ZERO; n];

        for _ in 0..iterations {
            let mut forces = vec![Vec2::ZERO; n];
            // Repulsión
            for i in 0..n {
                for j in (i + 1)..n {
                    let delta = self.nodes[i].pos - self.nodes[j].pos;
                    let dist = delta.length().max(1.0);
                    let force = delta.normalized() * (k_repulse / (dist * dist));
                    forces[i] += force;
                    forces[j] -= force;
                }
            }
            // Atracción
            for &(a, b) in &self.edges {
                let delta = self.nodes[b].pos - self.nodes[a].pos;
                let dist = delta.length().max(1.0);
                let force = delta.normalized() * (dist - rest_len) * k_attract;
                forces[a] += force;
                forces[b] -= force;
            }
            // Integrar
            for i in 0..n {
                velocities[i] = (velocities[i] + forces[i]) * damping;
                self.nodes[i].pos += velocities[i];
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) -> GraphAction {
        let mut action = GraphAction::None;
        let avail = ui.available_size();
        let (rect, resp) = ui.allocate_exact_size(avail, Sense::click_and_drag());

        ui.painter()
            .rect_filled(rect, CornerRadius::same(4), COL_BG);

        if self.nodes.is_empty() {
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Sin notas en el vault",
                egui::FontId::proportional(13.0),
                COL_MUTED,
            );
            return action;
        }

        // Centrar el grafo en el rect disponible
        let center = rect.center();
        let node_radius = 8.0;

        // Dibujar aristas
        let edge_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(0x60, 0x65, 0x80, 140));
        for &(a, b) in &self.edges {
            let pa = center + self.nodes[a].pos.to_vec2();
            let pb = center + self.nodes[b].pos.to_vec2();
            ui.painter().line_segment([pa, pb], edge_stroke);
        }
        let _ = COL_EDGE;

        // Drag handling
        let ptr = ui.ctx().pointer_hover_pos();
        if let Some(pos) = ptr {
            if resp.drag_started() {
                for (i, node) in self.nodes.iter().enumerate() {
                    let np = center + node.pos.to_vec2();
                    if (np - pos).length() < node_radius + 4.0 {
                        self.dragging = Some(i);
                        self.drag_offset = np - pos;
                        break;
                    }
                }
            }
            if resp.dragged() {
                if let Some(i) = self.dragging {
                    let new_pos = pos + self.drag_offset;
                    self.nodes[i].pos = (new_pos - center).to_pos2();
                }
            }
            if resp.drag_stopped() {
                self.dragging = None;
            }
        }

        // Dibujar nodos
        for (_i, node) in self.nodes.iter().enumerate() {
            let np = center + node.pos.to_vec2();
            let node_rect = Rect::from_center_size(np, Vec2::splat(node_radius * 2.0));
            let is_hovered = ptr
                .map(|p| (p - np).length() < node_radius + 2.0)
                .unwrap_or(false);
            let color = if is_hovered { COL_NODE_HOVER } else { COL_NODE };
            ui.painter().circle_filled(np, node_radius, color);

            // Label debajo del nodo
            ui.painter().text(
                np + Vec2::new(0.0, node_radius + 4.0),
                egui::Align2::CENTER_TOP,
                &node.title,
                egui::FontId::proportional(10.5),
                COL_TEXT,
            );

            // Click → abrir
            let _ = node_rect;
            if is_hovered && resp.clicked() && self.dragging.is_none() {
                action = GraphAction::OpenNote(node.path.clone());
            }
        }

        // Panel de info en esquina
        Frame::default()
            .fill(Color32::from_rgba_unmultiplied(0x16, 0x17, 0x1C, 220))
            .stroke(Stroke::new(1.0, tok::BORDER))
            .corner_radius(CornerRadius::same(4))
            .inner_margin(Margin::symmetric(8, 4))
            .show(ui, |ui| {
                ui.label(
                    RichText::new(format!(
                        "{} notas · {} enlaces",
                        self.nodes.len(),
                        self.edges.len()
                    ))
                    .size(10.5)
                    .color(COL_MUTED),
                );
            });

        action
    }

    #[allow(dead_code)]
    pub fn needs_build(&self) -> bool {
        !self.built
    }
}

fn find_close_double_bracket(haystack: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i + 1 < haystack.len() {
        if haystack[i] == b']' && haystack[i + 1] == b']' {
            return Some(i);
        }
        if haystack[i] == b'\n' {
            return None; // no se permiten saltos de línea dentro del link
        }
        i += 1;
    }
    None
}
