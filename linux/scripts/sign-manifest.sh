#!/bin/sh
# Signs dist/manifest.json with the update key, on the maintainer's machine only (never in CI):
#   scripts/sign-manifest.sh --key /path/outside/the/repo/keyloom-update-private-key.b64 [--manifest dist/manifest.json]
# Same key file and output as macos/Scripts/release-sign-manifest.swift (base64 of the raw 32-byte Ed25519 key;
# writes MANIFEST.sig = base64 of the raw 64-byte signature over the exact file bytes), for machines without Swift
# CryptoKit. Needs OpenSSL >= 3.0. The signature is verified against crates/keyloom-update/update-public-key.txt
# (override with --public-key FILE, for self-tests with a throwaway key). Never prints or copies key material: the
# private key only passes through a pipe.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
KEY="" MANIFEST="$ROOT/dist/manifest.json" PUBFILE="$ROOT/crates/keyloom-update/update-public-key.txt"
while [ $# -gt 0 ]; do
  case "$1" in
    --key) KEY=${2:?}; shift 2 ;;
    --manifest) MANIFEST=${2:?}; shift 2 ;;
    --public-key) PUBFILE=${2:?}; shift 2 ;;
    *) echo "usage: $0 --key PRIVATE_KEY [--manifest FILE] [--public-key FILE]" >&2; exit 2 ;;
  esac
done
fail() { echo "error: $*" >&2; exit 1; }
[ -n "$KEY" ] || fail "--key is required"
if [ ! -f "$KEY" ] || [ -L "$KEY" ]; then fail "$KEY is not a regular file"; fi
# shellcheck disable=SC2012 # one ls -ln gives mode and owner portably (GNU and BSD stat differ)
perms=$(ls -ln "$KEY" | awk '{print $1, $3}')
[ "${perms#* }" = "$(id -u)" ] || fail "$KEY is not owned by you"
case "$perms" in
  -??-------*) ;;
  *) fail "$KEY is accessible by group/others; chmod 600 it" ;;
esac
keydir=$(cd "$(dirname "$KEY")" && pwd -P)
if git -C "$keydir" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  fail "refusing to use a private key inside a git work tree ($keydir)"
fi
[ -f "$MANIFEST" ] || fail "$MANIFEST not found (scripts/make-manifest.sh)"
openssl version | grep -q '^OpenSSL [3-9]' || fail "OpenSSL 3 or newer is required"

# PKCS#8 / SPKI DER prefixes for Ed25519 (RFC 8410), followed by the 32 raw key bytes.
pkcs8() {
  printf '\060\056\002\001\000\060\005\006\003\053\145\160\004\042\004\040'
  tr -d ' \r\n' < "$KEY" | openssl base64 -d -A
}
[ "$(tr -d ' \r\n' < "$KEY" | openssl base64 -d -A | wc -c | tr -d ' ')" = 32 ] || fail "$KEY is not a valid private key file"

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
pkcs8 | openssl pkeyutl -sign -rawin -keyform DER -inkey /dev/stdin -in "$MANIFEST" -out "$work/sig"
[ "$(wc -c < "$work/sig" | tr -d ' ')" = 64 ] || fail "signing failed"

# Verify with the public key the app ships, not one derived from the private key.
pub=$(grep -v '^#' "$PUBFILE" | grep -v '^[[:space:]]*$' | head -n 1 | tr -d ' \r')
[ "$pub" != PLACEHOLDER ] || fail "$PUBFILE has no key yet"
{ printf '\060\052\060\005\006\003\053\145\160\003\041\000'; printf '%s' "$pub" | openssl base64 -d -A; } > "$work/pub.der"
openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey "$work/pub.der" -in "$MANIFEST" -sigfile "$work/sig" >/dev/null ||
  fail "the signature does not verify with $PUBFILE (wrong private key?)"

{ openssl base64 -A < "$work/sig"; echo; } > "$MANIFEST.sig"
echo "$MANIFEST.sig"
