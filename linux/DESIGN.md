# Keyloom for Linux: design

Status: **0.1.0-alpha.1**, in development. The macOS app (`../macos`) is the reference: same features, same data
formats, same behaviour, unless a section below says why Linux differs. Where this page and the macOS code disagree on
shared behaviour (matching, templates, archive, sync), the macOS code wins.

## Goals

- **Works on every mainstream distro, X11 and Wayland, any desktop** (GNOME, KDE, Xfce, Cinnamon, sway, Hyprland, …).
- **One password prompt, at install.** After that, nothing to configure: no groups to join, no logout, no extension.
- **Feature parity with macOS** (table at the end), and interoperability: archives and encrypted sync files written on
  one platform are read on the other.
- **Keystrokes are seen by one small process only**, never stored, never logged, at most the last 66 characters in RAM.
- Budgets, as on macOS: agent idle CPU ≈ 0 (no polling, blocking reads only), footprint < 15 MiB at 1,000 snippets,
  expansion p95 < 20 ms.

Non-goals: Flatpak and Snap (their sandboxes forbid input devices), non-systemd init systems (documented manual
install only), 32-bit, distros older than Ubuntu 24.04 / Debian 13 / Fedora 40 (GTK ≥ 4.14, libadwaita ≥ 1.5).

## Why the kernel input layer

Wayland forbids one client from reading another's keys, and there is no portable Wayland API for global key listening.
Input methods (IBus/Fcitx) don't see every app and fight with CJK users. The only layer that is the same everywhere
is the kernel's: read key events from `/dev/input/event*` (evdev) and type through a virtual keyboard (`/dev/uinput`).
Reading evdev needs membership of the `input` group, which on its own would let *every* program of the user log keys.
Hence the split below.

## Processes

```
 ┌──────────────────────── system ────────────────────────┐      ┌────────────────── user session ──────────────────┐
 │ keyloom-inputd  (systemd system service, user keyloom, │ unix │ keyloom-agent (systemd --user service)            │
 │   groups input; no home access, no network)            │◀────▶│   matching engine, templates, store (read),       │
 │ • reads keyboards from /dev/input/event*                │sock  │   xkb keycode→character, insertion planning      │
 │ • forwards key events only to the authenticated agent   │      │   socket $XDG_RUNTIME_DIR/keyloom/agent.sock     │
 │   of the user whose session is active on seat0          │      │            ▲                                      │
 │ • types key sequences the agent sends, via one uinput   │      │            │ unix socket (JSON lines)             │
 │   virtual keyboard (never reads its own device)         │      │ keyloom-app (GTK4/libadwaita)   keyloom (CLI)     │
 └─────────────────────────────────────────────────────────┘      │   UI, forms, settings, sync      import/export…   │
                                                                   └───────────────────────────────────────────────────┘
```

### keyloom-inputd (crate `keyloom-inputd`, logic in `keyloom-input`)

- Socket `/run/keyloom/inputd.sock` (systemd `RuntimeDirectory=keyloom`, mode 0666 on the socket; access is decided
  per connection, below).
- **Client authentication**, every connection, before any byte is sent:
  1. `SO_PEERCRED` gives pid and uid.
  2. The peer's **effective gid** (from `SO_PEERCRED`, captured by the kernel at `connect()`) must be the
     `keyloom-agent` group. Only the installed agent has it: `/usr/libexec/keyloom/keyloom-agent` is
     `root:keyloom-agent`, mode `2755` (setgid). Why not `/proc/<pid>/exe`: reading another uid's `exe` link needs
     ptrace access (CAP_SYS_PTRACE, far too broad for this daemon), and a path check can be bypassed by connecting
     first and exec'ing the real agent afterwards; the credentials of `connect()` can't. A setgid process is also
     non-dumpable, so the user's other programs can't ptrace or inject into the agent, and `LD_*` variables are ignored
     (secure-exec). The agent therefore treats its environment as untrusted beyond the XDG/`KEYLOOM_HOME` paths, and
     its user unit must not set `NoNewPrivileges` (it would drop the setgid). Debug builds of inputd also accept the
     gid in `KEYLOOM_DEV_AGENT_GID`; release builds ignore it.
  3. The uid must own the **active session on seat0** (logind over D-Bus: `org.freedesktop.login1`, `Seat.ActiveSession`
     → `Session.User`). Key events are forwarded only while that stays true (fast user switching, lock screen of
     another user); otherwise they are dropped, not queued.
  4. One subscriber per uid; a new authenticated connection replaces the old one.
