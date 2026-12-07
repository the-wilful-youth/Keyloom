#!/bin/sh
# Phase 10 benchmark campaign: ONE sequential run for the maintainer's controlled session (docs/development/benchmarks.md).
# Usage: Scripts/run-benchmarks.sh [step ...]
#   default steps: preflight probe datasets stress storm flood dbstress idle
#   optional:      extended appmem restore      (e.g. `Scripts/run-benchmarks.sh preflight idle` re-runs only those)
# Every agent run uses an isolated KEYLOOM_DB under Benchmarks/datasets/. The agent is left on the last dataset unless
# the `restore` step is requested. It asks before any synthetic typing and aborts if TextEdit isn't frontmost.
# It never runs sudo, never rebuilds or re-signs a bundle, and never touches the real database.
#
# Env (defaults in brackets):
#   KEYLOOM_AGENT_APP [.build/arm64-apple-macosx/release/KeyloomAgent.app]  e.g. the RC: …/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app
#   KEYLOOM_BENCH_APP [.build/arm64-apple-macosx/release/KeyloomBench.app]
#   KEYLOOM_CLI       [Keyloom.app's keyloom when the agent is inside it, else a debug build]
#   DATASETS ["10 100 1000 1000:100 10000"]  N or N:TEMPLATES     ITER [1000]   TEMPLATE_ITER [50]
#   STRESS_DATASET [1000:100]  STRESS_BATCHES ["100 400 500 4000 5000"]  START_RUNS [6]
#   STORM_ITER [5000]  STORM_INTERVALS ["1 0.2 0.1 0"]  FLOOD_POSTS [10000]  DB_WRITERS [40]
#   IDLE_SECONDS [1800]  EXTENDED_HOURS [8]  EXTENDED_INTERVAL [900]  PROBE_SECONDS [120]
set -eu
cd "$(dirname "$0")/.."
export KEYLOOM_AGENT_APP=${KEYLOOM_AGENT_APP:-.build/arm64-apple-macosx/release/KeyloomAgent.app}
export KEYLOOM_BENCH_APP=${KEYLOOM_BENCH_APP:-.build/arm64-apple-macosx/release/KeyloomBench.app}
APP=$KEYLOOM_AGENT_APP; BENCH=$KEYLOOM_BENCH_APP
DATASETS=${DATASETS:-"10 100 1000 1000:100 10000"}; ITER=${ITER:-1000}; TEMPLATE_ITER=${TEMPLATE_ITER:-50}
STRESS_DATASET=${STRESS_DATASET:-1000:100}; STRESS_BATCHES=${STRESS_BATCHES:-"100 400 500 4000 5000"}; START_RUNS=${START_RUNS:-6}
STORM_ITER=${STORM_ITER:-5000}; STORM_INTERVALS=${STORM_INTERVALS:-"1 0.2 0.1 0"}; FLOOD_POSTS=${FLOOD_POSTS:-10000}
DB_WRITERS=${DB_WRITERS:-40}; IDLE_SECONDS=${IDLE_SECONDS:-1800}; EXTENDED_HOURS=${EXTENDED_HOURS:-8}
EXTENDED_INTERVAL=${EXTENDED_INTERVAL:-900}; PROBE_SECONDS=${PROBE_SECONDS:-120}
STEPS=${*:-"preflight probe datasets stress storm flood dbstress idle"}

RES=Benchmarks/results; DS=Benchmarks/datasets; mkdir -p "$RES" "$DS"
RUN="$RES/run-$(date +%Y%m%d-%H%M%S)"; LOG="$RUN.log"; SUMMARY="$RUN.md"; AGENT_ERR="$RUN-agent.stderr"
export KEYLOOM_AGENT_STDERR="$AGENT_ERR"

