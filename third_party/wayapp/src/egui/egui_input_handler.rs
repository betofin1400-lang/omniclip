//! EGUI view manager implementation
//!
//! This module provides a ViewManager-based approach to handling EGUI surfaces
//! following the pattern from single_color.rs

use egui::Event;
use egui::Key;
use egui::Modifiers as EguiModifiers;
use egui::PointerButton;
use egui::Pos2;
use egui::RawInput;
use log::trace;
use smithay_client_toolkit::seat::keyboard::KeyEvent;
use smithay_client_toolkit::seat::keyboard::Keysym;
use smithay_client_toolkit::seat::keyboard::Modifiers as WaylandModifiers;
use smithay_client_toolkit::seat::pointer::PointerEvent;
use smithay_client_toolkit::seat::pointer::PointerEventKind;
use smithay_clipboard::Clipboard;
use std::time::Instant;
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;

/// Handles input events from Wayland and converts them to EGUI RawInput
pub struct WaylandToEguiInput {
    modifiers: EguiModifiers,
    pointer_pos: Pos2,
    events: Vec<Event>,
    screen_width: u32,
    screen_height: u32,
    start_time: Instant,
    clipboard: Clipboard,
    last_key_utf8: Option<String>,
    has_keyboard_focus: bool,
}

impl WaylandToEguiInput {
    pub fn new(clipboard: Clipboard) -> Self {
        Self {
            modifiers: EguiModifiers::default(),
            pointer_pos: Pos2::ZERO,
            events: Vec::new(),
            screen_width: 256,
            screen_height: 256,
            start_time: Instant::now(),
            clipboard,
            last_key_utf8: None,
            has_keyboard_focus: false,
        }
    }

    pub fn set_screen_size(&mut self, width: u32, height: u32) {
        self.screen_width = width;
        self.screen_height = height;
    }

    pub fn handle_pointer_event(&mut self, event: &PointerEvent) {
        match &event.kind {
            PointerEventKind::Enter { .. } => {}
            PointerEventKind::Leave { .. } => {
                self.events.push(Event::PointerGone);
            }
            PointerEventKind::Motion { .. } => {
                let (x, y) = event.position;
                self.pointer_pos = Pos2::new(x as f32, y as f32);
                self.events.push(Event::PointerMoved(self.pointer_pos));
            }
            PointerEventKind::Press { button, .. } => {
                if let Some(egui_button) = wayland_button_to_egui(*button) {
                    self.events.push(Event::PointerButton {
                        pos: self.pointer_pos,
                        button: egui_button,
                        pressed: true,
                        modifiers: self.modifiers,
                    });
                }
            }
            PointerEventKind::Release { button, .. } => {
                if let Some(egui_button) = wayland_button_to_egui(*button) {
                    self.events.push(Event::PointerButton {
                        pos: self.pointer_pos,
                        button: egui_button,
                        pressed: false,
                        modifiers: self.modifiers,
                    });
                }
            }
            PointerEventKind::Axis {
                horizontal,
                vertical,
                source,
                ..
            } => {
                if super::ritmo_vsync::instrumentacion_activa() {
                    eprintln!(
                        "[frames] rueda v: abs={} v120={} disc={} · h: abs={} v120={} disc={} · fuente={source:?}",
                        vertical.absolute,
                        vertical.value120,
                        vertical.discrete,
                        horizontal.absolute,
                        horizontal.value120,
                        horizontal.discrete,
                    );
                }
                if let Some((unit, delta)) = delta_rueda(horizontal, vertical) {
                    self.events.push(Event::MouseWheel {
                        unit,
                        delta,
                        modifiers: self.modifiers,
                    });
                }
            }
        }
    }

    pub fn handle_keyboard_enter(&mut self) {
        self.has_keyboard_focus = true;
        self.events.push(Event::WindowFocused(true));
    }

