# Keyloom for Linux: user guide

> **Alpha (0.1.0-alpha.1).** Keyloom for Linux is a port of the macOS app and is still in development. Most of it is
> covered by automated tests only; what has and hasn't been tried on real distributions is listed in
> [development.md, "Validation status"](development.md#validation-status). Back up your snippets (`keyloom backup FILE`)
> and expect rough edges.

Keyloom replaces short abbreviations with longer text as you type, in any app. Type `;sig` and it becomes your
signature. It works on X11 and Wayland, in any desktop (GNOME, KDE Plasma, Xfce, Cinnamon, sway, Hyprland, …).
Everything stays on your computer unless you turn on sync.

Contents: [Requirements](#requirements) · [Install](#install) · [First run](#first-run) · [Using Keyloom](#using-keyloom) ·
[Keyboard layouts](#keyboard-layouts) · [Limitations](#limitations) · [Privacy](#privacy) · [Sync](#sync) ·
[Updates](#updates) · [Troubleshooting](#troubleshooting) · [Uninstall](#uninstall)

## Requirements

- 64-bit x86 (`x86_64`) or ARM (`aarch64`).
- systemd (as the init system and for the user session).
- Ubuntu 24.04 or newer, Debian 13, Fedora 40 or newer, openSUSE Tumbleweed, Arch, Linux Mint 22, or any distribution
  with GTK 4.14+ and libadwaita 1.5+.
- Recommended: `wl-clipboard` (Wayland) or `xclip` (X11), so characters your keyboard layout can't type are pasted
  instead (see [Keyboard layouts](#keyboard-layouts)). The packages recommend them.

Flatpak and Snap are not offered: their sandboxes don't allow the access to the keyboard a text expander needs.

## Install

Download the file for your distribution and architecture from the newest `linux-v…` release on the
[releases page](https://github.com/the-wilful-youth/Keyloom/releases) (Linux releases are never marked "Latest"; that
label belongs to the Mac app). Check it against `SHA256SUMS.txt` from the same release:

```sh
sha256sum -c --ignore-missing SHA256SUMS.txt
```

| Distribution | Command |
|---|---|
| Ubuntu, Debian, Linux Mint, Pop!_OS | `sudo apt install ./keyloom_0.1.0-alpha.1_amd64.deb` (`arm64` on ARM) |
| Fedora | `sudo dnf install ./keyloom-0.1.0-alpha.1-1.x86_64.rpm` (`aarch64` on ARM) |
| openSUSE | `sudo zypper install --allow-unsigned-rpm ./keyloom-0.1.0-alpha.1-1.x86_64.rpm` |
| Arch, Manjaro, EndeavourOS | from the AUR: `keyloom` (for example `git clone https://aur.archlinux.org/keyloom.git && cd keyloom && makepkg -si`), or build with [`packaging/aur/PKGBUILD`](../packaging/aur/PKGBUILD) |
| Anything else with systemd | the tarball: `tar xzf keyloom-0.1.0-alpha.1-x86_64.tar.gz && cd keyloom-0.1.0-alpha.1-x86_64 && sudo ./install.sh` |

The packages are not GPG-signed; the checksum file above (and, for in-app updates, the signed update manifest) is how
you know the file is the one the project published.

### What the password prompt does

Installing asks for your password **once** (through `sudo`, or your software centre's dialog). Keyloom needs it to set up
the one small part that must run as a system service. The install:

1. Copies the programs: `keyloom` and `keyloom-app` to `/usr/bin`, the agent and the input daemon to
   `/usr/libexec/keyloom/`.
2. Creates a system user **`keyloom`** (member of the `input` group, no home directory, no login) and a group
   **`keyloom-agent`**. The agent binary is made `root:keyloom-agent` with the setgid bit (mode `2755`): that group is
   how the input daemon recognises the real Keyloom agent.
3. Loads the `uinput` kernel module (now and at every boot) and installs a udev rule that lets only the `keyloom`
   group (the daemon) use `/dev/uinput`, the virtual keyboard Keyloom types through.
4. Enables and starts **`keyloom-inputd`**, a system service that runs as the `keyloom` user, with no network and no
   access to home directories. It is the only process that reads the keyboard.
5. Installs, but does not enable, the per-user **`keyloom-agent`** service: each user turns it on from the Keyloom app
   (and can turn it off again without an administrator).

You are **not** added to the `input` group, and nothing else on your system gains access to the keyboard. Nothing has
to be configured afterwards: no groups to join, no extension, no logout for permissions.

## First run

Open **Keyloom** from your applications menu. The welcome screen checks the three things expansion needs (the input
daemon, the agent, and your keyboard layout) and turns the agent on for your user with one click; it then starts at
every login ("Start expansion at login" in Settings). Without the app:

```sh
systemctl --user enable --now keyloom-agent
```
 Create a snippet,
type its shortcut in any app, and it expands.

The agent keeps working after you close the Keyloom window, as on the Mac. Where your desktop has a tray (KDE, Xfce,
Cinnamon, Ubuntu's GNOME with its AppIndicator extension), Keyloom shows a tray icon with the same menu as the Mac's menu
bar icon. Without a tray, closing the window quits the app; expansion continues.

## Using Keyloom

Keyloom for Linux has the Mac app's features and uses the same snippet format, so the Mac guides apply: snippets,
folders and triggers ([usage](../../macos/docs/user-guide/usage.md#snippets)), the
[template language](../../macos/docs/user-guide/templates.md), [forms and workflows](../../macos/docs/user-guide/workflows.md),
and [importing from other tools](../../macos/docs/user-guide/migration.md). Differences:

- **Ctrl** where the Mac uses ⌘: Ctrl+N new snippet, Ctrl+F find, Ctrl+S save, Ctrl+, settings.
- **Pause** expansion from the tray menu or Settings → Expansion (use it before typing anything sensitive; see
  [Limitations](#limitations)). You can also set a **pause shortcut** in Settings (for example Ctrl+Alt+P): pressing it
  anywhere pauses or resumes expansion. Keyloom only listens to the keyboard, so the app in front receives the shortcut
  too; pick one your apps don't use.
- **Excluded apps** are named by their Wayland app id or X11 window class (`org.gnome.Terminal`, `firefox`, `code`).
  To find one: `xprop WM_CLASS` (X11, then click the window), `swaymsg -t get_tree` (sway), `hyprctl clients`
  (Hyprland), or, on KDE, System Settings → Window Rules → Detect Window Properties.
- **Terminals** are detected the same way: long or multi-line text is pasted with Ctrl+Shift+V instead of typed.
- **Files:** your library is `~/.local/share/keyloom/keyloom.db` (folder 0700, file 0600), backups in
  `~/.local/share/keyloom/Backups/`, app settings in `~/.config/keyloom/settings.json`.
- **Command line:** `keyloom` is on your PATH and has the Mac CLI's commands, options and exit codes
  ([command list](../../macos/docs/user-guide/usage.md#command-line); `exclude add` takes an app id instead of a bundle id).
  `keyloom help` prints everything; `keyloom status` and `keyloom doctor` check your setup.

## Keyboard layouts

Keyboards send key positions, not letters, so Keyloom has to know your layout to recognise shortcuts and to type. It
uses the first of:

1. Settings → Expansion → **Keyboard layout**, if you chose one (stored as `keyboardLayout` in `settings.json`).
2. GNOME's input sources (`org.gnome.desktop.input-sources`), using the one you used most recently.
3. KDE's keyboard settings (`~/.config/kxkbrc`).
4. X11's current layout (`setxkbmap -query`).
5. `XKB_DEFAULT_LAYOUT` / `XKB_DEFAULT_VARIANT`.
6. US English (`us`).

Changes are picked up while the agent runs. Modifiers and lock keys (Shift, AltGr, Caps Lock, Num Lock) are tracked
from the keys themselves.

When typing an expansion, Keyloom presses the keys your layout uses for each character. Characters your layout can't
produce (an emoji, `€` on a layout without it, Chinese text) are **pasted** instead: Keyloom saves your clipboard, puts
the text on it, presses Ctrl+V (Ctrl+Shift+V in terminals) and restores the clipboard half a second later. This needs
`wl-copy` (from `wl-clipboard`) on Wayland or `xclip`/`xsel` on X11. Without one, Keyloom falls back to Ctrl+Shift+U
Unicode entry, which works in GTK and IBus apps only; the status in Settings tells you when that happens.

Pasting restores only **text**: plain text on your clipboard comes back after a pasted expansion, an image or other
non-text content doesn't.

If your desktop switches layouts in a way Keyloom doesn't see (shortcuts come out wrong after switching), choose the
layout in Settings explicitly. In particular, a layout changed on X11 with `setxkbmap` while Keyloom runs is not
noticed until the agent restarts (`systemctl --user restart keyloom-agent`).

Shortcuts use what the keys type: AltGr characters (`@`, `€` on many European layouts) and dead-key accents (`é` typed as
´ then e) count as text, while Ctrl, Alt and Super combinations are commands and start the shortcut over.

## Limitations

- **No password-field protection.** macOS has "Secure Input", which hides keystrokes in password fields from every
  other program; Linux has nothing equivalent. Keyloom's agent sees what you type in password fields like everywhere
  else. It keeps at most the last 66 characters, only in memory, never logs or stores them, and only uses them to match
  your shortcuts. If you don't want even that, pause Keyloom first. Avoid shortcuts that could appear inside passwords.
- **GNOME on Wayland doesn't say which app is in front.** Keyloom then can't apply **per-app exclusions** and treats every
  window as a non-terminal (so long text in a terminal is typed, not pasted). Settings → Exclusions says so. X11
  sessions, KDE Plasma and wlroots compositors (sway, Hyprland, river, labwc, Wayfire) are not affected.
- **Input methods** (IBus/Fcitx for Chinese, Japanese, Korean, …) haven't been validated: Keyloom sees physical keys,
  not the text an input method composes. Pause Keyloom if shortcuts misfire while one is active.
- **Desktops that don't start systemd's graphical session** (plain sway, i3 and other window managers started without a
  desktop session) may not start the agent at login. Add `exec systemctl --user start keyloom-agent` to their startup
  configuration. Xfce, Cinnamon and MATE start it through an autostart entry the package installs.
- **Secrets without a keyring.** The sync keyring and sign-in tokens are kept in your desktop's keyring (GNOME Keyring,
  KWallet) through the Secret Service. On a bare window manager without one, Keyloom uses an owner-only file in
  `~/.local/share/keyloom/secrets/` instead and shows a warning in Settings → Sync.

## Privacy

Keyloom is local-first: no telemetry, no analytics, no server, no account (signing in to Google or Microsoft is optional,
for sync only). The Mac [privacy page](../../macos/docs/user-guide/privacy.md) applies, with these Linux differences:

- **Who sees your keystrokes.** `keyloom-inputd` reads all keyboards, as a system service with no network and no access
  to home directories. It forwards key events only to the Keyloom agent of the user whose session is currently active
  on the seat, only after checking that the connecting process carries the `keyloom-agent` group, and drops them (never
  queues them) while another user's session or lock screen is active. It never logs keys or characters, only counts and
  connection events. The agent keeps at most the last 66 characters in memory, as on the Mac.
- **Password fields** are not protected (see [Limitations](#limitations)).
- **The clipboard.** Unlike the Mac agent, the Linux agent writes the clipboard when it pastes an expansion it can't type,
  and restores your previous clipboard 500 ms later. A **clipboard manager** (history) may record the pasted
  expansion. Exclude Keyloom in your clipboard manager if it supports that, or avoid characters your layout can't type
  in sensitive snippets.
- **Where data lives:** `~/.local/share/keyloom/` (database, backups, `sync.json`, and the secrets file fallback),
  `~/.config/keyloom/settings.json`, and the runtime folder `$XDG_RUNTIME_DIR/keyloom/` (agent socket and status; no
  content). Secrets go to the Secret Service item with `service = com.keyloom.sync`.
- **Logs** go to the systemd journal and never contain typed text, snippet content, variable values, tokens or
  passwords.

## Sync

Sync works exactly as on the Mac and uses the same encrypted files, so a Linux computer and a Mac can share one library:
folder sync (any folder a sync tool shares: Syncthing, Nextcloud, Dropbox, a network share), Google Drive and OneDrive,
protected by a **sync password**. How to set it up and resolve conflicts: the Mac guide's
[Sync section](../../macos/docs/user-guide/usage.md#sync) (read "computer" for "Mac"); the format itself:
[docs/sync-format.md](../../docs/sync-format.md).

On Linux, sync runs only while the Keyloom app is open; the agent never syncs. Sign-in with Google or Microsoft is only
in builds made with the project's OAuth client IDs (the official releases); builds from source or CI without them offer
folder sync only.

## Updates

Keyloom checks for a new Linux release once a day while the app is open (Settings → About to turn it off) and never
installs without your click. Releases are verified with the same Ed25519-signed manifest as the Mac app, plus size and
SHA-256 of the package. **Install and Restart** installs the verified `.deb` or `.rpm` with your system's package manager
(it asks for your password through `pkexec`), then restarts the agent and the app. Tarball and AUR installs are shown the
file to install themselves.

## Troubleshooting

Quick checks:

```sh
keyloom status                                   # agent and library health
keyloom doctor                                   # deeper checks of the library
systemctl status keyloom-inputd                  # the system service (should be "active (running)")
systemctl --user status keyloom-agent            # your agent
journalctl -u keyloom-inputd -b                  # input daemon log since boot
journalctl --user -u keyloom-agent -b            # agent log since boot
```

**Nothing expands.**
1. Is expansion paused (tray menu, Settings)? Is the snippet enabled, and does its trigger match how you type it?
2. Is the agent running? `systemctl --user start keyloom-agent`. If it shows `failed` with "start request repeated too
   quickly", it stopped itself after repeated crashes (as on the Mac): `systemctl --user reset-failed keyloom-agent`,
   start it again, and please report the journal lines.
3. Is the input daemon running? `sudo systemctl restart keyloom-inputd`, then check its journal.
4. Is the agent set up correctly? `stat -c '%U:%G %a' /usr/libexec/keyloom/keyloom-agent` must print
   `root:keyloom-agent 2755`. If not, reinstall the package (or run `sudo /usr/libexec/keyloom/keyloom-setup configure`).
5. Another user's session in front (fast user switching) or a lock screen: keys are not forwarded until you're back.

**Shortcuts are recognised but nothing (or the wrong text) is typed.**
- `ls -l /dev/uinput` should show group `keyloom` and `crw-rw----`. If not: `sudo modprobe uinput && sudo udevadm trigger
  --subsystem-match=misc --sysname-match=uinput`.
- Wrong characters: choose your keyboard layout in Settings → Expansion.
- Emoji or other characters missing: install `wl-clipboard` (Wayland) or `xclip` (X11).

**Exclusions don't apply.** On GNOME Wayland they can't ([Limitations](#limitations)). Elsewhere, check that the excluded
id matches the app's Wayland app id or X11 window class exactly (see [Using Keyloom](#using-keyloom)).

**More detail in the logs.** `systemctl --user edit keyloom-agent`, add the two lines `[Service]` and
`Environment=RUST_LOG=debug`, then `systemctl --user restart keyloom-agent`. Debug logs still never contain typed text or
snippet content. Remove the override (`systemctl --user revert keyloom-agent`) when done.

Library, import, restore and sync problems behave as on the Mac: [troubleshooting](../../macos/docs/user-guide/troubleshooting.md).
When reporting a problem, include `keyloom status`, your distribution, desktop, X11 or Wayland, and the journal lines
above (check them first: they shouldn't contain anything private, but you decide what to share).

## Uninstall

| Installed with | Remove | Also remove the system user and group |
|---|---|---|
| `.deb` | `sudo apt remove keyloom` | `sudo apt purge keyloom` |
| `.rpm` | `sudo dnf remove keyloom` (`zypper remove keyloom`) | kept, as Fedora policy requires; `sudo userdel keyloom; sudo groupdel keyloom-agent` if you want |
| AUR | `sudo pacman -R keyloom` | `sudo userdel keyloom; sudo groupdel keyloom-agent` |
| tarball | `sudo /usr/libexec/keyloom/uninstall.sh` | done by the script |

Removal stops and disables both services and deletes the programs, units and rules. The `uinput` module stays loaded and
`/dev/uinput` goes back to its default (root only). **Your snippets are never removed.** To delete them too, run
`keyloom export` first if you want a copy, then:

```sh
rm -rf ~/.local/share/keyloom ~/.config/keyloom
secret-tool clear service com.keyloom.sync       # the sync keyring, if you used sync
```
