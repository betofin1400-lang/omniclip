//! Ventana del lector de markdown: `omniclip-popup --open archivo.md`.
//!
//! Es una ventana normal (`xdg_toplevel`), no el popup de capa: Hyprland la
//! gestiona como a cualquier app y se puede dejar abierta. Vive en el mismo
//! proceso que el popup (ver `main.rs`), así que comparte el dispositivo de
//! GPU y la caché de syntect del panel de notas.
//!
//! Abre con el editor y la vista previa lado a lado. Cuando el archivo cambia
//! en disco (las sesiones de Claude reescriben los `.md` mientras se leen),
//! `vigia.rs` avisa y el lector relee: si no hay cambios sin guardar, recarga
//! sola; si los hay, no pisa el texto y muestra un aviso para elegir.

use crate::design as tok;
use crate::icons;
use crate::vista_md::VistaVirtual;
use egui::{Color32, Key, KeyboardShortcut, Margin, Modifiers, RichText, ScrollArea};
use egui_commonmark::CommonMarkCache;
use std::path::{Path, PathBuf};

/// app_id de la ventana. Sirve para reglas de Hyprland (`windowrule`) y casa
/// con `StartupWMClass` del `.desktop`.
pub const APP_ID: &str = "omniclip-lector";

#[cfg(test)]
mod banco;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Modo {
    Editor,
    LadoALado,
    Vista,
}

/// Zoom de la ventana: Ctrl+rueda, Ctrl + / Ctrl - y Ctrl 0 para volver al 100 %.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Zoom {
    Mas,
    Menos,
    Reiniciar,
    /// lo que egui junta de Ctrl+rueda en este frame (multiplicativo)
    Factor(f32),
}

/// Editor y vista juntos se apilan (editor arriba, vista abajo) en una ventana más alta que
/// ancha, como en un monitor vertical; si no, van lado a lado (editor a la izquierda).
pub fn apilar(ancho: f32, alto: f32) -> bool {
    alto > ancho
}

pub const ZOOM_MIN: f32 = 0.5;
pub const ZOOM_MAX: f32 = 3.0;
const ZOOM_PASO: f32 = 1.1;

/// El zoom que sigue a `actual` con `accion`, siempre dentro de [ZOOM_MIN, ZOOM_MAX].
pub fn zoom_siguiente(actual: f32, accion: Zoom) -> f32 {
    let nuevo = match accion {
        Zoom::Mas => actual * ZOOM_PASO,
        Zoom::Menos => actual / ZOOM_PASO,
        Zoom::Reiniciar => 1.0,
        Zoom::Factor(f) => actual * f,
    };
    nuevo.clamp(ZOOM_MIN, ZOOM_MAX)
}

/// Qué hacer cuando el archivo cambia en disco.
#[derive(Debug, PartialEq, Eq)]
pub enum CambioExterno {
    /// El disco sigue igual a lo que conocíamos (p. ej. lo escribimos nosotros).
    Ninguno,
    /// No hay conflicto: se adopta lo del disco.
    Recargar,
    /// Hay cambios sin guardar y el disco trae otra cosa: preguntar.
    Avisar,
}

/// Decide ante un cambio en disco. `base` es el último contenido de disco
/// conocido (el cargado o el guardado); `buffer`, lo que hay en el editor.
pub fn decidir_cambio_externo(buffer: &str, base: &str, disco: &str) -> CambioExterno {
    if disco == base {
        CambioExterno::Ninguno
    } else if buffer == base || buffer == disco {
        // Sin cambios propios, o los propios ya coinciden con el disco.
        CambioExterno::Recargar
    } else {
        CambioExterno::Avisar
    }
}

#[derive(Debug, PartialEq, Eq)]
enum EstadoDisco {
    Ok,
    /// El archivo ya no está. Ctrl+S lo vuelve a crear.
    Borrado,
    Error(String),
}

pub struct Lector {
    ruta: PathBuf,
    texto: String,
    /// Último contenido de disco conocido.
    base: String,
    sucio: bool,
    /// Contenido externo que llegó con cambios sin guardar: espera decisión.
    pendiente: Option<String>,
    disco: EstadoDisco,
    modo: Modo,
    confirmar_cierre: bool,
    cerrar: bool,
    error_guardar: Option<String>,
    /// la vista previa: solo dibuja los bloques que se ven
    vista: VistaVirtual,
}

impl Lector {
    pub fn abrir(ruta: PathBuf) -> std::io::Result<Self> {
        let contenido = std::fs::read_to_string(&ruta)?;
        Ok(Self::nuevo(ruta, contenido))
    }

