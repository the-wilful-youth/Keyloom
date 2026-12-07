#!/bin/sh
# Turns a packaged Keyloom.app into release artifacts: Keyloom-<v>.zip, Keyloom-<v>.dmg and SHA256SUMS.txt.
#
#   Scripts/package-dist.sh [--app PATH] [--out DIR]
#     --app PATH  default: <out>/Keyloom.app (run Scripts/package-app.sh first)
#     --out DIR   default: /private/tmp/claude-501/keyloom-dist
#   NOTARY_PROFILE  optional: a `xcrun notarytool store-credentials` keychain profile. When set (and the app is
#                   signed with Developer ID), the ZIP and DMG are notarised and stapled. Skipped by default.
#   KEYLOOM_RELEASE_SHA1  release certificate SHA-1; default Packaging/release-signing-sha1.txt. Any other signer
#                   (ad-hoc, "Keyloom Local Development", Apple Development, ...) is refused (docs/development/release-process.md).
#
# LICENSE and NOTICE (required) are in Contents/Resources of the app, at the DMG root and next to the artifacts.
# Uploading is the maintainer's job; this script never publishes anything.
set -eu
cd "$(dirname "$0")/.."
OUT=/private/tmp/claude-501/keyloom-dist
APP=
while [ $# -gt 0 ]; do
  case "$1" in
    --app) APP=$2; shift 2 ;;
    --out) OUT=$2; shift 2 ;;
    -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done
APP=${APP:-$OUT/Keyloom.app}
[ -d "$APP" ] || { echo "error: $APP not found; run Scripts/package-app.sh first" >&2; exit 1; }
codesign --verify --strict --deep "$APP"
# The local development identity is for this Mac only (docs/development/code-signing.md): nobody else holds its key.
codesign -dvv "$APP" 2>&1 | grep -q '^Authority=Keyloom Local Development' &&
  { echo "error: $APP is signed with the local development identity; set SIGN_ID to the project release identity (docs/development/code-signing.md) and repackage" >&2; exit 1; }
# Ad-hoc releases can't survive an update (launch constraint and TCC pinned to the CDHash, docs/development/code-signing.md §6).
codesign -dv "$APP" 2>&1 | grep -q '^Signature=adhoc' &&
  { echo "error: $APP is ad-hoc signed; public releases need the project release identity (docs/development/code-signing.md)" >&2; exit 1; }
