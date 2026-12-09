//! Banco de la vista previa del lector, sin GPU ni ventana: corre un `egui::Context` a mano con el
//! markdown de `OMNICLIP_BANCO_MD` (por defecto `~/SETUP.md`) y mide ms por frame en reposo, con
//! scroll y arrastrando una selección. Está ignorado; se corre con
//! `cargo test --release -p omniclip-popup banco -- --ignored --nocapture`.

use super::*;
use std::time::{Duration, Instant};

const ANCHO: f32 = 1068.0;
const ALTO: f32 = 1300.0;

fn entrada(eventos: Vec<egui::Event>) -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(ANCHO, ALTO),
        )),
        events: eventos,
        ..Default::default()
    }
}

struct Banco {
    ctx: egui::Context,
    lector: Lector,
    cache: CommonMarkCache,
}

impl Banco {
    fn nuevo(texto: String) -> Self {
        let ctx = egui::Context::default();
        let mut fonts = egui::FontDefinitions::default();
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        ctx.set_fonts(fonts);
        crate::theme::apply_theme(&ctx);
        crate::app::apply_font_scale(&ctx, 13.0);
        let lector = Lector::nuevo(PathBuf::from("/tmp/banco.md"), texto);
        Self {
            ctx,
            lector,
            cache: CommonMarkCache::default(),
        }
    }

    /// Un frame completo: la UI y la teselación (lo que hace el bucle real antes de la GPU).
    fn frame(&mut self, eventos: Vec<egui::Event>) -> Duration {
        self.frame_con_salida(eventos).0
    }

    fn frame_con_salida(&mut self, eventos: Vec<egui::Event>) -> (Duration, egui::PlatformOutput) {
        let t = Instant::now();
        let lector = &mut self.lector;
        let cache = &mut self.cache;
        let salida = self.ctx.run(entrada(eventos), |ctx| lector.ui(ctx, cache));
        let _ = self.ctx.tessellate(salida.shapes, salida.pixels_per_point);
        (t.elapsed(), salida.platform_output)
    }

    /// Ctrl+C: lo que egui manda al portapapeles.
    fn copiar(&mut self) -> String {
        let (_, salida) = self.frame_con_salida(vec![egui::Event::Copy]);
        salida
            .commands
            .into_iter()
            .find_map(|c| match c {
                egui::OutputCommand::CopyText(t) => Some(t),
                _ => None,
            })
            .unwrap_or_default()
    }
}

fn resumen(nombre: &str, tiempos: &mut [Duration]) {
    tiempos.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let media = tiempos.iter().map(|d| ms(*d)).sum::<f64>() / tiempos.len() as f64;
    println!(
        "{nombre:<10} media {media:6.2} ms · mediana {:6.2} · p95 {:6.2} · máx {:6.2}",
        ms(tiempos[tiempos.len() / 2]),
        ms(tiempos[tiempos.len() * 95 / 100]),
        ms(*tiempos.last().unwrap()),
    );
}