if [ -z "${KEYLOOM_CLI:-}" ]; then
  case "$APP" in
    */Contents/Library/LoginItems/*) KEYLOOM_CLI="${APP%%/Contents/Library/LoginItems/*}/Contents/MacOS/keyloom" ;;
    *) swift build --product keyloom >/dev/null; KEYLOOM_CLI="$(swift build --show-bin-path)/keyloom" ;;
  esac
fi
export KEYLOOM_CLI; K=$KEYLOOM_CLI

say() { echo "$*" | tee -a "$LOG"; }
die() { say "ABORT: $*"; row "abort" "FAIL" "$*" "$LOG"; exit 1; }
row() { echo "| $1 | $2 | $(echo "$3" | tr '|' '/') | $4 |" >> "$SUMMARY"; }
frontmost() { lsappinfo info -only bundleid "$(lsappinfo front)" 2>/dev/null | sed -n 's/.*="\(.*\)"/\1/p'; }
agent_pid() { pgrep -x KeyloomAgent | head -1; }

# Confirmation before synthetic typing: read from the terminal, never assumed.
confirm_typing() {
  say ""
  say ">>> $1: KeyloomBench will TYPE into the frontmost TextEdit document. Keep an empty TextEdit document open,"
  say ">>> don't touch the keyboard or mouse until the step ends. Type YES to continue (anything else aborts):"
  read -r answer </dev/tty
  [ "$answer" = "YES" ] || die "typing not confirmed for $1"
}
require_textedit() {
  open -a TextEdit; sleep 1
  [ "$(frontmost)" = "com.apple.TextEdit" ] || die "TextEdit is not frontmost (frontmost: $(frontmost)); open an empty document and re-run"
}
require_no_app() {
  # Keyloom.app can launch the login agent over XPC on the user's database between our stop and start.
  ! pgrep -x KeyloomApp >/dev/null || die "Keyloom.app (KeyloomApp) is running; quit it for agent benchmarks"
}

# Dataset database for "N" or "N:TEMPLATES"; sets DB. Rebuilt every time (deterministic generator).
make_db() {
  n=${1%%:*}; t=0; case "$1" in *:*) t=${1##*:} ;; esac
  dir="$DS/db-$n-t$t"; DB="$PWD/$dir/keyloom.sqlite3"
  rm -rf "$dir"; Scripts/gen-dataset.py "$n" "$DS/ds-$n-t$t.json" "$t" 2>>"$LOG"
  KEYLOOM_DB="$DB" "$K" import "$DS/ds-$n-t$t.json" >>"$LOG"
}
start_agent() { # DB
  pkill -x KeyloomAgent 2>/dev/null || true
  for i in $(seq 1 20); do pgrep -x KeyloomAgent >/dev/null || break; perl -e 'select(undef,undef,undef,0.25)'; done
  : > "$AGENT_ERR"
  open -n --env KEYLOOM_DB="$1" --stderr "$AGENT_ERR" "$APP"
  for i in $(seq 1 50); do grep -q "event tap created" "$AGENT_ERR" 2>/dev/null && break; perl -e 'select(undef,undef,undef,0.1)'; done
  grep -q "event tap created" "$AGENT_ERR" || die "agent did not start: $(cat "$AGENT_ERR")"
  sleep 2
}

# Runs a command, logs everything, puts its key lines in the summary table. ABORT in the output stops the campaign.
step() { # NAME CMD...
  name=$1; shift; out=$(mktemp)
  say ""; say "=== $name: $*"
  set +e; "$@" 2>&1 | tee "$out" | tee -a "$LOG"; set -e
  keys=$(grep -E '^(RESULT|LATENCY_MS|TEMPLATE_|EDGE FAIL|MEM |NET |STORM|DBSTRESS_RESULT|PROBE_RESULT|ABORT|- Agent (startup|CPU)|- reload|- Database reads|- Handled|- Idle memory|mean_cpu|idle_wakeups|\| [0-9]+ \| (first|warm))' "$out" | tr '\n' ';' | sed 's/;$//')
  file=$(sed -n 's/^Report: //p; s/.* file=\([^ ]*\).*/\1/p' "$out" | tail -1)
  status=done; grep -qE '^ABORT|EDGE FAIL|failed=[1-9]|failures=[1-9]|unexpected_event_counts=[1-9]|pass=no|leaks=[1-9]' "$out" && status=FAIL
  row "$name" "$status" "${keys:-see log}" "${file:-$LOG}"
  grep -q '^ABORT' "$out" && { rm -f "$out"; die "$name aborted (see $LOG)"; }
  rm -f "$out"
}

{
  echo "# Benchmark campaign $(basename "$RUN")"
  echo
  echo "- Steps: $STEPS"
  echo "- Agent: $APP (CDHash $(codesign -dvvv "$APP" 2>&1 | awk -F= '/^CDHash=/{print $2}'))"
  echo "- Bench: $BENCH (CDHash $(codesign -dvvv "$BENCH" 2>&1 | awk -F= '/^CDHash=/{print $2}'))"
  echo "- CLI: $K; commit $(git rev-parse --short HEAD 2>/dev/null) ($(git status --porcelain 2>/dev/null | wc -l | tr -d ' ') uncommitted paths)"
  echo "- Machine: $(sysctl -n hw.model), macOS $(sw_vers -productVersion) ($(sw_vers -buildVersion)); power: $(pmset -g batt | head -1 | sed "s/.*'\(.*\)'.*/\1/")"
  echo "- Raw log: $LOG; agent stderr: $AGENT_ERR"
  echo
  echo "| Step | Status | Key results | Raw file |"
  echo "|---|---|---|---|"
} > "$SUMMARY"

