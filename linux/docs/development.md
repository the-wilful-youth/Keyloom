# Keyloom for Linux: development

The design is in [../DESIGN.md](../DESIGN.md) (binding for contributors and agents); the repository rules are in
[../../AGENTS.md](../../AGENTS.md) (no git integration operations by agents, incremental testing, deferred tests recorded
below). Releases: [release-process.md](release-process.md).

## Layout

A Cargo workspace (`linux/Cargo.toml`) with one crate per macOS module (`crates/keyloom-core` ↔
`macos/Sources/KeyloomCore`, …), four binaries (`keyloom`, `keyloom-app`, `keyloom-agent`, `keyloom-inputd`),
`packaging/` (systemd units, sysusers, udev, desktop integration, icons, maintainer scripts, AUR and tarball) and
`scripts/`.

## Building

Toolchain: stable Rust (≥ 1.85, edition 2024). On Linux, the system libraries of `Dockerfile.build`:

```sh
# Ubuntu 24.04 / Debian 13
sudo apt install build-essential pkg-config libgtk-4-dev libadwaita-1-dev libxkbcommon-dev libdbus-1-dev libssl-dev
# Fedora
sudo dnf install gcc pkgconf-pkg-config gtk4-devel libadwaita-devel libxkbcommon-devel dbus-devel openssl-devel
# Arch
sudo pacman -S --needed base-devel gtk4 libadwaita libxkbcommon
```

```sh
cd linux
cargo build --workspace                  # debug
cargo build --release --workspace        # what the packages contain
```

On macOS (or any Docker host), only the toolkit- and kernel-independent crates build natively; everything else runs in
the build container (Ubuntu 24.04, the oldest supported base, so binaries built there run on newer distros):

```sh
scripts/docker.sh cargo build --workspace
scripts/docker.sh scripts/check.sh
```

The container mounts the repository at `/src` (`macos/` and the root `docs/` read-only) and keeps its build output and
cargo registry in Docker volumes, so it never mixes with a native `linux/target`. On Apple silicon it builds `aarch64`.

Sign-in sync is compiled in only when `KEYLOOM_GOOGLE_CLIENT_ID`, `KEYLOOM_GOOGLE_CLIENT_SECRET` and
`KEYLOOM_MICROSOFT_CLIENT_ID` are set at build time; use the Mac build's IDs (DESIGN.md, "Sync and accounts"). Never
commit them or print them in logs.

### Running a development build

The installed input daemon only serves the installed, setgid agent. To try a development agent, run a debug
`keyloom-inputd` on its own socket and give it the development agent's group, for example in a throwaway VM:

```sh
sudo groupadd -f keyloom-dev
sudo chgrp keyloom-dev target/debug/keyloom-agent && sudo chmod 2755 target/debug/keyloom-agent
sudo KEYLOOM_DEV_AGENT_GID=$(getent group keyloom-dev | cut -d: -f3) target/debug/keyloom-inputd --socket /run/keyloom-dev.sock
```

`KEYLOOM_DEV_AGENT_GID` is honoured by debug builds only. Use `KEYLOOM_HOME=/tmp/kl` for the agent, app and CLI so they
never touch your real library.

The agent exits with 77 (EX_NOPERM) when inputd's socket stays missing, or inputd keeps refusing it while the user's
own session is the active, unlocked seat0 session, for 30 s; the unit's `RestartPreventExitStatus=77 78` keeps
systemd from restarting it into the same failure (78 is the test-isolation refusal). Anything else (inputd
restarting, `ECONNREFUSED`, timeouts, a protocol mismatch during an upgrade, another user's turn on the seat, a lock
screen) is retried with the reconnect backoff (100 ms doubling to 5 s).

## Testing

