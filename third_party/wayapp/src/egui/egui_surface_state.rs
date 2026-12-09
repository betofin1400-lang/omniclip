//! EGUI view manager implementation
//!
//! This module provides a ViewManager-based approach to handling EGUI surfaces
//! following the pattern from single_color.rs

use super::ritmo_vsync::Accion;
use super::ritmo_vsync::Medidor;
use super::ritmo_vsync::Origen;
use super::ritmo_vsync::RitmoVsync;
use super::ritmo_vsync::instrumentacion_activa;
use crate::Application;
use crate::EguiWgpuRenderer;
#[allow(unused_imports)]
use crate::EguiWgpuRendererThread;
use crate::FrameScheduler2 as FrameScheduler;
use crate::Kind;
use crate::WaylandEvent;
use crate::WaylandToEguiInput;
use crate::egui_to_cursor_shape;
use egui::Context;
use log::trace;
use smithay_client_toolkit::reexports::csd_frame::WindowState;
use smithay_client_toolkit::seat::keyboard::KeyEvent;
use smithay_client_toolkit::seat::keyboard::Modifiers as WaylandModifiers;
use smithay_client_toolkit::seat::pointer::PointerEvent;
use smithay_clipboard::Clipboard;
use std::num::NonZero;
use std::ops::Deref;
use std::ops::DerefMut;
use std::time::Duration;
use std::time::Instant;
use wayland_client::Proxy;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

/// Surface-specific EGUI state
/// Zoom de una superficie, que la app fija con `set_zoom` (1.0 = sin zoom). wayapp fija la escala
/// de egui en cada frame según el monitor, así que el `set_zoom_factor` de egui no dura: el zoom
/// vive aquí y se multiplica por la escala, la pantalla y el puntero.
const ZOOM_ID: &str = "wayapp_zoom";

pub fn zoom(ctx: &egui::Context) -> f32 {
    ctx.data(|d| d.get_temp::<f32>(egui::Id::new(ZOOM_ID)))
        .unwrap_or(1.0)
}

pub fn set_zoom(ctx: &egui::Context, zoom: f32) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::new(ZOOM_ID), zoom));
    ctx.request_repaint();
}

pub struct EguiSurfaceState<T: Into<Kind> + Clone> {
    // [omniclip] `renderer` va primero a propósito: los campos se sueltan en
    // orden de declaración, y la swapchain de wgpu debe destruirse mientras
    // la `wl_surface` sigue viva. Con `t`/`kind` delante, al cerrar una
    // ventana se destruía la superficie Wayland antes que su swapchain.
    // renderer: EguiWgpuRendererThread, // for async rendering thread
    renderer: EguiWgpuRenderer, // for direct rendering (sync)
    viewport: Option<WpViewport>,
    t: T,
    kind: Kind,
    input_state: WaylandToEguiInput,
    init_width: u32,
    init_height: u32,
    width: u32,  // WGPU Surface width in logical pixels
    height: u32, // WGPU Surface height in logical pixels
    scale_factor: i32,
    suspended: bool,
    last_fulloutput: Option<egui::FullOutput>,
    frame_timings: Option<(Instant, Instant)>,
    has_keyboard_focus: bool,
    egui_context: Context,
    frame_scheduler: FrameScheduler,
    /// [omniclip] `Some` = ritmo al refresco del monitor (ver `set_ritmo_vsync`).
    ritmo: Option<RitmoVsync>,
    /// [omniclip] `Some` con `OMNICLIP_FRAMES=1`: registro de frames a stderr.
    medidor: Option<Medidor>,
    /// [omniclip] Marca de tiempo (ms) del último frame callback, para la instrumentación.
    ultimo_callback_ms: Option<u32>,
}

/// [omniclip] Con ritmo vsync el temporizador solo dice "hace falta un frame"; el tope de
/// frames lo pone el compositor con sus callbacks. Un mínimo de 1 ms (en vez de 1/60 s) evita
/// esperar hasta 16 ms extra en el primer frame tras el reposo.
const FPS_TEMPORIZADOR_VSYNC: f32 = 1000.0;