preflight() {
  for p in swift-build swift-frontend xcodebuild; do
    ! pgrep -x "$p" >/dev/null || die "$p is running; wait for builds to finish (they distort CPU and latency)"
  done
  [ -d "$APP" ] || die "agent bundle not found: $APP"
  [ -d "$BENCH" ] || die "bench bundle not found: $BENCH (Scripts/bundle-bench.sh, then grant it Input Monitoring + PostEvent)"
  [ -x "$K" ] || die "keyloom CLI not found: $K"
  power=$(pmset -g batt | head -1 | sed "s/.*'\(.*\)'.*/\1/")
  lowpower=$(pmset -g | awk '/lowpowermode/{print $2}')
  spot=$(ps -Ao pcpu=,comm= | awk '/mds|mdworker/{s+=$1} END{printf "%.1f", s}')
  busy=$(ps -Ao pcpu=,comm= | sort -rn | awk '$1 > 20 {printf "%s(%s%%) ", $2, $1}')
  therm=$(pmset -g therm 2>/dev/null | grep -i 'CPU_Speed_Limit' | tr -d ' \t' || true)
  say "power=$power lowpowermode=${lowpower:-?} spotlight_cpu=${spot}% busy=[${busy}] ${therm}"
  [ "$(echo "$spot > 10" | bc)" = 0 ] || say "WARNING: Spotlight is indexing (${spot}% CPU); results may be noisy"
  [ -z "$busy" ] || say "WARNING: processes above 20 % CPU: $busy"
  say "Open an empty TextEdit document now (File > New) and leave it frontmost; press Return here when ready."
  read -r _ </dev/tty
  require_textedit
  row preflight done "power=$power lowpower=${lowpower:-?} spotlight=${spot}% busy=[${busy}] TextEdit frontmost" "$LOG"
}

probe() {
  say ""
  say ">>> PROBE (${PROBE_SECONDS}s, P5-1/P1-9). KeyloomBench only LISTENS (no typing; logs event type and pids, never characters)."
  say ">>> When it starts: 1) click into the TextEdit document and type a few letters; 2) click another app's text field"
  say ">>> (Safari address bar) and type; 3) if a form can be opened (Keyloom.app + agent as login job), expand a form"
  say ">>> template, then click and type in the form window; 4) click the Dock and the menu bar once. Press Return to start."
  read -r _ </dev/tty
  step probe sh -c "open -W -n --stdout '$RUN-probe.log' --stderr '$RUN-probe.log' '$BENCH' --args --probe-targets $PROBE_SECONDS; cat '$RUN-probe.log'"
}

datasets() {
  require_no_app
  confirm_typing "datasets ($DATASETS; $ITER expansions + edge cases + $TEMPLATE_ITER× each template per dataset)"
  for d in $DATASETS; do
    n=${d%%:*}; t=0; case "$d" in *:*) t=${d##*:} ;; esac
    require_textedit
    step "dataset $d" Scripts/bench-dataset.sh "$n" "$ITER" "$t" --template-iterations "$TEMPLATE_ITER"
    PID=$(agent_pid); [ -n "$PID" ] || die "agent not running after dataset $d"
    step "dataset $d memory" Scripts/measure-memory.sh "$PID" "ds$n-t$t-after"
  done
}

stress() {
  require_no_app
  make_db "$STRESS_DATASET"
  step "start (cold/warm, $STRESS_DATASET)" Scripts/measure-start.sh "$DB" "$START_RUNS"
  PID=$(agent_pid); [ -n "$PID" ] || die "agent not running"
  step "stress checkpoint 0" Scripts/measure-memory.sh "$PID" "stress-0" --full
  confirm_typing "10,000-expansion staged stress (batches $STRESS_BATCHES)"
  total=0
  for b in $STRESS_BATCHES; do
    require_textedit
    step "stress batch $b" Scripts/bench-expansion.sh "$b" 40 --template-iterations 0
    total=$((total + b))
    step "stress checkpoint $total" Scripts/measure-memory.sh "$PID" "stress-$total" --full
  done
  step "stress network" Scripts/measure-network.sh "$PID" "stress-end"
}

storm() {
  require_no_app
  make_db "$STRESS_DATASET"; export KEYLOOM_DB="$DB"
  start_agent "$DB"
  confirm_typing "reload during typing (500 @ 0.1 s) and reload storms ($STORM_ITER @ $STORM_INTERVALS s)"
  require_textedit
  step "reload during typing 500@0.1s" Scripts/bench-reload-storm.sh 500 0.1
  for i in $STORM_INTERVALS; do
    require_textedit
    step "reload storm ${STORM_ITER}@${i}s" Scripts/bench-reload-storm.sh "$STORM_ITER" "$i"
  done
  step "storm memory" Scripts/measure-memory.sh "$(agent_pid)" "storm-end"
  unset KEYLOOM_DB
}

