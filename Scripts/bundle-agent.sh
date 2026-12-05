#!/bin/sh
# Builds KeyloomAgent.app (bundle ID com.keyloom.agent) so it can run as its own TCC-responsible app.
# Signing: ad-hoc by default (SIGN_ID=-). Ad-hoc grants are bound to the binary's hash, so every rebuild
# needs the permissions re-granted; set SIGN_ID to a stable certificate to keep grants across builds.
set -eu
cd "$(dirname "$0")/.."
. Scripts/sign-id.sh
swift build -c release
APP=.build/arm64-apple-macosx/release/KeyloomAgent.app
mkdir -p "$APP/Contents/MacOS"
cp Configuration/KeyloomAgent-Info.plist "$APP/Contents/Info.plist"
# Ask SwiftPM where products go: it moved between toolchains (Swift 6.4: .build/out/Products/Release).
cp "$(swift build -c release --show-bin-path)/KeyloomAgent" "$APP/Contents/MacOS/KeyloomAgent"
codesign --force --options runtime --sign "$SIGN_ID" --identifier com.keyloom.agent "$APP" # hardened runtime: S-01
codesign --verify --strict "$APP"
echo "$APP"
