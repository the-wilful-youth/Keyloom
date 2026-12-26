#!/bin/sh
# Database concurrency stress (VALIDATION_BACKLOG P1-11). Usage: Scripts/bench-db-concurrency.sh [writers=40]
# Against a throwaway database (never KEYLOOM_DB from the caller, never the real one): W parallel `keyloom add`,
# W/2 parallel edits of one snippet, W/4 parallel deletes, then PRAGMA integrity_check and a count check.
# Expected: every add succeeds; exactly one edit wins per revision (the rest exit 4 = conflict, no lost update);
# deletes succeed or exit 3; integrity ok; live count = seeded + W - deleted. Needs no permission, launches nothing.
# Each CLI write posts com.keyloom.snippets.changed; a running agent on another database only stats its own file.
set -eu
cd "$(dirname "$0")/.."
W=${1:-40}; E=$((W / 2)); D=$((W / 4))
K=${KEYLOOM_CLI:-"$(swift build --show-bin-path)/keyloom"}
OUT=Benchmarks/results; mkdir -p "$OUT"; STAMP=$(date +%Y%m%d-%H%M%S); REPORT="$OUT/dbstress-$STAMP.md"
TMP=$(mktemp -d); trap 'rm -rf "$TMP"' EXIT
export KEYLOOM_DB="$TMP/db/keyloom.sqlite3"
"$K" add --shortcut ';target' --content 'edit target' >/dev/null
i=0; while [ $i -lt $D ]; do "$K" add --shortcut ";del$i" --content "to delete $i" >/dev/null; i=$((i + 1)); done
SEEDED=$((D + 1))

T0=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')
i=0; while [ $i -lt $W ]; do ( "$K" add --shortcut ";par$i" --content "parallel $i" >/dev/null 2>&1; echo $? > "$TMP/add.$i" ) & i=$((i + 1)); done
i=0; while [ $i -lt $E ]; do ( "$K" edit ';target' --content "edit $i" >/dev/null 2>&1; echo $? > "$TMP/edit.$i" ) & i=$((i + 1)); done
i=0; while [ $i -lt $D ]; do ( "$K" delete ";del$i" >/dev/null 2>&1; echo $? > "$TMP/del.$i" ) & i=$((i + 1)); done
wait
T1=$(perl -MTime::HiRes=time -e 'printf "%.3f", time')

codes() { cat "$TMP"/$1.* 2>/dev/null | sort | uniq -c | awk '{printf "%s×exit%s ", $1, $2}'; }
ok() { grep -lx 0 "$TMP"/$1.* 2>/dev/null | wc -l | tr -d ' '; }
ADDS=$(ok add); DELS=$(ok del)
INTEGRITY=$(sqlite3 "$KEYLOOM_DB" 'PRAGMA integrity_check;' 2>&1 | tr '\n' ' ')
LIVE=$("$K" status | awk '/snippets:/{print $2}')
EXPECT=$((SEEDED + ADDS - DELS))
CONTENT=$("$K" show ';target' 2>/dev/null | grep -c 'edit [0-9]' || true)
PASS=yes
[ "$ADDS" = "$W" ] || PASS=no
[ "$(ok edit)" -ge 1 ] || PASS=no
[ "$INTEGRITY" = "ok " ] || PASS=no
[ "$LIVE" = "$EXPECT" ] || PASS=no
{
  echo "# Database concurrency stress ($STAMP)"
  echo
  echo "- $W adds, $E edits of one snippet, $D deletes, all in parallel; $(echo "$T1 - $T0" | bc) s wall"
  echo "- add: $(codes add)"
  echo "- edit: $(codes edit)(conflicts exit 4 are expected; ≥ 1 must be exit 0)"
  echo "- delete: $(codes del)"
  echo "- integrity_check: $INTEGRITY"
  echo "- live snippets: $LIVE (expected $EXPECT = $SEEDED seeded + $ADDS added - $DELS deleted); target holds an edited body: $CONTENT"
  echo; echo "DBSTRESS_RESULT pass=$PASS adds_ok=$ADDS/$W edits_ok=$(ok edit)/$E deletes_ok=$DELS/$D integrity=$INTEGRITY"
} > "$REPORT"
cat "$REPORT"
echo "Report: $REPORT"
