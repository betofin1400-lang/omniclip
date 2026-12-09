# Development

How to build, run and test OmniClip locally.

## Requirements

- **Rust stable** 1.85+ (`edition = "2024"`). Install it with
  [rustup](https://rustup.rs).
- **Linux with Wayland**. No X11 support.
- **System dependencies:**

  | Distribution | Package |
  |---|---|
  | Arch / CachyOS | `libxkbcommon`, `wl-clipboard` |
  | Fedora | `libxkbcommon-devel`, `wl-clipboard` |
  | Debian / Ubuntu | `libxkbcommon-dev`, `wl-clipboard` |

  `libgit2` and `SQLite` are vendored in their crates, so they are not needed on
  the system. You do need `cmake` and a C compiler, because both are built.

## Build

```bash
cargo build --release --workspace
```

Use `--release`. The debug build is unusable for the UI: the cost is in wgpu
rendering, not in your code.

Binaries land in `target/release/omniclip-daemon` and
`target/release/omniclip-popup`.

## Run

You need a **live Wayland session** with `wlr-layer-shell`. The popup cannot
start from a plain terminal without a compositor.

```bash
# Terminal 1: daemon, with logs
RUST_LOG=info ./target/release/omniclip-daemon

# Terminal 2: popup, with logs (quiet the wgpu noise)
RUST_LOG=debug,wgpu=warn ./target/release/omniclip-popup
```

The popup does not stay in the foreground: it opens, you use it, `Esc` hides it.
To show it again, run the binary again (the live instance receives `SHOW` and the
second one exits).

Open a Markdown file in the reader window:

```bash
./target/release/omniclip-popup --open ~/notes/notes.md
```

## Tests

```bash
cargo test --all
```

These are **unit tests of pure logic**: notes tree keys, single-instance
protocol, CLI, the reader's reload decision, the inotify watcher, the compositor
JSON parsers, and the filesystem permission helpers. They do not touch Wayland or
wgpu.

A green `cargo test` therefore does **not** prove compositor compatibility. That
is verified by hand, in a real session.

### Preview benchmark

There is an ignored test that measures the reader's virtualized drawing:

```bash
cargo test --release -p omniclip-popup banco -- --ignored --nocapture
```

## Format and lints

```bash
cargo fmt --all
cargo fmt --all --check
cargo clippy --all-targets
```

`clippy` carries accumulated warnings. CI deliberately does not use
`-D warnings`: visible debt is better than a CI that fails on style. When you
touch a file, leave fewer warnings than you found if reasonable, but do not
reformat unrelated code.

## Testing on a compositor

There is no simulated environment. To validate an integration change:

1. Start the daemon and the popup in the real session.
2. Move focus between monitors and check the focused output.
3. Copy text and an image and verify they appear in history.
4. Show and hide the popup several times: it must come back in milliseconds.
5. Plug and unplug a monitor: the popup must reposition without breaking.

If your compositor is not in the README compatibility table, say so in the PR:
"builds and starts on X" is useful information, as long as you do not present it
as "supported" without having used it.

## Troubleshooting

| Symptom | Likely cause |
|---|---|
| Popup does not appear | Compositor does not expose `wlr-layer-shell`, or the binding is missing |
| `libxkbcommon` not found at build time | Missing the `-dev`/`-devel` package |
| History does not update | Compositor lacks `zwlr_data_control_v1` and polling is disabled |
| wgpu fails to create a device | No Vulkan driver; GL is attempted as a last resort |
| Reader does not reload on save | External editor writes without renaming the file |

Daemon logs go to `stderr`, controlled by `RUST_LOG`.

## Layout

- `omniclip-shared`: contract between binaries. Changing `models.rs` changes the
  wire format; rebuild both binaries.
- `omniclip-daemon`: background process.
- `omniclip-popup`: UI.
- `third_party/`: vendored third-party crates. **Do not edit them** unless
  strictly necessary, and if you do, explain why in the PR.

See [ARCHITECTURE.md](ARCHITECTURE.md) for details.
