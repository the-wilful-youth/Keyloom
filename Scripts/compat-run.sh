#!/bin/sh
# Automated application-compatibility run (docs/development/compat-harness.md).
# Drives the installed /Applications/Keyloom.app on a FRESH isolated test database and writes matrix.md, cases.md and
# results.json into the run folder. Your real database is never opened: a fail-closed test-isolation marker covers
# every Keyloom process for the whole run, and its SHA-256 is compared before and after.
#
# Usage: Scripts/compat-run.sh [harness args, e.g. --apps textedit,terminal]
# Needs: Scripts/bundle-compat.sh once, and Accessibility for KeyloomCompat.app. Hands off keyboard and mouse
# while it runs (a few minutes); it aborts an app if anything else takes focus.
set -eu
cd "$(dirname "$0")/.."
APP=/Applications/Keyloom.app
K=$APP/Contents/MacOS/keyloom
H=${KEYLOOM_COMPAT_APP:-$HOME/KeyloomTest/tools/KeyloomCompat.app}
SUPPORT="$HOME/Library/Application Support/Keyloom"
MARKER="$SUPPORT/test-isolation"
REAL="$SUPPORT/keyloom.sqlite3"

[ -x "$K" ] || { echo "Keyloom.app not installed"; exit 2; }
[ -d "$H" ] || { echo "harness missing: run Scripts/bundle-compat.sh"; exit 2; }
[ ! -e "$MARKER" ] || { echo "a test-isolation marker already exists ($MARKER): finish that session first"; exit 2; }
VER="$(plutil -extract KeyloomVersion raw "$APP/Contents/Info.plist") ($(plutil -extract CFBundleVersion raw "$APP/Contents/Info.plist"))"
CDHASH=$(codesign -dvvv "$APP" 2>&1 | sed -n 's/^CDHash=//p')
OUT=$HOME/KeyloomTest/compat/$(echo "$VER" | tr -d ' ()' )-$(date +%Y%m%d-%H%M%S)
mkdir -p "$(dirname "$OUT")"

sum() { if [ -f "$REAL" ]; then shasum -a 256 "$REAL" | cut -d' ' -f1; else echo absent; fi; }
BEFORE=$(sum)

KEYLOOM_CLI=$K Scripts/compat-check.sh "$OUT" >/dev/null # fresh fixtures (10 snippets, Stickies excluded)
DB=$OUT/keyloom.sqlite3
WAS_RUNNING=no; pgrep -x KeyloomAgent >/dev/null && WAS_RUNNING=yes
# An open Keyloom.app resolved its database before the marker existed (possibly the real one): quit it first.
pkill -x KeyloomApp 2>/dev/null && sleep 2
pgrep -x KeyloomApp >/dev/null && { echo "quit Keyloom.app first"; exit 2; }
KEYLOOM_DB=$DB "$K" agent stop >/dev/null 2>&1 || true
printf '%s\n' "$DB" > "$MARKER"

finish() {
  KEYLOOM_DB=$DB "$K" agent stop >/dev/null 2>&1 || true
  rm -f "$MARKER"
  if [ -e "$MARKER" ]; then echo "WARNING: test-isolation marker still present: $MARKER"; fi
  AFTER=$(sum)
  echo "real database sha256: before $BEFORE, after $AFTER" | tee "$OUT/real-db-checksum.txt"
  if [ "$BEFORE" != "$AFTER" ]; then echo "REAL DATABASE CHANGED: stop and investigate"; exit 3; fi
  echo "agent left stopped (it was running before: $WAS_RUNNING). Start it with: open -a Keyloom"
}
trap finish EXIT
trap 'exit 130' INT TERM

KEYLOOM_DB=$DB "$K" agent start
# Isolation proof from the processes themselves: the launchd agent's published index and a fresh diagnose child.
STATUS=$(KEYLOOM_DB=$DB "$K" status)
echo "$STATUS" | grep -q "index has 10 snippet(s)" || { echo "agent isn't on the test database:"; echo "$STATUS"; exit 4; }
DIAG=$OUT/diagnose.txt
open -n -W -g --stdout /dev/null --stderr "$DIAG" "$APP/Contents/Library/LoginItems/KeyloomAgent.app" --args --diagnose 2>/dev/null
grep -qF "[store] $DB:" "$DIAG" || { echo "diagnose child isn't on the test database:"; cat "$DIAG"; exit 4; }
echo "isolated: launchd agent + diagnose child on $DB"

echo "Keyloom $VER, CDHash $CDHASH. Hands off keyboard and mouse until it finishes."
open -n -W --stdout "$OUT/harness.out" --stderr "$OUT/harness.err" "$H" \
  --args --out "$OUT" --db "$DB" --keyloom "$VER, CDHash $CDHASH" "$@"
tail -1 "$OUT/harness.log" 2>/dev/null || cat "$OUT/harness.err"
echo "results: $OUT/matrix.md (details: cases.md, results.json, harness.log)"
