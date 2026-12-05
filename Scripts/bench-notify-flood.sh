#!/bin/sh
# Notification flood (VALIDATION_BACKLOG P1-3). Usage: Scripts/bench-notify-flood.sh [posts=10000]
# Posts com.keyloom.snippets.changed N times in a tight loop (libSystem notify_post via python ctypes: no compile, no
# process per post) while the database is unchanged. Expected: 0 new "index #" lines in the agent's stderr (the agent
# stats the file once per coalesced batch and skips the read), a bounded CPU-time cost, and 0 CPU afterwards.
# Env: KEYLOOM_AGENT_STDERR = the agent's stderr file (written by bench-dataset.sh / run-benchmarks.sh); without it the
# DB-read evidence is "unknown". KEYLOOM_CLI = keyloom binary. Types nothing; needs no permission of its own.
set -eu
cd "$(dirname "$0")/.."
POSTS=${1:-10000}
K=${KEYLOOM_CLI:-"$(swift build --show-bin-path)/keyloom"}
PID=$(pgrep -x KeyloomAgent | head -1) || true
[ -n "$PID" ] || { echo "KeyloomAgent is not running"; exit 1; }
OUT=Benchmarks/results; mkdir -p "$OUT"; STAMP=$(date +%Y%m%d-%H%M%S); REPORT="$OUT/flood-$STAMP.md"
ERR=${KEYLOOM_AGENT_STDERR:-}

gen() { "$K" status | awk -F'reload #' '/agent:/{print $2+0}'; }
cpu() { ps -o time= -p "$PID" | tr -d ' '; }
loads() { if [ -n "$ERR" ] && [ -f "$ERR" ]; then grep -c 'index #' "$ERR" || true; else echo unknown; fi; }
# ps prints [[dd-]hh:]mm:ss.cc; convert to seconds
secs() { echo "$1" | awk -F: '{s=0; for(i=1;i<=NF;i++) s=s*60+$i; printf "%.2f", s}'; }

G0=$(gen); C0=$(cpu); L0=$(loads); T0=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')
python3 -I -c '
import ctypes, sys
lib = ctypes.CDLL("/usr/lib/libSystem.B.dylib")
for _ in range(int(sys.argv[1])): lib.notify_post(b"com.keyloom.snippets.changed")' "$POSTS"
T1=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')
# settle: wait until the published generation stops changing for 1 s (max 30 s)
prev=-1; for i in $(seq 1 30); do g=$(gen); [ "$g" = "$prev" ] && break; prev=$g; sleep 1; done
G1=$(gen); C1=$(cpu); L1=$(loads)
sleep 10; C2=$(cpu)   # must not move: nothing left queued
D_LOADS=$([ "$L0" = unknown ] && echo unknown || echo $((L1 - L0)))
{
  echo "# Notification flood ($STAMP)"
  echo
  echo "- Agent pid $PID; CLI database (KEYLOOM_DB) $("$K" status | awk '/database:/{print $2}')"
  echo "- Posts: $POSTS in $(echo "$T1 - $T0" | bc) s"
  echo "- Handled reload requests (generation delta, coalesced batches): $((G1 - G0))"
  echo "- Database reads (new 'index #' lines in agent stderr): $D_LOADS (expected 0)"
  echo "- Agent CPU time: $C0 -> $C1 (+$(echo "$(secs "$C1") - $(secs "$C0")" | bc) s during flood), $C2 after 10 s more (+$(echo "$(secs "$C2") - $(secs "$C1")" | bc) s, expected 0)"
} > "$REPORT"
cat "$REPORT"
echo "Report: $REPORT"