    pub fn handle_keyboard_leave(&mut self) {
        self.has_keyboard_focus = false;
        self.events.push(Event::WindowFocused(false));
    }

    pub fn handle_keyboard_event(&mut self, event: &KeyEvent, pressed: bool, is_repeat: bool) {
        if pressed && !is_repeat && self.modifiers.ctrl {
            match event.keysym {
                Keysym::c | Keysym::C => self.events.push(Event::Copy),
                Keysym::x | Keysym::X => self.events.push(Event::Cut),
                Keysym::v | Keysym::V => self
                    .events
                    .push(Event::Paste(self.clipboard.load().unwrap_or_default())),
                _ => (),
            }
        }

        if let Some(key) = keysym_to_egui_key(event.keysym) {
            self.events.push(Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: is_repeat,
                modifiers: self.modifiers,
            });
        } else {
            trace!(
                "[INPUT] No EGUI key mapping for keysym: {:?}",
                event.keysym.raw()
            );
        }

        if pressed || is_repeat {
            let mut text = event.utf8.clone();
            if is_repeat && text.is_none() {
                text = self.last_key_utf8.clone();
            }
            if let Some(text) = text {
                if !text.chars().any(|c| c.is_control()) {
                    self.events.push(Event::Text(text.clone()));
                }
            }
        }

        if event.utf8.is_some() {
            self.last_key_utf8 = event.utf8.clone();
        }
    }

    pub fn update_modifiers(&mut self, wayland_mods: &WaylandModifiers) {
        self.modifiers = EguiModifiers {
            alt: wayland_mods.alt,
            ctrl: wayland_mods.ctrl,
            shift: wayland_mods.shift,
            mac_cmd: false,
            command: wayland_mods.ctrl,
        };
    }

    /// `zoom` agranda todo: la pantalla mide menos puntos y el puntero cae en el punto que
    /// corresponde a lo que se ve (1.0 = sin zoom).
    pub fn take_raw_input(&mut self, zoom: f32) -> RawInput {
        let zoom = if zoom > 0.0 { zoom } else { 1.0 };
        let mut events = std::mem::take(&mut self.events);
        if zoom != 1.0 {
            for event in &mut events {
                match event {
                    Event::PointerMoved(pos) => *pos = (pos.to_vec2() / zoom).to_pos2(),
                    Event::PointerButton { pos, .. } => *pos = (pos.to_vec2() / zoom).to_pos2(),
                    _ => {}
                }
            }
        }
        RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(self.screen_width as f32, self.screen_height as f32) / zoom,
            )),
            time: Some(self.start_time.elapsed().as_secs_f64()),
            predicted_dt: 1.0 / 60.0,
            modifiers: self.modifiers,
            events,
            hovered_files: Vec::new(),
            dropped_files: Vec::new(),
            focused: self.has_keyboard_focus,
            ..Default::default()
        }
    }

    pub fn handle_output_command(&mut self, output: &egui::OutputCommand) {
        match output {
            egui::OutputCommand::CopyText(text) => {
                self.clipboard.store(text.clone());
            }
            egui::OutputCommand::CopyImage(_image) => {
                // Handle image copy if needed
                trace!("[INPUT] CopyImage command received (not implemented)");
                // TODO: Implement image copying to clipboard if required
            }
            egui::OutputCommand::OpenUrl(url) => {
                trace!("[INPUT] OpenUrl command received: {}", url.url);
            }
        }
    }
}

fn wayland_button_to_egui(button: u32) -> Option<PointerButton> {
    // Linux button codes (from linux/input-event-codes.h)
    match button {
        0x110 => Some(PointerButton::Primary),
        0x111 => Some(PointerButton::Secondary),
        0x112 => Some(PointerButton::Middle),
        _ => None,
    }
}

