# Changelog

All notable changes to this project will be documented here.

## [Unreleased]

### Added
- Documentación para contribuidores: arquitectura, desarrollo, contribución,
  roadmap, soporte, seguridad, código de conducta y avisos de terceros.
- CI con formato, lints, pruebas y compilación en cada push y PR.

### Changed
- La compatibilidad del README distingue lo probado (Niri, Umbriel, Hyprland,
  Mango) de lo que solo usa `wlr-layer-shell` (Sway, wayfire, river).
- Se retira el bloque de donaciones de Ajustes: no había página de patrocinio
  activa y el enlace llevaba al perfil.

### Security
- The data directory is created with `0700` and history, caches, images, config,
  tags and both sockets with `0600`, independent of the process umask. Existing
  files are corrected at daemon startup. Symlinks are never followed.

### Changed (docs)
- Public technical documentation is now in English. The Spanish README is kept in
  `README.es.md`.

### Fixed
- The workspace passes `cargo fmt --check`.

## [0.1.0] — 2026-04-20

First public release.

### Core
- Wayland-native popup via `wlr-layer-shell` (wrapped by `wayapp`), no X11.
- Single-instance socket lock: re-running the binary signals `SHOW` to the live instance.
- Hide/show preserves the `wgpu` state — popup restores in ~1ms instead of recreating (~68ms).

### Clipboard
- Background daemon polls `wl-paste` every 500ms, stores history in SQLite.
- Text + image (PNG) capture with UTF-8 fallback handling.
- Fuzzy search, pin/unpin, delete, usage counter.
- Manual clip creation with auto-save/auto-delete heuristics (empty clips cleared after 60s; filled ones persisted when navigating away).
- Inline editor with 5-minute discard timeout for unsaved changes.
- `SuppressNext` IPC so copying an edited buffer doesn't duplicate history.

### Notes (Markdown vault)
- Vault at `~/.local/share/omniclip/vault`, auto-scanned with `notify`.
- File tree with create/rename/delete, drag-to-move.
- Multi-tab editor: tabs only persist for notes with unsaved changes + the active one.
- Breadcrumbs with vault-relative path.
- Preview mode (CommonMark) and edit mode (monospace).

### Tags
- Curated palette persisted at `~/.config/omniclip/tags.json` (defaults: personal, trabajo, soporte, dev, prompt, url, history, vault, manual).
- Pills visible in the clipboard list (meta tags filtered).
- Autocomplete dropdown when adding tags to a clip.
- Settings panel (activity bar ⚙) for editing tag names and colors inline.

### Navigation
- Quick switcher `Ctrl+O` — fuzzy filter over notes.
- Command palette `Ctrl+P` — 10 actions including view switches and tag manager.
- Global search `Ctrl+Shift+F` across clips + notes.
- Graph view: force-directed layout of note `[[links]]`, drag nodes, click to open.

### UI
- Obsidian-like neutral palette (dark gray).
- Activity bar with vertical accent, slim panel headers.
- Status bar with daemon dot indicator + clip count + active view + version.
- Phosphor icon font.

### Keybindings
- `Super+V` — open (configured via Niri binding).
- `Esc` — hide.
- `Enter` — copy selected clip + hide (`Shift+Enter` inserts newline inside editor).
- `↑ / ↓` — navigate list (skipped when editor has focus).
- `Ctrl+Shift+P` — pin selected clip.
- `Ctrl+Shift+D` — delete selected clip.
- `Ctrl+B` — toggle notes sidebar.
- `Ctrl+S` — save note.
