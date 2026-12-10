# Third-party notices

OmniClip is MIT (see [LICENSE](LICENSE)). It includes and redistributes
third-party components that keep their own licenses.

## Vendored code in the repository

These two crates live in `third_party/` and are compiled into the binaries. The
first is a path dependency; the second is wired through `[patch.crates-io]`.

### `wayapp` 0.2.2

- Author: Jari Otto Oskari Pennanen (`Ciantic`).
- Source: https://github.com/Ciantic/wayapp
- License: MIT, declared with `license-file`. Text in
  `third_party/wayapp/LICENSE.txt` (Copyright (c) 2025).
- Note: the crate has no `license` field in its manifest, so `cargo-about`
  reports it as unidentified and it is documented here manually.

It is the layer that integrates `wlr-layer-shell` with `egui-wgpu`.

### `egui_commonmark` 0.22.0

- Author: Erlend Walstad (`lampsitter`).
- Source: https://github.com/lampsitter/egui_commonmark
- License: MIT OR Apache-2.0. Texts in
  `third_party/egui_commonmark/LICENSE-MIT` and `LICENSE-APACHE`.

Renders the reader's CommonMark preview. The vendored copy includes one local
change in table drawing (top-aligned rows instead of centering each cell in the
previous row's height). That change is distributed under the crate's own license.

## Fonts embedded in the binaries

**Fonts are redistributed inside the executable.** OmniClip calls
`egui::FontDefinitions::default()` and adds the Phosphor icon font, so these
files are compiled in:

| Font | Source | Copyright | License | Text |
|---|---|---|---|---|
| Ubuntu Light | `epaint_default_fonts` 0.33.3 | 2011 Canonical Ltd. | Ubuntu Font Licence 1.0 | [`third_party/fonts/Ubuntu-Light-UFL-1.0.txt`](third_party/fonts/Ubuntu-Light-UFL-1.0.txt) |
| Hack | `epaint_default_fonts` 0.33.3 | 2018 Source Foundry Authors; 2003 Bitstream, Inc. | MIT | [`third_party/fonts/Hack-MIT.txt`](third_party/fonts/Hack-MIT.txt) |
| Noto Emoji | `epaint_default_fonts` 0.33.3 | 2013 Google Inc. | SIL OFL 1.1 | [`third_party/fonts/NotoEmoji-OFL-1.1.txt`](third_party/fonts/NotoEmoji-OFL-1.1.txt) |
| emoji-icon-font | `epaint_default_fonts` 0.33.3 | 2014 John Slegers | MIT | [`third_party/fonts/emoji-icon-font-MIT.txt`](third_party/fonts/emoji-icon-font-MIT.txt) |
| Phosphor (Regular) | `egui-phosphor` 0.11.0 | Phosphor Icons | MIT | [`third_party/fonts/Phosphor-MIT.txt`](third_party/fonts/Phosphor-MIT.txt) |

The fonts are used unmodified and no Reserved Font Name is claimed. Provenance
and verification details are in
[`third_party/fonts/README.md`](third_party/fonts/README.md).

The UFL and OFL require the copyright notice and the license text to accompany
every copy, including binary ones. **These files must be shipped with every
distribution artifact.**

## Rust dependencies

The full inventory is generated from the resolved graph and committed as
[`THIRD_PARTY_LICENSES.html`](THIRD_PARTY_LICENSES.html) (383 KB).

- Generated with `cargo-about` 0.9.3 from `Cargo.lock`.
- Build and development dependencies are excluded; they are not linked into the
  distributed binaries.
- 402 crate-license attributions over **393 crates**, resolved into 10 effective
  licenses: MIT (363), Unicode-3.0 (19), Apache-2.0 (8), ISC (3), Zlib (3),
  CC0-1.0 (2), BSD-3-Clause (1), MPL-2.0 (1), OFL-1.1 (1), Ubuntu-font-1.0 (1).

How to regenerate:

```bash
cargo install cargo-about --locked --features cli
cargo about generate about.hbs -o THIRD_PARTY_LICENSES.html --locked
```

`cargo-about` identifies the license from the license files shipped inside each
crate. That is stronger than reading the manifest, but it is **not a manual legal
review of 393 packages**. Items that deserve a human look:

- **`r-efi`** is `MIT OR Apache-2.0 OR LGPL-2.1-or-later`. The inventory resolves
  it under MIT; no LGPL obligation is taken.
- **MPL-2.0** (`option-ext`): file-level copyleft. It does not extend to
  OmniClip's code, but the notice must be kept. (`colored` is MPL-2.0 too, but it
  only enters as a dev-dependency of `wayapp`, so it is not in the distributed
  graph and is excluded from the inventory.)
- **CC0-1.0** (`notify`, `hexf-parse`): public-domain dedication, no attribution
  required, kept for completeness.
- **`epaint_default_fonts`** mixes code (MIT/Apache) with fonts under OFL and UFL.
  The font obligations are the ones listed above.

## What must accompany a binary distribution

1. `LICENSE` — OmniClip's MIT license.
2. `THIRD_PARTY_NOTICES.md` — this file.
3. `THIRD_PARTY_LICENSES.html` — the generated dependency inventory.
4. `third_party/fonts/*.txt` — UFL, OFL and MIT texts for the embedded fonts.

OmniClip does not currently publish binaries, so these obligations are **not yet
fulfilled in any artifact**. They apply from the first release onward.

## Trademarks

Compositor and project names mentioned in the documentation (Niri, Hyprland,
Sway, Mango, Umbriel, wlroots, Wayland) belong to their respective authors.
OmniClip is not affiliated with any of them.
