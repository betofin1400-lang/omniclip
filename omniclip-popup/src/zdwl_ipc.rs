//! Cliente Wayland del protocolo `dwl-ipc-unstable-v2` (mango/dwl).
//!
//! Una sola función pública: [`focused_output`]. Abre conexión fresca,
//! pide al compositor el evento `active` por output, y devuelve el nombre
//! del que tenga el foco. Si el compositor no implementa el protocolo
//! (Hyprland, GNOME, KDE…), retorna `None` rápidamente sin bloquear.

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_output, wl_registry},
};

mod proto {
    #![allow(non_camel_case_types, unused, clippy::all)]
    use wayland_client;
    use wayland_client::protocol::*;

    pub mod __interfaces {
        use wayland_client::protocol::__interfaces::*;
        wayland_scanner::generate_interfaces!("protocols/dwl-ipc-unstable-v2.xml");
    }
    use self::__interfaces::*;

    wayland_scanner::generate_client_code!("protocols/dwl-ipc-unstable-v2.xml");
}

use proto::{zdwl_ipc_manager_v2::ZdwlIpcManagerV2, zdwl_ipc_output_v2::ZdwlIpcOutputV2};

#[derive(Default)]
struct State {
    outputs: Vec<OutputInfo>,
}

struct OutputInfo {
    wl_output: wl_output::WlOutput,
    name: Option<String>,
    active: bool,
}

/// Pregunta al compositor (vía dwl-ipc-v2) qué output tiene el foco.
/// Devuelve el nombre tipo `eDP-1` o `DP-2`. `None` si no aplica.
pub fn focused_output() -> Option<String> {
    let conn = Connection::connect_to_env().ok()?;
    let (globals, mut event_queue) = registry_queue_init::<State>(&conn).ok()?;
    let qh = event_queue.handle();

    // Manager: si no existe, no estamos en mango/dwl → salir rápido.
    let manager: ZdwlIpcManagerV2 = globals.bind(&qh, 1..=2, ()).ok()?;

    // Bind todos los wl_output con versión 4 (para tener evento `name`).
    let mut state = State::default();
    let registry = globals.registry();
    for global in globals.contents().clone_list() {
        if global.interface == wl_output::WlOutput::interface().name {
            let version = global.version.min(4);
            let wl_out: wl_output::WlOutput = registry.bind(global.name, version, &qh, ());
            state.outputs.push(OutputInfo {
                wl_output: wl_out,
                name: None,
                active: false,
            });
        }
    }

    if state.outputs.is_empty() {
        return None;
    }

    // Pedimos un proxy IPC por output. El user_data = índice en `state.outputs`.
    let mut ipc_proxies: Vec<ZdwlIpcOutputV2> = Vec::with_capacity(state.outputs.len());
    for (idx, info) in state.outputs.iter().enumerate() {
        let ipc = manager.get_output(&info.wl_output, &qh, idx);
        ipc_proxies.push(ipc);
    }

    // Roundtrips para que lleguen `name` (de wl_output) y `active` (de zdwl).
    // Dos pasadas son suficientes en la práctica; cada una ~1-2 ms.
    event_queue.roundtrip(&mut state).ok()?;
    event_queue.roundtrip(&mut state).ok()?;

    // Cortesía: liberar proxies y manager antes de cerrar.
    for ipc in ipc_proxies {
        ipc.release();
    }
    for info in &state.outputs {
        if info.wl_output.version() >= 3 {
            info.wl_output.release();
        }
    }
    manager.release();

    state
        .outputs
        .into_iter()
        .find(|i| i.active)
        .and_then(|i| i.name)
}

// === Dispatch impls ===

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Globals dinámicos no nos importan para una consulta one-shot.
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(info) = state.outputs.iter_mut().find(|i| &i.wl_output == proxy)
        {
            info.name = Some(name);
        }
    }
}

impl Dispatch<ZdwlIpcManagerV2, ()> for State {
    fn event(
        _: &mut Self,
        _: &ZdwlIpcManagerV2,
        _: <ZdwlIpcManagerV2 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // El manager emite `tags` y `layout`; no nos interesan.
    }
}

impl Dispatch<ZdwlIpcOutputV2, usize> for State {
    fn event(
        state: &mut Self,
        _: &ZdwlIpcOutputV2,
        event: <ZdwlIpcOutputV2 as Proxy>::Event,
        idx: &usize,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use proto::zdwl_ipc_output_v2::Event as E;
        if let E::Active { active } = event
            && let Some(info) = state.outputs.get_mut(*idx)
        {
            info.active = active != 0;
        }
        // Otros eventos (tag, layout, title…) los ignoramos.
    }
}