```sh
scripts/check.sh                          # fmt, clippy -D warnings, tests, CLI end to end, packaging lint, release-tool self-test
scripts/docker.sh scripts/check.sh        # the same for every crate (from macOS)
scripts/test-cli.sh                       # CLI end to end against a throwaway database (port of the Mac script; the
                                          # v1 read-only section needs the sqlite3 shell, in Dockerfile.build and CI)
scripts/test-release-tools.sh             # make-manifest.sh + sign-manifest.sh with a throwaway key
scripts/docker.sh scripts/package.sh      # .deb, .rpm, .tar.gz into dist/
scripts/docker.sh scripts/check-packages.sh   # every file at its DESIGN.md path, with the right mode
scripts/third-party-notices.sh            # regenerate THIRD-PARTY-NOTICES.md after any Cargo.lock change
```

- Tests never touch real input devices, `/dev/uinput`, the real Secret Service, real accounts or the network. They use
  temporary directories (`KEYLOOM_HOME`), injected device/bus/HTTP fakes and in-memory key stores.
- The Swift tests are ported next to the code they test; Linux-only code (evdev, uinput, xkb, focus providers,
  clipboard, logind, the inputd auth check) has its own unit tests with injected fakes.
- `scripts/check-packages.sh --lint` runs `shellcheck`, `desktop-file-validate`, `appstreamcli validate` and
  `systemd-analyze verify` where installed (CI installs them), and checks that the rpm `%pre` creates the same users as
  `sysusers.d/keyloom.conf`, that nothing enables the agent globally, and that `THIRD-PARTY-NOTICES.md` matches
  `Cargo.lock` (`scripts/third-party-notices.sh --check`: `cargo metadata` plus the licence files of the crates in the
  local registry, no extra tool).
- Follow the incremental testing policy of AGENTS.md: test what changed and what it directly affects, reuse earlier
  results for the rest, and record what needs a real machine below instead of skipping it silently.

## Continuous integration

`.github/workflows/linux.yml` runs on pull requests and pushes to `main` that touch `linux/**`, `docs/sync-format.md`,
`LICENSE`, `NOTICE` or the workflow, on `ubuntu-24.04` (x86_64) and `ubuntu-24.04-arm` (aarch64): the same apt packages
as `Dockerfile.build` (including `sqlite3`), `cargo fmt --check`, clippy `-D warnings`, tests, `scripts/test-cli.sh`,
the packaging lint and release-tool self-test,
`scripts/package.sh`, `scripts/check-packages.sh`, and uploads `linux/dist/` as the workflow artifact
`keyloom-linux-<arch>` (kept 14 days). No secrets, no OAuth client IDs, no signing, no publishing. Checkout is a plain
`git fetch` because the repository uses SHA-256 object IDs, which `actions/checkout` can't fetch (same step as
`build.yml`).

## Validation status

Never describe something as validated unless it was. "Unit-tested" means automated tests with fakes; "built" means it
compiled and packaged; nothing below has run on a real desktop yet.

### Verified (automated, in CI or the build container)

- Wave 1 crates (core, templates, storage, sync without the engine, migration, update, input, inputd, ipc frame codec):
  424 unit tests, Linux-only parts in the Ubuntu 24.04 container.
- Release tools: `scripts/test-release-tools.sh` (manifest fields, sizes and SHA-256 of six fake artifacts, an openssl
  Ed25519 signature checked with a throwaway key, wrong key / loose key permissions / tampered manifest rejected). A
  manifest signed by `sign-manifest.sh` was also accepted by `keyloom_update::UpdateVerifier::verify_manifest` (one-off
  check, 2026-12-26).
- Packaging files: rpm `%pre` users equal `sysusers.d/keyloom.conf`; the agent unit has no `NoNewPrivileges`.
- `scripts/test-cli.sh`: all checks pass natively on macOS (sqlite3 present, so the v1 read-only section ran) and in
  the build container; the script is written to be shellcheck-clean (SC2015/SC2164/SC2010 removed), checked by CI's
  `check-packages.sh --lint`.
- Agent pause shortcut (`pauseShortcut` chord, toggle, repeats ignored, other modifier sets ignored, settings reload),
  full case folding in search (`ß` = `ss`, NFKD), and the app's registration-change barrier before restore and Delete
  All: unit-tested with fakes.

