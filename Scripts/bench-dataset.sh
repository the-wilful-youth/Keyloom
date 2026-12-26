#!/bin/sh
# Per-dataset benchmark on the real (granted) KeyloomAgent.app.
# Usage: Scripts/bench-dataset.sh N [iterations=1000] [templates=0] [extra KeyloomBench args]
# Env: KEYLOOM_AGENT_APP (bundle to launch), KEYLOOM_CLI (keyloom binary; default: debug build), KEYLOOM_AGENT_STDERR
# (keep the agent's stderr at this path instead of a temp file; later steps read its "index #" lines).
# Builds Benchmarks/datasets/db-N from a generated dataset (never touches your real database), restarts the agent
# on it via `open --env KEYLOOM_DB=…`, records startup/index/reload/memory, then runs the expansion bench.
# Leaves the agent running on the dataset; restart it normally afterwards (see output).
set -eu
cd "$(dirname "$0")/.."
N=$1; ITER=${2:-1000}; TPL=${3:-0}; [ $# -ge 3 ] && shift 3 || shift $#
APP=${KEYLOOM_AGENT_APP:-.build/arm64-apple-macosx/release/KeyloomAgent.app}
K=${KEYLOOM_CLI:-"$(swift build --show-bin-path)/keyloom"}
DS=Benchmarks/datasets; DB="$PWD/$DS/db-$N/keyloom.sqlite3"; mkdir -p "$DS" Benchmarks/results
STAMP=$(date +%Y%m%d-%H%M%S); OUT=Benchmarks/results/dataset-$N-$STAMP.md; ERR=${KEYLOOM_AGENT_STDERR:-$(mktemp)}; : > "$ERR"
[ -n "${KEYLOOM_CLI:-}" ] || swift build --product keyloom >/dev/null
STATS=$(Scripts/gen-dataset.py "$N" "$DS/ds-$N.json" "$TPL" 2>&1)
rm -rf "$DS/db-$N"; KEYLOOM_DB="$DB" "$K" import "$DS/ds-$N.json" >/dev/null
# Fail-closed isolation (Scripts/bench-isolated.sh): from here on every Keyloom process uses this database.
[ -n "${KEYLOOM_TEST_MARKER:-}" ] && printf '%s\n' "$DB" > "$KEYLOOM_TEST_MARKER"

pkill -x KeyloomAgent 2>/dev/null || true
# wait until the old agent is gone (it holds the single-instance lock)
for i in 1 2 3 4 5 6 7 8 9 10; do pgrep -x KeyloomAgent >/dev/null || break; perl -e 'select(undef,undef,undef,0.3)'; done
open -n --env KEYLOOM_DB="$DB" --stderr "$ERR" "$APP"
for i in 1 2 3 4 5 6 7 8 9 10; do grep -q "event tap created" "$ERR" 2>/dev/null && break; perl -e 'select(undef,undef,undef,0.3)'; done
grep -q "event tap created" "$ERR" || { cat "$ERR"; echo "agent did not start"; exit 1; }
PID=$(pgrep -x KeyloomAgent | head -1)
perl -e 'select(undef,undef,undef,2)'
IDLE_MEM="footprint=$(footprint -p "$PID" | awk '/phys_footprint:/{print $2$3}') peak=$(footprint -p "$PID" | awk '/phys_footprint_peak:/{print $2$3}') rss=$(ps -o rss= -p "$PID" | tr -d ' ')KB"
# touch: the agent skips re-reading an unchanged file, so make each measured reload a real read
RELOADS=$(for i in 1 2 3 4 5; do touch "$DB"; KEYLOOM_DB="$DB" "$K" reload --wait 5 | sed -E 's/.* ([0-9.]+) ms/\1/'; done | tr '\n' ' ')
AFTER_RELOAD="footprint=$(footprint -p "$PID" | awk '/phys_footprint:/{print $2$3}') peak=$(footprint -p "$PID" | awk '/phys_footprint_peak:/{print $2$3}')"
DBSIZE=$(stat -f %z "$DB")
{
  echo "# Dataset benchmark: $N snippets ($STAMP)"
  echo
  echo "- macOS $(sw_vers -productVersion) ($(sw_vers -buildVersion)), $(sysctl -n hw.model), $(pmset -g batt | head -1 | sed "s/.*'\(.*\)'.*/\1/")"
  echo "- Agent CDHash $(codesign -dvvv "$APP" 2>&1 | awk -F= '/^CDHash=/{print $2}'), pid $PID"
  echo "- Dataset: $STATS"
  echo "- Database size: $DBSIZE bytes"
  echo "- Agent startup: $(grep -m1 'index #1' "$ERR" | sed 's/^KeyloomAgent: //'); $(grep -m1 'cold start' "$ERR" | sed 's/.*(//;s/)//')"
  echo "- Idle memory after start: $IDLE_MEM"
  echo "- reload --wait latency (ms, 5 runs): $RELOADS"
  echo "- Memory after reloads: $AFTER_RELOAD"
  echo
} > "$OUT"
cat "$OUT"
Scripts/bench-expansion.sh "$ITER" 40 "$@" | tee -a "$OUT" | grep -E "Agent|EDGE|RESULT|LATENCY|ABORT"
[ -n "${KEYLOOM_AGENT_STDERR:-}" ] || rm -f "$ERR"
echo "Report: $OUT"
echo "Agent still running on the dataset database. To return to your own snippets: pkill -x KeyloomAgent; open -n $APP"
