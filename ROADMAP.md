# Roadmap

This document separates what **exists**, what **is missing**, and what is only an
**idea**. There are no dates: a project maintained by one person cannot promise
them.

## Current status

`0.1.0`, daily use. Documentation is in English; the UI and code comments are in
Spanish.

Tested in a real session on **Niri**, **Umbriel**, **Hyprland** and **Mango**.
Sway, wayfire and river use generic `wlr-layer-shell`: the popup should open, but
there is no focused-monitor detection and it has not been verified.

## Implemented

**Clipboard**
- Event-driven capture via `zwlr_data_control_v1`, with `wl-paste` polling as a
  fallback.
- Text, HTML and PNG images in SQLite.
- Fuzzy search, pin, delete, usage counter.
- Inline editing with syntax highlighting and JSON formatting.
- Suppression list so an edited copy is not duplicated.
- Sensitive clips skipped by password-manager MIME hint.

**Notes vault**
- Markdown vault watched with `notify`, multiple registered vaults, hot switching.
- File tree with create, rename, move and delete.
- Persistent tabs, breadcrumbs and CommonMark preview.
- Backlinks, `[[link]]` graph, colored tags.
- Reader in its own window, reloading when the file changes on disk.
- Optional local git time machine, no remotes.

**UI**
- Layer-shell popup with one cached surface per monitor; hiding does not destroy
  it.
- Single instance: relaunching shows the live window.
- Global search across clips and notes, command palette, smart views.
- Neutral dark theme, zen mode, configurable margins and size.

## Known limitations

Real debt, not a wish list:

1. **Wayland with `wlr-layer-shell` only.** X11 is out of scope and not planned.
   GNOME Shell does not expose `wlr-layer-shell`; KDE does not either. Neither is
   planned.
2. **No focus detection on Sway, wayfire or river.** Placement follows
   `display_mode`.
3. **The IPC is unauthenticated.** The filesystem is the boundary; the socket is
   `0600` inside a `0700` directory.
4. **History is not encrypted.**
5. **Lint debt.** `cargo clippy` accumulates warnings, mostly style. CI does not
   block on them.
6. **No compositor integration tests.** The 49 unit tests do not prove
   compatibility.
7. **Language.** The UI and code comments are Spanish; there is no
   internationalization.
8. **No distro packaging** (AUR, Flathub) and no prebuilt binaries.
9. **No releases.** The project is installed by building it.

## Next

Reasonable order, no promised deadline:

1. **Internationalize the UI.** Externalize strings and add English, without
   half-translated screens.
2. **Clean `clippy`** for quality, security and performance warnings; style can
   wait.
3. **First `0.1.0` release**: binaries, checksums, notes, license notices.
4. **AUR packaging** for Arch, where it is used today.
5. **Issue and PR templates**, labels and Discussions.
6. **Per-compositor testing guide** with what has already been verified.

## Ideas, not commitments

None of these is decided or designed. They are listed so nobody implements them
twice:

- Optional vault sync between machines (today it is 100% local).
- Regex search in history.
- Export history to JSON or Markdown.
- Configurable keybindings from the app itself.
- `wlr-screencopy` support for visual captures.
- Vim bindings in the editor.
- Split panes (clip + note, or two notes side by side).
- Outbound `wl_data_device` (today copying delegates to `wl-copy`).
- Nerd Fonts as an alternative to the current icon set.
- Automatic end-to-end tests of the Wayland flow.

## Where help is needed

| Area | What is needed | Difficulty |
|---|---|---|
| Documentation | Real screenshots, per-compositor guide, Spanish README upkeep | Low |
| Tests | Tests for compositor parsers and the IPC protocol | Low |
| Compatibility | Test and report on Sway, wayfire, river, KDE | Medium |
| Accessibility | Full keyboard navigation, contrast, sizes | Medium |
| Performance | Profile reader rendering with large documents | Medium |
| Packaging | AUR, Flathub, Nix | Medium |

## How a task gets labelled

- **`good first issue`**: closed scope, identified file, written acceptance
  criteria, no need to understand the daemon/popup split.
- **`help wanted`**: defined, but requires context or a design decision.

Nothing is labelled `good first issue` just for being small: without acceptance
criteria it is not a good first task.
