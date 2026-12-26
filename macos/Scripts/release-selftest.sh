#!/bin/sh
# Regression checks for Scripts/release-sign-manifest.swift with DISPOSABLE keys in a temp dir (deleted on exit).
# Never touches a real release key. Usage: Scripts/release-selftest.sh
set -eu
cd "$(dirname "$0")/.."
T=$(mktemp -d "${TMPDIR:-/private/tmp}/keyloom-selftest.XXXXXX")
trap 'rm -rf "$T"' EXIT
S="swift Scripts/release-sign-manifest.swift"
pass() { echo "ok   $1"; }
bad() { echo "FAIL $1" >&2; exit 1; }
refused() { # $1 = label, rest = command; must fail
  label=$1; shift
  if "$@" >"$T/out" 2>&1; then bad "$label (was accepted)"; else pass "$label"; fi
}

(umask 000; $S --generate-key "$T/keys" >"$T/gen.out") || bad "generate"
PRIV="$T/keys/keyloom-update-private-key.b64"
[ "$(stat -f %Lp "$PRIV")" = 600 ] && [ "$(stat -f %Lp "$T/keys")" = 700 ] && pass "0600 key / 0700 dir under umask 000" || bad "modes"
grep -qF "$(cat "$PRIV")" "$T/gen.out" && bad "private key printed" || pass "private key not printed"
grep -qF "$(cat "$T/keys/keyloom-update-public-key.b64")" "$T/gen.out" && pass "public key printed" || bad "public key missing"

refused "no overwrite of an existing key" $S --generate-key "$T/keys"
refused "refuse inside this repo" $S --generate-key "$PWD/tmp-key-dir"
[ ! -e "$PWD/tmp-key-dir" ] || bad "created a dir inside the repo"
mkdir -p "$T/other-repo/.git" "$T/other-repo/sub"
refused "refuse inside another git work tree" $S --generate-key "$T/other-repo/sub/keys"
ln -s "$PWD" "$T/repo-link"
refused "refuse via symlink into the repo" $S --generate-key "$T/repo-link/keys"
mkdir -m 755 "$T/open"
refused "refuse a group/other-readable dir" $S --generate-key "$T/open"

cat >"$T/manifest.json" <<JSON
{"version":"1.0.0","build":1,"minimumSystemVersion":"14.0","url":"https://example.invalid/Keyloom-1.0.0.zip",
 "sha256":"$(printf x | shasum -a 256 | cut -d' ' -f1)","size":1,"releaseNotes":"test","publishedAt":"2026-01-01T00:00:00Z",
 "expiresAt":"2099-01-01T00:00:00Z"}
JSON
$S --key "$PRIV" --manifest "$T/manifest.json" >"$T/sign.out" 2>&1 && [ -s "$T/manifest.json.sig" ] && pass "sign + self-verify" || bad "sign"
grep -qF "$(cat "$PRIV")" "$T/sign.out" && bad "private key printed while signing" || pass "private key not printed while signing"
cp "$PRIV" "$T/loose.b64"; chmod 644 "$T/loose.b64"
refused "refuse a 0644 key" $S --key "$T/loose.b64" --manifest "$T/manifest.json"
ln -s "$PRIV" "$T/link.b64"
refused "refuse a symlinked key" $S --key "$T/link.b64" --manifest "$T/manifest.json"
sed 's/https:/http:/' "$T/manifest.json" >"$T/http.json"
refused "refuse an http url" $S --key "$PRIV" --manifest "$T/http.json"
sed 's/2099-01-01/2020-01-01/' "$T/manifest.json" >"$T/expired.json"
refused "refuse an already expired manifest" $S --key "$PRIV" --manifest "$T/expired.json"
grep -qF "$(cat "$PRIV")" "$T/out" && bad "private key in an error message" || pass "no key material in errors"
echo "all release-sign-manifest checks passed"
