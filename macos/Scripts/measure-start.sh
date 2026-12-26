#!/bin/sh
# Agent start time. Usage: Scripts/measure-start.sh DB [runs=6]   (SESSION ONLY: launches and kills the granted agent)
# Run 1 is the first launch of this binary in the session ("cold": includes any first-launch signature evaluation;
# a true post-boot cold start can't be forced without `sudo purge`, which this never runs). Runs 2..N are warm.
# Per run: the agent's own "cold start X ms after exec" (kernel process start → tap enabled, includes the initial index
# load), the "index #1" load time and the footprint 2 s after start. Leaves the agent running on DB.
# Env: KEYLOOM_AGENT_APP, KEYLOOM_AGENT_STDERR (the last run's stderr is kept there).
set -eu
cd "$(dirname "$0")/.."
DB=$1; RUNS=${2:-6}
APP=${KEYLOOM_AGENT_APP:-.build/arm64-apple-macosx/release/KeyloomAgent.app}
OUT=Benchmarks/results; mkdir -p "$OUT"; STAMP=$(date +%Y%m%d-%H%M%S); REPORT="$OUT/start-$STAMP.md"
ERR=${KEYLOOM_AGENT_STDERR:-$(mktemp)}
stop() {
  pkill -x KeyloomAgent 2>/dev/null || true
  for i in $(seq 1 20); do pgrep -x KeyloomAgent >/dev/null || return 0; perl -e 'select(undef,undef,undef,0.25)'; done
  echo "agent did not exit"; exit 1
}
{ echo "# Agent start ($STAMP)"; echo; echo "- $APP on $DB"; echo; echo "| Run | Kind | exec → tap (agent) | index #1 | footprint +2 s | rss +2 s |"; echo "|---|---|---|---|---|---|"; } > "$REPORT"
r=1; while [ $r -le "$RUNS" ]; do
  stop; : > "$ERR"
  open -n --env KEYLOOM_DB="$DB" --stderr "$ERR" "$APP"
  for i in $(seq 1 50); do grep -q "event tap created" "$ERR" 2>/dev/null && break; perl -e 'select(undef,undef,undef,0.1)'; done
  grep -q "event tap created" "$ERR" || { cat "$ERR"; echo "agent did not start"; exit 1; }
  sleep 2; PID=$(pgrep -x KeyloomAgent | head -1)
  COLD=$(sed -n 's/.*cold start \([0-9.]*\) ms.*/\1/p' "$ERR" | head -1)
  LOAD=$(sed -n 's/.*index #1 loaded: .* in \([0-9.]*\) ms.*/\1/p' "$ERR" | head -1)
  KIND=$([ $r -eq 1 ] && echo first || echo warm)
  echo "| $r | $KIND | ${COLD:-?} ms | ${LOAD:-?} ms | $(footprint -p "$PID" 2>/dev/null | awk '/phys_footprint:/{print $2 $3; exit}') | $(ps -o rss= -p "$PID" | tr -d ' ') KB |" >> "$REPORT"
  r=$((r + 1))
done
cat "$REPORT"; echo "Report: $REPORT"
