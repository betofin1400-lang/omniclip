# Security

OmniClip stores clipboard history, which can contain sensitive information. This
document explains what counts as a vulnerability, how to report it, and what
protections the project actually has.

## Reporting

**Do not open a public issue with vulnerability details.**

1. Use the repository's **Security → Report a vulnerability** tab, if available.
   It opens a private advisory only the maintainer can see.
2. If it is not available, open an issue saying only "I need a private channel to
   report a security issue", **without details**, and a channel will be enabled.

No security email address is published on purpose: an unmonitored mailbox gives a
false sense of coverage.

Include: version or commit, compositor and distribution, reproduction steps,
impact, and any proof of concept. If the sensitive data itself is at stake, do not
paste it: describe its shape.

## Scope

Considered vulnerabilities:

- Exposure of history or images to another local user.
- Reading or writing the IPC socket by someone who should not.
- Writing outside the data directory (path traversal) through the vault, tags or
  config.
- Executing commands with untrusted data.
- Leaking sensitive content into logs.
- Corrupting history or the vault through a crafted input.
- A dependency vulnerability that affects the binary.

Not considered vulnerabilities:

- The session owner reading their own data.
- A process with the same permissions as the user reading their files.
- Denial of service by filling the disk with copies.
- Lack of encryption at rest (see limitations).

## Supported versions

Only the latest `main` receives fixes. The project is at `0.1.x`; there are no
maintenance branches.

## Current protections

### What it does

- **No network.** No telemetry, no auto-updates, no outbound calls. IPC is a local
  Unix socket.
- **Sensitive clip detection.** If the source advertises a password-manager MIME
  (`x-kde-passwordManagerHint`, `org.kde.plasma.clipboard.secret`,
  `application/x-confidential`, `text/x-password`,
  `x-gnome-secret-clipboard`), the clip is not stored. Works in both capture
  paths.
- **Restrictive permissions.** The data directory is created with `0700` and
  user-content files with `0600`, independent of the process umask: the SQLite
  database and its sidecars, caches, `config.toml`, `tags.json`, captured images,
  and both Unix sockets. Existing resources are corrected at startup, so
  installations from older versions are fixed on the next daemon start.
- **No execution of binaries with user data.** The only external calls are to
  `wl-paste`, `niri`, `umbriel`, `hyprctl`, `swaymsg` and `mmsg`, with fixed
  arguments.
- **Process separation.** The popup never opens the database: everything goes
  through the daemon.

### Known limitations

These are real; know them before trusting OmniClip with secrets:

1. **IPC has no authentication.** Whoever can open the socket can list, copy and
   delete history. The socket is `0600` and lives in a `0700` directory, so the
   filesystem is the boundary, not the protocol.
2. **History is not encrypted.** Plain SQLite. Any process running as your user
   sees all of it.
3. **Sensitive clip detection is best-effort.** If a password manager advertises
   none of those MIME types, its content is stored like any other clip.
4. **The time machine writes to the vault.** With `notes.git_time_machine`
   enabled, every save creates a commit in `{vault}/.git` containing the note.
5. **Images are stored as PNG** in the data directory, unencrypted.
6. **Symlinks are not followed.** If a path inside the data directory is a
   symlink, OmniClip leaves its permissions untouched rather than `chmod` a file
   outside its own tree. That is deliberate, but it means a symlinked data
   directory keeps whatever permissions you gave it.

We do not promise more privacy than these lines describe.

## User guidance

- Keep `~/.local/share/omniclip` at `0700`. The daemon enforces it, but a
  symlinked location is your responsibility.
- Lower `max_text_items` and `max_images` if history worries you.
- Delete a clip with `Ctrl+Shift+D` when you are done with it.
- Disable the time machine on vaults holding sensitive data.
- Review logs before sharing them: `RUST_LOG=debug` can include clipboard content.
