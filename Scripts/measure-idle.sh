#!/bin/sh
# Idle baseline for KeyloomAgent. Usage: Scripts/measure-idle.sh [seconds=1800] [interval=30]
# Don't type into other apps while it runs: measures the agent with no relevant input events.
# Reports: RSS (ps), physical footprint (footprint), CPU% and idle wakeups (top, per-interval deltas).
set -eu
cd "$(dirname "$0")/.."
DURATION=${1:-1800}; INTERVAL=${2:-30}
SAMPLES=$(( DURATION / INTERVAL + 1 ))
OUT=Benchmarks/results; mkdir -p "$OUT"
STAMP=$(date +%Y%m%d-%H%M%S); RAW="$OUT/idle-$STAMP.raw"; REPORT="$OUT/idle-$STAMP.md"

swift build -c release >/dev/null
.build/release/KeyloomAgent & PID=$!
trap 'kill $PID 2>/dev/null || true' EXIT
# top's first sample covers process startup, so it's excluded from the summary below.
top -c d -l "$SAMPLES" -s "$INTERVAL" -pid "$PID" -stats pid,cpu,mem,idlew,threads > "$RAW" || true
kill -0 "$PID" 2>/dev/null || { echo "agent exited early (missing permissions?)"; exit 1; }
RSS_KB=$(ps -o rss= -p "$PID" | tr -d ' ')
FOOT=$(footprint -p "$PID" 2>/dev/null | awk '/phys_footprint:/ {print $2, $3; exit}')

awk -v pid="$PID" -v interval="$INTERVAL" '
  $1 == pid { n++; if (n == 1) next; cpu += $2; if ($2 > maxcpu) maxcpu = $2; w += $4; m++ }
  END { printf "samples=%d interval=%ss\nmean_cpu_pct=%.2f max_cpu_pct=%.2f\nidle_wakeups_total=%d idle_wakeups_per_sec=%.3f\n",
        m, interval, (m ? cpu/m : 0), maxcpu, w, (m ? w/(m*interval) : 0) }' "$RAW" > "$OUT/.summary"

{
  echo "# KeyloomAgent idle baseline ($STAMP)"
  echo
  echo "- Machine: $(sysctl -n hw.model), $(uname -m), macOS $(sw_vers -productVersion)"
  echo "- Build: release, $(stat -f %z .build/release/KeyloomAgent) bytes"
  echo "- Duration: ${DURATION}s, sample interval ${INTERVAL}s, no typing during the run"
  echo "- RSS at end (ps): ${RSS_KB} KB"
  echo "- Physical footprint at end (footprint): ${FOOT:-n/a}"
  echo
  echo '```'; cat "$OUT/.summary"; echo '```'
} > "$REPORT"
rm -f "$OUT/.summary"
cat "$REPORT"
