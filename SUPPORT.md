# Support

## Where to ask

| You need | Where |
|---|---|
| A reproducible bug | [Issues](https://github.com/betofin1400-lang/omniclip/issues) |
| An idea or feature | Issues (label `enhancement`) |
| A usage question | Issues (label `question`) |
| A security problem | [SECURITY.md](SECURITY.md), **never** in public |
| To contribute code | [CONTRIBUTING.md](CONTRIBUTING.md) |

## What to include

Without this it is hard to reproduce anything:

1. **What you expected and what happened.** One sentence each.
2. **Exact steps.** "Opened the popup and it failed" is not reproducible.
3. **Compositor and version** (`niri --version`, `hyprctl version`, etc.).
4. **Distribution and version**, and whether it is native or nested Wayland.
5. **OmniClip version**: the commit, or `omniclip-popup --version` if your build
   has it.
6. **Logs**, with `RUST_LOG=debug,wgpu=warn`, trimmed to what matters.

> **Review the logs before pasting them.** Clipboard history can appear in them.
> Remove anything sensitive.

## What is not supported

- **X11.** Wayland with `wlr-layer-shell` only.
- **GNOME and KDE.** They do not implement `wlr-layer-shell`; the popup cannot be
  drawn.
- **Windows and macOS.** The project uses Wayland protocols directly.
- **Sway, wayfire and river with monitor detection.** The popup works through
  layer-shell, but there is no dedicated focus path: placement follows
  `display_mode`.
- **Unlisted compositors.** It may work. If you test it, tell us: it is useful
  information even though it does not make it "supported".

## Response times

There is no SLA. This is a project maintained by one person. Issues with clear
steps and logs are handled first. If an issue has had no answer for a while, a
comment reminding us is acceptable.

## Before opening an issue

- Search for an existing one.
- Try the latest `main`.
- For visual bugs, attach a screenshot; for behaviour, the logs.
- If it affects data (history deleted, corrupted vault), say so in the title: it
  is prioritised.