impl<T: Into<Kind> + Clone> EguiSurfaceState<T> {
    pub fn new(app: &Application, t: T, width: u32, height: u32) -> Self {
        let kind = t.clone().into();
        let wl_surface = kind.get_wl_surface();
        let egui_context = Context::default();
        let renderer = EguiWgpuRenderer::new(&egui_context, wl_surface, &app.conn);
        let clipboard = unsafe { Clipboard::new(app.conn.display().id().as_ptr() as *mut _) };
        let input_state = WaylandToEguiInput::new(clipboard);
        let emitter = app.get_event_emitter();
        let wl_surface_clone = wl_surface.clone();
        let frame_scheduler = FrameScheduler::new(move || {
            // Note: Using wl_surface.frame(), wl_surface.commit(), conn.flush()
            // caused crashes with WGPU handling, so I created a way to emit Frame
            // event without Wayland dispatching.
            // [omniclip] `ScheduledFrame`, no `Frame`: así se distingue del frame
            // callback del compositor (ver `set_ritmo_vsync`).
            emitter.emit_events(vec![crate::WaylandEvent::ScheduledFrame(
                wl_surface_clone.clone(),
            )]);
        });
        let frame_scheduler_fn = frame_scheduler.create_scheduler();
        egui_context.set_request_repaint_callback(move |i| {
            frame_scheduler_fn(i.delay);
        });

        Self {
            viewport: None,
            t,
            kind,
            renderer,
            input_state,
            init_height: height,
            init_width: width,
            width,
            height,
            scale_factor: 1,
            suspended: false,
            last_fulloutput: None,
            frame_timings: None,
            has_keyboard_focus: false,
            egui_context,
            frame_scheduler,
            ritmo: None,
            medidor: instrumentacion_activa().then(Medidor::default),
            ultimo_callback_ms: None,
        }
    }

    /// [omniclip] Activa el ritmo al refresco del monitor: tras presentar se pide
    /// `wl_surface.frame()` y, mientras egui siga pidiendo frames (scroll, animaciones), cada
    /// frame se dibuja al llegar el callback, alineado al vblank. En reposo no se pide nada:
    /// cero frames y cero despertares si nada cambia. Ver `ritmo_vsync.rs`.
    ///
    /// Solo para superficies que el compositor muestra de verdad (la ventana del lector). El
    /// popup de layer-shell se oculta sacándolo de pantalla y ahí el compositor puede no mandar
    /// callbacks; sigue con el temporizador.
    pub fn set_ritmo_vsync(&mut self, activo: bool) {
        self.ritmo = activo.then(RitmoVsync::default);
        self.ajustar_fps_temporizador();
    }

    fn ajustar_fps_temporizador(&mut self) {
        let fps = if self.suspended {
            0.05 // 0.0001
        } else if self.ritmo.is_some() {
            FPS_TEMPORIZADOR_VSYNC
        } else {
            60.0
        };
        self.frame_scheduler.set_fps_target(fps);
    }

    pub fn get_content(&self) -> &T {
        &self.t
    }

    fn wl_surface(&self) -> &WlSurface {
        self.kind.get_wl_surface()
    }

    // pub fn get_kind(&self) -> &Kind {
    //     &self.kind
    // }

    // pub fn contains<V: Into<Kind>>(&self, other: V) -> bool {
    //     self.kind == other.into()
    // }