flood() {
  require_no_app
  make_db "$STRESS_DATASET"
  start_agent "$DB"
  step "notification flood $FLOOD_POSTS" env KEYLOOM_DB="$DB" Scripts/bench-notify-flood.sh "$FLOOD_POSTS"
  confirm_typing "expansions after the flood (100)"
  require_textedit
  step "after flood: 100 expansions" Scripts/bench-expansion.sh 100 40 --template-iterations 0
}

dbstress() { step "database concurrency ($DB_WRITERS writers)" Scripts/bench-db-concurrency.sh "$DB_WRITERS"; }

idle() {
  PID=$(agent_pid)
  if [ -z "$PID" ]; then require_no_app; make_db "$STRESS_DATASET"; start_agent "$DB"; PID=$(agent_pid); fi
  say ""
  say ">>> IDLE ${IDLE_SECONDS}s on pid $PID. Leave the machine alone (keys typed in ANY app reach the agent's tap)."
  say ">>> Optional, in another terminal (root; this script never runs sudo):"
  say ">>>   sudo powermetrics --samplers tasks --show-process-energy -i 5000 -n $((IDLE_SECONDS / 5)) > $RUN-powermetrics.txt"
  say ">>>   sudo fs_usage -w -f filesys $PID > $RUN-fs_usage.txt   (Ctrl-C when idle ends)"
  say ">>> Press Return to start."
  read -r _ </dev/tty
  step "idle ${IDLE_SECONDS}s" env KEYLOOM_PID="$PID" Scripts/measure-idle.sh "$IDLE_SECONDS" 30
  step "idle network" Scripts/measure-network.sh "$PID" "idle-end"
  step "idle memory" Scripts/measure-memory.sh "$PID" "idle-end" --full
}

extended() {
  PID=$(agent_pid); [ -n "$PID" ] || die "no agent running for the extended run"
  secs=$((EXTENDED_HOURS * 3600))
  say ">>> EXTENDED ${EXTENDED_HOURS} h on pid $PID: normal use is fine (the agent serves the dataset database, not yours)."
  KEYLOOM_PID="$PID" Scripts/measure-idle.sh "$secs" 60 >>"$LOG" 2>&1 & IDLE=$!
  t=0; while [ $t -lt $secs ] && kill -0 "$PID" 2>/dev/null; do
    Scripts/measure-memory.sh "$PID" "extended-$t" | tee -a "$LOG"; sleep "$EXTENDED_INTERVAL"; t=$((t + EXTENDED_INTERVAL))
  done
  wait $IDLE || true
  step "extended end" Scripts/measure-memory.sh "$PID" "extended-end" --full
  row "extended CPU" done "$(grep -A4 '^samples=' "$(ls -t "$RES"/idle-*.md | head -1)" | tr '\n' ' ')" "$(ls -t "$RES"/idle-*.md | head -1)"
}

appmem() {
  say ">>> APP MEMORY: launch Keyloom.app yourself, close all its windows (menu bar only), wait 30 s, press Return."
  read -r _ </dev/tty
  APID=$(pgrep -x KeyloomApp | head -1); [ -n "$APID" ] || die "KeyloomApp is not running"
  step "app menu bar only" Scripts/measure-memory.sh "$APID" "app-menubar"
  say ">>> Open the main window (and the snippet editor), wait 30 s, press Return."; read -r _ </dev/tty
  step "app window open" Scripts/measure-memory.sh "$APID" "app-window"
  say ">>> Close the window, wait 60 s, press Return."; read -r _ </dev/tty
  step "app window closed again" Scripts/measure-memory.sh "$APID" "app-closed"
  step "app network" Scripts/measure-network.sh "$APID" "app"
}

restore() {
  pkill -x KeyloomAgent 2>/dev/null || true; sleep 1
  if "$K" agent start >>"$LOG" 2>&1; then r="keyloom agent start"; else open -n "$APP"; r="open -n $APP (no launchd job)"; fi
  row restore done "agent restarted on the user's database via $r" "$LOG"
}

for s in $STEPS; do
  case "$s" in
    preflight|probe|datasets|stress|storm|flood|dbstress|idle|extended|appmem|restore) "$s" ;;
    *) die "unknown step $s" ;;
  esac
done
say ""; say "Summary: $SUMMARY"
cat "$SUMMARY"
[ "${STEPS#*restore}" != "$STEPS" ] || say "If an agent step ran, the agent is still on a benchmark dataset. Restore: Scripts/run-benchmarks.sh restore"
