#!/bin/sh
# Builds release binaries and the .deb, .rpm and .tar.gz for this machine's architecture into linux/dist/.
#   scripts/package.sh                    (on Linux with cargo-deb, cargo-generate-rpm and dpkg-deb)
#   scripts/docker.sh scripts/package.sh  (from macOS or any Docker host; aarch64 on Apple silicon)
# Names match keyloom-update's manifest (crates/keyloom-update/README.md): keyloom_<version>_<debarch>.deb,
# keyloom-<version>-1.<arch>.rpm, keyloom-<version>-<arch>.tar.gz. No signing here: see docs/release-process.md.
set -eu
cd "$(dirname "$0")/.."
[ "$(uname)" = Linux ] || { echo "package.sh runs on Linux (use scripts/docker.sh scripts/package.sh)" >&2; exit 1; }

VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
ARCH=$(uname -m)
case "$ARCH" in
  x86_64) DEBARCH=amd64 ;;
  aarch64) DEBARCH=arm64 ;;
  *) echo "unsupported architecture: $ARCH" >&2; exit 1 ;;
esac
TARGET=${CARGO_TARGET_DIR:-target}
DIST=dist
DEB="$DIST/keyloom_${VERSION}_${DEBARCH}.deb"
RPM="$DIST/keyloom-${VERSION}-1.${ARCH}.rpm"
TGZ="$DIST/keyloom-${VERSION}-${ARCH}.tar.gz"

# Sign-in sync is compiled in only when the maintainer's OAuth client IDs are in the environment (DESIGN.md,
# "Sync and accounts"); say which kind of build this is, without printing them.
if [ -n "${KEYLOOM_GOOGLE_CLIENT_ID:-}" ]; then echo "OAuth client IDs: set"; else echo "OAuth client IDs: not set (sign-in sync hidden)"; fi

cargo build --release --locked --workspace --bins
for bin in keyloom keyloom-app keyloom-agent keyloom-inputd; do
  [ -x "$TARGET/release/$bin" ] || { echo "missing $TARGET/release/$bin" >&2; exit 1; }
done

mkdir -p "$DIST"
rm -f "$DEB" "$RPM" "$TGZ"
cargo deb -p keyloom-cli --no-build --no-strip -o "$DEB"
# RPM versions can't contain '-'; '~' sorts a prerelease before its release (0.1.0~alpha.1 < 0.1.0), as in the .deb.
RPMVER=$(echo "$VERSION" | tr - '~')
cargo generate-rpm -p crates/keyloom-cli --target-dir "$TARGET" -s "version = \"$RPMVER\"" -o "$RPM"

# The tarball is the .deb's file tree (one source of truth for the layout) plus the installer scripts.
STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
NAME="keyloom-${VERSION}-${ARCH}"
mkdir -p "$STAGE/$NAME/root"
dpkg-deb -x "$DEB" "$STAGE/$NAME/root"
install -m 755 packaging/tarball/install.sh packaging/tarball/uninstall.sh "$STAGE/$NAME/"
install -m 755 packaging/tarball/uninstall.sh "$STAGE/$NAME/root/usr/libexec/keyloom/uninstall.sh"
install -m 644 packaging/tarball/README.txt "$STAGE/$NAME/README.txt"
echo "$ARCH" > "$STAGE/$NAME/ARCH"
tar -C "$STAGE" --owner=0 --group=0 --numeric-owner -czf "$TGZ" "$NAME"

ls -l "$DEB" "$RPM" "$TGZ"