    fn configure(
        &mut self,
        app: &Application,
        width: u32,
        height: u32,
        window_state: Option<WindowState>,
    ) {
        self.resize_viewport(app, width, height);
        self.width = width.max(1);
        self.height = height.max(1);
        self.input_state.set_screen_size(self.width, self.height);
        let estaba_suspendida = self.suspended;
        self.suspended = window_state.map_or(false, |state| state.contains(WindowState::SUSPENDED));
        // [omniclip] Suspendida, el compositor no manda frame callbacks: al volver no se
        // espera uno que quizá nunca llegue.
        if estaba_suspendida
            && !self.suspended
            && let Some(ritmo) = &mut self.ritmo
        {
            ritmo.olvidar_callback();
        }
        self.ajustar_fps_temporizador();
    }

    fn resize_viewport(&mut self, app: &Application, width: u32, height: u32) {
        let wl_surface = self.wl_surface().clone();
        let viewport = self.viewport.get_or_insert_with(|| {
            trace!("[EGUI] Creating viewport for surface {:?}", wl_surface.id());
            app.viewporter
                .get()
                .expect("wp_viewporter not available")
                .get_viewport(&wl_surface, &app.qh, ())
        });

        viewport.set_destination(width as i32, height as i32);
    }

    fn handle_pointer_event(&mut self, event: &PointerEvent) {
        self.input_state.handle_pointer_event(event);
    }

    fn handle_keyboard_enter(&mut self) {
        self.input_state.handle_keyboard_enter();
    }

    fn handle_keyboard_leave(&mut self) {
        self.input_state.handle_keyboard_leave();
    }

    fn handle_keyboard_event(&mut self, event: &KeyEvent, pressed: bool, repeat: bool) {
        self.input_state
            .handle_keyboard_event(event, pressed, repeat);
    }

    fn update_modifiers(&mut self, modifiers: &WaylandModifiers) {
        self.input_state.update_modifiers(modifiers);
    }

    fn scale_factor_changed(&mut self, new_factor: i32) {
        self.wl_surface().set_buffer_scale(new_factor);
        let factor = new_factor.max(1);
        if factor == self.scale_factor {
            return;
        }
        self.scale_factor = factor;
    }

    /// Request a frame via dispatching
    ///
    /// Strictly this wouldn't be necessary, as
    /// `egui_frame_scheduler.schedule_frame` could be used. However, this
    /// method can be used to break the FPS limit, and I wanted to break it
    /// for the window resizing events at least for now.
    fn request_dispatch_frame(&mut self, app: &mut Application) {
        self.wl_surface().frame(&app.qh, self.wl_surface().clone());
        self.wl_surface().commit();
        app.conn.flush().unwrap();
    }

    /// Request a frame via Frame scheduler
    pub fn request_frame(&mut self) {
        self.frame_scheduler.schedule_frame(Duration::ZERO);
    }

    /// Process EGUI frame (layout, input) without GPU rendering
    /// This is cheap and can be called frequently
    fn process_egui_frame(&mut self, ui: &mut impl FnMut(&egui::Context)) {
        // el zoom que pidió la app (ver `zoom`), sobre la escala del monitor
        let zoom = zoom(&self.egui_context);
        let raw_input = self.input_state.take_raw_input(zoom);
        self.egui_context
            .set_pixels_per_point(self.physical_scale() as f32 * zoom);
        let full_output = self.egui_context.run(raw_input, ui);
        for command in &full_output.platform_output.commands {
            self.input_state.handle_output_command(command);
        }
        if let Some(last_fulloutput) = &mut self.last_fulloutput {
            last_fulloutput.append(full_output);
        } else {
            self.last_fulloutput = Some(full_output);
        }
    }

    /// Render the last processed EGUI frame to WGPU
    /// Only call this when necessary (e.g., on frame callback or when content
    /// changed)
    fn render_to_wgpu(&mut self, full_output: egui::FullOutput) {
        let width = self.width.saturating_mul(self.physical_scale());
        let height = self.height.saturating_mul(self.physical_scale());
        let pixels_per_point = self.physical_scale() as f32 * zoom(&self.egui_context);

        self.renderer
            .render_to_wgpu(full_output, width, height, pixels_per_point);

        // Update frame timings
        let now = Instant::now();
        let old = self
            .frame_timings
            .as_ref()
            .map(|(_, end)| *end)
            .unwrap_or(now);
        self.frame_timings = Some((old, now));
    }

