# Changelog

All notable changes to this project are documented here. No GitHub Release has
been published. The repository became public on 2026-12-09 with a single initial
commit.

## [Unreleased]

Changes already present in the current code and in the initial public commit, but
not part of any tagged version or GitHub Release.

### Added
- Dependency license inventory (`THIRD_PARTY_LICENSES.html`), original license
  texts for the fonts embedded in the binary (`third_party/fonts/`) and updated
  third-party notices.
- Contributor documentation: architecture, development, contributing, roadmap,
  support, security, code of conduct and third-party notices.
- CI with formatting, lints, tests and build on every push and PR.

### Changed
- README compatibility now separates what is tested (Niri, Umbriel, Hyprland,
  Mango) from what only uses `wlr-layer-shell` (Sway, wayfire, river).
- The donations block was removed from Settings: there was no active sponsorship
  page and the link led to the profile.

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

First development snapshot, committed as `Initial commit: OmniClip v0.1.0`.
It was never published as a GitHub Release; the repository was still private.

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
