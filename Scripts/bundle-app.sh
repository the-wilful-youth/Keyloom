#!/bin/sh
# Assembles Keyloom.app (com.keyloom.app):
#   Contents/MacOS/KeyloomApp                     app executable (Phase 2 shell, Phase 3 SwiftUI)
#   Contents/MacOS/keyloom                        CLI (inside the bundle so SMAppService finds the plist)
#   Contents/Library/LaunchAgents/com.keyloom.agent.plist        agent job (on demand, XPC, crash restart)
#   Contents/Library/LaunchAgents/com.keyloom.agent.login.plist  optional: starts the agent at login
#   Contents/Library/LoginItems/KeyloomAgent.app  the agent, unchanged (com.keyloom.agent keeps its TCC identity)
# Signed inside-out with Scripts/sign-id.sh's identity. Prints the app path.
set -eu
cd "$(dirname "$0")/.."
. Scripts/sign-id.sh
AGENT=$(Scripts/bundle-agent.sh | tail -1) # release build + signed KeyloomAgent.app
BIN=$(swift build -c release --show-bin-path)
APP=.build/arm64-apple-macosx/release/Keyloom.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Library/LaunchAgents" "$APP/Contents/Library/LoginItems"
cp Configuration/Keyloom-Info.plist "$APP/Contents/Info.plist"
cp "$BIN/KeyloomApp" "$APP/Contents/MacOS/KeyloomApp"
cp "$BIN/keyloom" "$APP/Contents/MacOS/keyloom"
cp Configuration/com.keyloom.agent.plist Configuration/com.keyloom.agent.login.plist "$APP/Contents/Library/LaunchAgents/"
ditto "$AGENT" "$APP/Contents/Library/LoginItems/KeyloomAgent.app" # copied, not re-signed: same signature
codesign --force --sign "$SIGN_ID" --identifier com.keyloom.cli "$APP/Contents/MacOS/keyloom"
codesign --force --sign "$SIGN_ID" --identifier com.keyloom.app "$APP"
codesign --verify --strict --deep "$APP"
plutil -lint -s "$APP/Contents/Info.plist" "$APP"/Contents/Library/LaunchAgents/*.plist
echo "$APP"
