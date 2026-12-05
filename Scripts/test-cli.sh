#!/bin/sh
# End-to-end CLI check against a throwaway database (never touches the real one).
set -u
cd "$(dirname "$0")/.."
swift build --product keyloom >/dev/null || exit 1
K="$(swift build --show-bin-path)/keyloom"
TMP=$(mktemp -d); export KEYLOOM_DB="$TMP/db/keyloom.sqlite3"
trap 'rm -rf "$TMP"' EXIT
FAIL=0
expect() { # expect <exit-code> <description> <command...>
  want=$1; what=$2; shift 2
  out=$("$@" 2>&1); got=$?
  if [ "$got" = "$want" ]; then echo "ok   $what"; else echo "FAIL $what (exit $got, want $want): $out"; FAIL=1; fi
}
expect 0 "add immediate"              "$K" add --shortcut /sig --name Signature --content 'Best,\nAnu' --folder Work
expect 0 "add delimiter + emoji"      "$K" add --shortcut brb --content 'be right back ☕️' --trigger delimiter
printf 'line 1\nline 2\n' | expect 0 "add multiline from stdin" "$K" add --shortcut /ml --content -
expect 4 "duplicate rejected"         "$K" add --shortcut /sig --content x
expect 4 "unreachable rejected"       "$K" add --shortcut /s --content x
expect 4 "whitespace shortcut"        "$K" add --shortcut 'a b' --content x
expect 2 "missing content"            "$K" add --shortcut /x
expect 2 "unknown option"             "$K" list --bogus
expect 2 "unknown command"            "$K" frobnicate
expect 0 "list"                       "$K" list
expect 0 "show by shortcut"           "$K" show /sig
"$K" show /ml | grep -q '^line 2$' && echo "ok   multiline content preserved" || { echo "FAIL multiline"; FAIL=1; }
expect 3 "show missing"               "$K" show /nope
expect 0 "edit"                       "$K" edit /sig --content 'Regards'
expect 2 "edit without changes"       "$K" edit /sig
expect 0 "disable"                    "$K" disable /sig
expect 0 "enable"                     "$K" enable /sig
"$K" search REGARDS | grep -q /sig && echo "ok   search" || { echo "FAIL search"; FAIL=1; }
expect 0 "export"                     "$K" export "$TMP/out.json"
[ "$(stat -f %Lp "$TMP/out.json")" = 600 ] && echo "ok   export is 0600" || { echo "FAIL export mode"; FAIL=1; }
[ "$(stat -f %Lp "$KEYLOOM_DB")" = 600 ] && echo "ok   database is 0600" || { echo "FAIL db mode"; FAIL=1; }
expect 0 "delete"                     "$K" delete /sig
expect 4 "import dry-run reports id clash" "$K" import --dry-run "$TMP/out.json"
expect 4 "import conflicting ids"     "$K" import "$TMP/out.json"
echo '{"format":"keyloom","version":1,"snippets":[{"shortcut":"/j","content":"json"}]}' > "$TMP/min.json"
expect 0 "import dry-run ok"          "$K" import --dry-run "$TMP/min.json"
"$K" show /j >/dev/null 2>&1 && { echo "FAIL dry-run imported"; FAIL=1; } || echo "ok   dry-run changed nothing"
expect 0 "import minimal"             "$K" import "$TMP/min.json"
echo 'nope' > "$TMP/bad.json"
expect 4 "import invalid json"        "$K" import "$TMP/bad.json"
expect 0 "status"                     "$K" status
expect 0 "reload (no wait)"           "$K" reload
expect 0 "help"                       "$K" help
expect 0 "add template"               "$K" add --shortcut /tpl --content 'Hi {var:name|there}' --template
expect 4 "invalid template rejected"  "$K" add --shortcut /badt --content 'Hi {nope}' --template
expect 0 "move to folder via edit"    "$K" edit /tpl --folder Templates
expect 2 "agent: unknown action"      "$K" agent bogus
expect 1 "agent enable needs bundle"  "$K" agent enable
head -c 8192 /dev/urandom > "$KEYLOOM_DB"
expect 5 "corrupt database detected"  "$K" list
expect 5 "doctor reports corruption"  "$K" doctor
expect 0 "doctor --repair"            "$K" doctor --repair
ls "$TMP/db" | grep -q corrupt- && echo "ok   damaged file kept aside" || { echo "FAIL damaged file not kept"; FAIL=1; }
expect 0 "usable after repair"        "$K" list
exit $FAIL
