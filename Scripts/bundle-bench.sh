#!/bin/sh
# Builds KeyloomBench.app (com.keyloom.bench), signed per Scripts/sign-id.sh, so the harness holds its own TCC grants.
# Does not touch KeyloomAgent.app.
set -eu
cd "$(dirname "$0")/.."
. Scripts/sign-id.sh
swift build -c release --product KeyloomBench
APP=.build/arm64-apple-macosx/release/KeyloomBench.app
mkdir -p "$APP/Contents/MacOS"
cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>com.keyloom.bench</string>
  <key>CFBundleName</key><string>KeyloomBench</string>
  <key>CFBundleExecutable</key><string>KeyloomBench</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>LSUIElement</key><true/>
</dict></plist>
PLIST
cp "$(swift build -c release --show-bin-path)/KeyloomBench" "$APP/Contents/MacOS/KeyloomBench"
codesign --force --options runtime --sign "$SIGN_ID" --identifier com.keyloom.bench "$APP"
echo "$APP"