# Only the configured release certificate (docs/development/release-process.md): app, CLI and agent must all carry its leaf,
# because TCC, BTM and the XPC peer check pin "identifier + certificate leaf" on every user's Mac.
WANT=${KEYLOOM_RELEASE_SHA1:-$(cat Packaging/release-signing-sha1.txt 2>/dev/null || true)}
WANT=$(printf %s "$WANT" | tr -d ' \n' | tr a-f A-F)
case "$WANT" in *[!0-9A-F]*|"") WANT=bad ;; esac
[ ${#WANT} -eq 40 ] || { echo "error: no valid release certificate SHA-1 (Packaging/release-signing-sha1.txt or KEYLOOM_RELEASE_SHA1; docs/development/release-process.md)" >&2; exit 1; }
CERTS=$(mktemp -d "${TMPDIR:-/private/tmp}/keyloom-certs.XXXXXX")
for b in "$APP" "$APP/Contents/MacOS/keyloom" "$APP/Contents/Library/LoginItems/KeyloomAgent.app"; do
  rm -f "$CERTS"/leaf*
  (cd "$CERTS" && codesign -d --extract-certificates=leaf "$b" 2>/dev/null) || true
  GOT=; [ -f "$CERTS/leaf0" ] && GOT=$(shasum -a 1 <"$CERTS/leaf0" | cut -c1-40 | tr a-f A-F)
  [ "$GOT" = "$WANT" ] || { rm -rf "$CERTS"; echo "error: $b is signed by leaf ${GOT:-none}, not the release certificate $WANT; build with Scripts/release-sign.sh" >&2; exit 1; }
done
rm -rf "$CERTS"
# KeyloomVersion carries the SemVer incl. prerelease (1.0.0-beta.1); CFBundleShortVersionString stays numeric.
VERSION=$(plutil -extract KeyloomVersion raw "$APP/Contents/Info.plist" 2>/dev/null || plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")
NAME=Keyloom-$VERSION
mkdir -p "$OUT"
WORK=$(mktemp -d "${TMPDIR:-/private/tmp}/keyloom-dist.XXXXXX")
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
# Unregister the temporary staging/verification copies before deleting them (see bundle-app.sh).
trap 'for b in "$WORK"/*/Keyloom.app "$WORK"/*/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app; do "$LSREGISTER" -u "$b" >/dev/null 2>&1 || true; done; rm -rf "$WORK"' EXIT

notarize() { # $1 = file to submit
  xcrun notarytool submit "$1" --keychain-profile "$NOTARY_PROFILE" --wait
}
if [ -n "${NOTARY_PROFILE:-}" ]; then
  codesign -dv "$APP" 2>&1 | grep -q '^Authority=Developer ID Application' ||
    { echo "error: NOTARY_PROFILE set but $APP is not signed with Developer ID; notarisation would be rejected" >&2; exit 1; }
  ditto -c -k --keepParent "$APP" "$WORK/submit.zip"
  notarize "$WORK/submit.zip"
  xcrun stapler staple "$APP"
else
  echo "note: notarisation skipped (set NOTARY_PROFILE to enable; requires Developer ID)" >&2
fi

# ZIP: the app alone, so `unzip` / Homebrew yields Keyloom.app directly.
rm -f "$OUT/$NAME.zip" "$OUT/$NAME.dmg"
ditto -c -k --keepParent "$APP" "$OUT/$NAME.zip"

# DMG: app + /Applications symlink + LICENSE + NOTICE, compressed read-only.
STAGE="$WORK/$NAME"
mkdir -p "$STAGE"
ditto "$APP" "$STAGE/Keyloom.app"
ln -s /Applications "$STAGE/Applications"
for f in LICENSE NOTICE; do
  [ -f "$f" ] && [ -f "$APP/Contents/Resources/$f" ] || { echo "error: $f missing in the repo or in the app bundle" >&2; exit 1; }
  cp "$f" "$STAGE/"; cp "$f" "$OUT/"
done
hdiutil create -quiet -volname "Keyloom $VERSION" -srcfolder "$STAGE" -fs HFS+ -format UDZO -ov "$OUT/$NAME.dmg"
if [ -n "${NOTARY_PROFILE:-}" ]; then
  codesign --force --timestamp --sign "$(codesign -dv "$APP" 2>&1 | sed -n 's/^Authority=//p' | head -1)" "$OUT/$NAME.dmg"
  notarize "$OUT/$NAME.dmg"
  xcrun stapler staple "$OUT/$NAME.dmg"
fi

# Verify what users will get: the extracted ZIP's app still validates, and the DMG image checksums are intact.
mkdir "$WORK/unzip"
ditto -x -k "$OUT/$NAME.zip" "$WORK/unzip"
codesign --verify --strict --deep "$WORK/unzip/Keyloom.app"
hdiutil verify -quiet "$OUT/$NAME.dmg"

(cd "$OUT" && shasum -a 256 "$NAME.zip" "$NAME.dmg" > SHA256SUMS.txt && cat SHA256SUMS.txt) >&2
echo "size $NAME.zip: $(stat -f %z "$OUT/$NAME.zip") bytes (for the update manifest)" >&2
# Informational only: non-notarised builds are expected to be rejected here ("Open Anyway" path, docs/user-guide/installation.md).
spctl --assess --type execute -vv "$APP" 2>&1 | sed 's/^/gatekeeper: /' >&2 || true
echo "$OUT/$NAME.zip"
echo "$OUT/$NAME.dmg"
