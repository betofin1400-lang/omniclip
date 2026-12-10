# OmniClip

> Wayland-native clipboard manager with an integrated Markdown notes vault — in Rust.

OmniClip is a clipboard history **and** a Markdown vault in a single VSCode-like
window, built for modern Wayland compositors via `wlr-layer-shell`.

- **Instant open**: ~2 ms to bring the popup back (measured; the daemon keeps
  everything in memory).
- **Real multi-monitor**: the popup appears on the focused monitor and caches one
  surface per output.
- **Event-driven clipboard**: capture via `wlr-data-control` — no polling, no
  missed copies between quick pastes.
- **Privacy by default**: ignores clips flagged as sensitive by password managers
  (KeePassXC, KWallet, 1Password…).
- **Single binary pair**: background daemon + on-demand popup, talking over a
  Unix socket.
- **Obsidian-like UI**: neutral dark palette, persistent editor tabs,
  breadcrumbs, graph view, backlinks, zen mode.
- **Clipboard editing**: inline editing with syntax highlighting
  (JSON/XML/SQL/shell), one-click JSON formatting, tags with colors,
  deduplication.
- **Optional time machine**: every note save can be silently committed to a local
  git repo inside the vault (100% offline, opt-in).

![OmniClip main window: search bar, list of recent clips and a JSON preview](assets/screenshots/omniclip-main.png)

<p align="center"><sub>Clipboard history with search, a JSON clip selected and its preview.</sub></p>

## Architecture

```
┌─────────────────┐   IPC (JSON)    ┌─────────────────┐
│  omniclip-popup │ ◄─────────────► │  omniclip-daemon │
│   (egui UI)     │                 │   (background)   │
└─────────────────┘                 └────────┬────────┘
                                             │
        ┌────────────────┬───────────────────┼───────────────────┐
        │                │                   │                   │
  ┌─────▼──────┐  ┌──────▼──────┐     ┌──────▼──────┐    ┌───────▼──────┐
  │  SQLite    │  │ wlr-data-   │     │   notify     │    │   libgit2    │
  │ (history)  │  │ control     │     │ (vault)      │    │ (time-machine)│
  └────────────┘  └─────────────┘     └──────────────┘    └──────────────┘
```

- **`omniclip-daemon`** listens to the clipboard via `zwlr_data_control_v1`,
  falling back to `wl-paste` polling when the compositor does not expose it.
  Persists to `~/.local/share/omniclip/history.db`, watches the vault with
  `notify`, and serves IPC on `~/.local/share/omniclip/omniclip.sock`.
- **`omniclip-popup`** is the `egui` UI over `wayapp` (layer-shell + wgpu). If an
  instance is already running it sends `SHOW` and exits. Hiding pushes the
  surface off-screen and releases the keyboard; the wgpu state survives.

## Documentation

| Document | Contents |
|---|---|
| [ARCHITECTURE.md](ARCHITECTURE.md) | Daemon/popup split, IPC, cache, data paths |
| [DEVELOPMENT.md](DEVELOPMENT.md) | Build, run, test, troubleshooting |
| [CONTRIBUTING.md](CONTRIBUTING.md) | How to propose a change and what a PR must pass |
| [ROADMAP.md](ROADMAP.md) | Real status, limitations, where help is needed |
| [SUPPORT.md](SUPPORT.md) | Where to ask and what to include |
| [SECURITY.md](SECURITY.md) | How to report a vulnerability |
| [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md) | Community rules |
| [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) | Licenses of third-party code |

Spanish documentation: [README.es.md](README.es.md).

## Features

### Clipboard
- Persistent history of text, HTML and images in SQLite.
- Fuzzy search, pin/unpin, delete, usage counter.
- Inline editor with syntax highlighting and JSON formatting.
- Automatic deduplication and a suppression list for edited buffers.
- Ignores clips flagged as sensitive by password managers.

### Notes (Markdown vault)
- Vault watched with `notify`; multiple vaults with hot switching.
- File tree with create, rename, move and delete.
- Persistent tabs, breadcrumbs, CommonMark preview, backlinks.
- `[[link]]` graph view.
- Optional local git time machine.

![OmniClip notes view: the Bienvenida note rendered as Markdown](assets/screenshots/omniclip-notes.png)

<p align="center"><sub>The Markdown vault: a note opened in the Notes view.</sub></p>

### Reader window
- `omniclip-popup --open file.md` opens a normal window (`app_id =
  omniclip-lector`), editor and preview side by side, reloads when the file
  changes on disk.

## Install

### One-liner

```bash
curl -fsSL https://raw.githubusercontent.com/betofin1400-lang/omniclip/main/scripts/install.sh | bash
```

The script checks requirements, clones/updates the source in
`~/.local/src/omniclip`, builds in release, installs the binaries in
`~/.local/bin`, optionally creates a `systemd --user` unit, and prints the
compositor snippets.

### Requirements

