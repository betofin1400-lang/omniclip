# Embedded fonts — provenance and licenses

OmniClip compiles fonts into its binaries. This directory keeps the original
license texts so they can accompany any distribution.

## How they are embedded

`omniclip-popup/src/main.rs` calls `egui::FontDefinitions::default()` and
`egui_phosphor::add_to_fonts(..., Variant::Regular)`. Those two calls pull the
files in with `include_bytes!` inside the crates:

| Font | File | Source | Copyright (font metadata) | License | Text |
|---|---|---|---|---|---|
| Ubuntu Light | `Ubuntu-Light.ttf` | `epaint_default_fonts` 0.33.3 | Copyright 2011 Canonical Ltd. | Ubuntu Font Licence 1.0 | `Ubuntu-Light-UFL-1.0.txt` |
| Hack | `Hack-Regular.ttf` | `epaint_default_fonts` 0.33.3 | Copyright (c) 2018 Source Foundry Authors; Copyright (c) 2003 Bitstream, Inc. | MIT | `Hack-MIT.txt` |
| Noto Emoji | `NotoEmoji-Regular.ttf` | `epaint_default_fonts` 0.33.3 | Copyright 2013 Google Inc. | SIL Open Font License 1.1 | `NotoEmoji-OFL-1.1.txt` |
| emoji-icon-font | `emoji-icon-font.ttf` | `epaint_default_fonts` 0.33.3 | Copyright (c) 2014 John Slegers | MIT | `emoji-icon-font-MIT.txt` |
| Phosphor (Regular) | `Phosphor.ttf` | `egui-phosphor` 0.11.0 | Phosphor Icons | MIT | `Phosphor-MIT.txt` |

## Provenance of the texts

- `Ubuntu-Light-UFL-1.0.txt`, `Hack-MIT.txt`, `NotoEmoji-OFL-1.1.txt` and
  `emoji-icon-font-MIT.txt` are verbatim copies of the files shipped with the
  fonts inside the `epaint_default_fonts` 0.33.3 crate as downloaded from
  crates.io: `fonts/UFL.txt`, `fonts/Hack-Regular.txt`, `fonts/OFL.txt` and
  `fonts/emoji-icon-font-mit-license.txt`.
- `Phosphor-MIT.txt` is the `LICENSE` file from the
  [phosphor-icons/core](https://github.com/phosphor-icons/core) project, which
  declares the MIT license. The `egui-phosphor` crate does not ship a separate
  license text for the font it bundles.

## Obligations

The UFL and OFL require the copyright notice and the license text to accompany
every copy of the software, including binary copies. These files must therefore
be included in any distribution artifact (tarball, distro package or release),
together with `LICENSE` and `THIRD_PARTY_NOTICES.md`.

The fonts are unmodified. No Reserved Font Name is claimed.

## Verification

Copyright lines were extracted from the `nameID 0` record of each TTF with
`fontTools`. File names and crate versions come from the Cargo registry used for
the build (`Cargo.lock`).
