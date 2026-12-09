# Third-party notices

OmniClip is MIT (see [LICENSE](LICENSE)). It includes or redistributes
third-party components that keep their own licenses.

## Vendored code in the repository

These two crates are copied into `third_party/` and compiled into the binaries.
They are kept unmodified unless stated otherwise.

### `wayapp` 0.2.2

- Author: Jari Otto Oskari Pennanen (`Ciantic`).
- Source: https://github.com/Ciantic/wayapp
- License: MIT. Full text in `third_party/wayapp/LICENSE.txt`, with the 2025
  copyright notice.

It is the layer that integrates `wlr-layer-shell` with `egui-wgpu`.

### `egui_commonmark` 0.22.0

- Author: Erlend Walstad (`lampsitter`).
- Source: https://github.com/lampsitter/egui_commonmark
- License: MIT OR Apache-2.0. Texts in `third_party/egui_commonmark/LICENSE-MIT`
  and `LICENSE-APACHE`.

Renders the reader's CommonMark preview. The vendored copy includes one local
change in table drawing (top-aligned rows instead of centering each cell in the
previous row's height). That change is distributed under the crate's own license.

## Fonts and icons

- The UI uses its own vector icons (`icons.rs`), with no external icon fonts.
- **No font files are redistributed.** The application uses the system font
  through egui.

## Rust dependencies

The remaining dependencies (egui, wgpu, rusqlite, git2, tokio, serde…) are
statically linked and keep their own licenses. Most are MIT and/or Apache-2.0,
but the authoritative list is generated from the resolved graph and is not written
by hand:

```bash
cargo install cargo-about
cargo about generate about.hbs > THIRD_PARTY_LICENSES.html
```

**Pending before the first release:** generate that file and attach it to binary
artifacts. Hand-writing it here risks declaring licenses that do not match the
resolved versions.

## Trademarks

Compositor and project names mentioned in the documentation (Niri, Hyprland,
Sway, Mango, Umbriel, wlroots, Wayland) belong to their respective authors.
OmniClip is not affiliated with any of them.
