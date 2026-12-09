# OmniClip architecture

Two binaries and one socket. The **daemon** is the source of truth; the **popup**
is a viewer with its own state that mutates history through commands.

```
┌─────────────────┐   IPC (JSON)    ┌─────────────────┐
│  omniclip-popup │ ◄─────────────► │  omniclip-daemon │
│   (egui UI)     │                 │   (background)   │
└─────────────────┘                 └────────┬────────┘
                                             │
        ┌────────────────┬───────────────────┼───────────────────┐
  ┌─────▼──────┐  ┌──────▼──────┐     ┌──────▼──────┐    ┌───────▼──────┐
  │  SQLite    │  │ wlr-data-   │     │   notify     │    │   libgit2    │
  │ (history)  │  │ control     │     │ (vault)      │    │ (time-machine)│
  └────────────┘  └─────────────┘     └──────────────┘    └──────────────┘
```

## Crates

| Crate | Responsibility | Lines |
|---|---|---|
| `omniclip-shared` | Contract between binaries: models, IPC, paths, config, cache | ~1,250 |
| `omniclip-daemon` | Background process: SQLite, capture, vault, IPC server | ~2,080 |
| `omniclip-popup` | On-demand UI: all rendering and interaction | ~13,700 |

`third_party/` holds two vendored crates (`wayapp`, `egui_commonmark`). They are
not project code; see `THIRD_PARTY_NOTICES.md`.

## The daemon

`omniclip-daemon/src/main.rs` wires up `Storage` (SQLite), the vault watcher
thread, the clipboard capturer and the IPC server, then blocks on Ctrl+C.

- **Dual capture.** At startup it picks a path: if the compositor exposes
  `zwlr_data_control_v1`, it uses `clipboard_watcher.rs` (event-driven, no
  polling); otherwise it falls back to `clipboard.rs` polling `wl-paste` every
  `capture_interval_ms`.
- **Persistence.** `storage.rs` writes to `history.db` and enforces
  `max_text_items` / `max_images`. Vault notes enter the same store with
  `source = Vault`, so search and listing are uniform.
- **Vault.** Only the **active** vault is watched and loaded. `SwitchVault` is a
  hot swap: evict the previous vault's blocks, replace the watcher, rescan in the
  background. Other vaults are metadata until activated.
- **IPC server.** `server.rs` handles each `DaemonCommand` and, after any
  mutation, rewrites `items.cache.json` so the popup can start cold without
  waiting.

### Suppression list

When the popup copies an edited buffer it sends `SuppressNext { content }`. The
daemon hashes it and drops the next matching capture, so the text the user just
wrote is not duplicated in history.

## The popup

`main.rs` runs the `wayapp` event loop; `app.rs` holds the state and the render
logic. The other modules are features composed by `app.rs`.

### Lifecycle

- **Single instance** (`single_instance.rs`): the first process listens on
  `popup.sock`; later ones send `SHOW` (or `OPEN <path>` with `--open`) and exit.
  A stale socket from a dead process is detected and reclaimed.
- **Hiding does not destroy.** Hiding pushes the surface off-screen and releases
  the keyboard but keeps the wgpu state: showing again costs milliseconds.
  `CachedPopup` keeps **one surface per monitor**; the first show on a new
  monitor pays the creation cost.
- **Reader window** (`lector.rs`): `--open file.md` opens an `xdg_toplevel` in
  the same process (`app_id = omniclip-lector`), editor and preview side by side.
  `vigia.rs` watches the file's directory with `notify` (an atomic save orphans a
  per-file watch), ignores open-for-read events and debounces bursts. The preview
  is virtualized (`vista_md.rs`): only visible blocks are drawn.

### Monitor detection

`main.rs::focused_output` tries, in order:

1. Umbriel, only if `UMBRIEL_SOCKET` exists (`umbriel outputs --json`).
2. The value kept by the background watchers: Niri
   (`niri msg --json event-stream`) or Hyprland (`.socket.sock` / `.socket2.sock`).
3. `niri msg --json focused-output` via a subprocess.
4. `dwl-ipc-unstable-v2` (`zdwl_ipc.rs`), which covers Mango and dwl.

If none answers (GNOME, KDE, Sway), it returns `None` and `display_mode` in the
config decides placement.

## IPC

`omniclip-shared/src/ipc.rs`: JSON messages with a 4-byte big-endian length prefix
over a Unix socket. The popup waits at most 5 s.

`DaemonCommand` (`models.rs`) is the contract. **Changing those enums changes the
wire format**: daemon and popup must be rebuilt together.

