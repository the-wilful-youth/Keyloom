#!/bin/sh
# Builds and signs a release Keyloom.app with the "Keyloom Release" identity (docs/development/release-process.md).
# Then run Scripts/package-dist.sh, which accepts only this certificate.
#
#   Scripts/release-sign.sh [Scripts/package-app.sh options]
#   KEYLOOM_RELEASE_KEYCHAIN  default ~/Library/Keychains/keyloom-release.keychain-db (Scripts/release-signing-setup.sh)
#   KEYLOOM_RELEASE_SHA1      default: contents of Packaging/release-signing-sha1.txt
#
# The keychain is unlocked only for the signing step: the build is warmed up first without the key (ad-hoc,
# overwritten), then `security unlock-keychain` asks for the password itself (never in argv or logs), the
# near no-op rebuild is signed, and the keychain is locked again on every exit path (success, error, Ctrl-C,
# TERM, HUP; TERM/HUP to this shell alone take effect when the running step returns).
# SIGKILL or a crash skips the trap; the keychain's own 5-minute/sleep auto-lock covers that.
set -eu
cd "$(dirname "$0")/.."
KC=${KEYLOOM_RELEASE_KEYCHAIN:-$HOME/Library/Keychains/keyloom-release.keychain-db}
SHA1=${KEYLOOM_RELEASE_SHA1:-$(cat Packaging/release-signing-sha1.txt 2>/dev/null || true)}
SHA1=$(printf %s "$SHA1" | tr -d ' \n' | tr a-f A-F)
die() { echo "error: $*" >&2; exit 1; }
case "$SHA1" in *[!0-9A-F]*|"") die "no release certificate SHA-1 (Packaging/release-signing-sha1.txt or KEYLOOM_RELEASE_SHA1)" ;; esac
[ ${#SHA1} -eq 40 ] || die "release SHA-1 must be 40 hex digits"
case "$KC" in /*) ;; *) die "KEYLOOM_RELEASE_KEYCHAIN must be an absolute path" ;; esac
case "$KC" in *" "*) die "keychain path must not contain spaces (bundle-app.sh word-splits it)" ;; esac
[ -f "$KC" ] || die "$KC not found (Scripts/release-signing-setup.sh)"

echo "== warm-up build (ad-hoc, no key involved)" >&2
SIGN_ID=- Scripts/package-app.sh "$@" >/dev/null

trap 'security lock-keychain "$KC" && echo "release keychain locked" >&2' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
echo "== unlocking $KC for the signing step" >&2
security unlock-keychain "$KC"
security find-identity -p codesigning "$KC" | grep -q " $SHA1 " || die "identity $SHA1 is not in $KC"
SIGN_ID=$SHA1 KEYLOOM_KEYCHAIN=$KC Scripts/package-app.sh "$@"
