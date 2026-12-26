# Keyloom for Linux: release process

The maintainer does every step that tags, signs or publishes (AGENTS.md); agents and CI only build and test. The trust
model, key ceremony, rotation and loss procedures are the Mac's
([macos/docs/development/updates.md](../../macos/docs/development/updates.md),
[release-process.md](../../macos/docs/development/release-process.md)): one Ed25519 update key for both platforms, whose
public half is `crates/keyloom-update/update-public-key.txt` (kept identical to the Mac's by a test).

## Rules

- Tags are **`linux-vX.Y.Z`** (for example `linux-v0.1.0-alpha.1`), never `vX.Y.Z`: the Mac updater reads every `v`
  tag. The Linux updater reads only `linux-v` tags.
- A Linux release is **never marked "Latest"** on GitHub (the README's Download button points to the latest release,
  which must stay the Mac app). Publish with "Set as the latest release" unchecked (`gh release create … --latest=false`).
- Prerelease versions (`-alpha.N`, `-beta.N`, `-rc.N`) are published as GitHub **pre-releases**; stable builds never see
  them.
- The update key never touches CI, a git work tree or a shared machine. CI artifacts are unsigned.

## Checklist

1. **Version.** Set `version` in `linux/Cargo.toml` (`[workspace.package]`), add a `<release>` to
   `packaging/desktop/io.github.the_wilful_youth.Keyloom.metainfo.xml` (AppStream writes prereleases with `~`:
   `0.1.0~alpha.1`), set `_tag` in `packaging/aur/PKGBUILD` and reset `pkgrel=1`. Write the release notes
   (`linux/docs/releases/<version>.md`).
2. **Green CI** on `main` for that commit (`linux.yml`, both architectures), and the real-distro checks that the change
   calls for ([development.md, "Validation status"](development.md#validation-status)).
3. **Build with the OAuth client IDs.** Official packages include sign-in sync, so they are built by the maintainer with
   `KEYLOOM_GOOGLE_CLIENT_ID`, `KEYLOOM_GOOGLE_CLIENT_SECRET` and `KEYLOOM_MICROSOFT_CLIENT_ID` (the Mac build's IDs) in
   the environment, on an x86_64 and an aarch64 Linux machine or in `scripts/docker.sh` on each architecture:

   ```sh
   export KEYLOOM_GOOGLE_CLIENT_ID=… KEYLOOM_GOOGLE_CLIENT_SECRET=… KEYLOOM_MICROSOFT_CLIENT_ID=…
   scripts/package.sh && scripts/check-packages.sh
   ```

   (`scripts/docker.sh` passes no environment through; use `docker run -e …` with the same mounts, or build natively.)
   Collect all six files into one `linux/dist/`.
4. **Manifest.**

   ```sh
   scripts/make-manifest.sh --build N --notes docs/releases/<version>.md   # writes dist/manifest.json, dist/SHA256SUMS.txt
   ```

   `N` is a monotonic build number (Linux has its own sequence). `expiresAt` defaults to 90 days after `publishedAt`;
   re-sign a fresh manifest (new `publishedAt`) before it lapses, as on the Mac.
5. **Sign, offline.** Mount the encrypted key image, then either (macOS, CryptoKit):

   ```sh
   swift ../macos/Scripts/release-sign-manifest.swift --key <mounted image>/update-key/keyloom-update-private-key.b64 --manifest dist/manifest.json
   ```

   or (Linux or macOS with OpenSSL 3):

   ```sh
   scripts/sign-manifest.sh --key <mounted image>/update-key/keyloom-update-private-key.b64
   ```

   Both write `dist/manifest.json.sig` (base64 of the raw 64-byte signature over the exact bytes) and refuse a key that
   is group/world-readable or inside a git work tree. `sign-manifest.sh` also verifies the signature against
   `update-public-key.txt`. Don't touch `manifest.json` after signing. Unmount the image.
6. **Tag and publish** (maintainer): tag the commit `linux-v<version>`, create the GitHub release as a pre-release when
   the version has a suffix, **not latest**, and upload `manifest.json`, `manifest.json.sig`, `SHA256SUMS.txt` and the
   six packages. Each release carries exactly one `manifest.json` and one `manifest.json.sig`.
7. **Check** from a test machine running the previous version: Settings → About → Check for Updates offers the release,
   Install and Restart works ([development.md](development.md#real-distro-test-plan), "in-app update").
8. **AUR:** in the AUR repository, update `PKGBUILD` from `packaging/aur/PKGBUILD`, run `updpkgsums` (replaces the
   `SKIP` checksum with the tag archive's SHA-256), `makepkg --printsrcinfo > .SRCINFO`, `namcap PKGBUILD`, test with
   `makepkg -si` in a clean chroot, then push.

## Artifacts

| File | Made by |
|---|---|
| `keyloom_<version>_amd64.deb`, `keyloom_<version>_arm64.deb` | `scripts/package.sh` (cargo-deb) |
| `keyloom-<version>-1.x86_64.rpm`, `keyloom-<version>-1.aarch64.rpm` | `scripts/package.sh` (cargo-generate-rpm) |
| `keyloom-<version>-x86_64.tar.gz`, `keyloom-<version>-aarch64.tar.gz` | `scripts/package.sh` (the .deb's file tree + `install.sh`/`uninstall.sh`) |
| `manifest.json`, `SHA256SUMS.txt` | `scripts/make-manifest.sh` |
| `manifest.json.sig` | maintainer, offline |

The manifest format (Mac fields plus `artifacts`, one per format and architecture) is described in
[crates/keyloom-update/README.md](../crates/keyloom-update/README.md).