fn keysym_to_egui_key(keysym: Keysym) -> Option<Key> {
    Some(match keysym {
        // Commands:
        Keysym::downarrow | Keysym::Down => Key::ArrowDown,
        Keysym::leftarrow | Keysym::Left => Key::ArrowLeft,
        Keysym::rightarrow | Keysym::Right => Key::ArrowRight,
        Keysym::uparrow | Keysym::Up => Key::ArrowUp,
        Keysym::Escape => Key::Escape,
        Keysym::Tab => Key::Tab,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Return => Key::Enter,
        Keysym::Insert => Key::Insert,
        Keysym::Delete => Key::Delete,
        Keysym::Home => Key::Home,
        Keysym::End => Key::End,
        Keysym::Prior => Key::PageUp,
        Keysym::Next => Key::PageDown,
        // Punctuation:
        Keysym::space => Key::Space,
        Keysym::colon => Key::Colon,
        Keysym::comma => Key::Comma,
        Keysym::minus => Key::Minus,
        Keysym::period => Key::Period,
        Keysym::plus => Key::Plus,
        Keysym::equal => Key::Equals,
        Keysym::semicolon => Key::Semicolon,
        Keysym::bracketleft => Key::OpenBracket,
        Keysym::bracketright => Key::CloseBracket,
        Keysym::braceleft => Key::OpenCurlyBracket,
        Keysym::braceright => Key::CloseCurlyBracket,
        Keysym::grave => Key::Backtick,
        Keysym::backslash => Key::Backslash,
        Keysym::slash => Key::Slash,
        Keysym::bar => Key::Pipe,
        Keysym::question => Key::Questionmark,
        Keysym::exclam => Key::Exclamationmark,
        Keysym::apostrophe => Key::Quote,
        // Digits:
        Keysym::_0 => Key::Num0,
        Keysym::_1 => Key::Num1,
        Keysym::_2 => Key::Num2,
        Keysym::_3 => Key::Num3,
        Keysym::_4 => Key::Num4,
        Keysym::_5 => Key::Num5,
        Keysym::_6 => Key::Num6,
        Keysym::_7 => Key::Num7,
        Keysym::_8 => Key::Num8,
        Keysym::_9 => Key::Num9,
        // Letters: mapeamos tanto minúsculas como mayúsculas, porque xkb
        // emite la keysym mayúscula cuando Shift está activo. Sin esto,
        // cualquier atajo Ctrl+Shift+<letra> o Shift+<letra> se pierde.
        Keysym::a | Keysym::A => Key::A,
        Keysym::b | Keysym::B => Key::B,
        Keysym::c | Keysym::C => Key::C,
        Keysym::d | Keysym::D => Key::D,
        Keysym::e | Keysym::E => Key::E,
        Keysym::f | Keysym::F => Key::F,
        Keysym::g | Keysym::G => Key::G,
        Keysym::h | Keysym::H => Key::H,
        Keysym::i | Keysym::I => Key::I,
        Keysym::j | Keysym::J => Key::J,
        Keysym::k | Keysym::K => Key::K,
        Keysym::l | Keysym::L => Key::L,
        Keysym::m | Keysym::M => Key::M,
        Keysym::n | Keysym::N => Key::N,
        Keysym::o | Keysym::O => Key::O,
        Keysym::p | Keysym::P => Key::P,
        Keysym::q | Keysym::Q => Key::Q,
        Keysym::r | Keysym::R => Key::R,
        Keysym::s | Keysym::S => Key::S,
        Keysym::t | Keysym::T => Key::T,
        Keysym::u | Keysym::U => Key::U,
        Keysym::v | Keysym::V => Key::V,
        Keysym::w | Keysym::W => Key::W,
        Keysym::x | Keysym::X => Key::X,
        Keysym::y | Keysym::Y => Key::Y,
        Keysym::z | Keysym::Z => Key::Z,
        // Function keys:
        Keysym::F1 => Key::F1,
        Keysym::F2 => Key::F2,
        Keysym::F3 => Key::F3,
        Keysym::F4 => Key::F4,
        Keysym::F5 => Key::F5,
        Keysym::F6 => Key::F6,
        Keysym::F7 => Key::F7,
        Keysym::F8 => Key::F8,
        Keysym::F9 => Key::F9,
        Keysym::F10 => Key::F10,
        Keysym::F11 => Key::F11,
        Keysym::F12 => Key::F12,
        Keysym::F13 => Key::F13,
        Keysym::F14 => Key::F14,
        Keysym::F15 => Key::F15,
        Keysym::F16 => Key::F16,
        Keysym::F17 => Key::F17,
        Keysym::F18 => Key::F18,
        Keysym::F19 => Key::F19,
        Keysym::F20 => Key::F20,
        Keysym::F21 => Key::F21,
        Keysym::F22 => Key::F22,
        Keysym::F23 => Key::F23,
        Keysym::F24 => Key::F24,
        Keysym::F25 => Key::F25,
        Keysym::F26 => Key::F26,
        Keysym::F27 => Key::F27,
        Keysym::F28 => Key::F28,
        Keysym::F29 => Key::F29,
        Keysym::F30 => Key::F30,
        Keysym::F31 => Key::F31,
        Keysym::F32 => Key::F32,
        Keysym::F33 => Key::F33,
        Keysym::F34 => Key::F34,
        Keysym::F35 => Key::F35,
        // Navigation keys:
        // Keysym::BrowserBack => Key::BrowserBack,
        _ => return None,
    })
}

