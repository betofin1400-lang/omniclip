use egui::Context;
use egui_wgpu::Renderer;
use egui_wgpu::RendererOptions;
use egui_wgpu::ScreenDescriptor;
use egui_wgpu::wgpu;
use egui_wgpu::wgpu::Device;
use egui_wgpu::wgpu::Queue;
use egui_wgpu::wgpu::StoreOp;
use egui_wgpu::wgpu::Surface;
use egui_wgpu::wgpu::SurfaceConfiguration;
use egui_wgpu::wgpu::TextureFormat;
use raw_window_handle::RawDisplayHandle;
use raw_window_handle::RawWindowHandle;
use raw_window_handle::WaylandDisplayHandle;
use raw_window_handle::WaylandWindowHandle;
use std::ptr::NonNull;
use wayland_client::Connection;
use wayland_client::Proxy;
use wayland_client::protocol::wl_surface::WlSurface;

/// [omniclip] Instancia, adaptador y dispositivo wgpu que comparten todas las
/// superficies del proceso (ver `EguiWgpuRenderer::new`).
struct GpuCompartida {
    instance: wgpu::Instance,
    adapter: wgpu::Adapter,
    device: Device,
    queue: Queue,
}

static GPU_COMPARTIDA: std::sync::Mutex<Option<GpuCompartida>> = std::sync::Mutex::new(None);

/// [omniclip] Suelta el dispositivo compartido: la próxima superficie que se
/// cree levantará uno nuevo. Las superficies vivas conservan el suyo (cada
/// una guarda un clon). Lo usa el botón de pánico de recarga de superficies,
/// para que rehacerlas siga partiendo de un dispositivo limpio.
pub fn olvidar_gpu_compartida() {
    GPU_COMPARTIDA
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
}

pub struct EguiWgpuRenderer {
    egui_context: Context,
    renderer: Renderer,
    surface: Surface<'static>,
    device: Device,
    queue: Queue,
    surface_config: Option<SurfaceConfiguration>,
    output_format: TextureFormat,
    width: u32,
    height: u32,
}

