#!/bin/sh
# Lifecycle helpers for the Phase 10 manual session (docs/development/testing.md).
#
#   Scripts/validate-lifecycle.sh [status]   read-only snapshot (default): launchd jobs, pid, last exit, login items,
#                                            agent state files, Secure Input holder, KEYLOOM_DB, signature
#   Scripts/validate-lifecycle.sh guide      walks through steps 5a-5m, showing the status between them
#   Scripts/validate-lifecycle.sh kill9      SIGKILL the agent, then wait for launchd's restart        (asks first)
#   Scripts/validate-lifecycle.sh crash-loop SIGSEGV the agent until the crash-loop guard stops it     (asks first)
#   Scripts/validate-lifecycle.sh log [MIN]  agent unified log of the last MIN minutes (default 10), read-only
#
# Env: APP (default /Applications/Keyloom.app). Nothing here launches Keyloom, grants permissions or types text;
# every state-changing action is behind an explicit "yes" prompt. Never run from an automated agent.
set -eu

APP=${APP:-/Applications/Keyloom.app}
AGENT="$APP/Contents/Library/LoginItems/KeyloomAgent.app"
K="$APP/Contents/MacOS/keyloom"
UIDN=$(id -u)
JOB="gui/$UIDN/com.keyloom.agent"
LOGIN_JOB="gui/$UIDN/com.keyloom.agent.login"
SUP="$HOME/Library/Application Support/Keyloom"

# Prints KEY from `launchctl print` output ("state", "pid", "runs", "last exit code"; which "last …" keys appear varies).
field() { printf '%s\n' "$1" | sed -n "s/^[[:space:]]*$2 = //p" | head -1; }

confirm() {
  printf '%s\nType "yes" to continue: ' "$1"
  read -r answer || answer=
  [ "$answer" = yes ]
}

agent_pid() { pgrep -x KeyloomAgent | head -1 || true; }

job_line() { # $1 label, $2 target
  if out=$(launchctl print "$2" 2>/dev/null); then
    printf '  %-26s state=%s pid=%s runs=%s last-exit=%s\n' "$1" "$(field "$out" state)" "$(field "$out" pid)" \
      "$(field "$out" runs)" "$(field "$out" 'last exit code')$(field "$out" 'last terminating signal')$(field "$out" 'last exit reason')"
  else
    printf '  %-26s not loaded\n' "$1"
  fi
}

status() {
  echo "== Keyloom lifecycle status ($(date '+%Y-%m-%d %H:%M:%S'))"
  echo "app: $APP"
  [ -d "$APP" ] || echo "  WARNING: app not found (set APP=…)"
  echo "launchd:"
  job_line com.keyloom.agent "$JOB"
  job_line com.keyloom.agent.login "$LOGIN_JOB"
  pids=$(pgrep -x KeyloomAgent | tr '\n' ' ' || true)
  n=$(printf '%s' "$pids" | wc -w | tr -d ' ')
  echo "processes: KeyloomAgent x$n ${pids:+(pids $pids)}"
  if [ "$n" -gt 1 ]; then echo "  WARNING: more than one KeyloomAgent process"; fi
  if [ -x "$K" ]; then
    echo "bundled CLI (agent status):"
    "$K" agent status 2>&1 | sed 's/^/  /' || true
  else
    echo "bundled CLI: not found at $K"
  fi
  echo "state files ($SUP):"
  for f in agent-paused agent-crash-loop input-monitoring-requested agent.lock; do
    if [ -e "$SUP/$f" ]; then echo "  $f: present"; else echo "  $f: absent"; fi
  done
  if [ -f "$SUP/agent-starts" ]; then
    now=$(date +%s)
    echo "  agent-starts (launchd starts, seconds ago; 5 within 120 s = crash loop):"
    while read -r t; do if [ -n "$t" ]; then echo "    $(( now - ${t%.*} ))"; fi; done < "$SUP/agent-starts"
  else
    echo "  agent-starts: absent"
  fi
  db=$(launchctl getenv KEYLOOM_DB || true)
  echo "KEYLOOM_DB: launchd=${db:-(unset)} shell=${KEYLOOM_DB:-(unset)}"
  # The window server records which process holds Secure Input (expansion is silent while it's on).
  sip=$(ioreg -l -w 0 2>/dev/null | LC_ALL=C sed -n 's/.*"kCGSSessionSecureInputPID"=\([0-9]*\).*/\1/p' | head -1)
  if [ -n "$sip" ] && [ "$sip" != 0 ]; then
    echo "Secure Input: ON, held by pid $sip ($(ps -o comm= -p "$sip" 2>/dev/null || echo '?'))"
  else
    echo "Secure Input: off"
  fi
  if [ -d "$AGENT" ]; then
    codesign -dv --verbose=4 "$AGENT" 2>&1 | grep -E '^(CDHash|CodeDirectory)' | sed 's/^/agent signature: /'
  fi
}