    fn nuevo(ruta: PathBuf, contenido: String) -> Self {
        Self {
            ruta,
            texto: contenido.clone(),
            base: contenido,
            sucio: false,
            pendiente: None,
            disco: EstadoDisco::Ok,
            // para leer: la vista previa sola; el editor queda a un clic en la barra
            modo: Modo::Vista,
            confirmar_cierre: false,
            cerrar: false,
            error_guardar: None,
            vista: VistaVirtual::default(),
        }
    }

    pub fn ruta(&self) -> &Path {
        &self.ruta
    }

    /// Título de la ventana: nombre del archivo, con `●` si hay cambios.
    pub fn titulo(&self) -> String {
        let nombre = self
            .ruta
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        format!("{}{nombre} — omniclip", if self.sucio { "● " } else { "" })
    }

    /// El archivo cambió en disco: releerlo y decidir.
    pub fn releer(&mut self) {
        let leido = std::fs::read_to_string(&self.ruta);
        self.aplicar_lectura(leido);
    }

    fn aplicar_lectura(&mut self, leido: std::io::Result<String>) {
        match leido {
            Ok(disco) => {
                self.disco = EstadoDisco::Ok;
                match decidir_cambio_externo(&self.texto, &self.base, &disco) {
                    // Si había un aviso y el disco volvió a lo conocido, ya
                    // no hay conflicto que resolver.
                    CambioExterno::Ninguno => self.pendiente = None,
                    CambioExterno::Recargar => self.adoptar(disco),
                    CambioExterno::Avisar => self.pendiente = Some(disco),
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                self.disco = EstadoDisco::Borrado;
            }
            Err(e) => self.disco = EstadoDisco::Error(e.to_string()),
        }
    }

    fn adoptar(&mut self, disco: String) {
        self.texto = disco.clone();
        self.base = disco;
        self.sucio = false;
        self.pendiente = None;
    }

    /// Aviso: tirar lo propio y quedarse con lo del disco.
    fn recargar_pendiente(&mut self) {
        if let Some(disco) = self.pendiente.take() {
            self.adoptar(disco);
        }
    }

    /// Aviso: quedarse con lo propio. Lo del disco pasa a ser la base, así que
    /// el buffer queda sucio y el próximo Ctrl+S lo sobrescribe.
    fn conservar_mio(&mut self) {
        if let Some(disco) = self.pendiente.take() {
            self.base = disco;
            self.sucio = self.texto != self.base;
        }
    }

    pub fn guardar(&mut self) -> bool {
        match std::fs::write(&self.ruta, &self.texto) {
            Ok(()) => {
                self.base = self.texto.clone();
                self.sucio = false;
                self.pendiente = None;
                self.disco = EstadoDisco::Ok;
                self.error_guardar = None;
                true
            }
            Err(e) => {
                self.error_guardar = Some(e.to_string());
                false
            }
        }
    }

    /// Escape, el botón de cerrar o Super+Q. Con cambios sin guardar no
    /// cierra: pide confirmación.
    pub fn pedir_cierre(&mut self) {
        if self.sucio {
            self.confirmar_cierre = true;
        } else {
            self.cerrar = true;
        }
    }

    pub fn take_cerrar(&mut self) -> bool {
        std::mem::replace(&mut self.cerrar, false)
    }

    pub fn ui(&mut self, ctx: &egui::Context, cache: &mut CommonMarkCache) {
        // Escape con el foco en el editor solo lo suelta (lo hace el propio
        // TextEdit); sin foco, cierra. Así no se cierra la ventana a mitad de
        // escribir.
        let habia_foco = ctx.memory(|m| m.focused().is_some());
        self.zoom_teclado(ctx);
        if ctx.input_mut(|i| i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, Key::S)))
        {
            self.guardar();
        }
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if self.confirmar_cierre {
                self.confirmar_cierre = false;
            } else if !habia_foco {
                self.pedir_cierre();
            }
        }

        egui::TopBottomPanel::top("lector_barra")
            .frame(
                egui::Frame::default()
                    .fill(tok::BG_PANEL)
                    .inner_margin(Margin::symmetric(10, 6)),
            )
            .show(ctx, |ui| self.ui_barra(ui));

        if self.hay_avisos() {
            egui::TopBottomPanel::top("lector_avisos")
                .frame(
                    egui::Frame::default()
                        .fill(tok::BG_ACTIVITY)
                        .inner_margin(Margin::symmetric(10, 6)),
                )
                .show(ctx, |ui| self.ui_avisos(ui));
        }

        let marco = |fill: Color32| {
            egui::Frame::default()
                .fill(fill)
                .inner_margin(Margin::symmetric(12, 8))
        };
        match self.modo {
            Modo::LadoALado => {
                let area = ctx.content_rect();
                if apilar(area.width(), area.height()) {
                    egui::TopBottomPanel::top("lector_editor_arriba")
                        .resizable(true)
                        .default_height(area.height() / 2.0)
                        .height_range(120.0..=f32::INFINITY)
                        .frame(marco(tok::BG_PANEL))
                        .show(ctx, |ui| self.ui_editor(ui));
                } else {
                    egui::SidePanel::left("lector_editor")
                        .resizable(true)
                        .default_width(area.width() / 2.0)
                        .width_range(200.0..=f32::INFINITY)
                        .frame(marco(tok::BG_PANEL))
                        .show(ctx, |ui| self.ui_editor(ui));
                }
                egui::CentralPanel::default()
                    .frame(marco(tok::BG_CONTENT))
                    .show(ctx, |ui| ui_vista(ui, cache, &mut self.vista, &self.texto));
            }
            Modo::Editor => {
                egui::CentralPanel::default()
                    .frame(marco(tok::BG_PANEL))
                    .show(ctx, |ui| self.ui_editor(ui));
            }
            Modo::Vista => {
                egui::CentralPanel::default()
                    .frame(marco(tok::BG_CONTENT))
                    .show(ctx, |ui| ui_vista(ui, cache, &mut self.vista, &self.texto));
            }
        }
    }

    fn hay_avisos(&self) -> bool {
        self.confirmar_cierre
            || self.pendiente.is_some()
            || self.disco != EstadoDisco::Ok
            || self.error_guardar.is_some()
    }

    fn ui_barra(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let nombre = self
                .ruta
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            ui.label(RichText::new(nombre).strong().color(tok::TEXT));
            if let Some(dir) = self.ruta.parent() {
                ui.label(
                    RichText::new(dir.to_string_lossy())
                        .size(11.0)
                        .color(tok::TEXT_FAINT),
                );
            }
            if self.sucio {
                ui.label(
                    RichText::new("● sin guardar")
                        .size(11.0)
                        .color(tok::ACCENT_SUCCESS),
                );
            }

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let color = if self.sucio {
                    tok::ACCENT_SUCCESS
                } else {
                    tok::TEXT_MUTED
                };
                if ui
                    .button(RichText::new(icons::SAVE).color(color))
                    .on_hover_text("Guardar (Ctrl+S)")
                    .clicked()
                {
                    self.guardar();
                }
                ui.add_space(8.0);
                // el zoom, solo cuando no es el 100 %; un clic lo devuelve
                let z = wayapp::zoom(ui.ctx());
                if (z - 1.0).abs() > 0.01
                    && ui
                        .button(RichText::new(format!("{:.0} %", z * 100.0)).color(tok::TEXT_MUTED))
                        .on_hover_text(
                            "Zoom: Ctrl+rueda, Ctrl + / Ctrl -. Clic o Ctrl 0 para 100 %",
                        )
                        .clicked()
                {
                    wayapp::set_zoom(ui.ctx(), 1.0);
                }
                // De derecha a izquierda: el orden visual queda Editor ·
                // Lado a lado · Vista.
                for (m, icono, tip) in [
                    (Modo::Vista, icons::PREVIEW, "Solo vista previa"),
                    (
                        Modo::LadoALado,
                        icons::SIDEBAR_TOGGLE,
                        "Editor y vista (lado a lado, o apilados si la ventana es vertical)",
                    ),
                    (Modo::Editor, icons::EDIT, "Solo editor"),
                ] {
                    let on = self.modo == m;
                    if ui
                        .selectable_label(on, RichText::new(icono))
                        .on_hover_text(tip)
                        .clicked()
                    {
                        self.modo = m;
                    }
                }
            });
        });
    }

    /// Ctrl+rueda, Ctrl + / Ctrl - (también Ctrl =) y Ctrl 0. El zoom propio de egui con teclado
    /// se apaga para no aplicarlo dos veces; cada ventana tiene su contexto, así que no toca el popup.
    fn zoom_teclado(&mut self, ctx: &egui::Context) {
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let atajo = |i: &mut egui::InputState, k| {
            i.consume_shortcut(&KeyboardShortcut::new(Modifiers::COMMAND, k))
        };
        let accion = ctx.input_mut(|i| {
            if atajo(i, Key::Plus) || atajo(i, Key::Equals) {
                Some(Zoom::Mas)
            } else if atajo(i, Key::Minus) {
                Some(Zoom::Menos)
            } else if atajo(i, Key::Num0) {
                Some(Zoom::Reiniciar)
            } else {
                let d = i.zoom_delta();
                (d != 1.0).then_some(Zoom::Factor(d))
            }
        });
        if let Some(accion) = accion {
            wayapp::set_zoom(ctx, zoom_siguiente(wayapp::zoom(ctx), accion));
        }
    }

    fn ui_avisos(&mut self, ui: &mut egui::Ui) {
        if self.confirmar_cierre {
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new("Hay cambios sin guardar.").color(tok::ACCENT_WARNING));
                if ui.button("Guardar y cerrar").clicked() && self.guardar() {
                    self.cerrar = true;
                }
                if ui.button("Cerrar sin guardar").clicked() {
                    self.cerrar = true;
                }
                if ui.button("Cancelar (Esc)").clicked() {
                    self.confirmar_cierre = false;
                }
            });
        }
        if self.pendiente.is_some() {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new("El archivo cambió en disco y tienes cambios sin guardar.")
                        .color(tok::ACCENT_WARNING),
                );
                if ui
                    .button("Recargar del disco")
                    .on_hover_text("Descarta tus cambios")
                    .clicked()
                {
                    self.recargar_pendiente();
                }
                if ui
                    .button("Conservar los míos")
                    .on_hover_text("Al guardar se sobrescribe la versión del disco")
                    .clicked()
                {
                    self.conservar_mio();
                }
            });
        }
        match &self.disco {
            EstadoDisco::Ok => {}
            EstadoDisco::Borrado => {
                ui.label(
                    RichText::new("El archivo ya no existe en disco. Ctrl+S lo vuelve a crear.")
                        .color(tok::ACCENT_WARNING),
                );
            }
            EstadoDisco::Error(e) => {
                ui.label(
                    RichText::new(format!("No se pudo releer el archivo: {e}"))
                        .color(tok::ACCENT_DANGER),
                );
            }
        }
        if let Some(e) = &self.error_guardar {
            ui.label(RichText::new(format!("No se pudo guardar: {e}")).color(tok::ACCENT_DANGER));
        }
    }

    fn ui_editor(&mut self, ui: &mut egui::Ui) {
        let alto = ui.available_height();
        let filas = ((alto / 16.0) as usize).max(18);
        ScrollArea::vertical()
            .id_salt("lector_editor_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let resp = ui.add_sized(
                    [ui.available_width(), alto],
                    crate::notes::editor_markdown(
                        &mut self.texto,
                        egui::Id::new("lector_editor"),
                        filas,
                    ),
                );
                if resp.changed() {
                    self.sucio = self.texto != self.base;
                }
            });
    }
}