    /// [omniclip] Frame con ritmo vsync: como `render`, pero pide `wl_surface.frame()` justo
    /// antes del `present` (el commit de wgpu lleva el callback) y avisa al ritmo.
    fn render_vsync(
        &mut self,
        app: &Application,
        ui: &mut impl FnMut(&egui::Context),
        origen: Origen,
    ) {
        let t = Instant::now();
        self.process_egui_frame(ui);
        if self.suspended {
            return;
        }
        let Some(full_output) = self.last_fulloutput.take() else {
            return;
        };
        let width = self.width.saturating_mul(self.physical_scale());
        let height = self.height.saturating_mul(self.physical_scale());
        let pixels_per_point = self.physical_scale() as f32 * zoom(&self.egui_context);
        let superficie = self.wl_surface().clone();
        let qh = app.qh.clone();
        let presentado = self.renderer.render_to_wgpu_con(
            full_output,
            width,
            height,
            pixels_per_point,
            move || {
                superficie.frame(&qh, superficie.clone());
            },
        );
        if !presentado {
            return;
        }
        // El commit lo hizo el present de wgpu; el flush asegura que la petición del
        // callback salga ya (es barato si no hay nada pendiente).
        app.conn.flush().ok();
        let ahora = Instant::now();
        if let Some(ritmo) = &mut self.ritmo {
            ritmo.presentado(ahora);
        }
        let old = self.frame_timings.map(|(_, end)| end).unwrap_or(ahora);
        self.frame_timings = Some((old, ahora));
        self.anotar_frame(origen, t, ahora);
    }

    /// [omniclip] `OMNICLIP_FRAMES=1`: una línea por frame presentado a stderr.
    fn anotar_frame(&mut self, origen: Origen, inicio: Instant, ahora: Instant) {
        let Some(medidor) = &mut self.medidor else {
            return;
        };
        let (intervalo, resumen) = medidor.frame(ahora, origen);
        let id = self.wl_surface().id().protocol_id();
        if let Some(r) = resumen {
            eprintln!("[frames] sup={id} {r}");
        }
        let dt = intervalo.map_or_else(|| "-".to_string(), |ms| format!("{ms:.2}ms"));
        let cb = match (origen, self.ultimo_callback_ms) {
            (Origen::Callback, Some(ms)) => format!(" cb={ms}"),
            _ => String::new(),
        };
        eprintln!(
            "[frames] sup={id} origen={} dt={dt} coste={:.2}ms{cb}",
            origen.nombre(),
            ahora.saturating_duration_since(inicio).as_secs_f32() * 1000.0,
        );
    }

    /// Full render of EGUI frame (layout, input + GPU rendering)
    fn render(&mut self, ui: &mut impl FnMut(&egui::Context)) {
        let t = Instant::now();
        self.process_egui_frame(ui);

        if self.suspended {
            trace!(
                "[EGUI] Skipping rendering for suspended surface {:?}",
                self.wl_surface().id()
            );
            return;
        }

        if let Some(full_output) = self.last_fulloutput.take() {
            self.render_to_wgpu(full_output);
            self.anotar_frame(Origen::Temporizador, t, Instant::now());
        }
    }

    fn physical_scale(&self) -> u32 {
        self.scale_factor.max(1) as u32
    }

    /// Get the last frame timings (previous frame time, current frame time)
    pub fn get_frame_timings(&self) -> Option<(Instant, Instant)> {
        self.frame_timings
    }

    /// Get FPS of last two frames
    ///
    /// EGUI is immediate mode GUI, this means it easier to show historical FPS,
    /// as most of the time it could be zero.
    pub fn get_fps(&self) -> f32 {
        if let Some((prev_frame, next_frame)) = &self.frame_timings {
            let frame_time = next_frame.duration_since(prev_frame.clone()).as_secs_f32();
            if frame_time > 0.0 {
                return 1.0 / frame_time;
            }
        }
        return 0.0;
    }

