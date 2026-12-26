#!/bin/sh
# Expansions while snippets change underneath the running agent. Usage: Scripts/bench-reload-storm.sh ITER INTERVAL_S
# Edits an unrelated snippet (;g00011) every INTERVAL_S seconds in the agent's current dataset database (KEYLOOM_DB),
# so every reload is a real read and swap. Expectation: every expansion still succeeds.
set -eu
cd "$(dirname "$0")/.."
ITER=$1; INTERVAL=$2
: "${KEYLOOM_DB:?set KEYLOOM_DB to the dataset database the agent is running on}"
K=${KEYLOOM_CLI:-"$(swift build --show-bin-path)/keyloom"}
pgrep -x KeyloomAgent >/dev/null || { echo "KeyloomAgent is not running"; exit 1; }
STOP=$(mktemp -u); n0=$("$K" status | awk -F'reload #' '/agent:/{print $2+0}')
( i=0; while [ ! -e "$STOP" ]; do i=$((i+1)); "$K" edit ';g00011' --content "storm edit $i" >/dev/null; perl -e "select(undef,undef,undef,$INTERVAL)"; done ) & L=$!
Scripts/bench-expansion.sh "$ITER" 40 | grep -E 'Agent (before|after|CPU)|EDGE|^RESULT|LATENCY|ABORT|Report' || true
touch "$STOP"; wait $L; rm -f "$STOP"
n1=$("$K" status | awk -F'reload #' '/agent:/{print $2+0}')
echo "STORM interval=${INTERVAL}s reloads_during_run=$((n1 - n0))"
