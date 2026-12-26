#!/bin/sh
# Assembles Keyloom.app (com.keyloom.app):
#   Contents/MacOS/KeyloomApp                     app executable (Phase 2 shell, Phase 3 SwiftUI)
#   Contents/MacOS/keyloom                        CLI (inside the bundle so SMAppService finds the plist)
#   Contents/Resources/                           Resources/* (AppIcon.icns, MenuBarIconTemplate.pdf), update-public-key.txt,
#                                                 LICENSE, NOTICE (Apache-2.0 §4: redistributions carry both)
#   Contents/Library/LaunchAgents/com.keyloom.agent.plist        agent job (on demand, XPC, crash restart)
#   Contents/Library/LaunchAgents/com.keyloom.agent.login.plist  optional: starts the agent at login
#   Contents/Library/LoginItems/KeyloomAgent.app  the agent, unchanged (com.keyloom.agent keeps its TCC identity)
# Signed inside-out with Scripts/sign-id.sh's identity. Prints the app path.
#
# Environment (used by Scripts/package-app.sh; unset = the original developer flow):
#   KEYLOOM_SCRATCH  SwiftPM --scratch-path. The agent bundle is then built inside it instead of by
#                    bundle-agent.sh, so the permission-holding .build/…/KeyloomAgent.app is not re-signed.
#   KEYLOOM_ARCHS    e.g. "arm64 x86_64" for a universal build (passed as --arch flags).
# A "Developer ID …" SIGN_ID also adds --timestamp (needed for notarisation).
# Unregisters its outputs from LaunchServices: see the comment at the end.
set -eu
cd "$(dirname "$0")/.."
. Scripts/sign-id.sh
# Rewrite source paths compiled into the binaries (#file/#filePath, debug info): they would otherwise publish the
# builder's home folder and account name in every release.
FLAGS="-c release -Xswiftc -file-prefix-map -Xswiftc $PWD=/keyloom -Xcc -ffile-prefix-map=$PWD=/keyloom" # C targets too (CKeyloomSQLite)
[ -n "${KEYLOOM_SCRATCH:-}" ] && FLAGS="$FLAGS --scratch-path $KEYLOOM_SCRATCH"
for a in ${KEYLOOM_ARCHS:-}; do FLAGS="$FLAGS --arch $a"; done
# shortcut: FLAGS is word-split, so KEYLOOM_SCRATCH must not contain spaces; switch to arrays if that ever matters.
# Hardened runtime for every identity, ad-hoc included (SECURITY_REVIEW S-01): without it a same-user process could
# launch the permission-holding agent with DYLD_INSERT_LIBRARIES and log keystrokes. No exception entitlements.
case "$SIGN_ID" in "Developer ID"*) CS="--force --options runtime --timestamp --sign" ;; *) CS="--force --options runtime --sign" ;; esac
# Release identity (Scripts/release-sign.sh): its keychain is outside the search list, so name it (no spaces).
[ -n "${KEYLOOM_KEYCHAIN:-}" ] && CS="--keychain $KEYLOOM_KEYCHAIN $CS"
if [ -n "${KEYLOOM_SCRATCH:-}" ]; then
  swift build $FLAGS >&2
  BIN=$(swift build $FLAGS --show-bin-path)
  AGENT="$BIN/KeyloomAgent.app" # same steps as bundle-agent.sh, inside the scratch path
  rm -rf "$AGENT"; mkdir -p "$AGENT/Contents/MacOS"
  cp Configuration/KeyloomAgent-Info.plist "$AGENT/Contents/Info.plist"
  cp "$BIN/KeyloomAgent" "$AGENT/Contents/MacOS/KeyloomAgent"
  codesign $CS "$SIGN_ID" --identifier com.keyloom.agent "$AGENT"
  APP="$BIN/Keyloom.app"
else
  AGENT=$(Scripts/bundle-agent.sh | tail -1) # release build + signed KeyloomAgent.app
  BIN=$(swift build -c release --show-bin-path)
  APP=.build/arm64-apple-macosx/release/Keyloom.app
fi
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources" "$APP/Contents/Library/LaunchAgents" "$APP/Contents/Library/LoginItems"
cp Configuration/Keyloom-Info.plist "$APP/Contents/Info.plist"
# OAuth clients stay out of git (docs/development/cloud-sync.md); without the file, sign-in sync is hidden
[ -f Configuration/OAuthClients.local.plist ] &&
  /usr/libexec/PlistBuddy -c "Merge Configuration/OAuthClients.local.plist" "$APP/Contents/Info.plist" >/dev/null
cp "$BIN/KeyloomApp" "$APP/Contents/MacOS/KeyloomApp"
cp "$BIN/keyloom" "$APP/Contents/MacOS/keyloom"
[ -d Resources ] && cp -R Resources/. "$APP/Contents/Resources/"
cp Packaging/update-public-key.txt "$APP/Contents/Resources/" # read by UpdateChecker.bundledPublicKey()
cp ../LICENSE ../NOTICE "$APP/Contents/Resources/" # shared by all platforms, at the repository root
cp Configuration/com.keyloom.agent.plist Configuration/com.keyloom.agent.login.plist "$APP/Contents/Library/LaunchAgents/"
ditto "$AGENT" "$APP/Contents/Library/LoginItems/KeyloomAgent.app" # copied, not re-signed: same signature
codesign $CS "$SIGN_ID" --identifier com.keyloom.cli "$APP/Contents/MacOS/keyloom"
codesign $CS "$SIGN_ID" --identifier com.keyloom.app "$APP"
codesign --verify --strict --deep "$APP"
for b in "$APP" "$APP/Contents/MacOS/keyloom" "$APP/Contents/Library/LoginItems/KeyloomAgent.app"; do
  codesign -dv "$b" 2>&1 | grep -q 'flags=.*runtime' || { echo "hardened runtime missing on $b" >&2; exit 1; }
done
plutil -lint -s "$APP/Contents/Info.plist" "$APP"/Contents/Library/LaunchAgents/*.plist
# Build-tree copies must not stay registered: TCC resolves com.keyloom.agent through LaunchServices and stored the
# requirement of a stale build copy instead of the installed one (docs/development/background-agent.md). Opening a
# bundle (e.g. a benchmark's `open -n`) registers it again; installed copies are never touched here.
LSREGISTER=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
for b in "$AGENT" "$APP/Contents/Library/LoginItems/KeyloomAgent.app" "$APP"; do "$LSREGISTER" -u "$b" >/dev/null 2>&1 || true; done
echo "$APP"