    /// Handle Wayland events and update surfaces accordingly
    /// Returns an optional cursor shape change
    pub fn handle_events(
        &mut self,
        app: &mut Application,
        events: &[WaylandEvent],
        ui: &mut impl FnMut(&egui::Context),
    ) {
        for event in events {
            if let Some(surface) = event.get_wl_surface() {
                if surface.id() != self.wl_surface().id() {
                    continue;
                }
            }
            match event {
                WaylandEvent::WindowConfigure(_, configure) => {
                    let width = configure
                        .new_size
                        .0
                        .unwrap_or_else(|| NonZero::new(self.init_width).unwrap())
                        .get();
                    let height = configure
                        .new_size
                        .1
                        .unwrap_or_else(|| NonZero::new(self.init_height).unwrap())
                        .get();

                    self.configure(app, width, height, Some(configure.state));
                    // [omniclip] Igual que en `LayerShellConfigure`: nada de
                    // `frame()` + `commit()` sin buffer. Una ventana aún sin
                    // mapear puede no recibir nunca ese frame callback (y no
                    // se pintaría). El scheduler emite `Frame` sin pasar por
                    // Wayland y el present de wgpu adjunta el buffer.
                    self.request_frame();
                }
                WaylandEvent::LayerShellConfigure(_, config) => {
                    let width = config.new_size.0;
                    let height = config.new_size.1;

                    self.configure(app, width, height, None);
                    // [omniclip] No `request_dispatch_frame` aquí: hace
                    // `frame()` + `commit()` sin buffer, y en Hyprland un commit
                    // vacío de una layer-surface sin mapear provoca OTRO
                    // configure → bucle de ~24 000 configures/s, nunca llega a
                    // pintarse y cada vuelta deja un `wl_callback` pendiente (en
                    // el cliente y en el compositor: fuga de memoria en ambos).
                    // El scheduler emite `Frame` sin pasar por Wayland, se
                    // renderiza, y el present de wgpu adjunta el buffer.
                    self.request_frame();
                }
                WaylandEvent::PopupConfigure(_, config) => {
                    let width = config.width as u32;
                    let height = config.height as u32;

                    self.configure(app, width, height, None);
                    self.request_dispatch_frame(app);
                }
                WaylandEvent::Frame(_, time) => {
                    // [omniclip] Con ritmo vsync es el frame callback del compositor:
                    // se dibuja solo si se pidió algo desde el frame anterior.
                    if let Some(ritmo) = &mut self.ritmo {
                        self.ultimo_callback_ms = Some(*time);
                        match ritmo.al_callback() {
                            Accion::Dibujar(origen) => self.render_vsync(app, ui, origen),
                            Accion::Nada => {
                                // fin de la ráfaga: a reposo
                                if let Some(r) = self.medidor.as_mut().and_then(Medidor::cerrar) {
                                    eprintln!(
                                        "[frames] sup={} {r} · reposo",
                                        self.wl_surface().id().protocol_id()
                                    );
                                }
                            }
                        }
                    } else {
                        self.render(ui);
                    }
                }
                WaylandEvent::ScheduledFrame(_) => {
                    if let Some(ritmo) = &mut self.ritmo {
                        match ritmo.al_vencer(Instant::now()) {
                            Accion::Dibujar(origen) => self.render_vsync(app, ui, origen),
                            Accion::Nada => {}
                        }
                    } else {
                        self.render(ui);
                    }
                }
                WaylandEvent::ScaleFactorChanged(_, factor) => {
                    self.scale_factor_changed(*factor);
                    self.process_egui_frame(ui);
                    self.request_frame();
                }
                WaylandEvent::PointerEvent((surface, position, event_kind)) => {
                    self.handle_pointer_event(&PointerEvent {
                        surface: surface.clone(),
                        position: position.clone(),
                        kind: event_kind.clone(),
                    });
                    self.process_egui_frame(ui);
                    if let Some(cursor) = self
                        .last_fulloutput
                        .as_ref()
                        .map(|o| o.platform_output.cursor_icon)
                    {
                        app.set_cursor(egui_to_cursor_shape(cursor));
                    }
                }
                WaylandEvent::KeyboardEnter(_, _serials, _keysyms) => {
                    self.handle_keyboard_enter();
                    self.has_keyboard_focus = true;
                    self.process_egui_frame(ui);
                }
                WaylandEvent::KeyboardLeave(_) => {
                    self.handle_keyboard_leave();
                    self.has_keyboard_focus = false;
                    self.process_egui_frame(ui);
                }
                WaylandEvent::KeyPress(key_event) => {
                    if self.has_keyboard_focus {
                        self.handle_keyboard_event(key_event, true, false);
                        self.process_egui_frame(ui);
                    }
                }
                WaylandEvent::KeyRelease(key_event) => {
                    if self.has_keyboard_focus {
                        self.handle_keyboard_event(key_event, false, false);
                        self.process_egui_frame(ui);
                    }
                }
                WaylandEvent::KeyRepeat(key_event) => {
                    if self.has_keyboard_focus {
                        self.handle_keyboard_event(key_event, true, true);
                        self.process_egui_frame(ui);
                    }
                }
                WaylandEvent::ModifiersChanged(modifiers) => {
                    self.update_modifiers(modifiers);
                    self.process_egui_frame(ui);

                    // Note: EGUI Doesn't have Event::ModifiersChanged, so we need to
                    // request a frame manually here. There doesn't appear to be a way to determine
                    // when modifiers change, but rather if they are pressed or not.
                    //
                    // Same problem in winit implementation:
                    //
                    // https://github.com/emilk/egui/blob/fa78d25564a5dbcb546ff6db0a9e14cb603ba03b/crates/egui-winit/src/lib.rs#L443-L465
                    //
                    // It doesn't call on_keyboard_input, it just updates state of modifiers without
                    // emitting events.
                    self.request_frame();
                }
                _ => {}
            }
        }
    }
}