- Review fixes (2026-12-26 pass), each with a regression test: inputd skips keyboards udev assigned to another seat
  (`keys::on_other_seat`, parser only), rejects `Type` requests whose pauses add up to more than 1 s, and the OAuth
  loopback receiver ends a sign-in on an `error` redirect only when its `state` matches (real 127.0.0.1 listener in
  the test); the udev rule gives `/dev/uinput` to group `keyloom` instead of `input`, and `keyloom-setup deconfigure`
  sets it back to `root:root 0600`; a CRLF in snippet content is typed as one Enter (and pasted as LF); Text Blaze v7
  JSON import (port of the macOS adapter and its fixture test; auto-detected; `test-cli.sh` imports one); templates:
  `{title}` keeps contractions, ordinals and `_` inside a word and titlecases digraphs, pt_PT weeks (minDays 4),
  medium date and weekday names, en_IN/NZ/SG/AU/ZA/IE times, es_MX/US/419 times and number symbols, de/fr/it_CH,
  de_AT and en_ZA separators and currency placement, en_IN/en_AU/Commonwealth currency symbols, `-0` kept as on
  macOS, and zone `UTC` printed as `GMT` (Foundation's alias; `Etc/UTC` stays `UTC`). Expected values for the
  template cases come from Foundation on macOS (NumberFormatter, DateFormatter, `capitalized(with:)`), not from
  memory.
  Checks that ran for this pass: `scripts/docker.sh scripts/check.sh` (fmt, clippy `-D warnings`, 935 tests, 0
  failed, `test-cli.sh`, packaging lint, release tools; run with `CARGO_BUILD_JOBS=2` after the first attempt's linker
  was OOM-killed in the Docker VM), `check-packages.sh --lint` (shellcheck, desktop-file-validate, appstreamcli and
  systemd-analyze not installed in the image, so skipped), `package.sh` (aarch64 .deb/.rpm/.tar.gz, no warnings; the
  .deb carries the `GROUP="keyloom"` rule), and `scripts/test-cli.sh` natively on macOS. Not run: shellcheck on the
  changed `keyloom-setup` and `test-cli.sh` (CI's lint job has it), anything on a real distribution.

- Package install and removal in throwaway containers (2026-12-27, aarch64 packages built from this commit, systemd
  not PID 1, so `keyloom-setup` took its not-booted branch): `.deb` on Ubuntu 24.04 (`apt install`, `apt purge`),
  `.rpm` on Fedora 45 (`dnf install`, `dnf remove`), `.tar.gz` on Ubuntu 24.04 (`install.sh`, `uninstall.sh`). Each:
  users `keyloom` (groups `input keyloom`) and group `keyloom-agent` created, agent `root:keyloom-agent 2755`,
  `keyloom-inputd` enabled, agent not enabled globally, `keyloom help` runs, `keyloom-setup configure` re-run keeps the
  agent's mode, removal deletes every file, `/usr/libexec/keyloom`, `/usr/share/doc/keyloom` and the inputd enable link
  (the deb purge and the tarball also delete the `keyloom` user; the rpm keeps it by design). This found one defect,
  fixed and re-checked: the rpm left `/usr/libexec/keyloom` and `/usr/share/doc/keyloom` behind (cargo-generate-rpm
  records no directories; `%postun` now removes them if empty). `check-packages.sh` now reads rpm owners with `--qf`
  (`-qlv` truncated `keyloom-agent`) and expects `0/0` in the deb listing, as CI's dpkg prints. Not covered by this:
  anything that needs a booted systemd (starting inputd, udev, `/dev/uinput`), the x86_64 packages, the AUR package.

### Built or written, not yet run on a real system

- **Packages** (`.deb`, `.rpm`, `.tar.gz`): file list and modes are checked by `scripts/check-packages.sh`; installing,
  upgrading and removing them, and every maintainer script (`keyloom-setup configure|deconfigure`, deb
  `postinst/prerm/postrm`, rpm `%pre/%post/%preun/%postun`, `install.sh`/`uninstall.sh`, the AUR `.install`), have not
  run on a real distribution. The PKGBUILD has not been built with `makepkg` or checked with `namcap`.
- **systemd units:** the hardening of `keyloom-inputd.service` (in particular `DeviceAllow`, `SystemCallFilter`,
  `MemoryDenyWriteExecute`, `PrivateNetwork` with logind over the system bus) and the agent's restart limits
  (`RestartSec=10`, 5 starts in 120 s, `RestartPreventExitStatus=77 78`) are untested at runtime, as are
  `ProtectProc=invisible` and `ProcSubset=pid` together with logind over D-Bus, and the agent's exit 77 after 30 s
  without inputd (unit-tested with sockets in a temp dir and an injected session check; the logind query itself is not).
- **Per-user agent enabling:** the package no longer enables the agent for everyone; the app's onboarding does it per
  user. Fresh install (agent stays off until the app turns it on), upgrade (running agents are try-restarted), and a
  second user (unaffected) need one real run.
- **xkb modifier mask and compose status** (`keyloom_input::keymap::Translator`): unit-tested in the container with
  xkeyboard-config (us, de, us+`caps:ctrl_modifier`, dead keys); not yet tried with real keyboards and desktop layouts.
- **The XDG autostart entry** for desktops without `graphical-session.target` (Xfce, Cinnamon, MATE).
- **Desktop integration:** desktop file, D-Bus activation, AppStream metainfo in a software centre, icons at every size,
  the symbolic icon in a tray.
- **In-app update install** through `pkexec` + apt/dnf/zypper.

### Needs a real Linux machine (checklist)

Everything below is implemented and unit-tested with fakes but has never run against the real thing. Batch it into
**one manual session per distribution** (VMs are fine except where real hardware is noted). Use a test user and a
disposable library (`keyloom import` of a small fixture), never a real one, and throwaway Google/Microsoft test
accounts. Install from the CI artifact of the same commit (x86_64 for the VMs, so the x86_64 build is exercised too) and
record the distribution version, desktop, session type, kernel and architecture. Tick an item only after it ran.

**Session 1: Ubuntu 24.04, GNOME, Wayland, x86_64 (real hardware: real keyboards)**
- [ ] x86_64 build: the CI x86_64 job is green and its artifacts are what gets installed (development builds so far
      were aarch64, in the container on Apple silicon).
- [ ] Package install with `sudo apt install ./keyloom_*.deb`: exactly one password prompt; `systemctl status
      keyloom-inputd` active; `id keyloom` (groups `keyloom`, `input`); `getent group keyloom-agent`;
      `stat -c '%U:%G %a' /usr/libexec/keyloom/keyloom-agent` = `root:keyloom-agent 2755`; `/dev/uinput` group `keyloom`
      0660 (not `input`); `systemctl --global is-enabled keyloom-agent` = disabled.
- [ ] systemd hardening at runtime: `systemd-analyze security keyloom-inputd` (record the score); inputd still reads
      `/dev/input/event*`, writes `/dev/uinput` and queries logind with `DeviceAllow`, `SystemCallFilter`,
      `MemoryDenyWriteExecute`, `PrivateNetwork`, `ProtectProc=invisible` and `ProcSubset=pid` in force;
      `journalctl -u keyloom-inputd` has no key codes or characters.
- [ ] Input devices: a USB keyboard, the laptop keyboard and a Bluetooth keyboard are each picked up; hot-plugging one
      while expanding works; the `Keyloom virtual keyboard` is never read back (no expansion loops).
- [ ] uinput typing: immediate, delimiter and multi-line snippets in GNOME Text Editor, Firefox and GNOME Terminal;
      keys held while a shortcut completes (Shift) are released first; nothing is dropped in a long (2,000 character)
      snippet.
- [ ] Per-user enabling: the welcome screen's one click enables the agent (`systemctl --user is-enabled
      keyloom-agent` = enabled, survives logout/login); a second user's agent stays off until they turn it on.
- [ ] Layouts: us → de via GNOME input sources (shortcuts and typed text follow, `gsettings monitor` picks it up); the
      Settings layout wins; `de(nodeadkeys)`; AltGr characters (`@`, `€` on de) inside a shortcut match; a dead-key
      accent (`´` then `e`) inside a shortcut matches; Ctrl/Alt chords reset the buffer.
- [ ] Pause shortcut: set Ctrl+Alt+P in Settings; pressing it pauses (tray and Settings update), again resumes; holding it
      toggles once; after changing it in Settings the old chord stops working without restarting the agent.
- [ ] Focus backend GNOME Wayland: Settings → Exclusions states exclusions are unavailable; long text in GNOME Terminal is
      typed, not pasted; a form inserts into the original window after the 300 ms settle.
- [ ] Clipboard tools: with `wl-clipboard` an emoji snippet is pasted and the previous text clipboard restored; with
      an image on the clipboard the image is not restored (documented); without any tool, Ctrl+Shift+U entry is used and
      the status says so.
- [ ] Multi-seat (if a second seat can be set up with `loginctl attach seat1 <keyboard sysfs path>`): `journalctl -u
      keyloom-inputd` doesn't list the seat1 keyboard, and typing on it never expands in the seat0 session.
- [ ] `/dev/uinput` after removal: `root:root 0600` (keyloom-setup deconfigure); after reinstall `root:keyloom 0660`.
- [ ] logind: fast user switching to a second user stops forwarding (the second user's agent receives nothing while
      the first user's session is active, and vice versa); the lock screen stops forwarding; unlocking resumes.
- [ ] Security: a copy of the agent run from `/tmp` is refused by inputd (journal shows a refused connection).
- [ ] Agent exit codes: with inputd stopped for 30 s the agent exits 77 and is not restarted; an invalid
      test-isolation marker exits 78 and is not restarted; `pkill -SEGV keyloom-agent` five times in two minutes →
      restarts after 10 s, then stays failed and the app says so; `reset-failed` + start recovers.
- [ ] Secret Service (GNOME Keyring): set up folder sync; the sync keyring item appears in Seahorse; no secrets file in
      `~/.local/share/keyloom/secrets/`.
- [ ] Google Drive live (build with the client IDs): sign in through the browser (loopback + PKCE), sync two snippets
      with a Mac signed in to the same test account (same client IDs, same appDataFolder), sign out removes the token.
- [ ] OneDrive live: the same with a Microsoft test account and the app folder.
- [ ] Tray host: Ubuntu's AppIndicator extension shows the icon and the menu mirrors the Mac menu; without the extension
      the app quits when its window closes and the agent keeps expanding.
- [ ] D-Bus activation: with the app closed, a form snippet starts it through `ActivateAction("show-forms")` within 5 s;
      `gapplication launch io.github.the_wilful_youth.Keyloom` works; a second launch raises the first instance.
- [ ] Desktop integration: the menu entry and icon, GNOME Software shows the metainfo, the symbolic icon in the tray.
- [ ] Package upgrade (same version rebuilt with a bumped version): inputd restarts, running agents restart, the agent
      is still `2755`; in-app update through `pkexec apt` (Install and Restart).
- [ ] Package remove, then purge: services and units gone, `~/.local/share/keyloom` untouched; purge removes the user
      and groups.

**Session 2: Fedora (current), KDE Plasma, Wayland**
- [ ] Install (`sudo dnf install ./keyloom-*.rpm`, unsigned local rpm), the same post-install checks as session 1;
      SELinux enforcing with no AVC denials for `keyloom-inputd` (`ausearch -m avc -ts boot`); `rpm -V keyloom` clean.
- [ ] Focus backend KDE (KWin scripting): an exclusion for `org.kde.konsole` applies; Konsole gets Ctrl+Shift+V paste.
- [ ] Layouts: switching in System Settings → Keyboard (`kxkbrc` inotify) is picked up without a restart.
- [ ] Clipboard: `wl-copy`/`wl-paste` paste path and restore.
- [ ] Secret Service (KWallet): sync keyring stored and read back after a reboot.
- [ ] Tray host: Plasma's system tray (StatusNotifierItem).
- [ ] D-Bus activation for forms, as in session 1.
- [ ] Upgrade (`dnf upgrade` of a bumped rpm) and in-app update through `pkexec dnf`; remove (`dnf remove`).

**Session 3: openSUSE Tumbleweed, Xfce, X11**
- [ ] Install (`sudo zypper install ./keyloom-*.rpm`), the same post-install checks; sysusers and the udev rule apply
      on openSUSE's layout.
- [ ] The agent starts at login through the XDG autostart entry (Xfce has no `graphical-session.target`).
- [ ] Focus backend X11: `WM_CLASS` exclusions apply; xfce4-terminal is detected as a terminal.
- [ ] Layouts: `setxkbmap -query` detection at start; a runtime `setxkbmap de` is not noticed until
      `systemctl --user restart keyloom-agent` (documented limitation; confirm, don't fix).
- [ ] Clipboard: `xclip` paste path and restore, then with only `xsel` installed.
- [ ] Tray host: the Xfce status notifier plugin.
- [ ] Upgrade (`zypper install` of a bumped rpm) and in-app update through `pkexec zypper`; remove (`zypper remove`).

**Session 4: Arch, sway (Wayland), then a second clean Arch VM**
- [ ] Build and install from `packaging/aur/PKGBUILD` (`makepkg -si`, `namcap` clean); post-install checks.
- [ ] With sway's systemd integration the agent starts at login; without it, the documented
      `exec systemctl --user start keyloom-agent` line works.
- [ ] Focus backend wlroots (`zwlr_foreign_toplevel_manager_v1`): exclusions by app id; foot/alacritty detected as
      terminals and pasted into with Ctrl+Shift+V.
- [ ] No Secret Service: the secrets-file fallback (0600 under `~/.local/share/keyloom/secrets/`) and its warning in
      Settings → Sync.
- [ ] Tray host: waybar's tray module (StatusNotifierItem); without one the app quits on close and the agent keeps
      running.
- [ ] Upgrade (`makepkg -si` of a bumped `pkgver`) and remove (`pacman -R keyloom`).
- [ ] Second VM: tarball install with `install.sh` (one password prompt, same post-install checks) and removal with
      `uninstall.sh`.

### Known limitations (documented, not bugs)

- Multi-seat: only seat0's active session gets expansions; keyboards on other seats are not read. A keyboard hot-plugged
  before udev has written its database record is treated as seat0 (narrow race, multi-seat only).
- Template locale data covers the languages in `keyloom-templates/src/locale.rs`. Known differences from macOS that
  remain: negative currency amounts in de_CH (`EUR-1'234.50` on macOS) and it_CH (`€-1234.50`); other Latin American
  Spanish regions (es_AR, es_CO, es_CL: macOS groups 4-digit numbers and puts the currency first) and fr_CA (NBSP
  grouping); long time-zone names (`zzzz`) outside English. `<WEEKDAY` on that same weekday goes back a full week on
  Linux, as documented; macOS 1.2.1 lands one day later (a Mac-side bug; macos/ is not changed by the Linux port).

- No secure-input equivalent; GNOME Wayland has no focused-app information (user-guide.md, "Limitations").
- The paste path restores text only; a runtime `setxkbmap` change on X11 isn't detected until the agent restarts; the
  pause shortcut also reaches the focused app (inputd is listen-only). DESIGN.md, "Where the Linux agent deliberately
  differs from macOS", lists every such deviation.
- Packages are not GPG-signed (integrity comes from `SHA256SUMS.txt` and the signed update manifest).
- The repository's `NOTICE` describes the Mac app (no third-party dependencies). The Linux packages ship
  `THIRD-PARTY-NOTICES.md` (every crate linked into the four binaries, with its licence files) next to it; `NOTICE`
  itself still needs the maintainer's update for Linux.