wait_for_new_pid() { # $1 old pid, $2 seconds
  i=0
  while [ "$i" -lt "$2" ]; do
    p=$(agent_pid)
    if [ -n "$p" ] && [ "$p" != "$1" ]; then echo "$p"; return 0; fi
    sleep 1; i=$((i + 1))
  done
  return 1
}

kill9() {
  pid=$(agent_pid)
  [ -n "$pid" ] || { echo "agent not running"; exit 1; }
  confirm "Send SIGKILL to KeyloomAgent pid $pid (launchd should restart it within ~10 s)?" || { echo "skipped"; return 0; }
  kill -9 "$pid"
  if new=$(wait_for_new_pid "$pid" 30); then echo "restarted: pid $new"; else echo "NOT restarted within 30 s"; fi
  status
}

crash_loop() {
  pid=$(agent_pid)
  [ -n "$pid" ] || { echo "agent not running: start it with \"$K\" agent start first (that start counts as start 1)"; exit 1; }
  cat <<EOF
Crash-loop test (P2-10). Sends SIGSEGV to the running agent and waits for each launchd restart (ThrottleInterval 10 s).
The agent's own manual/launchd start counts as start 1; after the 4th kill the 5th start within 120 s should exit 0,
write agent-crash-loop and stay stopped. Crash reports are written to ~/Library/Logs/DiagnosticReports.
Afterwards "$K" agent start clears the state.
EOF
  confirm "Run it now?" || { echo "skipped"; return 0; }
  k=1
  while [ "$k" -le 5 ]; do
    pid=$(agent_pid)
    if [ -z "$pid" ]; then echo "no agent process before kill $k: stopped"; break; fi
    echo "kill $k: SIGSEGV pid $pid"
    kill -SEGV "$pid"
    if new=$(wait_for_new_pid "$pid" 25); then
      echo "  restarted as pid $new"
      sleep 2 # let the new start pass the crash-loop check before deciding
      [ -n "$(agent_pid)" ] || echo "  ...and exited (crash-loop guard)"
    else
      echo "  not restarted within 25 s"
    fi
    k=$((k + 1))
  done
  status
  [ -e "$SUP/agent-crash-loop" ] && echo "RESULT: agent-crash-loop present (expected)" || echo "RESULT: agent-crash-loop ABSENT"
}

show_log() {
  log show --last "${1:-10}m" --style compact --predicate 'subsystem == "com.keyloom.agent"' 2>/dev/null | tail -100
}

pause() { printf '\n-- %s\n   Press Return when done (Ctrl-C to quit). ' "$1"; read -r _ || true; status; }

guide() {
  cat <<EOF
Guided lifecycle steps (docs/development/testing.md). This script changes nothing by itself here; it shows the
status after each step. Before every expansion check, confirm that the frontmost window is the test document.
EOF
  status
  pause "5a Manual start: run  \"$K\" agent stop  then  \"$K\" agent start ; check ;klt expands"
  pause "5b Login start on:  \"$K\" agent enable ; log out and back in, rerun this script (status) after login"
  pause "5c Login start off: \"$K\" agent disable ; log out and in: agent must NOT be running; then  \"$K\" agent start"
  pause "5d Pause in the menu bar; \"$K\" agent restart ; expect agent-paused present and ;klt not expanding; then Resume"
  echo; if confirm "5e kill -9 test now?"; then kill9; else echo "skipped 5e kill -9"; fi
  pause "5f Second instance:  open -n \"$AGENT\"  (expect it to exit 0; one expansion per shortcut)"
  echo; if confirm "5g crash-loop test now?"; then crash_loop; else echo "skipped 5g"; fi
  pause "5h Type ;kl, sleep the Mac, wake, type t (no expansion), then ;klt (expands). Repeat with Ctrl-Cmd-Q lock"
  pause "5i-5k Keyboard layout (German), dead keys (US International), input method (Japanese Romaji)"
  pause "5l Turn KeyloomAgent's Post events switch OFF: ;klt types nothing, agent keeps running; switch ON: expands"
  pause "5m Turn Input Monitoring OFF; \"$K\" agent restart ; expect last-exit 77 and runs not growing; switch ON; agent start"
  echo "Done. Record results in docs/development/testing.md ("Validation status")."
}

case "${1:-status}" in
  status) status ;;
  guide) guide ;;
  kill9) kill9 ;;
  crash-loop) crash_loop ;;
  log) show_log "${2:-10}" ;;
  -h|--help|help) sed -n '2,12p' "$0" | sed 's/^# \{0,1\}//' ;;
  *) echo "unknown command: $1 (try --help)" >&2; exit 2 ;;
esac
