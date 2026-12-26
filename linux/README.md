# Keyloom for Linux

**Status: alpha (0.1.0-alpha.1), in development.** A port of the macOS app ([`../macos`](../macos)) in Rust, with GTK 4
and libadwaita: same features, same snippet library format, same templates and the same encrypted
[sync format](../docs/sync-format.md), so a Linux computer and a Mac can share one library. Most of it is covered by
automated tests only; see [what has been validated](docs/development.md#validation-status).

Type `;sig` and it becomes your signature, in any app, on X11 and Wayland, in any desktop. A small system service
(`keyloom-inputd`) is the only process that reads the keyboard and types expansions through a virtual keyboard; a
per-user agent does the matching. Typed text is never stored or logged, and at most the last 66 characters are kept in
memory. How and why: [DESIGN.md](DESIGN.md).

## Install

From the newest `linux-v…` release on the [releases page](https://github.com/the-wilful-youth/Keyloom/releases)
(Linux releases are never marked "Latest"):

```sh
sudo apt install ./keyloom_<version>_amd64.deb        # Ubuntu 24.04+, Debian 13, Mint 22
sudo dnf install ./keyloom-<version>-1.x86_64.rpm     # Fedora 40+
sudo ./install.sh                                     # any other systemd distro, from the tar.gz
```

Arch: the `keyloom` AUR package ([PKGBUILD](packaging/aur/PKGBUILD)). Installing asks for your password once; then
open Keyloom and its welcome screen turns expansion on for your user. Details, limitations (no
password-field protection on Linux; no per-app exclusions on GNOME Wayland), privacy, troubleshooting and uninstalling:
[docs/user-guide.md](docs/user-guide.md).

## Build

```sh
cd linux
cargo build --release --workspace     # needs GTK 4.14+, libadwaita 1.5+, libxkbcommon dev packages
scripts/check.sh                      # fmt, clippy, tests, packaging lint
scripts/package.sh                    # .deb, .rpm and .tar.gz into dist/
scripts/docker.sh scripts/check.sh    # from macOS or any Docker host (Ubuntu 24.04 container)
```

[docs/development.md](docs/development.md) (building, testing, CI, validation status) ·
[docs/release-process.md](docs/release-process.md).

## Releases

Tagged `linux-vX.Y.Z`, never plain `vX.Y.Z`: the macOS updater reads every `v` tag in this repository
([AGENTS.md](../AGENTS.md#repository-layout)). Don't mark a Linux release as GitHub's "latest release", because the
README's Download button points there.

## License

Apache-2.0 ([LICENSE](../LICENSE), [NOTICE](../NOTICE)).