Wayland compositor with `wlr-layer-shell` (see [compatibility](#compatibility)).
Event-driven capture also needs `zwlr_data_control_v1`; without it OmniClip falls
back to polling.

Rust stable **1.85+** (`edition = "2024"`).

| Distro | Command |
|---|---|
| **Fedora / Atomic** | `rpm-ostree install --apply-live wl-clipboard libxkbcommon-devel` |
| **Fedora (traditional)** | `sudo dnf install wl-clipboard libxkbcommon-devel` |
| **Debian / Ubuntu** | `sudo apt install wl-clipboard libxkbcommon-dev pkg-config` |
| **Arch / Manjaro** | `sudo pacman -S wl-clipboard libxkbcommon` |
| **openSUSE** | `sudo zypper install wl-clipboard libxkbcommon-devel` |

### Autostart the daemon

```bash
systemctl --user daemon-reload
systemctl --user enable --now omniclip-daemon.service
```

### Bind it in your compositor

**Niri** (`~/.config/niri/config.kdl`):

```kdl
binds {
    Mod+V { spawn "~/.local/bin/omniclip-popup"; }
}
```

See [`examples/niri-config.kdl`](examples/niri-config.kdl).

**Sway** (`~/.config/sway/config`):

```
bindsym $mod+v exec ~/.local/bin/omniclip-popup
```

**Hyprland** (`~/.config/hypr/hyprland.conf`):

```
bind = SUPER, V, exec, ~/.local/bin/omniclip-popup
```

### Manual build

```bash
git clone https://github.com/betofin1400-lang/omniclip.git
cd omniclip
cargo build --release
install -m 0755 target/release/omniclip-daemon target/release/omniclip-popup ~/.local/bin/
```

### Uninstall

```bash
~/.local/src/omniclip/scripts/uninstall.sh          # keeps data and config
~/.local/src/omniclip/scripts/uninstall.sh --purge  # removes everything
```

### Update

Re-run the one-liner. The script detects the existing checkout, runs
`fetch` + `reset --hard origin/main` and rebuilds.

## Keybindings

### Global
| Key | Action |
|---|---|
| `Super+V` | Open / bring to front (configured in your compositor) |
| `Esc` | Hide |

### Clipboard panel
| Key | Action |
|---|---|
| `↑` / `↓` | Move through the list |
| `Enter` | Copy the selected clip and hide |
| `Shift+Enter` | Insert a newline inside the editor |
| `Ctrl+Shift+P` | Pin / unpin |
| `Ctrl+Shift+D` | Delete |
| `Ctrl+B` | Toggle the notes sidebar |
| `Ctrl+S` | Save the note |
| `Ctrl+O` | Quick note switcher |
| `Ctrl+P` | Command palette |
| `Ctrl+Shift+F` | Global search (clips + notes) |

## Configuration

Generated at `~/.config/omniclip/config.toml`. Start from
[`config.example.toml`](config.example.toml). The most relevant settings:

- `[clipboard] max_text_items`, `max_images`, `monitor_primary`
- `[vaults] active` and `[[vaults.list]]` entries
- `[ui] width_percent`, `height_percent`, `margin_top`, `margin_left`,
  `fill_height`, `width_px`

![OmniClip settings: general behaviour, font size and monitor selection](assets/screenshots/omniclip-settings.png)

<p align="center"><sub>Settings: behaviour, typography and monitor selection.</sub></p>

## Data paths

| Path | Contents |
|---|---|
| `~/.config/omniclip/config.toml` | Configuration |
| `~/.config/omniclip/tags.json` | Tag palette |
| `~/.local/share/omniclip/history.db` | Clipboard history |
| `~/.local/share/omniclip/images/` | Captured images |
| `~/.local/share/omniclip/omniclip.sock` | IPC socket |
| `~/.local/share/omniclip/popup.sock` | Single-instance signalling |
| `~/.local/share/omniclip/items.cache.json` | Cold-start cache |
| `~/.local/share/omniclip/vault/` | Default vault |
| `~/.local/share/omniclip/vault/.git/` | Local time machine, if enabled |
| `~/.local/share/omniclip/vault/_templates/` | Note templates for the palette |

Data files are created with `0600` and directories with `0700`. If you have data
from an older version, it is fixed on the next daemon start.

## Compatibility

What has its own focus-detection path is **tested**. The rest should work via
`wlr-layer-shell`, but has not been verified.

| Compositor | Focused monitor | Status |
|---|---|---|
| Niri | `niri msg --json event-stream` + `focused-output` | Tested |
| Umbriel | `UMBRIEL_SOCKET` + `umbriel outputs --json` | Tested |
| Hyprland | `.socket2.sock` (`focusedmon>>`) | Tested |
| Mango / dwl | `dwl-ipc-unstable-v2` protocol | Tested |
| Sway | no dedicated path: uses configured `display_mode` | Unverified |
| wayfire, river | no dedicated path | Unverified |

On compositors without a dedicated path, the popup opens on the monitor selected
by `display_mode`, not necessarily the focused one.

Umbriel support is optional and uses only its public CLI. OmniClip is not
affiliated with any compositor.

## Status

**Alpha — daily use.** Tested on Niri, Umbriel, Hyprland and Mango. Bug reports
and feedback are welcome.

See [CHANGELOG.md](CHANGELOG.md) for changes and [ROADMAP.md](ROADMAP.md)
for what is planned.

## Contributing

Read [CONTRIBUTING.md](CONTRIBUTING.md). Security issues: [SECURITY.md](SECURITY.md).
Participation is covered by the [Code of Conduct](CODE_OF_CONDUCT.md).

## License

MIT. See [LICENSE](LICENSE) and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

---

## Español

La documentación en español del README está en [README.es.md](README.es.md).
El resto de la documentación técnica está en inglés.
