# Contributing to OmniClip

Thanks for taking the time. This document explains how to set up the environment,
propose a change, and what a PR is expected to pass.

If something here does not work on your machine, **that is a bug too**: report it.

## Before you start

- Read [ARCHITECTURE.md](ARCHITECTURE.md) to understand the daemon/popup split.
  Almost every change touches one of the two.
- Usage questions: [SUPPORT.md](SUPPORT.md). Vulnerabilities:
  [SECURITY.md](SECURITY.md), never a public issue.
- Large changes (new feature, architectural change) are discussed in an issue
  first. A 2,000-line PR without prior context is hard to review and more likely
  to be closed.

## Requirements

The same as for development (see [DEVELOPMENT.md](DEVELOPMENT.md)):

- Rust stable 1.85+.
- Linux with Wayland and `wlr-layer-shell`.
- `libxkbcommon`, `wl-clipboard`, `cmake` and a C compiler.

## Clone and build

```bash
git clone https://github.com/betofin1400-lang/omniclip.git
cd omniclip
cargo build --release --workspace
```

The debug build is too slow for the UI. For rendering work, always use
`--release`.

## Run the tests

```bash
cargo test --all
cargo fmt --all --check
cargo clippy --all-targets
```

Tests are unit tests and do not need Wayland. A green run does **not** mean your
change works on a compositor: that is verified by hand, in a real session. If
your change touches monitor detection, IPC or layer-shell surfaces, say so in the
PR and tell us which compositor you tested on.

## Reproducing a bug

A good report saves more time than a good patch. Before touching code:

1. Reproduce the failure on `main`.
2. Note the exact steps, the compositor and its version, the distribution, and
   whether it is native or nested Wayland.
3. Collect logs:

   ```bash
   RUST_LOG=debug,wgpu=warn ./target/release/omniclip-daemon 2> daemon.log
   RUST_LOG=debug,wgpu=warn ./target/release/omniclip-popup 2> popup.log
   ```

4. **Review the logs before pasting them.** Clipboard history can show up in
   them. Remove anything sensitive.

If the failure depends on the vault, say whether it is a git repo and whether the
time machine is enabled.

## Create a branch

```bash
git switch -c fix/popup-does-not-open
git switch -c feat/regex-search
git switch -c docs/fedora-install
```

Prefixes: `feat/`, `fix/`, `docs/`, `refactor/`, `perf/`, `test/`. One branch, one
purpose.

## Commit convention

Format: `type(scope): imperative summary`.

```
feat(popup): open the reader on the focused monitor
fix(daemon): honour max_images when reloading config
docs: document the tag file format
perf(preview): cache block height per width
```

- Lowercase summary, no trailing period, imperative mood.
- The body explains **why**, not what (the diff says what).
- If the change has a cost or a debatable decision, say so in the body.
- Do not mix formatting with behaviour in the same commit.
- No AI co-author trailers. Authorship belongs to the person who signs the commit.

## Prepare the Pull Request

Before opening it:

1. `cargo fmt --all` — CI checks formatting.
2. `cargo clippy --all-targets` — it does not have to be zero, but do not add new
   warnings without a reason.
3. `cargo test --all` — everything green.
4. Rebase on `main`, no upstream merges inside your branch.
5. If you change `DaemonCommand` or the shared models, rebuild both binaries and
   say so: the wire format changes.

In the description, include:

- Which problem it solves and how to reproduce it before the change.
- What you did and what you discarded.
- How you tested it: compositor, version, steps.
- If it affects user data (history, vault, config), state it explicitly.
- Screenshots or a GIF if it is visual.

## What a contribution must pass

CI runs on every PR:

| Check | Command |
|---|---|
| Format | `cargo fmt --all --check` |
| Lints | `cargo clippy --all-targets` |
| Tests | `cargo test --all` |
| Build | `cargo build --all --release` |

CI does not test any compositor. If your change is integration work, the real
test belongs in the PR description.

## Licenses and provenance

- OmniClip is MIT. By contributing, you agree your work is distributed under that
  license.
- **Do not include code, fonts, icons, images or snippets from other projects
  without a compatible license and its attribution.** If unsure, ask before
  opening the PR.
- If you add a dependency, explain why and check its license.
- Do not send screenshots containing personal data, tokens or client names.

## Code style

- Comments and UI strings are in **Spanish**, like the rest of the project.
- Identifiers in English when the domain asks for it (Wayland API, egui), in
  Spanish when they describe project logic.
- No `unwrap()` on paths that can fail because of the environment (missing
  Wayland, deleted file). In tests it is fine.
- If you touch rendering, measure before and after. The project has a documented
  memory and latency budget in [ARCHITECTURE.md](ARCHITECTURE.md); a change that
  makes it worse needs justification.

## Review

- A PR needs green CI and maintainer review.
- A change of approach may be requested. It is not a judgement on your work.
- A PR with no activity for a long time may be closed. Reopen it when you can
  continue; the work is not lost.

## Code of Conduct

By participating you accept the [Code of Conduct](CODE_OF_CONDUCT.md).