- Keyboard discovery: devices whose capabilities include `EV_KEY` with `KEY_A`…`KEY_Z` and `KEY_ENTER`; hot-plug via
  inotify on `/dev/input`. Never grabs devices (listen-only, like the macOS listen-only tap). Keyboards that udev
  assigned to another seat (`E:ID_SEAT=` other than `seat0` in `/run/udev/data/c<major>:<minor>`) are skipped, since
  keys go only to seat0's active session (multi-seat: other seats get no expansion).
- The uinput device is named `Keyloom virtual keyboard`; inputd skips it when enumerating, so typed text never loops back.
- Hardening in the unit: `NoNewPrivileges`, `ProtectHome=yes`, `PrivateNetwork=yes`, `ProtectSystem=strict`,
  `DeviceAllow=char-input r` + `/dev/uinput rw`, `RestrictAddressFamilies=AF_UNIX`, `SystemCallFilter=@system-service`,
  `CapabilityBoundingSet=` (empty), `MemoryDenyWriteExecute`, `ProtectProc=invisible` + `ProcSubset=pid` (the auth
  check needs no `/proc` of other processes).
- Never logs key codes or characters; logs counts and connection events only.

### keyloom-agent (crate `keyloom-agent`)

Port of `macos/Sources/KeyloomAgent`. A `systemd --user` service (`keyloom-agent.service`, enabled per user by the app's onboarding and its "Start expansion at
login" setting with `systemctl --user enable --now`, no password needed; `Restart=on-failure` with the same crash-loop limits as macOS).

- Connects to inputd, receives key events, turns key codes into characters with **xkbcommon** using the user's layout,
  and feeds `keyloom-core`'s `KeystrokeEngine` exactly as the macOS tap callback does.
- **Layout detection**, first hit wins: the app's setting (`settings.json` → `keyboardLayout`), GNOME
  (`gsettings get org.gnome.desktop.input-sources sources` + `mru-sources`), KDE (`~/.config/kxkbrc`), X11
  (`setxkbmap -query`), `XKB_DEFAULT_LAYOUT`/`_VARIANT`, then `us`. Re-read on change (inotify / gsettings monitor).
  The xkb state tracks modifiers and lock keys from the events themselves.
- **Typing** (port of `Insertion.swift`): erase the shortcut with BackSpace, then type. Each character is mapped to a
  key code + modifiers through the reverse keymap. Characters the layout can't produce, and long or multi-line text in
  terminals, use the **paste path**: save the clipboard, set it (`wl-copy` on Wayland, else `xclip`/`xsel`), send
  Ctrl+V (Ctrl+Shift+V in terminals), restore the clipboard after 500 ms. If no clipboard tool exists, fall back to
  GTK/IBus Unicode entry (Ctrl+Shift+U, hex, space) and report the limitation in the agent status.
- **Focused app** (exclusions, terminal safety): a `FocusProvider` with implementations for X11
  (`_NET_ACTIVE_WINDOW`, `WM_CLASS`, `_NET_WM_PID`) and wlroots compositors (`zwlr_foreign_toplevel_manager_v1`:
  sway, Hyprland, river, labwc, Wayfire), and KDE Plasma (KWin D-Bus `org.kde.KWin /KWin queryWindowInfo` is
  interactive, so: `org.kde.KWin` scripting with a one-line script that reports `workspace.activeWindow.resourceClass`).
  GNOME on Wayland exposes nothing: the app is "unknown" there, so per-app exclusions don't apply and the agent treats
  the target as a non-terminal. The app says so in Settings → Exclusions.
  App identity on Linux is the Wayland `app_id` / X11 `WM_CLASS` (e.g. `org.gnome.Terminal`, `firefox`, `code`).
- **No secure-input equivalent exists on Linux.** The agent sees password fields. Mitigations: the 66-character RAM
  buffer, nothing logged or stored, Pause shortcut (Settings), and the privacy page states it plainly.
- Reloads the snippet index when the store changes (inotify on the database directory, debounced 150 ms) and on a
  `reload` message.
- Agent state file `$XDG_RUNTIME_DIR/keyloom/agent-state.json` (port of `AgentStateFile`).
- Socket `$XDG_RUNTIME_DIR/keyloom/agent.sock` (0600, peer uid must equal ours) for the app and CLI.

### Where the Linux agent deliberately differs from macOS

These follow from the kernel input layer and the desktops; they are implemented, unit-tested with fakes, and listed in
`docs/development.md` ("Validation status") where they still need a real machine.

- **Key classification (`KeyEffect`).** macOS reports modifiers as `flagsChanged`, which never reach the matcher; here
  every key arrives. Modifier and lock keys on their own (Shift, Ctrl, Alt, AltGr, Super, Caps/Num/Scroll Lock, Fn) are
  `KeyEffect::Ignore`, so Shift for a capital doesn't reset the buffer. Ctrl, Alt and Super chords reset: Alt is a
  command modifier on Linux (menus, readline), unlike macOS Option. **AltGr** (ISO_Level3, Mod5) is the Option
  equivalent: third-level characters are text and append; AltGr+Backspace resets. Modifier roles come from xkbcommon by
  modifier name, so remaps (`caps:ctrl_modifier`, a right Alt that is a plain Alt on `us`) report their real role.
- **Dead keys and Compose** use the compose table of the user's locale (xkbcommon). A dead key or Compose step is
  `KeyEffect::DeadKey`: no text yet, the buffer is kept, so a shortcut containing `é` matches when the composed
  character arrives; a cancelled sequence types nothing and resets. A locale without a compose table still flags dead
  keysyms, and the focused app composes.
- **Pause shortcut.** The app stores a GTK accelerator in `settings.json` → `pauseShortcut` (`<Control><Alt>p`; at least
  one modifier other than Shift). No compositor-independent global-shortcut API exists, so the agent matches the chord in
  its own key stream: exact Shift/Ctrl/Alt/Super set (AltGr and locks ignored), key by keysym name after modifiers,
  ASCII case ignored. A press toggles pause (persisted in `agent-paused`, status published to subscribers), repeats
  don't, and the chord never reaches the matcher. inputd is listen-only, so the focused app also receives the chord:
  pick one that apps don't use. Changes apply when `settings.json` changes (the existing settings watch).
- **Clipboard:** the paste path saves and restores **plain text only**; an image or rich content on the clipboard is
  lost by a pasted expansion (the clipboard tools can't round-trip arbitrary MIME types cheaply).
- **Layout changes** are noticed through `settings.json`, `gsettings monitor` (GNOME) and inotify on `kxkbrc` (KDE);
  group switches within a multi-layout keymap (`grp:alt_shift_toggle`) are tracked from the key events. A layout
  changed at runtime with **`setxkbmap` on X11** changes no file or setting and is **not detected** until the agent
  restarts; choosing the layout in Settings avoids it.
- **Focused app:** unknown on **GNOME Wayland** (no protocol exposes it): no per-app exclusions, terminal safety off,
  and forms rely on the typing generation plus a 300 ms settle instead of verifying the original window.
- **No secure input:** nothing on Linux marks password fields; see the agent section above.
- **Exit codes:** the agent exits **77** (EX_NOPERM) when inputd stays missing or keeps refusing it for 30 s while the
  user's session is active, and **78** (EX_CONFIG) on an invalid test-isolation marker; the unit's
  `RestartPreventExitStatus=77 78` keeps systemd from restarting it into the same failure.
- **Per-user enabling:** the package never enables the agent globally; each user's onboarding (or "Start expansion at
  login") runs `systemctl --user enable --now`, so any user can turn it off without an administrator.
- **`ProtectProc=invisible` + `ProcSubset=pid`** on inputd: it can't read other processes' `/proc` entries at all, so
  client authentication relies on `SO_PEERCRED` (uid, effective gid at `connect()`) and logind only; inputd code must
  never look up a peer's `/proc/<pid>`.

### keyloom-app (crates `keyloom-app` GTK, `keyloom-appmodel` logic)

Port of `KeyloomApp` + `KeyloomAppModel`. Application id **`io.github.the_wilful_youth.Keyloom`**, D-Bus activatable,
single instance (GApplication). Logic that the macOS app keeps in `KeyloomAppModel` stays toolkit-free in
`keyloom-appmodel` and is unit-tested; `keyloom-app` holds only widgets.

- Background presence: a StatusNotifierItem tray icon (KDE, Xfce, Cinnamon, GNOME with the AppIndicator extension,
  which Ubuntu ships) mirrors the macOS menu bar menu. Without a tray the app simply quits when its window closes; the
  agent keeps expanding, as on macOS.
- Forms: the agent sends `present_form` over the agent socket; if no app is connected, it activates the app over D-Bus
  (`org.freedesktop.Application.ActivateAction("show-forms")`) and waits up to 5 s.
- Shortcuts use Ctrl where macOS uses ⌘ (Ctrl+N, Ctrl+F, Ctrl+, …).

### keyloom (CLI, crate `keyloom-cli`)

Port of `KeyloomCLI` with the same commands, options, output and exit codes (so docs and scripts carry over).
`Scripts/test-cli.sh` is ported to `linux/scripts/test-cli.sh`.

## Files

| What | Path |
|---|---|
| Database | `$XDG_DATA_HOME/keyloom/keyloom.db` (default `~/.local/share/keyloom/`), directory 0700, file 0600, WAL |
| Backups | `$XDG_DATA_HOME/keyloom/Backups/` |
| App settings | `$XDG_CONFIG_HOME/keyloom/settings.json` |
| Sync settings | next to the database, as on macOS (`sync.json`) |
| Secrets (sync keyring, OAuth tokens) | Secret Service (GNOME Keyring, KWallet) through D-Bus. Without one (bare window managers): a 0600 file in `$XDG_DATA_HOME/keyloom/secrets/`, shown as a warning in Settings → Sync |
| Runtime | `$XDG_RUNTIME_DIR/keyloom/` (agent socket, state file) |
| Test isolation | `KEYLOOM_HOME` overrides the data, config and runtime roots (port of `TestIsolation`) |

The database schema is the macOS schema (same tables, columns and migrations), so the store code ports directly.

## Protocols (crate `keyloom-ipc`)

- **inputd ⇄ agent**: binary frames, little-endian, `u16 length` + payload. Events from inputd:
  `Key { code: u16, value: u8 (0 up, 1 down, 2 repeat), device: u16 }`, `DevicesChanged`, `Inactive` / `Active`
  (session switch). Requests from the agent: `Type { steps: [ (code u16, down bool) ], delay_us: u32 }`,
  `Ping`. Replies: `Typed`, `Error(String)`, `Pong`. Version byte in a hello frame both ways; mismatch closes.
- **app/CLI ⇄ agent**: newline-delimited JSON, one object per line, `{"type": …}`. Status (mirrors `AgentStatus`),
  pause / resume, reload, shutdown, form request / response (mirrors `InteractiveXPC`), version handshake.

## Sync and accounts

Identical to macOS: [`../docs/sync-format.md`](../docs/sync-format.md) (format v1, sync password, key file), folder
sync, Google Drive (appDataFolder) and OneDrive (app folder). Its test vectors are Rust tests too.
OAuth: loopback redirect + PKCE, as on macOS. Client IDs come from the build environment (`KEYLOOM_GOOGLE_CLIENT_ID`,
`KEYLOOM_GOOGLE_CLIENT_SECRET`, `KEYLOOM_MICROSOFT_CLIENT_ID`, read with `option_env!`); a build without them hides
sign-in sync. **Use the same client IDs as the Mac build**: Google's appDataFolder and OneDrive's app folder belong to
the OAuth client/app registration, so different IDs would see different, empty folders.

## Updates

Same trust model as macOS (`macos/docs/development/updates.md`): Ed25519-signed `manifest.json` + `manifest.json.sig`
on a GitHub release, verified with the bundled public key, size + SHA-256 checked. Linux releases are tagged
`linux-vX.Y.Z` and the Linux checker reads only those. The Linux manifest lists one artifact per format and
architecture (`deb`/`rpm`/`tar.gz` × `x86_64`/`aarch64`). Daily automatic check (on by default, Settings → About) and
one-click **Install and Restart**: the verified package is installed with `pkexec` + the system package manager
(apt, dnf, zypper), then the agent and app restart. Tarball installs get the file shown instead.

## Packaging (`linux/packaging`)

`.deb` and `.rpm` (x86_64, aarch64), an AUR `PKGBUILD`, and a `tar.gz` with `install.sh` for other distros.
Installed files:

```
/usr/bin/keyloom                      /usr/bin/keyloom-app
/usr/libexec/keyloom/keyloom-agent    (root:keyloom-agent 2755)
/usr/libexec/keyloom/keyloom-inputd
/usr/lib/systemd/system/keyloom-inputd.service
/usr/lib/systemd/user/keyloom-agent.service
/usr/lib/sysusers.d/keyloom.conf      (system user keyloom in group input; group keyloom-agent)
/usr/lib/udev/rules.d/70-keyloom.rules (uinput: group keyloom, 0660; static node)
/usr/lib/modules-load.d/keyloom.conf  (uinput)
/usr/share/applications/io.github.the_wilful_youth.Keyloom.desktop
/usr/share/metainfo/io.github.the_wilful_youth.Keyloom.metainfo.xml
/usr/share/dbus-1/services/io.github.the_wilful_youth.Keyloom.service
/usr/share/icons/hicolor/*/apps/io.github.the_wilful_youth.Keyloom.png (+ symbolic svg)
/usr/share/doc/keyloom/{LICENSE,NOTICE,THIRD-PARTY-NOTICES.md}
```

Post-install: `systemd-sysusers`, `modprobe uinput`, `udevadm trigger`, `systemctl daemon-reload`,
`systemctl enable --now keyloom-inputd`. The agent is **not** enabled globally (each user must be able to turn it
off without an administrator): the app's first-run onboarding enables it for that user with one click, as on macOS. Removal reverses it and
leaves user data alone.

## Conventions for contributors and agents

- **Port, don't redesign.** Each crate mirrors a macOS module; keep names close (`KeystrokeEngine` →
  `KeystrokeEngine`, `SnippetStore` → `SnippetStore`) and port its tests from `macos/Tests` alongside the code.
- **Swift → Rust string semantics:** Swift `String.count` and `Character` are extended grapheme clusters
  (`unicode-segmentation`, `graphemes(true)`); `utf16.count` is `encode_utf16().count()`; `Character.isPunctuation`
  is Unicode general category P*; `isWhitespace` is the Unicode White_Space property; `Date` is
  `chrono::DateTime<Utc>`; `UUID` is `uuid::Uuid` (uppercase when formatted, as Swift does, wherever it is stored or
  hashed).
- Each crate declares its own dependencies in its own `Cargo.toml`. Preferred crates: serde/serde_json, uuid, chrono,
  thiserror, log + env_logger (stderr → journald), rusqlite (`bundled`), aes-gcm, hkdf, sha2, hmac, pbkdf2,
  ed25519-dalek, base64, rand, lzfse_rust, ureq (rustls), zbus (blocking), evdev, xkbcommon, x11rb,
  wayland-client + wayland-protocols-wlr, rustix, gtk4 (`v4_14`), libadwaita (`v1_5`), sourceview5, ksni, clap,
  unicode-segmentation, unicode-normalization. No async runtime outside zbus/ksni internals unless a crate needs it.
- `unsafe` only in `keyloom-input` (ioctl/uinput), each block with a `// SAFETY:` comment.
- Never log typed text, snippet content, variable values, tokens or passwords.
- Checks: `scripts/check.sh` (natively on macOS for the portable crates; `scripts/docker.sh scripts/check.sh` for all).
  Zero warnings, `cargo fmt`, clippy `-D warnings`.

## Feature parity with macOS

| macOS | Linux |
|---|---|
| CGEventTap listen-only agent | inputd (evdev, listen-only) + agent |
| CGEvent posting | uinput through inputd |
| Input Monitoring / Accessibility permissions, onboarding | install-time setup; onboarding checks inputd + agent + layout instead |
| Secure Input pauses expansion | not available on Linux (documented); a user-set pause shortcut instead |
| Per-app exclusions, terminal safety | X11, wlroots, KDE; not GNOME Wayland (documented) |
| Templates, forms, variables, counters, clipboard, dates | same (`keyloom-templates`) |
| SQLite store, backups, archive import/export, Delete All | same |
| Importers: CSV/TSV, Espanso, macOS Text Replacements | same |
| Folder sync, Google Drive, OneDrive, sync password | same format and files |
| Keychain | Secret Service (file fallback) |
| launchd / SMAppService login item | systemd user service; "Open Keyloom at login" = XDG autostart entry |
| Menu bar extra | StatusNotifierItem tray |
| Signed updates, Install and Relaunch, daily check, What's New | same, via pkexec + package manager |
| `keyloom` CLI | same commands |
| Examples gallery, design system, density, appearance | libadwaita equivalents |