Commands: `GetAll`, `Search`, `Select`, `TogglePin`, `Delete`, `UpdateContent`,
`SetTags`, `CreateManual`, `SuppressNext`, `ReloadConfig`, `RescanVault`,
`ListVaults`, `SwitchVault`, `AddVault`, `RemoveVault`, `RenameVault`,
`UpdateVaultPath`.

## On-disk cache

The popup reads `items.cache.json` (and the per-vault cache) at startup to paint
immediately, then syncs over the socket. **It is a fast-start mirror, not the
source of truth**: SQLite is authoritative.

## Time machine (optional)

`vault_git.rs` uses `git2` (vendored libgit2) to commit silently to
`{vault}/.git` on every save when `notes.git_time_machine = true`. It runs on a
separate thread. **It disables itself if the vault is already a real repo with
remotes**, to avoid clobbering the user's history. 100% offline.

## Memory budget

Decisions that should not be undone without measuring:

- `mallopt(M_ARENA_MAX=2, M_TRIM_THRESHOLD=128K)` at the start of `main`, before
  any thread exists. Without it, freed memory stays retained per arena.
- Images are shown only through `image_cache::thumbnail` (decode once, downscale
  to 2× display size, LRU with a 24 MB budget).
- Texts over 64 KB are not loaded into the editor (`LIMITE_EDITOR_BYTES`):
  partial read-only view.
- One wgpu device per process (`GPU_COMPARTIDA`); each surface only creates its
  own `wgpu::Surface`.
- The daemon's tokio runtime is `new_current_thread`: it only awaits Ctrl+C.

## Data paths

Defined in `omniclip-shared/src/paths.rs`, not in documentation:

| Path | Contents |
|---|---|
| `~/.config/omniclip/config.toml` | Configuration |
| `~/.local/share/omniclip/history.db` | SQLite history |
| `~/.local/share/omniclip/images/` | Captured images |
| `~/.local/share/omniclip/omniclip.sock` | IPC socket |
| `~/.local/share/omniclip/items.cache.json` | Cold-start mirror |
| `~/.local/share/omniclip/vault/` | Default vault |

## Permissions

The daemon creates its data directory with `0700` and its files with `0600`,
independently of the process umask. This covers the SQLite database and its
sidecars (`-wal`, `-shm`, `-journal`), the caches, `config.toml`, `tags.json`,
captured images, and both Unix sockets (`omniclip.sock`, `popup.sock`).

Existing resources from older versions are corrected at daemon startup. Symlinks
are never followed: if a path is a symlink, its permissions are left untouched so
that `chmod` cannot modify a file outside OmniClip's data directory.

## Measured performance

Numbers from a real session, not targets. Each one has a date because hardware
changes:

| Metric | Value | Date |
|---|---|---|
| Popup show (after bootstrap) | **2.05 ms** median of 7 | 2026-07-22 |
| Popup cold bootstrap | ~60–80 ms | 2026-07-22 |
| Clipboard copy → list entry | ≤ 20 ms with `wlr-data-control` | 2026-07-22 |
| Daemon idle CPU | ~0% | 2026-07-22 |
| Daemon RSS | ~20 MB | 2026-07-22 |
| Popup RSS (visible) | ~90 MB | 2026-07-22 |

The 2 ms show only holds if the focused-output query is not on the show path:
spawning a subprocess there cost 13–15 ms. That is why the watchers exist.

## Key architecture decisions

| Decision | Why |
|---|---|
| Separate daemon and popup | Show stays at ~2 ms while the popup can be recreated if the binary changes |
| `wayapp` instead of hand-wrapping `wlr-layer-shell` | Less boilerplate, same capability |
| `egui` over `iced`/`gtk4` | Low-overhead immediate wgpu rendering, right for popups |
| `syntect` with default features (no onig) | No C dependency; pure-Rust highlighting |
| Vendored `libgit2` | Isolated from system git, reproducible behaviour |
| `zwlr_data_control_v1` event-driven | Removes polling and catches copies between fast events |
| Cached off-screen surface | Cheap hide, instant show, wgpu state preserved |
| One surface per output instead of re-anchoring | Simpler than dynamic re-anchoring; costs one extra surface per monitor |
| Opt-in time machine | Zero surprise: the user enables the behaviour that writes to disk |

## What is not here

- No X11: Wayland with `wlr-layer-shell` only.
- No network server: IPC is a local Unix socket.
- No telemetry and no outbound calls.
