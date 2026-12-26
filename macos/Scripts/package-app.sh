#!/bin/sh
# Release build of Keyloom.app into an output directory, via Scripts/bundle-app.sh in an isolated scratch path
# (the permission-holding .build/…/KeyloomAgent.app is never touched). Prints the packaged app path.
#
#   Scripts/package-app.sh [--out DIR] [--scratch DIR] [--universal]
#     --out DIR      where Keyloom.app is copied (default /private/tmp/claude-501/keyloom-dist)
#     --scratch DIR  SwiftPM scratch path (default /private/tmp/claude-501/keyloom-build-package); no spaces
#     --universal    arm64 + x86_64. Fails loudly if the toolchain can't build x86_64; never silently falls back.
#   SIGN_ID        signing identity (see Scripts/sign-id.sh): Apple Development, else "Keyloom Local Development", else ad-hoc.
#                  Public releases: Scripts/release-sign.sh (release identity in its own keychain, KEYLOOM_KEYCHAIN).
#
# Never installs, launches, or registers anything; the output is unregistered from LaunchServices after verification.
set -eu
cd "$(dirname "$0")/.."
OUT=/private/tmp/claude-501/keyloom-dist
SCRATCH=/private/tmp/claude-501/keyloom-build-package
ARCHS=$(uname -m)
UNIVERSAL=0
while [ $# -gt 0 ]; do
  case "$1" in
    --out) OUT=$2; shift 2 ;;
    --scratch) SCRATCH=$2; shift 2 ;;
    --universal) UNIVERSAL=1; ARCHS="arm64 x86_64"; shift ;;
    -h|--help) sed -n '2,12p' "$0"; exit 0 ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

PLIST=Configuration/Keyloom-Info.plist
VERSION=$(plutil -extract CFBundleShortVersionString raw "$PLIST")
BUILD=$(plutil -extract CFBundleVersion raw "$PLIST")
echo "Keyloom $VERSION ($BUILD), host $(uname -m), target: $ARCHS" >&2

if [ "$UNIVERSAL" = 1 ]; then
  export KEYLOOM_ARCHS="$ARCHS"
else
  unset KEYLOOM_ARCHS || true # single-arch build for the host: SwiftPM's default triple
fi
export KEYLOOM_SCRATCH="$SCRATCH"
if ! APP=$(Scripts/bundle-app.sh | tail -1) || [ ! -d "$APP" ]; then
  if [ "$UNIVERSAL" = 1 ]; then
    echo "error: universal (arm64 + x86_64) build failed; this toolchain/SDK can't produce x86_64 here." >&2
    echo "       Ship arm64-only and do not advertise Intel support." >&2
  fi
  exit 1
fi

mkdir -p "$OUT"
rm -rf "$OUT/Keyloom.app"
ditto "$APP" "$OUT/Keyloom.app"
APP="$OUT/Keyloom.app"

# Verify: signature (strict, deep, nested agent included), plists, and that every Mach-O has the expected arches.
codesign --verify --strict --deep --verbose=1 "$APP" >&2
# A stale KeyloomVersion (e.g. "-beta.1" left in a final build) would make the app offer its own version to itself.
SHORT=$(plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")
SEMVER=$(plutil -extract KeyloomVersion raw "$APP/Contents/Info.plist" 2>/dev/null || echo "$SHORT")
[ "${SEMVER%%-*}" = "$SHORT" ] || { echo "error: KeyloomVersion $SEMVER does not match CFBundleShortVersionString $SHORT" >&2; exit 1; }
plutil -lint -s "$APP/Contents/Info.plist" "$APP"/Contents/Library/LaunchAgents/*.plist "$APP/Contents/Library/LoginItems/KeyloomAgent.app/Contents/Info.plist"
for bin in "$APP/Contents/MacOS/KeyloomApp" "$APP/Contents/MacOS/keyloom" "$APP/Contents/Library/LoginItems/KeyloomAgent.app/Contents/MacOS/KeyloomAgent"; do
  have=$(lipo -archs "$bin")
  for a in $ARCHS; do
    case " $have " in *" $a "*) ;; *) echo "error: $bin lacks $a (has: $have)" >&2; exit 1 ;; esac
  done
  echo "  $(basename "$bin"): $have" >&2
done
[ -f "$APP/Contents/Resources/AppIcon.icns" ] || echo "warning: no AppIcon.icns in the bundle (run: swift Scripts/make-icon.swift)" >&2
[ "$(plutil -extract CFBundleIconFile raw "$APP/Contents/Info.plist" 2>/dev/null)" = AppIcon ] ||
  echo "warning: Info.plist has no CFBundleIconFile=AppIcon; Finder will show a generic icon" >&2
codesign -dvv "$APP" 2>&1 | grep -E '^(Identifier|Authority|Signature|TeamIdentifier)' >&2 || true
# A built-but-not-installed copy must not be the one TCC resolves com.keyloom.agent to (see bundle-app.sh).
case "$APP" in /Applications/*|"$HOME"/Applications/*) ;; *)
  LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
  for b in "$APP/Contents/Library/LoginItems/KeyloomAgent.app" "$APP"; do "$LSREGISTER" -u "$b" >/dev/null 2>&1 || true; done ;;
esac
echo "$APP"
