#!/bin/sh
# Memory snapshot of one process. Usage: Scripts/measure-memory.sh PID LABEL [--full]
# Always: physical footprint (primary budget metric) + peak, RSS (reported only, it moves with page compression),
# CPU time, VM regions, `vmmap --summary`. --full adds `heap` and `leaks` (checkpoints). Writes
# Benchmarks/results/mem-LABEL-STAMP.txt and prints one MEM line. Read-only; works for the agent or KeyloomApp.
# A hardened-runtime binary without get-task-allow may refuse vmmap/heap/leaks to a non-root user; the failure is
# recorded in the file, never retried with sudo.
set -eu
cd "$(dirname "$0")/.."
PID=$1; LABEL=$2; FULL=${3:-}
kill -0 "$PID" 2>/dev/null || { echo "no process $PID"; exit 1; }
OUT=Benchmarks/results; mkdir -p "$OUT"; FILE="$OUT/mem-$LABEL-$(date +%Y%m%d-%H%M%S).txt"
F=$(footprint -p "$PID" 2>&1 || true)
V=$(vmmap --summary "$PID" 2>&1 || true)
{
  echo "# $LABEL pid $PID ($(ps -o comm= -p "$PID")) $(date)"
  echo "## footprint"; echo "$F"
  echo "## vmmap --summary"; echo "$V"
  if [ "$FULL" = "--full" ]; then
    echo "## heap"; heap "$PID" 2>&1 | head -60 || true
    echo "## leaks"; leaks "$PID" 2>&1 | tail -40 || true
  fi
} > "$FILE"
LEAKS=$(awk '/leaks for [0-9]+ total leaked bytes/{print $3; exit}' "$FILE")
echo "MEM $LABEL pid=$PID footprint=$(echo "$F" | awk '/phys_footprint:/{print $2 $3; exit}') peak=$(echo "$F" | awk '/phys_footprint_peak:/{print $2 $3; exit}') rss=$(ps -o rss= -p "$PID" | tr -d ' ')KB vm_regions=$(echo "$F" | awk '/TOTAL$/{print $(NF-1)}') heap_allocated=$(echo "$V" | awk '/^DefaultMallocZone/{print $7; exit}') cputime=$(ps -o time= -p "$PID" | tr -d ' ')${FULL:+ leaks=${LEAKS:-unknown}} file=$FILE"