impl EguiWgpuRenderer {
    pub fn new(
        egui_context: &Context,
        wl_surface: &WlSurface,
        conn: &Connection,
    ) -> EguiWgpuRenderer {
        let raw_display_handle = RawDisplayHandle::Wayland(WaylandDisplayHandle::new(
            NonNull::new(conn.backend().display_ptr() as *mut _)
                .expect("Wayland display pointer was null"),
        ));
        let raw_window_handle = RawWindowHandle::Wayland(WaylandWindowHandle::new(
            NonNull::new(wl_surface.id().as_ptr() as *mut _)
                .expect("Wayland surface handle was null"),
        ));
        // [omniclip] Vulkan primero y GL solo si no hay adaptador Vulkan.
        // Con `Backends::all()` wgpu inicializaba también el driver OpenGL
        // (radeonsi + libLLVM, ~25 MB y 9 hilos más por superficie) aunque
        // al final dibujara con Vulkan.
        //
        // [omniclip] Y un solo dispositivo por proceso: cada superficie nueva
        // (otro monitor, la ventana del lector de markdown) reutiliza la
        // instancia, el adaptador y el `Device` de la primera, y solo crea su
        // `wgpu::Surface`. Antes cada superficie levantaba su propio
        // VkInstance + VkDevice. Si el adaptador compartido no sirve para la
        // superficie nueva (no debería pasar: es la misma conexión Wayland),
        // se crea uno propio como antes.
        let crear_superficie = |instance: &wgpu::Instance| unsafe {
            instance
                .create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                    raw_display_handle,
                    raw_window_handle,
                })
                .ok()
        };
        let mut compartida = GPU_COMPARTIDA.lock().unwrap_or_else(|e| e.into_inner());
        let reutilizada = compartida.as_ref().and_then(|g| {
            let surface = crear_superficie(&g.instance)?;
            if !g.adapter.is_surface_supported(&surface) {
                return None;
            }
            Some((
                surface,
                g.adapter.clone(),
                g.device.clone(),
                g.queue.clone(),
            ))
        });
        let (surface, adapter, device, queue) = match reutilizada {
            Some(t) => t,
            None => {
                let crear = |backends: wgpu::Backends| {
                    let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
                        backends,
                        ..Default::default()
                    });
                    let surface = crear_superficie(&instance)?;
                    let adapter = futures::executor::block_on(instance.request_adapter(
                        &wgpu::RequestAdapterOptions {
                            compatible_surface: Some(&surface),
                            ..Default::default()
                        },
                    ))
                    .ok()?;
                    Some((instance, surface, adapter))
                };
                let (instance, surface, adapter) = crear(wgpu::Backends::VULKAN)
                    .or_else(|| crear(wgpu::Backends::GL))
                    .expect("Failed to find a suitable adapter");

                let (device, queue) =
                    futures::executor::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                        memory_hints: wgpu::MemoryHints::MemoryUsage,
                        ..Default::default()
                    }))
                    .expect("Failed to request WGPU device");

                *compartida = Some(GpuCompartida {
                    instance,
                    adapter: adapter.clone(),
                    device: device.clone(),
                    queue: queue.clone(),
                });
                (surface, adapter, device, queue)
            }
        };
        drop(compartida);

        let caps = surface.get_capabilities(&adapter);
        let output_format = *caps
            .formats
            .get(0)
            .unwrap_or(&wgpu::TextureFormat::Bgra8Unorm);

        let egui_renderer = Renderer::new(
            &device,
            output_format,
            RendererOptions {
                msaa_samples: 1,
                depth_stencil_format: None,
                ..Default::default()
            },
        );

        EguiWgpuRenderer {
            renderer: egui_renderer,
            surface,
            device,
            queue,
            surface_config: None,
            output_format,
            width: 0,
            height: 0,
            egui_context: egui_context.clone(),
        }
    }

    /// Resize and reconfigure the WGPU surface
    fn reconfigure_surface(&mut self, width: u32, height: u32) {
        let width = width.max(1);
        let height = height.max(1);
        self.width = width;
        self.height = height;
        let config = SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: self.output_format,
            width,
            height,
            // [omniclip] Mailbox a propósito, también con ritmo vsync: el ritmo lo ponen
            // nuestros frame callbacks (`ritmo_vsync.rs`), así que se presenta como mucho un
            // frame por refresco y Mailbox nunca descarta nada. Con Fifo, el WSI Wayland de
            // Mesa además espera SU propio frame callback dentro del present/acquire, en este
            // mismo hilo que mueve el popup y todas las ventanas del lector: una ventana en un
            // workspace oculto (sin callbacks) bloquearía el bucle de eventos entero. Mailbox
            // no bloquea y no duplica el ritmo.
            present_mode: wgpu::PresentMode::Mailbox,
            alpha_mode: wgpu::CompositeAlphaMode::PreMultiplied,
            view_formats: vec![self.output_format],
            desired_maximum_frame_latency: 2,
        };
        self.surface.configure(&self.device, &config);
        self.surface_config = Some(config);
    }

    /// Renders EGUI output to the WGPU surface
    pub fn render_to_wgpu(
        &mut self,
        egui_fulloutput: egui::FullOutput,
        width: u32,
        height: u32,
        pixels_per_point: f32,
    ) {
        self.render_to_wgpu_con(egui_fulloutput, width, height, pixels_per_point, || {});
    }

    /// [omniclip] Como `render_to_wgpu`, pero llama a `antes_de_presentar` justo antes del
    /// `present` (que hace el commit de la `wl_surface`): ahí se pide `wl_surface.frame()` para
    /// que el callback quede ligado a ESTE commit. Devuelve si se presentó (si no se pudo
    /// adquirir la textura no hay commit, y no se llama a `antes_de_presentar`).
    pub fn render_to_wgpu_con(
        &mut self,
        egui_fulloutput: egui::FullOutput,
        width: u32,
        height: u32,
        pixels_per_point: f32,
        antes_de_presentar: impl FnOnce(),
    ) -> bool {
        if (width != self.width) || (height != self.height) {
            self.reconfigure_surface(width, height);
        }

        let surface_texture = match self.surface.get_current_texture() {
            Ok(texture) => texture,
            Err(e) => {
                log::warn!("Failed to acquire surface texture: {:?}", e);
                return false;
            }
        };

        let texture_view = surface_texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = self.device.create_command_encoder(&Default::default());

        // Clear pass
        {
            let _ = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui clear pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &texture_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
        }

        let screen_descriptor = ScreenDescriptor {
            size_in_pixels: [width, height],
            pixels_per_point,
        };

        // Draw EGUI shapes with WGPU
        let tris = self
            .egui_context
            .tessellate(egui_fulloutput.shapes, egui_fulloutput.pixels_per_point);
        for (id, image_delta) in &egui_fulloutput.textures_delta.set {
            self.renderer
                .update_texture(&self.device, &self.queue, *id, image_delta);
        }
        self.renderer.update_buffers(
            &self.device,
            &self.queue,
            &mut encoder,
            &tris,
            &screen_descriptor,
        );
        let rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &texture_view,
                resolve_target: None,
                depth_slice: None,
                ops: egui_wgpu::wgpu::Operations {
                    load: egui_wgpu::wgpu::LoadOp::Load,
                    store: StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            label: Some("egui main render pass"),
            occlusion_query_set: None,
        });

        self.renderer
            .render(&mut rpass.forget_lifetime(), &tris, &screen_descriptor);
        for x in &egui_fulloutput.textures_delta.free {
            self.renderer.free_texture(x)
        }

        self.queue.submit(Some(encoder.finish()));
        antes_de_presentar();
        surface_texture.present();
        true
    }
}
