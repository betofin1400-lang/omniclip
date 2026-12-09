//! Vista previa de markdown virtualizada, para documentos largos (la ventana del lector).
//!
//! `CommonMarkViewer::show` dentro de un `ScrollArea` maqueta el documento entero en cada frame, y
//! al arrastrar una selección egui repinta cada frame: con `~/SETUP.md` (94 KB) eran ~17 ms por
//! frame y la selección se arrastraba. Aquí el texto se parte en bloques de primer nivel
//! (párrafo, encabezado, lista, tabla, bloque de código…), cada bloque se dibuja por separado y se
//! recuerda su alto, y en cada frame solo se dibujan los que caen en la ventana; los demás son
//! espacio reservado.
//!
//! `show_scrollable` de egui_commonmark hace algo parecido, pero solo pone puntos de corte dentro
//! de listas y su propia doc lo marca como defectuoso fuera del ejemplo; por eso va aparte.
//!
//! La selección de texto no pierde nada: egui solo atiende la selección de los textos que están a
//! la vista (`Label` se salta los que caen fuera del recorte) y la borra cuando uno de sus extremos
//! sale de la pantalla, igual que antes de virtualizar.

use egui_commonmark::CommonMarkCache;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;

/// Un bloque de primer nivel del documento.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bloque {
    /// Bytes del texto fuente que ocupa.
    pub rango: Range<usize>,
    /// Empieza por un encabezado: el visor ya deja una línea en blanco encima.
    pub encabezado: bool,
    /// Es una regla `---`: el visor deja menos espacio después de ella.
    pub regla: bool,
}

/// Las mismas opciones con las que parsea egui_commonmark (`parser_options` del backend), para
/// que los bloques corten donde el visor ve bloques.
fn opciones() -> pulldown_cmark::Options {
    use pulldown_cmark::Options;
    Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_DEFINITION_LIST
}

/// Parte el markdown en sus bloques de primer nivel, en orden.
pub fn partir_bloques(texto: &str) -> Vec<Bloque> {
    use pulldown_cmark::{Event, Parser, Tag};
    let mut bloques = Vec::new();
    let mut nivel = 0usize;
    let mut inicio = 0usize;
    let mut encabezado = false;
    for (evento, rango) in Parser::new_ext(texto, opciones()).into_offset_iter() {
        match evento {
            Event::Start(tag) => {
                if nivel == 0 {
                    inicio = rango.start;
                    encabezado = matches!(tag, Tag::Heading { .. });
                }
                nivel += 1;
            }
            Event::End(_) => {
                nivel = nivel.saturating_sub(1);
                if nivel == 0 {
                    bloques.push(Bloque {
                        rango: inicio..rango.end,
                        encabezado,
                        regla: false,
                    });
                }
            }
            // una regla `---` (o algo suelto) en el primer nivel es un bloque por sí solo
            _ if nivel == 0 => bloques.push(Bloque {
                regla: matches!(evento, Event::Rule),
                rango,
                encabezado: false,
            }),
            _ => {}
        }
    }
    bloques
}

/// El espacio que el visor deja entre dos bloques seguidos. Depende de si el primero es una
/// regla `---` (deja menos) y de si el segundo es un encabezado (ya trae su línea en blanco).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Huecos {
    /// [anterior es regla][siguiente es encabezado]
    pub tabla: [[f32; 2]; 2],
}

impl Huecos {
    pub fn entre(&self, anterior: &Bloque, siguiente: &Bloque) -> f32 {
        self.tabla[anterior.regla as usize][siguiente.encabezado as usize]
    }
}

/// Mide los huecos con el visor mismo (sin pintar): lo que mide el par menos lo que mide cada uno.
/// Así la vista por bloques queda como el documento dibujado de una vez, con cualquier tema o
/// tamaño de letra.
fn medir_huecos(ui: &mut egui::Ui, cache: &mut CommonMarkCache, ancho: f32) -> Huecos {
    // un hijo suelto: no mueve el cursor de `ui` ni pinta nada
    let mut taller = ui.new_child(
        egui::UiBuilder::new()
            .id_salt("medir_huecos")
            .max_rect(ui.max_rect())
            .invisible()
            .sizing_pass(),
    );
    let mut medir = |md: &str| {
        taller
            .scope(|ui| {
                ui.set_max_width(ancho);
                crate::notes::mostrar_markdown(ui, cache, md);
            })
            .response
            .rect
            .height()
    };
    let mut tabla = [[0.0; 2]; 2];
    for (r, primero) in ["a", "---"].into_iter().enumerate() {
        for (e, segundo) in ["b", "# b"].into_iter().enumerate() {
            let par = medir(&format!("{primero}\n\n{segundo}"));
            tabla[r][e] = (par - medir(primero) - medir(segundo)).max(0.0);
        }
    }
    Huecos { tabla }
}

fn hash_de(texto: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    texto.hash(&mut h);
    h.finish()
}

/// Estado de la vista: bloques del texto y alto medido de cada uno.
#[derive(Default)]
pub struct VistaVirtual {
    /// copia del texto con que se partieron los bloques (para notar ediciones)
    fuente: String,
    bloques: Vec<Bloque>,
    /// alto medido de cada bloque; `None` = aún no se ha dibujado con la geometría actual
    altos: Vec<Option<f32>>,
    /// ancho, escala y tamaño de letra con que se midieron los altos
    geometria: (f32, f32, f32),
    /// espacio entre bloques según si el anterior es una regla y el siguiente un encabezado
    huecos: Huecos,
}

