#!/bin/sh
# Self-test for make-manifest.sh and sign-manifest.sh with throwaway files and a throwaway key (no real packages, no
# production key, nothing published). Needs python3 and OpenSSL 3.
#   scripts/test-release-tools.sh
set -eu
cd "$(dirname "$0")/.."
VERSION=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)
T=$(mktemp -d "${TMPDIR:-/tmp}/keyloom-release-test.XXXXXX")
trap 'rm -rf "$T"' EXIT
mkdir -m 700 "$T/dist" "$T/key"
for f in "keyloom_${VERSION}_amd64.deb" "keyloom_${VERSION}_arm64.deb" "keyloom-${VERSION}-1.x86_64.rpm" \
         "keyloom-${VERSION}-1.aarch64.rpm" "keyloom-${VERSION}-x86_64.tar.gz" "keyloom-${VERSION}-aarch64.tar.gz" \
         "unrelated.txt"; do
  printf 'fake %s\n' "$f" > "$T/dist/$f"
done
printf 'Test notes with "quotes" and ünïcode.\n' > "$T/notes.md"
scripts/make-manifest.sh --build 7 --notes "$T/notes.md" --dist "$T/dist" >/dev/null

python3 - "$T/dist" "$VERSION" <<'PY'
import hashlib, json, os, sys
dist, version = sys.argv[1:]
m = json.load(open(os.path.join(dist, "manifest.json"), encoding="utf-8"))
assert m["version"] == version and m["build"] == 7 and m["minimumSystemVersion"] == "0", m
assert m["releaseNotes"] == 'Test notes with "quotes" and ünïcode.'
assert m["url"].endswith(f"/linux-v{version}/keyloom-{version}-x86_64.tar.gz"), m["url"]
assert m["expiresAt"] > m["publishedAt"]
pairs = {(a["format"], a["arch"]) for a in m["artifacts"]}
assert pairs == {(f, a) for f in ("deb", "rpm", "tar.gz") for a in ("x86_64", "aarch64")}, pairs
for a in m["artifacts"]:
    name = a["url"].rsplit("/", 1)[1]
    data = open(os.path.join(dist, name), "rb").read()
    assert a["sha256"] == hashlib.sha256(data).hexdigest() and a["size"] == len(data), name
    assert a["url"].startswith("https://github.com/the-wilful-youth/Keyloom/releases/download/linux-v")
sums = open(os.path.join(dist, "SHA256SUMS.txt")).read().splitlines()
assert len(sums) == 6 and not any("unrelated" in s for s in sums)
PY

# Throwaway key in the Swift tool's format (base64 raw 32-byte seed) and its public key file.
openssl genpkey -algorithm ed25519 -outform DER -out "$T/key/k.der" 2>/dev/null
tail -c 32 "$T/key/k.der" | openssl base64 -A > "$T/key/private.b64"
chmod 600 "$T/key/private.b64"
openssl pkey -inform DER -in "$T/key/k.der" -pubout -outform DER | tail -c 32 | openssl base64 -A > "$T/key/public.txt"
scripts/sign-manifest.sh --key "$T/key/private.b64" --manifest "$T/dist/manifest.json" --public-key "$T/key/public.txt" >/dev/null
[ "$(tr -d '\n' < "$T/dist/manifest.json.sig" | openssl base64 -d -A | wc -c | tr -d ' ')" = 64 ]

# Negative cases: wrong public key, loose key permissions, tampered manifest.
openssl genpkey -algorithm ed25519 -outform DER 2>/dev/null | openssl pkey -inform DER -pubout -outform DER |
  tail -c 32 | openssl base64 -A > "$T/key/other.txt"
if scripts/sign-manifest.sh --key "$T/key/private.b64" --manifest "$T/dist/manifest.json" --public-key "$T/key/other.txt" 2>/dev/null; then
  echo "FAIL: signed although the public key does not match" >&2; exit 1
fi
chmod 644 "$T/key/private.b64"
if scripts/sign-manifest.sh --key "$T/key/private.b64" --manifest "$T/dist/manifest.json" --public-key "$T/key/public.txt" 2>/dev/null; then
  echo "FAIL: accepted a group/world-readable key" >&2; exit 1
fi
printf '0' >> "$T/dist/manifest.json"
{ printf '\060\052\060\005\006\003\053\145\160\003\041\000'; openssl base64 -d -A < "$T/key/public.txt"; } > "$T/key/pub.der"
tr -d '\n' < "$T/dist/manifest.json.sig" | openssl base64 -d -A > "$T/sig.bin"
if openssl pkeyutl -verify -rawin -pubin -keyform DER -inkey "$T/key/pub.der" -in "$T/dist/manifest.json" -sigfile "$T/sig.bin" >/dev/null 2>&1; then
  echo "FAIL: tampered manifest verified" >&2; exit 1
fi
echo "release tools: OK"
