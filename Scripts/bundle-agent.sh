#!/bin/sh
# Builds KeyloomAgent.app (bundle ID com.keyloom.agent) so it can run as its own TCC-responsible app.
# Signing: ad-hoc by default (SIGN_ID=-). Ad-hoc grants are bound to the binary's hash, so every rebuild
# needs the permissions re-granted; set SIGN_ID to a stable certificate to keep grants across builds.
set -eu
cd "$(dirname "$0")/.."
swift build -c release
APP=.build/arm64-apple-macosx/release/KeyloomAgent.app
mkdir -p "$APP/Contents/MacOS"
cp Configuration/KeyloomAgent-Info.plist "$APP/Contents/Info.plist"
cp .build/arm64-apple-macosx/release/KeyloomAgent "$APP/Contents/MacOS/KeyloomAgent"
codesign --force --sign "${SIGN_ID:--}" --identifier com.keyloom.agent "$APP"
codesign --verify --strict "$APP"
echo "$APP"