/// Margen por encima y por debajo de la ventana que también se dibuja.
const MARGEN: f32 = 120.0;

impl VistaVirtual {
    fn actualizar_texto(&mut self, texto: &str) {
        if self.fuente == texto {
            return;
        }
        // al editar solo cambian unos bloques: los idénticos conservan su alto
        let mut conocidos: HashMap<u64, f32> = HashMap::new();
        for (b, h) in self.bloques.iter().zip(&self.altos) {
            if let (Some(t), Some(h)) = (self.fuente.get(b.rango.clone()), h) {
                conocidos.insert(hash_de(t), *h);
            }
        }
        self.bloques = partir_bloques(texto);
        self.altos = self
            .bloques
            .iter()
            .map(|b| conocidos.get(&hash_de(&texto[b.rango.clone()])).copied())
            .collect();
        self.fuente.clear();
        self.fuente.push_str(texto);
    }

    /// Dibuja `texto` en un `ScrollArea` vertical de ancho fijo `ancho`.
    pub fn mostrar(
        &mut self,
        ui: &mut egui::Ui,
        cache: &mut CommonMarkCache,
        texto: &str,
        id: egui::Id,
        ancho: f32,
    ) {
        self.actualizar_texto(texto);
        let renglon = ui.text_style_height(&egui::TextStyle::Body);
        let geometria = (ancho, ui.ctx().pixels_per_point(), renglon);
        if geometria != self.geometria {
            self.geometria = geometria;
            self.altos.iter_mut().for_each(|h| *h = None);
            self.huecos = medir_huecos(ui, cache, ancho);
        }
        let huecos = self.huecos;
        let estimado = renglon * 2.0;

        egui::ScrollArea::vertical()
            .id_salt(id)
            .auto_shrink([false, false])
            .show_viewport(ui, |ui, viewport| {
                let origen = ui.max_rect().min;
                let (arriba, abajo) = (viewport.min.y - MARGEN, viewport.max.y + MARGEN);
                let mut y = 0.0;
                let mut cambio = false;
                for (i, bloque) in self.bloques.iter().enumerate() {
                    if i > 0 {
                        y += huecos.entre(&self.bloques[i - 1], bloque);
                    }
                    let alto = self.altos[i];
                    let h = alto.unwrap_or(estimado);
                    // lo que no se ha medido se dibuja aunque no se vea, para saber su alto
                    if (y + h > arriba && y < abajo) || alto.is_none() {
                        let rect = egui::Rect::from_min_size(
                            origen + egui::vec2(0.0, y),
                            egui::vec2(ancho, h),
                        );
                        let medido = ui
                            .scope_builder(
                                egui::UiBuilder::new().max_rect(rect).id_salt(("bloque", i)),
                                |ui| {
                                    ui.set_max_width(ancho);
                                    crate::notes::mostrar_markdown(
                                        ui,
                                        cache,
                                        &texto[bloque.rango.clone()],
                                    );
                                },
                            )
                            .response
                            .rect
                            .height();
                        if alto.is_none_or(|a| (a - medido).abs() > 0.5) {
                            self.altos[i] = Some(medido);
                            cambio = true;
                        }
                        y += medido;
                    } else {
                        y += h;
                    }
                }
                ui.set_min_size(egui::vec2(ancho, y));
                if cambio {
                    ui.ctx().request_repaint();
                }
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trozos(texto: &str) -> Vec<&str> {
        partir_bloques(texto)
            .into_iter()
            .map(|b| texto[b.rango].trim_end())
            .collect()
    }

    #[test]
    fn parte_en_bloques_de_primer_nivel() {
        let md = "# Título\n\nUn párrafo\nen dos líneas.\n\n- uno\n- dos\n\n  sigue\n\n---\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n```rust\nfn x() {}\n```\n";
        assert_eq!(
            trozos(md),
            vec![
                "# Título",
                "Un párrafo\nen dos líneas.",
                "- uno\n- dos\n\n  sigue",
                "---",
                "| a | b |\n|---|---|\n| 1 | 2 |",
                "```rust\nfn x() {}\n```",
            ]
        );
        let tipos: Vec<(bool, bool)> = partir_bloques(md)
            .iter()
            .map(|b| (b.encabezado, b.regla))
            .collect();
        let (e, r, o) = ((true, false), (false, true), (false, false));
        assert_eq!(tipos, vec![e, o, o, r, o, o]);
        assert!(partir_bloques("").is_empty());
    }

    #[test]
    fn el_hueco_depende_de_la_regla_anterior_y_del_encabezado_siguiente() {
        let h = Huecos {
            tabla: [[10.0, 4.0], [3.0, 1.0]],
        };
        let b = |encabezado, regla| Bloque {
            rango: 0..0,
            encabezado,
            regla,
        };
        assert_eq!(h.entre(&b(false, false), &b(false, false)), 10.0);
        assert_eq!(h.entre(&b(false, false), &b(true, false)), 4.0);
        assert_eq!(h.entre(&b(false, true), &b(false, false)), 3.0);
        assert_eq!(h.entre(&b(false, true), &b(true, false)), 1.0);
    }
}