pub fn egui_to_cursor_shape(cursor: egui::CursorIcon) -> Shape {
    use Shape as C;
    use egui::CursorIcon::*;

    match cursor {
        Default => C::Default,
        None => C::Default,
        ContextMenu => C::ContextMenu,
        Help => C::Help,
        PointingHand => C::Pointer,
        Progress => C::Progress,
        Wait => C::Wait,
        Cell => C::Cell,
        Crosshair => C::Crosshair,
        Text => C::Text,
        VerticalText => C::VerticalText,
        Alias => C::Alias,
        Copy => C::Copy,
        Move => C::Move,
        NoDrop => C::NoDrop,
        NotAllowed => C::NotAllowed,
        Grab => C::Grab,
        Grabbing => C::Grabbing,
        AllScroll => C::AllScroll,
        ResizeHorizontal => C::EwResize,
        ResizeNeSw => C::NeswResize,
        ResizeNwSe => C::NwseResize,
        ResizeVertical => C::NsResize,
        ResizeEast => C::EResize,
        ResizeSouthEast => C::SeResize,
        ResizeSouth => C::SResize,
        ResizeSouthWest => C::SwResize,
        ResizeWest => C::WResize,
        ResizeNorthWest => C::NwResize,
        ResizeNorth => C::NResize,
        ResizeNorthEast => C::NeResize,
        ResizeColumn => C::ColResize,
        ResizeRow => C::RowResize,
        ZoomIn => C::ZoomIn,
        ZoomOut => C::ZoomOut,
    }
}

/// [omniclip] Píxeles que el compositor manda por cada muesca de rueda (los 15° de libinput;
/// Hyprland/wlroots los pasan tal cual como `absolute`, ya multiplicados por el
/// `scroll_factor` del usuario).
const PX_POR_MUESCA: f64 = 15.0;