// [omniclip] El `wp_viewport` se destruye explícitamente: soltar el proxy no
// envía `destroy`, y una ventana que se cierra lo dejaba vivo en el
// compositor.
impl<T: Into<Kind> + Clone> Drop for EguiSurfaceState<T> {
    fn drop(&mut self) {
        if let Some(viewport) = self.viewport.take() {
            viewport.destroy();
        }
    }
}

impl<T: Into<Kind> + Clone> Deref for EguiSurfaceState<T> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.t
    }
}

impl<T: Into<Kind> + Clone> DerefMut for EguiSurfaceState<T> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.t
    }
}

/// Helper trait to allow calling `contains` on `Option<EguiSurfaceState<T>>`
pub trait OptionEguiSurfaceStateExt<T: Into<Kind> + Clone> {
    // fn contains<V: Into<Kind>>(&self, other: V) -> bool;

    fn handle_events(
        &mut self,
        app: &mut Application,
        events: &[WaylandEvent],
        ui: &mut impl FnMut(&egui::Context),
    ) -> ();
}

impl<T: Into<Kind> + Clone> OptionEguiSurfaceStateExt<T> for Option<EguiSurfaceState<T>> {
    // fn contains<V: Into<Kind>>(&self, other: V) -> bool {
    //     self.as_ref().map_or(false, |s| s.contains(other))
    // }

    fn handle_events(
        &mut self,
        app: &mut Application,
        events: &[WaylandEvent],
        ui: &mut impl FnMut(&egui::Context),
    ) -> () {
        if let Some(surface_state) = self {
            surface_state.handle_events(app, events, ui);
        }
    }
}
