> Documentación principal en inglés: [README.md](README.md).

# OmniClip

> Wayland-native clipboard manager with integrated Markdown notes vault — in Rust.

OmniClip es un gestor de portapapeles con historial persistente **y** un vault de notas
Markdown, unificados en una sola ventana tipo VSCode. Pensado para compositores Wayland
modernos vía `wlr-layer-shell`. Ver [compatibilidad](#compatibilidad) para lo que está
probado y lo que no.

- **Arranque instantáneo**: ~2 ms para traer el popup de vuelta (medido; el daemon mantiene todo en memoria).
- **Multi-monitor real**: el popup aparece en el monitor enfocado y cachea una surface por output, sin sacrificar velocidad.
- **Event-driven clipboard**: captura vía `wlr-data-control` — cero polling, cero copias perdidas entre pegados rápidos.
- **Privacidad por defecto**: ignora clips marcados como secretos por gestores de contraseñas (KeePassXC, KWallet, 1Password…).
- **Single binary pair**: daemon en background + popup on-demand, comunicados por Unix socket.
- **Obsidian-like UI**: neutral dark palette, tabs con buffer persistente, breadcrumbs, graph view, backlinks, Zen mode.
- **Pro clipboard**: edición inline con syntax highlighting (JSON/XML/SQL/shell), formatear JSON con un clic, auto-save, tags con colores, deduplicación.
- **Time-machine opcional**: cada guardado de nota puede commitearse silenciosamente a un `git` local del vault (100% offline, opt-in).

![Ventana principal de OmniClip: barra de búsqueda, lista de clips recientes y vista previa de un JSON](assets/screenshots/omniclip-main.png)

<p align="center"><sub>Historial del portapapeles con búsqueda, un clip JSON seleccionado y su vista previa.</sub></p>

## Arquitectura

```
┌─────────────────┐   IPC (JSON)    ┌─────────────────┐
│  omniclip-popup │ ◄───────────── ►│ omniclip-daemon │
│   (egui UI)     │                 │  (background)   │
└─────────────────┘                 └────────┬────────┘
                                             │
        ┌────────────────┬───────────────────┼───────────────────┬────────────────┐
        │                │                   │                   │                │
  ┌─────▼──────┐  ┌──────▼──────┐     ┌──────▼──────┐    ┌───────▼──────┐  ┌──────▼──────┐
  │  SQLite    │  │ wlr-data-   │     │ wl-paste    │    │   notify     │  │  libgit2    │
  │ (history)  │  │ control     │     │ (fallback)  │    │ (vault watch)│  │ (time-mach.)│
  └────────────┘  │ (event)     │     └─────────────┘    └──────────────┘  └─────────────┘
                  └─────────────┘
```

- **`omniclip-daemon`**: escucha clipboard vía `zwlr_data_control_v1` (event-driven) con fallback a `wl-paste` polling si el compositor no lo soporta. Persiste en `~/.local/share/omniclip/history.db`. Vigila el vault con `notify`. Expone IPC en `~/.local/share/omniclip/omniclip.sock`.
- **`omniclip-popup`**: UI en `egui` 0.33 sobre `wayapp` (layer-shell + wgpu). Al lanzarse, si ya hay instancia viva envía `SHOW` y sale. Al ocultarse, no se destruye — se empuja off-screen y se libera el teclado; el `wgpu` state sobrevive. Cachea un layer-surface por monitor: la primera vez en un output tarda ~60 ms; todas las siguientes ~2 ms.

## Funcionalidades

### Portapapeles
- Historial persistente con búsqueda fuzzy, pin/unpin, delete, contador de uso.
- **Captura event-driven** vía `zwlr_data_control_v1`: cada cambio de selección dispara una lectura inmediata. Si el compositor no soporta el protocolo, se usa polling `wl-paste` cada 500 ms.
- Texto (UTF-8 robusto con fallback latin-1) e imágenes PNG.
- **Filtro de clips sensibles**: ignora automáticamente ofertas con MIME `x-kde-passwordmanagerhint`, `org.kde.plasma.clipboard.secret`, `application/x-keepass-password`, etc.
- **Editor inline** sobre cualquier clip: syntax highlighting automático (JSON, XML, SQL, shebangs), botón "Formatear JSON" si detecta JSON válido, auto-save al navegar, descarte automático a 5 min si no se guarda.
- **`Shift+Enter` sanitizado**: al pegar como texto plano se eliminan zero-width, bidi marks, NBSP y separadores Unicode exóticos.
- **Nuevos clips manuales** con auto-focus; auto-delete si siguen vacíos tras 60 s.
- **Suppress de duplicados**: al copiar un buffer editado, el daemon ignora la próxima captura que coincida.

### Notas (vault Markdown)
- **Multi-vault estilo Obsidian**: registra varias bóvedas en `Settings → Bóvedas` y cambia entre ellas desde el selector inferior izquierdo del status bar (popover con la lista + "Administrar bóvedas…"). Solo la bóveda activa se observa, escanea y carga en RAM — las demás existen como metadata pura hasta que las activas. Cambiar de bóveda es hot-swap: el daemon evicta los blocks de la saliente del SQLite, dropea su inotify watcher, y rescanea la nueva en background sin reiniciar.
- Raíz por defecto en `~/.local/share/omniclip/vault` (auto-creada). Puedes añadir cualquier carpeta con `.md` como bóveda extra.
- Árbol recursivo con crear/renombrar/borrar/mover.
- **Multi-tab** inteligente: solo persisten tabs con cambios sin guardar + el activo.
- Breadcrumbs con path relativo al vault.
- **Preview CommonMark** con syntax highlighting y **Edit mode** con layout custom.
- **Backlinks**: panel "N menciones" en preview listando todas las notas que enlazan `[[esta_nota]]`, con snippet y click-to-jump. Índice TTL + mtime-based invalidation.
- **Templates**: insertar desde `{vault}/_templates/` vía file picker nativo (`Ctrl+P → Insertar template`).
- **Zen mode** (`Ctrl+Shift+Z`): oculta sidebar + activity bar + breadcrumbs para escritura sin distracciones.
- **Autosave configurable** (0 = manual con `Ctrl+S`).
- **Time-machine local (opt-in)**: cada save genera un commit silencioso en `{vault}/.git`. 100% offline vía `libgit2` vendored, ejecutado en thread aparte para no bloquear el UI. Respeta vaults que ya son repos reales (si hay remotes, se deshabilita automáticamente). Ver historial y restaurar versiones anteriores desde `Ctrl+P → Ver historial de archivo`.

![Vista de notas de OmniClip: la nota Bienvenida renderizada en Markdown](assets/screenshots/omniclip-notes.png)

<p align="center"><sub>El vault Markdown: una nota abierta en la vista de notas.</sub></p>

### Lector de Markdown (`--open`)
- `omniclip-popup --open archivo.md` abre el archivo en una **ventana normal** (no el popup de capa): el compositor la gestiona como cualquier app y se puede dejar abierta. `app_id` = `omniclip-lector`, para reglas del compositor.
- Abre con **editor y vista previa lado a lado** (tablas, código resaltado, encabezados, enlaces); la barra superior cambia a solo editor o solo vista.
- **Se recarga sola** cuando el archivo cambia en disco (inotify sobre el directorio, sin sondeo). Si tienes cambios sin guardar, no pisa tu texto: muestra un aviso para recargar o conservar los tuyos.
- `Ctrl+S` guarda. `Esc` (fuera del editor), el botón de cerrar o `Super+Q` cierran; con cambios sin guardar piden confirmación.
- Vive en el mismo proceso que el popup (se le pide `OPEN <ruta>` por el socket de instancia única): comparte el dispositivo de GPU y la caché de syntect, en vez de levantar otro proceso.
- `packaging/omniclip-lector.desktop` lo registra para `text/markdown` en «Abrir con». No se marca como predeterminado; para hacerlo: `xdg-mime default omniclip-lector.desktop text/markdown`.

### Etiquetas
- Paleta curada por defecto — `personal`, `trabajo`, `soporte`, `dev`, `prompt`, `url`.
- Config persistente en `~/.config/omniclip/tags.json`. Editable desde el panel Settings o `Ctrl+P → Gestionar tags`.
- Pills con borde + relleno semitransparente, visibles en la lista de clips.
- Autocomplete al añadir tags.

### Navegación
- `Ctrl+O` — Quick switcher (abrir nota por nombre con fuzzy match).
- `Ctrl+P` — Command palette con acciones: cambiar vista, crear clip/nota, gestionar tags, insertar template, ver historial de archivo, toggle Zen, etc.
- `Ctrl+Shift+F` — Búsqueda global unificada sobre clips + notas, con **toggle `.*` para regex** (case-insensitive, error hint si el patrón es inválido).
- **Graph view** — force-directed layout de enlaces `[[nota]]`, drag de nodos, click para abrir.

### Multimonitor
- El popup aparece en el monitor activo del compositor: en Niri consulta `niri msg --json focused-output`; en Umbriel, `umbriel outputs --json` (busca `focused: true`).
- Desde `Settings → Apariencia` puedes fijarlo en un output concreto (ej. `DP-1`).
- **Hot-unplug tolerante**: si desconectas un monitor (ej. cierras la laptop), la surface cacheada se invalida y el siguiente show crea una nueva en el output disponible.
- Cada monitor tiene su propia surface cacheada: la primera invocación en un output nuevo crea la surface (~60 ms), todas las siguientes son ~2 ms.

### UX
- Activity bar lateral con accent vertical (Obsidian style).
- Status bar inferior: ● daemon · N clips · vista activa · versión.
- Icon font Phosphor.
- Settings UI completa: clipboard, vault, apariencia (incluye selector de monitor), notas (incluye toggle time-machine), keybindings.

## Documentación

| Documento | Qué encontrarás |
|---|---|
| [ARCHITECTURE.md](ARCHITECTURE.md) | Reparto daemon/popup, IPC, caché, rutas de datos |
| [DEVELOPMENT.md](DEVELOPMENT.md) | Compilar, ejecutar, probar, problemas frecuentes |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Cómo proponer un cambio y qué debe cumplir un PR |
| [ROADMAP.md](ROADMAP.md) | Estado real, limitaciones y dónde hace falta ayuda |
| [SUPPORT.md](SUPPORT.md) | Dónde preguntar y qué incluir en un reporte |
| [SECURITY.md](SECURITY.md) | Cómo reportar una vulnerabilidad y qué protege OmniClip |
| [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) | Normas de convivencia |
| [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) | Licencias de lo que no es nuestro |

## Instalación

### Instalación en una línea (recomendado)

```bash
curl -fsSL https://raw.githubusercontent.com/betofin1400-lang/omniclip/main/scripts/install.sh | bash
```

El script:
1. Verifica requisitos (Rust, wl-clipboard, libxkbcommon).
2. Clona/actualiza el código en `~/.local/src/omniclip`.
3. Compila en release.
4. Instala binarios en `~/.local/bin`.
5. Crea unidad `systemd --user` para auto-arrancar el daemon (opcional).
6. Imprime los snippets de configuración para tu compositor.

### Requisitos previos

Compositor Wayland con `wlr-layer-shell`. Ver [compatibilidad](#compatibilidad).
Para clipboard event-driven también se requiere `zwlr_data_control_v1` (soportado por todos los wlroots-based). Si falta, OmniClip cae automáticamente a polling vía `wl-paste`.
Rust stable 1.85+ (instálalo desde [rustup.rs](https://rustup.rs)).

Dependencias del sistema (según tu distro):

| Distro | Comando |
|---|---|
| **Fedora / Atomic (Wayblue, Bluefin)** | `rpm-ostree install --apply-live wl-clipboard libxkbcommon-devel` |
| **Fedora (tradicional)** | `sudo dnf install wl-clipboard libxkbcommon-devel` |
| **Debian / Ubuntu** | `sudo apt install wl-clipboard libxkbcommon-dev pkg-config` |
| **Arch / Manjaro** | `sudo pacman -S wl-clipboard libxkbcommon` |
| **openSUSE** | `sudo zypper install wl-clipboard libxkbcommon-devel` |

### Habilitar el auto-arranque del daemon

El script crea la unidad systemd user. Para activarla:
```bash
systemctl --user daemon-reload
systemctl --user enable --now omniclip-daemon.service
```

### Configurar atajo en tu compositor

Añade el binding según tu compositor.

**Niri** (`~/.config/niri/config.kdl`):
```kdl
binds {
    Mod+V { spawn "~/.local/bin/omniclip-popup"; }
}
```
Ver [`examples/niri-config.kdl`](examples/niri-config.kdl).

**Sway** (`~/.config/sway/config`):
```
bindsym $mod+v exec ~/.local/bin/omniclip-popup
```

**Hyprland** (`~/.config/hypr/hyprland.conf`):
```
bind = SUPER, V, exec, ~/.local/bin/omniclip-popup
```

### Compilación manual (sin script)

```bash
git clone https://github.com/betofin1400-lang/omniclip.git
cd omniclip
cargo build --release
install -m 0755 target/release/omniclip-daemon target/release/omniclip-popup ~/.local/bin/
```

### Desinstalar

```bash
~/.local/src/omniclip/scripts/uninstall.sh          # preserva datos y config
~/.local/src/omniclip/scripts/uninstall.sh --purge  # borra todo
```

### Actualizar

Re-corre el one-liner. El script detecta el repo existente y hace `fetch` + `reset --hard origin/main` + rebuild.

## Atajos de teclado

### Globales
| Tecla | Acción |
|---|---|
| `Super+V` | Abrir / traer al frente (configurable por compositor) |
| `Esc` | Ocultar |
| `Ctrl+O` | Quick switcher (abrir nota) |
| `Ctrl+P` | Command palette |
| `Ctrl+Shift+F` | Búsqueda global (toggle regex con `.*`) |
| `Ctrl+B` | Toggle sidebar de notas |
| `Ctrl+Shift+Z` | Toggle Zen mode |

### Panel de portapapeles
| Tecla | Acción |
|---|---|
| `Enter` | Copiar clip seleccionado y ocultar |
| `Shift+Enter` | Copiar como texto plano sanitizado |
| `↑ / ↓` | Navegar la lista (cuando el editor no tiene foco) |
| `Ctrl+Shift+P` | Pin/Unpin |
| `Ctrl+Shift+D` | Delete |

### Panel de notas
| Tecla | Acción |
|---|---|
| `Ctrl+S` | Guardar nota |
| `Ctrl+B` | Toggle sidebar |

## Configuración

![Ajustes de OmniClip: comportamiento, tipografía y selección de monitor](assets/screenshots/omniclip-settings.png)

<p align="center"><sub>Ajustes: comportamiento, tipografía y selección de monitor.</sub></p>

`~/.config/omniclip/config.toml`:

```toml
[clipboard]
max_text_items = 500
max_images = 30
capture_interval_ms = 500      # solo fallback polling
capture_images = true
monitor_primary = false

[vault]
# Compatibilidad histórica. Si [vaults] está vacío se usa esto como bóveda "default".
directory = "~/.local/share/omniclip/vault"
extensions = [".md"]

[vaults]
active = "default"

[[vaults.list]]
name = "default"
path = "~/.local/share/omniclip/vault"

[[vaults.list]]
name = "prompts"
path = "~/notes/prompts"

[ui]
width_percent = 0.6
height_percent = 0.5
auto_close_seconds = 0
show_preview = true
font_size_base = 13.0
initial_view = "clipboard"     # "clipboard" o "notes"
display_mode = "focused"       # "focused" o "output:DP-1"

[behavior]
hotkey = "Super+V"

[notes]
default_mode = "preview"       # "preview" o "edit"
autosave_seconds = 0           # 0 = manual
git_time_machine = false       # opt-in, 100% local

[keybindings]
command_palette  = "Ctrl+P"
quick_switcher   = "Ctrl+O"
global_search    = "Ctrl+Shift+F"
toggle_sidebar   = "Ctrl+B"
pin              = "Ctrl+Shift+P"
delete           = "Ctrl+Shift+D"
save_note        = "Ctrl+S"
```

## Rutas de datos

| Archivo | Uso |
|---|---|
| `~/.local/share/omniclip/history.db` | SQLite con todos los clips |
| `~/.local/share/omniclip/items.cache.json` | Cache JSON rápido (bootstrap del popup) |
| `~/.local/share/omniclip/vault/` | Vault de notas |
| `~/.local/share/omniclip/vault/.git/` | Time-machine local (si está habilitado) |
| `~/.local/share/omniclip/vault/_templates/` | Templates para `Ctrl+P → Insertar template` |
| `~/.local/share/omniclip/images/` | PNGs capturadas |
| `~/.local/share/omniclip/omniclip.sock` | IPC daemon ↔ popup |
| `~/.local/share/omniclip/popup.sock` | Señalización de instancia única |
| `~/.config/omniclip/tags.json` | Config de tags |
| `~/.config/omniclip/config.toml` | Config general |

## Desarrollo

Guía completa en [DEVELOPMENT.md](DEVELOPMENT.md).

```bash
cargo build --release
cargo fmt --all
RUST_LOG=info ./target/release/omniclip-daemon
RUST_LOG=info ./target/release/omniclip-popup
```

## Compatibilidad

Lo que sigue una ruta propia de detección del monitor enfocado está **probado**.
El resto debería funcionar por `wlr-layer-shell`, pero no se ha verificado.

| Compositor | Monitor enfocado | Estado |
|---|---|---|
| Niri | watcher de `niri msg --json event-stream` + `focused-output` | Probado |
| Umbriel | `UMBRIEL_SOCKET` + `umbriel outputs --json` | Probado |
| Hyprland | sockets `.socket2.sock` (`focusedmon>>`) | Probado |
| Mango / dwl | protocolo `dwl-ipc-unstable-v2` | Probado |
| Sway | sin ruta propia: usa `display_mode` de la configuración | Sin verificar |
| wayfire, river | sin ruta propia | Sin verificar |

En los compositores sin ruta propia, el popup abre en el monitor que indique
`display_mode` en la configuración, no necesariamente en el que tiene el foco.

## Estado

**Alpha — uso diario**. Probado en Niri, Umbriel, Hyprland y Mango. Bugs y feedback bienvenidos.
Ver [CHANGELOG.md](CHANGELOG.md) para cambios y [ROADMAP.md](ROADMAP.md) para lo que está planificado.

## Contribuyendo

Lee [CONTRIBUTING.md](CONTRIBUTING.md). Problemas de seguridad: [SECURITY.md](SECURITY.md).
La participación se rige por el [Código de Conducta](CODE_OF_CONDUCT.md).

## Licencia

MIT — ver [LICENSE](LICENSE) y [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
