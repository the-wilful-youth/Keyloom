#!/bin/sh
# Builds the compatibility harness, KeyloomCompat.app (com.keyloom.compat), outside the repo (default
# ~/KeyloomTest/tools), signed with the LOCAL DEVELOPMENT identity so its one Accessibility grant survives rebuilds.
# Never part of Keyloom.app or any distribution artifact (bundle-app.sh / package-dist.sh don't reference it).
# Usage: Scripts/bundle-compat.sh [DEST_DIR]
set -eu
cd "$(dirname "$0")/.."
. Scripts/sign-id.sh
case "$SIGN_ID" in -) echo "refusing ad-hoc signing: the Accessibility grant would break on every rebuild (Scripts/dev-signing-cert.sh)"; exit 2 ;; esac
security find-certificate -c "Keyloom Release" -Z 2>/dev/null | grep -q "$SIGN_ID" && { echo "refusing the release identity for a test tool"; exit 2; }
DEST=${1:-$HOME/KeyloomTest/tools}
swift build -c release --product KeyloomCompat >&2
BIN=$(swift build -c release --show-bin-path)
"$BIN/KeyloomCompat" --self-test
APP=$DEST/KeyloomCompat.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>com.keyloom.compat</string>
  <key>CFBundleName</key><string>KeyloomCompat</string>
  <key>CFBundleExecutable</key><string>KeyloomCompat</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSUIElement</key><true/>
</dict></plist>
PLIST
cp "$BIN/KeyloomCompat" "$APP/Contents/MacOS/KeyloomCompat"
codesign --force --options runtime --sign "$SIGN_ID" --identifier com.keyloom.compat "$APP"
codesign -dr - "$APP" 2>&1 | sed -n 's/^designated => /designated requirement: /p'
echo "$APP"