fn ui_vista(ui: &mut egui::Ui, cache: &mut CommonMarkCache, vista: &mut VistaVirtual, texto: &str) {
    // el ancho de la vista, fijo cada frame: el scroll vertical recuerda el ancho del contenido y,
    // sin esto, algo ancho una vez hacía que los párrafos se ajustaran a más que la ventana
    let ancho = ui.available_width();
    let id = egui::Id::new("lector_vista_scroll");
    vista.mostrar(ui, cache, texto, id, ancho);
}

#[cfg(test)]
mod tests {
    #[test]
    fn editor_y_vista_se_apilan_solo_en_una_ventana_vertical() {
        assert!(apilar(1068.0, 1912.0)); // el Dell vertical
        assert!(!apilar(1920.0, 1080.0)); // el AOC
        assert!(!apilar(800.0, 800.0));
    }

    #[test]
    fn el_zoom_sube_baja_vuelve_y_no_se_sale_de_sus_limites() {
        assert!((zoom_siguiente(1.0, Zoom::Mas) - 1.1).abs() < 1e-6);
        assert!((zoom_siguiente(1.1, Zoom::Menos) - 1.0).abs() < 1e-6);
        assert_eq!(zoom_siguiente(2.4, Zoom::Reiniciar), 1.0);
        assert!((zoom_siguiente(1.0, Zoom::Factor(1.25)) - 1.25).abs() < 1e-6);
        assert_eq!(zoom_siguiente(2.9, Zoom::Factor(4.0)), ZOOM_MAX);
        assert_eq!(zoom_siguiente(0.6, Zoom::Menos), ZOOM_MIN.max(0.6 / 1.1));
        assert_eq!(zoom_siguiente(0.5, Zoom::Factor(0.1)), ZOOM_MIN);
    }

