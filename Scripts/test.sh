#!/bin/sh
# Runs the test suite. With Command Line Tools only (no Xcode), SwiftPM can't find Testing.framework on its own.
set -e
cd "$(dirname "$0")/.."
FW="$(xcode-select -p)/Library/Developer/Frameworks"
if [ -d "$FW/Testing.framework" ] && ! xcode-select -p | grep -q Xcode.app; then
  exec swift test -Xswiftc -F"$FW" -Xlinker -F"$FW" -Xlinker -rpath -Xlinker "$FW" "$@"
fi
exec swift test "$@"
