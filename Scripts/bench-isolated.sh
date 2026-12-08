#!/bin/sh
# The beta.1-equivalent performance run (1,000 snippets, 1,000 expansions at 40 ms, 3 templates × 20) on the INSTALLED
# Keyloom, under fail-closed test isolation: your real database is never opened, and its SHA-256 is compared before and
# after. Then 1,000-expansion memory, leaks, and a 60 s idle sample. Hands off keyboard and mouse while it runs.
# Needs KeyloomBench.app (Scripts/bundle-bench.sh) with Input Monitoring + PostEvent.
set -eu
cd "$(dirname "$0")/.."
APP=/Applications/Keyloom.app
AGENT=$APP/Contents/Library/LoginItems/KeyloomAgent.app
K=$APP/Contents/MacOS/keyloom
SUPPORT="$HOME/Library/Application Support/Keyloom"; MARKER="$SUPPORT/test-isolation"; REAL="$SUPPORT/keyloom.sqlite3"
[ ! -e "$MARKER" ] || { echo "a test-isolation marker already exists: finish that session first"; exit 2; }
VER="$(plutil -extract KeyloomVersion raw "$APP/Contents/Info.plist")-$(plutil -extract CFBundleVersion raw "$APP/Contents/Info.plist")"
OUT=$HOME/KeyloomTest/bench/$VER-$(date +%Y%m%d-%H%M%S); mkdir -p "$OUT"
sum() { if [ -f "$REAL" ]; then shasum -a 256 "$REAL" | cut -d' ' -f1; else echo absent; fi; }
BEFORE=$(sum)
pkill -x KeyloomApp 2>/dev/null && sleep 2 || true
"$K" agent stop >/dev/null 2>&1 || true
finish() {
  pkill -x KeyloomAgent 2>/dev/null || true
  rm -f "$MARKER"; [ ! -e "$MARKER" ] || echo "WARNING: marker still present"
  AFTER=$(sum); echo "real database sha256: before $BEFORE, after $AFTER" | tee "$OUT/real-db-checksum.txt"
  [ "$BEFORE" = "$AFTER" ] || { echo "REAL DATABASE CHANGED: stop and investigate"; exit 3; }
}
trap finish EXIT
trap 'exit 130' INT TERM
: > "$OUT/bench-target.txt"; open -a TextEdit "$OUT/bench-target.txt"; sleep 3 # the empty document the bench types into
KEYLOOM_TEST_MARKER=$MARKER KEYLOOM_AGENT_APP=$AGENT KEYLOOM_CLI=$K \
  Scripts/bench-dataset.sh 1000 1000 3 --template-iterations 20 2>&1 | tee "$OUT/bench.txt"
PID=$(pgrep -x KeyloomAgent | head -1)
{ echo "after 1,000 expansions: footprint $(footprint -p "$PID" | awk '/phys_footprint:/{print $2$3}'), rss $(ps -o rss= -p "$PID" | tr -d ' ')KB"
  leaks "$PID" 2>/dev/null | grep -E "leaks for|Process [0-9]+:" | head -3; } | tee "$OUT/memory-leaks.txt"
KEYLOOM_PID=$PID Scripts/measure-idle.sh 60 10 2>&1 | tail -12 | tee "$OUT/idle.txt"
echo "results: $OUT"