    use super::*;
    use std::io;

    fn lector(texto: &str) -> Lector {
        Lector::nuevo(PathBuf::from("/tmp/x.md"), texto.to_string())
    }

    #[test]
    fn decision_ante_cambio_externo() {
        use CambioExterno::*;
        // Nuestro propio guardado (el disco ya es la base).
        assert_eq!(decidir_cambio_externo("a", "a", "a"), Ninguno);
        // Con cambios propios y el disco intacto: nada que hacer.
        assert_eq!(decidir_cambio_externo("mío", "a", "a"), Ninguno);
        // Sin cambios propios: recarga sola.
        assert_eq!(decidir_cambio_externo("a", "a", "b"), Recargar);
        // Los cambios propios ya son lo que llegó: no hay conflicto.
        assert_eq!(decidir_cambio_externo("b", "a", "b"), Recargar);
        // Cambios propios y el disco trae otra cosa: avisar.
        assert_eq!(decidir_cambio_externo("mío", "a", "b"), Avisar);
    }

    #[test]
    fn sin_cambios_propios_recarga_sola() {
        let mut l = lector("uno");
        l.aplicar_lectura(Ok("dos".into()));
        assert_eq!(l.texto, "dos");
        assert!(!l.sucio && l.pendiente.is_none());
    }