/// [omniclip] Traduce un evento de scroll de Wayland a un `MouseWheel` de egui.
///
/// - **Rueda con muescas** (llega `value120` o `discrete`): en *líneas* de egui, una por
///   muesca (`line_scroll_speed`, 40 pt). Egui reparte los saltos de línea en varios frames
///   (suavizado exponencial, ~0,1 s), y con el ritmo vsync cada paso cae en un refresco. Antes
///   una muesca daban los 15 px crudos de `absolute` (lento), y si solo había `discrete` se
///   mandaban 10 líneas (400 pt) y además con el signo al revés.
///   La cantidad sale de `absolute / 15` cuando viene, para respetar el `scroll_factor` del
///   compositor y las ruedas de alta resolución (fracciones de muesca).
/// - **Touchpad / scroll continuo** (solo `absolute`): en puntos, tal cual, como antes: egui
///   aplica sin retardo los deltas pequeños, que es lo que pide un dedo.
///
/// Signo: libinput da positivo = hacia abajo; egui espera positivo = el contenido sube.
fn delta_rueda(
    horizontal: &smithay_client_toolkit::seat::pointer::AxisScroll,
    vertical: &smithay_client_toolkit::seat::pointer::AxisScroll,
) -> Option<(egui::MouseWheelUnit, egui::Vec2)> {
    let con_muescas =
        |e: &smithay_client_toolkit::seat::pointer::AxisScroll| e.value120 != 0 || e.discrete != 0;
    let lineas = |e: &smithay_client_toolkit::seat::pointer::AxisScroll| -> f32 {
        if e.absolute != 0.0 {
            (e.absolute / PX_POR_MUESCA) as f32
        } else if e.value120 != 0 {
            e.value120 as f32 / 120.0
        } else {
            e.discrete as f32
        }
    };
    let (unit, delta) = if con_muescas(horizontal) || con_muescas(vertical) {
        (
            egui::MouseWheelUnit::Line,
            egui::vec2(-lineas(horizontal), -lineas(vertical)),
        )
    } else {
        (
            egui::MouseWheelUnit::Point,
            egui::vec2(-horizontal.absolute as f32, -vertical.absolute as f32),
        )
    };
    (delta != egui::Vec2::ZERO).then_some((unit, delta))
}

#[cfg(test)]
mod tests_rueda {
    use super::*;
    use smithay_client_toolkit::seat::pointer::AxisScroll;

    fn eje(absolute: f64, value120: i32, discrete: i32) -> AxisScroll {
        AxisScroll {
            absolute,
            value120,
            discrete,
            ..Default::default()
        }
    }

    #[test]
    fn una_muesca_hacia_abajo_es_una_linea_que_sube_el_contenido() {
        let (u, d) = delta_rueda(&eje(0.0, 0, 0), &eje(15.0, 120, 1)).unwrap();
        assert_eq!(u, egui::MouseWheelUnit::Line);
        assert_eq!(d, egui::vec2(0.0, -1.0));
    }

    #[test]
    fn respeta_el_scroll_factor_del_compositor() {
        // scroll_factor 2: 30 px por muesca -> 2 líneas
        let (_, d) = delta_rueda(&eje(0.0, 0, 0), &eje(30.0, 120, 1)).unwrap();
        assert_eq!(d, egui::vec2(0.0, -2.0));
    }

    #[test]
    fn rueda_de_alta_resolucion_da_fracciones() {
        let (u, d) = delta_rueda(&eje(0.0, 0, 0), &eje(0.0, -30, 0)).unwrap();
        assert_eq!(u, egui::MouseWheelUnit::Line);
        assert_eq!(d, egui::vec2(0.0, 0.25));
    }

    #[test]
    fn solo_discrete_va_con_el_signo_correcto_y_sin_multiplicar() {
        let (u, d) = delta_rueda(&eje(0.0, 0, 0), &eje(0.0, 0, 1)).unwrap();
        assert_eq!(u, egui::MouseWheelUnit::Line);
        assert_eq!(d, egui::vec2(0.0, -1.0));
    }

    #[test]
    fn touchpad_sigue_en_puntos_tal_cual() {
        let (u, d) = delta_rueda(&eje(-2.5, 0, 0), &eje(3.75, 0, 0)).unwrap();
        assert_eq!(u, egui::MouseWheelUnit::Point);
        assert_eq!(d, egui::vec2(2.5, -3.75));
    }

    #[test]
    fn evento_vacio_no_genera_nada() {
        assert!(delta_rueda(&eje(0.0, 0, 0), &eje(0.0, 0, 0)).is_none());
    }
}
