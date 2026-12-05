#!/bin/sh
# Idle baseline for the *running* KeyloomAgent.app. Usage: Scripts/measure-idle.sh [seconds=1800] [interval=30]
# Never rebuilds or relaunches the agent: with ad-hoc signing a new binary loses its TCC grants.
# Don't type while it runs. Reports physical footprint (primary) and RSS at start/end, per-interval CPU %,
# idle wakeups and top's POWER score (a relative energy-impact score, not watts).
set -eu
cd "$(dirname "$0")/.."
DURATION=${1:-1800}; INTERVAL=${2:-30}
SAMPLES=$(( DURATION / INTERVAL + 1 ))
PID=${KEYLOOM_PID:-$(pgrep -f "KeyloomAgent.app/Contents/MacOS/KeyloomAgent" | head -1)}
[ -n "$PID" ] || { echo "KeyloomAgent.app is not running. Start it with: open -n .build/arm64-apple-macosx/release/KeyloomAgent.app"; exit 1; }
OUT=Benchmarks/results; mkdir -p "$OUT"
STAMP=$(date +%Y%m%d-%H%M%S); RAW="$OUT/idle-$STAMP.raw"; REPORT="$OUT/idle-$STAMP.md"

mem() { echo "footprint=$(footprint -p "$PID" | awk '/phys_footprint:/ {print $2 $3; exit}') rss=$(ps -o rss= -p "$PID" | tr -d ' ')KB cputime=$(ps -o time= -p "$PID" | tr -d ' ')"; }
START=$(mem)
top -c d -l "$SAMPLES" -s "$INTERVAL" -pid "$PID" -stats pid,cpu,idlew,power,threads > "$RAW" || true
kill -0 "$PID" 2>/dev/null || { echo "agent exited during the run"; exit 1; }
END=$(mem)

# The first top sample has no previous sample to diff against, so it's dropped.
SUMMARY=$(awk -v pid="$PID" -v interval="$INTERVAL" '
  $1 == pid { n++; if (n == 1) next; m++; cpu += $2; if ($2 > maxcpu) maxcpu = $2; w += $3; p += $4; if ($4 > maxp) maxp = $4 }
  END { printf "samples=%d interval=%ss\nmean_cpu_pct=%.3f max_cpu_pct=%.2f\nidle_wakeups_total=%d idle_wakeups_per_sec=%.4f\nmean_power=%.3f max_power=%.2f\n",
        m, interval, (m ? cpu/m : 0), maxcpu, w, (m ? w/(m*interval) : 0), (m ? p/m : 0), maxp }' "$RAW")

{
  echo "# KeyloomAgent idle run ($STAMP)"
  echo
  echo "- Machine: $(sysctl -n hw.model), $(uname -m), macOS $(sw_vers -productVersion) ($(sw_vers -buildVersion))"
  echo "- Agent: pid $PID, CDHash $(codesign -dvvv "${KEYLOOM_AGENT_APP:-.build/arm64-apple-macosx/release/KeyloomAgent.app}" 2>&1 | awk -F= '/^CDHash=/{print $2}')"
  echo "- Power source: $(pmset -g batt | head -1 | sed "s/.*'\(.*\)'.*/\1/")"
  echo "- Duration: ${DURATION}s, sample interval ${INTERVAL}s, no typing during the run"
  echo "- Start: $START"
  echo "- End:   $END"
  echo
  echo '```'; echo "$SUMMARY"; echo '```'
} > "$REPORT"
cat "$REPORT"
echo "Report: $REPORT"