#[test]
#[ignore]
fn banco_vista_previa() {
    let ruta = std::env::var("OMNICLIP_BANCO_MD")
        .unwrap_or_else(|_| format!("{}/SETUP.md", std::env::var("HOME").unwrap()));
    let texto = std::fs::read_to_string(&ruta).expect("no se pudo leer el markdown del banco");
    let mut b = Banco::nuevo(texto);
    println!(
        "{ruta}: {} bytes, ventana {ANCHO}x{ALTO}",
        b.lector.texto.len()
    );

    let t = Instant::now();
    b.frame(vec![]);
    println!("primer frame {:.2} ms", t.elapsed().as_secs_f64() * 1000.0);
    for _ in 0..10 {
        b.frame(vec![]);
    }

    let mut reposo: Vec<_> = (0..60).map(|_| b.frame(vec![])).collect();
    resumen("reposo", &mut reposo);

    // scroll: la rueda sobre la vista, hacia abajo y de vuelta
    let centro = egui::pos2(ANCHO / 2.0, ALTO / 2.0);
    b.frame(vec![egui::Event::PointerMoved(centro)]);
    let mut scroll = Vec::new();
    for i in 0..120 {
        let dy = if i < 60 { -80.0 } else { 80.0 };
        scroll.push(b.frame(vec![egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, dy),
            modifiers: Modifiers::NONE,
        }]));
    }
    resumen("scroll", &mut scroll);
    // dejar que el scroll animado termine
    for _ in 0..60 {
        b.frame(vec![]);
    }

    // selección: presionar sobre el texto y arrastrar hacia abajo y a la derecha
    let inicio = egui::pos2(60.0, 140.0);
    b.frame(vec![egui::Event::PointerMoved(inicio)]);
    b.frame(vec![egui::Event::PointerButton {
        pos: inicio,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    }]);
    let mut seleccion = Vec::new();
    for i in 1..=150 {
        let p = egui::pos2(60.0 + (i as f32 * 5.0) % 700.0, 140.0 + i as f32 * 6.0);
        seleccion.push(b.frame(vec![egui::Event::PointerMoved(p)]));
    }
    let fin = egui::pos2(400.0, 1040.0);
    b.frame(vec![egui::Event::PointerButton {
        pos: fin,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    }]);
    resumen("selección", &mut seleccion);

    // con algo seleccionado, en reposo
    let mut con_sel: Vec<_> = (0..60).map(|_| b.frame(vec![])).collect();
    resumen("tras sel.", &mut con_sel);
    let copiado = b.copiar();
    println!(
        "copiado: {} caracteres, empieza «{}»",
        copiado.chars().count(),
        copiado
            .chars()
            .take(40)
            .collect::<String>()
            .replace('\n', "⏎")
    );

    assert!(!copiado.is_empty(), "la selección no copió nada");

    // escribiendo en el editor (lado a lado): el texto cambia cada frame a mitad del documento
    b.lector.modo = Modo::LadoALado;
    for _ in 0..5 {
        b.frame(vec![]);
    }
    let medio = b.lector.texto.len() / 2;
    let medio = (medio..b.lector.texto.len())
        .find(|i| b.lector.texto.is_char_boundary(*i))
        .unwrap();
    let mut edicion = Vec::new();
    for _ in 0..60 {
        b.lector.texto.insert(medio, 'x');
        edicion.push(b.frame(vec![]));
    }
    resumen("edición", &mut edicion);
}

/// Textos dibujados (sin los vacíos) con su `y`, en orden de pintado.
fn posiciones(salida: &egui::FullOutput) -> Vec<(String, f32)> {
    salida
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::Shape::Text(t) if !t.galley.text().trim().is_empty() => {
                Some((t.galley.text().to_string(), t.pos.y))
            }
            _ => None,
        })
        .collect()
}

/// Compara dónde cae cada texto con la vista virtualizada y con el visor de siempre (todo el
/// documento de una vez), en una pantalla tan alta que cabe entero. Imprime cada salto.
#[test]
#[ignore]
fn banco_fidelidad() {
    let ruta = std::env::var("OMNICLIP_BANCO_MD")
        .unwrap_or_else(|_| format!("{}/SETUP.md", std::env::var("HOME").unwrap()));
    let texto = std::fs::read_to_string(&ruta).unwrap();
    let pantalla = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(ANCHO, 200_000.0));
    let correr = |virtual_: bool| {
        let b = Banco::nuevo(texto.clone());
        let mut cache = CommonMarkCache::default();
        let mut vista = crate::vista_md::VistaVirtual::default();
        let mut salida = None;
        for _ in 0..4 {
            let entrada = egui::RawInput {
                screen_rect: Some(pantalla),
                ..Default::default()
            };
            salida = Some(b.ctx.run(entrada, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let ancho = ui.available_width();
                    if virtual_ {
                        vista.mostrar(ui, &mut cache, &texto, egui::Id::new("v"), ancho);
                    } else {
                        ScrollArea::vertical().show(ui, |ui| {
                            ui.set_max_width(ancho);
                            crate::notes::mostrar_markdown(ui, &mut cache, &texto);
                        });
                    }
                });
            }));
        }
        posiciones(&salida.unwrap())
    };
    let (antes, ahora) = (correr(false), correr(true));
    println!("textos: antes {} · ahora {}", antes.len(), ahora.len());
    let mut desfase = 0.0;
    let mut saltos = 0;
    for ((ta, ya), (tb, yb)) in antes.iter().zip(&ahora) {
        if ta != tb {
            println!("distinto texto: «{ta}» / «{tb}»");
            break;
        }
        let d = yb - ya;
        if (d - desfase).abs() > 0.5 {
            saltos += 1;
            if saltos <= 25 {
                println!(
                    "{:+7.1} px en «{}»",
                    d - desfase,
                    ta.chars().take(50).collect::<String>()
                );
            }
            desfase = d;
        }
    }
    println!("saltos {saltos} · desfase final {desfase:+.1} px");
}