    #[test]
    fn con_cambios_propios_no_pisa_el_texto() {
        let mut l = lector("uno");
        l.texto = "editado".into();
        l.sucio = true;
        l.aplicar_lectura(Ok("dos".into()));
        assert_eq!(l.texto, "editado");
        assert_eq!(l.pendiente.as_deref(), Some("dos"));

        // Conservar: el texto se queda y sigue sucio respecto al disco nuevo.
        l.conservar_mio();
        assert_eq!(l.texto, "editado");
        assert_eq!(l.base, "dos");
        assert!(l.sucio && l.pendiente.is_none());
    }

    #[test]
    fn recargar_desde_el_aviso_descarta_lo_propio() {
        let mut l = lector("uno");
        l.texto = "editado".into();
        l.sucio = true;
        l.aplicar_lectura(Ok("dos".into()));
        l.recargar_pendiente();
        assert_eq!(l.texto, "dos");
        assert!(!l.sucio && l.pendiente.is_none());
    }

    #[test]
    fn el_aviso_se_va_si_el_disco_vuelve_a_lo_conocido() {
        let mut l = lector("uno");
        l.texto = "editado".into();
        l.sucio = true;
        l.aplicar_lectura(Ok("dos".into()));
        l.aplicar_lectura(Ok("uno".into()));
        assert!(l.pendiente.is_none());
        assert_eq!(l.texto, "editado");
    }

    #[test]
    fn archivo_borrado_conserva_el_texto() {
        let mut l = lector("uno");
        l.aplicar_lectura(Err(io::Error::from(io::ErrorKind::NotFound)));
        assert_eq!(l.disco, EstadoDisco::Borrado);
        assert_eq!(l.texto, "uno");
        // Si se recrea con otro contenido y no había cambios, se adopta.
        l.aplicar_lectura(Ok("nuevo".into()));
        assert_eq!(l.disco, EstadoDisco::Ok);
        assert_eq!(l.texto, "nuevo");
    }

    #[test]
    fn cerrar_con_cambios_pide_confirmacion() {
        let mut l = lector("uno");
        l.pedir_cierre();
        assert!(l.take_cerrar());

        l.texto = "editado".into();
        l.sucio = true;
        l.pedir_cierre();
        assert!(!l.take_cerrar());
        assert!(l.confirmar_cierre);
    }

    #[test]
    fn guardar_y_el_evento_propio_no_hace_nada() {
        let dir = std::env::temp_dir().join(format!("omniclip-lector-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ruta = dir.join("nota.md");
        std::fs::write(&ruta, "uno").unwrap();
        let mut l = Lector::abrir(ruta.clone()).unwrap();
        l.texto = "dos".into();
        l.sucio = true;
        assert!(l.guardar());
        assert_eq!(std::fs::read_to_string(&ruta).unwrap(), "dos");
        assert!(!l.sucio);
        // El watcher verá nuestra propia escritura: releer no cambia nada.
        l.releer();
        assert_eq!(l.texto, "dos");
        assert!(l.pendiente.is_none());
        assert!(l.titulo().starts_with("nota.md"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
