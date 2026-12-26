#!/bin/sh
# Network and open-file snapshot of one process (budget: no sockets, no flows, no database fd between reloads).
# Usage: Scripts/measure-network.sh PID LABEL   → Benchmarks/results/net-LABEL-STAMP.txt + one NET line. Read-only.
set -eu
cd "$(dirname "$0")/.."
PID=$1; LABEL=$2
kill -0 "$PID" 2>/dev/null || { echo "no process $PID"; exit 1; }
OUT=Benchmarks/results; mkdir -p "$OUT"; FILE="$OUT/net-$LABEL-$(date +%Y%m%d-%H%M%S).txt"
SOCK=$(lsof -nP -a -i -p "$PID" 2>/dev/null || true)
FILES=$(lsof -nP -p "$PID" 2>/dev/null || true)
# nettop: one sample of this pid's flows (-L 1 = one CSV sample, -x = raw numbers)
NET=$(nettop -p "$PID" -L 1 -x 2>&1 || true)
{
  echo "# $LABEL pid $PID $(date)"
  echo "## lsof -i"; echo "${SOCK:-(none)}"
  echo "## nettop -p $PID -L 1"; echo "$NET"
  echo "## lsof (all files)"; echo "$FILES"
} > "$FILE"
NSOCK=$([ -n "$SOCK" ] && echo "$SOCK" | tail -n +2 | wc -l | tr -d ' ' || echo 0)
NDB=$(echo "$FILES" | grep -c 'sqlite3' || true)
# nettop CSV: header line + one line per process/flow; flows show as lines containing "<->"
NFLOW=$(echo "$NET" | grep -c '<->' || true)
echo "NET $LABEL pid=$PID sockets=$NSOCK nettop_flows=$NFLOW sqlite_fds=$NDB file=$FILE"
