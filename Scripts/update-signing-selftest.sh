#!/bin/sh
# End-to-end update-signing check with a DISPOSABLE Ed25519 key (docs/development/updates.md "Self-test").
# Generates a throwaway key pair and a small test ZIP (not a release), signs manifests with
# Scripts/release-sign-manifest.swift, then verifies them with the real KeyloomUpdate code
# (Tests/KeyloomUpdateTests/SelftestFixtureTests.swift). No network, nothing published, never the production key.
# Usage: Scripts/update-signing-selftest.sh [WORK_DIR]   (default /private/tmp/claude-501/keyloom-upd; wiped each run)
# Leaves WORK_DIR/manifest.json + .sig as the signed test manifest. Delete WORK_DIR when done.
set -eu
cd "$(dirname "$0")/.."
W=${1:-/private/tmp/claude-$(id -u)/keyloom-upd}
case "$W" in /private/tmp/*|/tmp/*) ;; *) echo "error: WORK_DIR must be under /private/tmp (disposable)" >&2; exit 1;; esac
SCRATCH=${KEYLOOM_SCRATCH:-/private/tmp/claude-$(id -u)/keyloom-build-D2}
S="swift Scripts/release-sign-manifest.swift"

rm -rf "$W"; mkdir -p "$(dirname "$W")"; mkdir -m 700 "$W"
$S --generate-key "$W/keys" >/dev/null
$S --generate-key "$W/wrongkeys" >/dev/null
PRIV="$W/keys/keyloom-update-private-key.b64"
[ "$(stat -f %Lp "$PRIV")" = 600 ] && [ "$(stat -f %Lp "$W/keys")" = 700 ] || { echo "FAIL key modes" >&2; exit 1; }

# Test artifact: a tiny ZIP of a text file, plus a same-size tampered copy and a one-byte-longer copy.
echo "Keyloom update-signing selftest artifact, not a release" >"$W/README.txt"
(cd "$W" && zip -qX artifact.zip README.txt)
cp "$W/artifact.zip" "$W/artifact-long.zip"; printf x >>"$W/artifact-long.zip"
cp "$W/artifact.zip" "$W/artifact-tampered.zip"
printf Z | dd of="$W/artifact-tampered.zip" bs=1 seek=40 conv=notrunc 2>/dev/null
SHA=$(shasum -a 256 "$W/artifact.zip" | cut -d' ' -f1)
SIZE=$(stat -f %z "$W/artifact.zip")
iso() { date -u -v"$1" +%Y-%m-%dT%H:%M:%SZ; }

# manifest NAME VERSION BUILD SIZE PUBLISHED_OFFSET   (compact JSON; the test edits fields textually)
manifest() {
  printf '{"version":"%s","build":%s,"minimumSystemVersion":"14.0","url":"https://example.invalid/Keyloom-%s-selftest.zip","sha256":"%s","size":%s,"releaseNotes":"Selftest only, not a release.","publishedAt":"%s","expiresAt":"%s"}\n' \
    "$2" "$3" "$2" "$SHA" "$4" "$(iso "$5")" "$(iso +90d)" >"$W/$1"
  $S --key "$PRIV" --manifest "$W/$1" >/dev/null
}
manifest manifest.json      1.0.0        100 "$SIZE"           -1H
manifest older.json         0.9.0         90 "$SIZE"           -2d
manifest downgrade.json     0.9.5         95 "$SIZE"           -30M
manifest size-mismatch.json 1.0.0        100 "$((SIZE + 1))"   -1H
manifest beta.json          1.0.0-beta.1 100 "$SIZE"           -3H
cp "$W/manifest.json" "$W/wrongkey.json" # identical bytes, signed by another key
$S --key "$W/wrongkeys/keyloom-update-private-key.b64" --manifest "$W/wrongkey.json" >/dev/null
grep -qF "$(cat "$PRIV")" "$W"/*.json "$W"/*.sig && { echo "FAIL private key leaked into outputs" >&2; exit 1; }

KEYLOOM_UPD_SELFTEST_DIR="$W" Scripts/test.sh --scratch-path "$SCRATCH" --filter signedFixtureSelftest >"$W/test.log" 2>&1 \
  || { grep -E "SELFTEST|error|recorded an issue|failed" "$W/test.log" >&2; echo "FAIL see $W/test.log" >&2; exit 1; }
grep -q "SELFTEST" "$W/test.log" || { echo "FAIL selftest did not run (skipped?) see $W/test.log" >&2; exit 1; }
grep "SELFTEST" "$W/test.log" | sed 's/^.*SELFTEST //'
# The during-download size cap (KeyloomUpdate.receiveArtifact) is covered by Tests/KeyloomUpdateTests/UpdateDownloadTests.swift.
echo "all update-signing checks passed; signed test manifest: $W/manifest.json (+ .sig), public key: $W/keys/keyloom-update-public-key.b64"
