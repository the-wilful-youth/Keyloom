#!/bin/sh
# Stress/latency/edge-case run against the *running* KeyloomAgent.app using KeyloomBench.app.
# Usage: Scripts/bench-expansion.sh [iterations=1000] [gap-ms=40] [extra KeyloomBench args, e.g. --template-iterations 50]
# KEYLOOM_AGENT_APP / KEYLOOM_BENCH_APP override the bundle paths (e.g. the RC agent inside Keyloom.app).
# Requires: KeyloomBench.app granted Input Monitoring + PostEvent, an empty TextEdit document.
# It brings TextEdit to the front; don't touch the keyboard or mouse until it finishes.
set -eu
cd "$(dirname "$0")/.."
N=${1:-1000}; GAP=${2:-40}; [ $# -ge 2 ] && shift 2 || shift $#
AGENT=${KEYLOOM_AGENT_APP:-.build/arm64-apple-macosx/release/KeyloomAgent.app}
BENCH=${KEYLOOM_BENCH_APP:-.build/arm64-apple-macosx/release/KeyloomBench.app}
PID=$(pgrep -x KeyloomAgent | head -1)
[ -n "$PID" ] || { echo "KeyloomAgent.app is not running"; exit 1; }
OUT=Benchmarks/results; mkdir -p "$OUT"; STAMP=$(date +%Y%m%d-%H%M%S)
LOG="$OUT/stress-$STAMP.log"; CPU="$OUT/stress-$STAMP.cpu.raw"; REPORT="$OUT/stress-$STAMP.md"

mem() {
  F=$(footprint -p "$PID")
  echo "footprint=$(echo "$F" | awk '/phys_footprint:/ {print $2 $3; exit}') peak=$(echo "$F" | awk '/phys_footprint_peak:/ {print $2 $3; exit}') rss=$(ps -o rss= -p "$PID" | tr -d ' ')KB untagged=$(echo "$F" | awk '/Untagged$/ {print $1 $2 "/" $(NF-1) "regions"}') heap_allocated=$(vmmap --summary "$PID" 2>/dev/null | awk '/^DefaultMallocZone/ {print $7; exit}') vm_regions=$(echo "$F" | awk '/TOTAL$/ {print $(NF-1)}') cputime=$(ps -o time= -p "$PID" | tr -d ' ')"
}
BEFORE=$(mem)
top -c d -l 100000 -s 1 -pid "$PID" -stats pid,cpu,idlew,power > "$CPU" & TOP=$!
open -a TextEdit
open -g -W -n --stdout "$LOG" --stderr "$LOG" "$BENCH" --args --iterations "$N" --gap-ms "$GAP" "$@" || true
kill "$TOP" 2>/dev/null || true
AFTER=$(mem)
CPUSUM=$(awk -v pid="$PID" '$1==pid{n++; if(n==1)next; m++; c+=$2; if($2>mx)mx=$2; p+=$4} END{printf "samples=%d(1s) mean_cpu_pct=%.2f max_cpu_pct=%.1f mean_power=%.2f", m, c/m, mx, p/m}' "$CPU")
{
  echo "# KeyloomAgent stress run ($STAMP)"
  echo
  echo "- macOS $(sw_vers -productVersion) ($(sw_vers -buildVersion)), $(sysctl -n hw.model), $(pmset -g batt | head -1 | sed "s/.*'\(.*\)'.*/\1/")"
  echo "- Agent pid $PID, CDHash $(codesign -dvvv "$AGENT" 2>&1 | awk -F= '/^CDHash=/{print $2}')"
  echo "- Iterations $N, gap ${GAP}ms, target TextEdit"
  echo "- Agent before: $BEFORE"
  echo "- Agent after:  $AFTER"
  echo "- Agent CPU during run: $CPUSUM"
  echo; echo '```'; cat "$LOG"; echo '```'
} > "$REPORT"
cat "$REPORT"
echo "Report: $REPORT"
