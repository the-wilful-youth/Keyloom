#!/bin/sh
# End-to-end CLI check against a throwaway database (never touches the real one).
set -u
cd "$(dirname "$0")/.."
# KEYLOOM_SCRATCH=/path builds in a separate scratch directory (parallel builds); default: .build.
set -- ${KEYLOOM_SCRATCH:+--scratch-path "$KEYLOOM_SCRATCH"}
swift build "$@" --product keyloom >/dev/null || exit 1
K="$(swift build "$@" --show-bin-path)/keyloom"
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
expect 0 "add with escapes"           "$K" add --shortcut /esc --content 'C:\\new\\tools\q|a\tb'
"$K" show /esc | grep -qxF 'C:\new\tools\q|a	b' && echo "ok   --content escapes decoded" || { echo "FAIL --content escapes"; FAIL=1; }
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
expect 2 "reload --wait nan"          "$K" reload --wait nan
expect 2 "reload --wait negative"     "$K" reload --wait -5
expect 0 "help"                       "$K" help
expect 0 "add template"               "$K" add --shortcut /tpl --content 'Hi {var:name|there}' --template
expect 4 "invalid template rejected"  "$K" add --shortcut /badt --content 'Hi {nope}' --template
expect 0 "move to folder via edit"    "$K" edit /tpl --folder Templates
# folders, move
expect 0 "folder add"                 "$K" folder add Archive
expect 4 "folder add duplicate"       "$K" folder add archive
expect 0 "folder list"                "$K" folder list
expect 0 "move to folder"             "$K" move /tpl Archive
"$K" show /tpl | grep -q '^folder: *Archive$' && echo "ok   move applied" || { echo "FAIL move"; FAIL=1; }
expect 3 "move to missing folder"     "$K" move /tpl Nowhere
expect 0 "move --unfiled"             "$K" move /tpl --unfiled
expect 2 "move usage"                 "$K" move /tpl
expect 0 "folder rename"              "$K" folder rename Archive Old
expect 3 "folder rename missing"      "$K" folder rename Archive X
expect 0 "folder delete"              "$K" folder delete Old
expect 2 "folder usage"               "$K" folder bogus
# variables, counters
expect 0 "var set"                    "$K" var set name 'Ann Lee'
"$K" var list | grep -q 'Ann Lee' && echo "ok   var list" || { echo "FAIL var list"; FAIL=1; }
expect 4 "var invalid name"           "$K" var set '1bad' x
expect 0 "var unset"                  "$K" var unset name
expect 3 "var unset missing"          "$K" var unset name
expect 0 "counter set"                "$K" counter set invoice 41
"$K" counter list | grep -q 'invoice *41' && echo "ok   counter list" || { echo "FAIL counter list"; FAIL=1; }
expect 2 "counter set non-number"     "$K" counter set invoice x
expect 0 "counter reset"              "$K" counter reset invoice
expect 3 "counter reset missing"      "$K" counter reset invoice
# template check
expect 0 "template check ref"         "$K" template check /tpl
printf 'Hi\n{nope}' > "$TMP/t.txt"
"$K" template check --file "$TMP/t.txt" 2>&1 | grep -q 'line 2, column 1' && echo "ok   template error has line/column" || { echo "FAIL template location"; FAIL=1; }
expect 4 "template check invalid"     "$K" template check --file "$TMP/t.txt"
expect 3 "template check missing ref" "$K" template check /nope
expect 2 "template usage"             "$K" template bogus
# adapters
printf 'shortcut,content,folder\n/c1,"a, ""b""",Imported\n/c2,"two\nlines",\n' > "$TMP/in.csv"
expect 0 "import csv dry-run"         "$K" import --dry-run "$TMP/in.csv"
expect 0 "import csv"                 "$K" import "$TMP/in.csv"
"$K" show /c1 | grep -q '^a, "b"$' && echo "ok   csv quoting preserved" || { echo "FAIL csv content"; FAIL=1; }
printf 'shortcut,content\n/ok1,x\na b,x\n' > "$TMP/bad.csv"
expect 4 "import csv invalid record"  "$K" import "$TMP/bad.csv"
"$K" show /ok1 >/dev/null 2>&1 && { echo "FAIL partial csv import"; FAIL=1; } || echo "ok   invalid record imports nothing"
expect 0 "import --skip-invalid"      "$K" import --skip-invalid "$TMP/bad.csv"
printf 'shortcut,content\n/x,"open\n' > "$TMP/broken.csv"
expect 4 "import malformed csv"       "$K" import "$TMP/broken.csv"
printf 'shortcut\tcontent\n/t1\ttab\n' > "$TMP/in.tsv"
expect 0 "import tsv"                 "$K" import "$TMP/in.tsv"
cat > "$TMP/base.yml" <<'YAML'
matches:
  - trigger: ":esp"
    replace: "Today is {{d}}$|$"
    vars:
      - name: d
        type: date
        params:
          format: "%Y-%m-%d"
  - trigger: ":sh"
    replace: "{{out}}"
    vars:
      - name: out
        type: shell
        params:
          cmd: "echo hi"
YAML
"$K" import "$TMP/base.yml" 2>&1 | grep -q 'plain text' && echo "ok   espanso unmappable warned" || { echo "FAIL espanso warning"; FAIL=1; }
"$K" show :esp | grep -q '{date:yyyy-MM-dd}{cursor}' && echo "ok   espanso date mapped" || { echo "FAIL espanso mapping"; FAIL=1; }
"$K" show :sh | grep -q '^{{out}}$' && echo "ok   espanso original kept" || { echo "FAIL espanso plain"; FAIL=1; }
cat > "$TMP/repl.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><array><dict><key>phrase</key><string>On my way!</string><key>shortcut</key><string>omw</string></dict></array></plist>
PLIST
expect 0 "import macos plist"         "$K" import "$TMP/repl.plist"
expect 4 "import textblaze refused"   "$K" import --format textblaze "$TMP/min.json"
expect 2 "import bad format"          "$K" import --format bogus "$TMP/min.json"
echo 'hello' > "$TMP/what.txt"
expect 4 "import undetectable"        "$K" import "$TMP/what.txt"
expect 0 "export csv"                 "$K" export --format csv "$TMP/out.csv"
[ "$(stat -f %Lp "$TMP/out.csv")" = 600 ] && echo "ok   csv export is 0600" || { echo "FAIL csv export mode"; FAIL=1; }
expect 0 "export overwrites"          "$K" export --format csv "$TMP/out.csv"
printf 'shortcut,content,template\n/clip,"{clipboard}",true\n' > "$TMP/clip.csv"
"$K" import --dry-run "$TMP/clip.csv" | grep -q 'reads the clipboard' && echo "ok   import flags clipboard templates" || { echo "FAIL clipboard note"; FAIL=1; }
head -1 "$TMP/out.csv" | grep -q '^shortcut,content,name,folder,description,trigger,template,enabled' && echo "ok   csv header" || { echo "FAIL csv header"; FAIL=1; }
expect 2 "export bad format"          "$K" export --format xml
# variable flags, archive v2 export/import
expect 0 "var set --sensitive"        "$K" var set apikey s3cret --sensitive
"$K" var list | grep 'apikey' | grep -q 'sensitive' && echo "ok   var flags listed" || { echo "FAIL var flags"; FAIL=1; }
"$K" var list | grep -q 's3cret' && { echo "FAIL sensitive value shown"; FAIL=1; } || echo "ok   sensitive value masked"
expect 0 "var set keeps flags"        "$K" var set apikey s3cret2 --synced
"$K" var list | grep apikey | grep -q 'synced,sensitive' && echo "ok   flags kept and added" || { echo "FAIL flag merge"; FAIL=1; }
expect 2 "var set exclusive flags"    "$K" var set apikey x --synced --no-synced
expect 0 "var set plain"              "$K" var set city Pune
expect 0 "counter for export"         "$K" counter set inv 7
expect 0 "export selective"           "$K" export "$TMP/sel.json" --snippets /c1 :esp --variables city --counters
grep -q '"city"' "$TMP/sel.json" && grep -q '"inv"' "$TMP/sel.json" && ! grep -q 'apikey' "$TMP/sel.json" && ! grep -q '"/c2"' "$TMP/sel.json" \
  && echo "ok   selective export contents" || { echo "FAIL selective export"; FAIL=1; }
expect 3 "export unknown variable"    "$K" export "$TMP/x.json" --variables nope
expect 3 "export unknown snippet"     "$K" export "$TMP/x.json" --snippets /nope
expect 2 "export csv with variables"  "$K" export --format csv --variables city
expect 0 "export everything"          "$K" export "$TMP/all.json" --variables city apikey --counters
# backup and restore
expect 0 "backup"                     "$K" backup "$TMP/b.sqlite3"
[ "$(stat -f %Lp "$TMP/b.sqlite3")" = 600 ] && echo "ok   backup is 0600" || { echo "FAIL backup mode"; FAIL=1; }
expect 4 "backup refuses existing"    "$K" backup "$TMP/b.sqlite3"
expect 0 "backup --include-sensitive" "$K" backup "$TMP/b2.sqlite3" --include-sensitive
expect 0 "delete after backup"        "$K" delete /c1
expect 2 "restore needs --yes"        "$K" restore "$TMP/b.sqlite3" </dev/null
expect 3 "restore missing file"       "$K" restore "$TMP/none.sqlite3" --yes
expect 4 "restore non-database"       "$K" restore "$TMP/what.txt" --yes
expect 0 "restore --yes"              "$K" restore "$TMP/b.sqlite3" --yes
"$K" show /c1 >/dev/null 2>&1 && echo "ok   restore brought snippet back" || { echo "FAIL restore"; FAIL=1; }
"$K" var list | grep -q apikey && { echo "FAIL sensitive var in default backup"; FAIL=1; } || echo "ok   default backup omits sensitive"
ls "$TMP/db" | grep -q before-restore- && echo "ok   previous database kept" || { echo "FAIL before-restore copy"; FAIL=1; }
# import archive v2 opt-ins (fresh database)
SAVED_DB=$KEYLOOM_DB; export KEYLOOM_DB="$TMP/db2/keyloom.sqlite3"
"$K" import "$TMP/all.json" | grep -q 'not imported (pass --include-variables)' && echo "ok   variables not imported by default" || { echo "FAIL variables note"; FAIL=1; }
"$K" var list | grep -q city && { echo "FAIL variables imported without opt-in"; FAIL=1; } || echo "ok   no variables without opt-in"
export KEYLOOM_DB="$TMP/db3/keyloom.sqlite3"
expect 0 "import --include-variables --include-counters" "$K" import --include-variables --include-counters "$TMP/all.json"
"$K" var list | grep -q 'city' && "$K" counter list | grep -q 'inv *7' && echo "ok   variables and counters imported" || { echo "FAIL opt-in import"; FAIL=1; }
export KEYLOOM_DB=$SAVED_DB
# exclusions
expect 0 "exclude add"                "$K" exclude add com.apple.Terminal Terminal
"$K" exclude list | grep -q 'com.apple.Terminal' && echo "ok   exclude list" || { echo "FAIL exclude list"; FAIL=1; }
expect 4 "exclude invalid id"         "$K" exclude add 'bad id'
expect 0 "exclude remove"             "$K" exclude remove com.apple.Terminal
expect 3 "exclude remove missing"     "$K" exclude remove com.apple.Terminal
expect 2 "exclude usage"              "$K" exclude bogus
# forms in template check
printf '{field:who|label=Customer|required} {select:p|Low|High}' > "$TMP/form.txt"
"$K" template check --file "$TMP/form.txt" | grep -q 'field: *who (text; required) — Customer' && echo "ok   template check lists fields" || { echo "FAIL fields"; FAIL=1; }
expect 0 "export --help"              "$K" export --help
"$K" export --help | grep -q 'formulas' && echo "ok   export help warns about formulas" || { echo "FAIL export help"; FAIL=1; }
KEYLOOM_LOGIN_START=1 "$K" version | grep -q keyloom && echo "ok   login-start marker ignored outside launchd" || { echo "FAIL S-11"; FAIL=1; }
# sync: two databases through a temp folder; KEYLOOM_SYNC_KEYSTORE (debug builds only) keeps keys out of the Keychain
SAVED_DB=$KEYLOOM_DB; mkdir -p "$TMP/syncdir"
export KEYLOOM_DB="$TMP/sa/keyloom.sqlite3" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-a.json"
expect 0 "sync status (not set up)"   "$K" sync status
expect 1 "sync now before setup"      "$K" sync now
expect 3 "sync setup missing folder"  "$K" sync setup "$TMP/nowhere"
PW='correct horse battery'; PW2='a brand new password'
echo short | expect 4 "setup rejects a short password" "$K" sync setup "$TMP/syncdir"
echo "$PW" | expect 0 "sync setup (password on stdin)" "$K" sync setup "$TMP/syncdir" --name "Mac A"
[ -f "$TMP/syncdir/keyloom-sync/v1/sync-key" ] && echo "ok   key file in the sync folder" || { echo "FAIL no key file"; FAIL=1; }
grep -qF "$PW" "$TMP/syncdir/keyloom-sync/v1/sync-key" "$TMP/keys-a.json" && { echo "FAIL password stored"; FAIL=1; } || echo "ok   password never stored"
expect 4 "sync setup twice"           "$K" sync setup "$TMP/syncdir"
"$K" sync status | grep -q '^password: *set$' && echo "ok   status shows the password is set" || { echo "FAIL status password"; FAIL=1; }
[ "$(stat -f %Lp "$TMP/sa/sync.json")" = 600 ] && echo "ok   sync.json is 0600" || { echo "FAIL sync.json mode"; FAIL=1; }
expect 0 "add on A"                   "$K" add --shortcut /sync1 --content 'from A'
expect 0 "sync now on A"              "$K" sync now
export KEYLOOM_DB="$TMP/sb/keyloom.sqlite3" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-b.json"
expect 3 "join a folder without a group" "$K" sync join "$TMP"
echo 'not the password' | expect 4 "join with wrong password" "$K" sync join "$TMP/syncdir"
echo "$PW" | expect 0 "join with password on stdin" "$K" sync join "$TMP/syncdir" --name "Mac B"
expect 0 "sync now on B"              "$K" sync now
"$K" show /sync1 | grep -q '^from A$' && echo "ok   snippet synced A → B" || { echo "FAIL sync A→B"; FAIL=1; }
expect 0 "edit on B"                  "$K" edit /sync1 --content 'from B'
expect 0 "sync now on B (push)"       "$K" sync now
"$K" sync devices | grep -q 'Mac A' && echo "ok   devices lists peer" || { echo "FAIL devices"; FAIL=1; }
export KEYLOOM_DB="$TMP/sa/keyloom.sqlite3" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-a.json"
expect 0 "sync now on A (pull)"       "$K" sync now
"$K" show /sync1 | grep -q '^from B$' && echo "ok   edit synced B → A" || { echo "FAIL sync B→A"; FAIL=1; }
expect 0 "sync conflicts"             "$K" sync conflicts
expect 3 "resolve missing conflict"   "$K" sync resolve abcd1234 keep-local
expect 2 "resolve bad resolution"     "$K" sync resolve abcd1234 keep-neither
expect 3 "remove unknown device"      "$K" sync remove-device nope
B_ID=$("$K" sync devices | grep 'Mac B' | awk '{print $1}')
[ -n "$B_ID" ] && echo "ok   peer id found" || { echo "FAIL peer id"; FAIL=1; }
"$K" sync remove-device "$B_ID" | grep -q 'change-password' && echo "ok   remove-device points to change-password" || { echo "FAIL remove-device"; FAIL=1; }
printf '%s\n' "$PW2" | expect 0 "change-password"   "$K" sync change-password
export KEYLOOM_DB="$TMP/sb/keyloom.sqlite3" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-b.json"
expect 4 "B asks for the new password" "$K" sync now
echo "$PW" | expect 4 "unlock with the old password" "$K" sync unlock
echo "$PW2" | expect 0 "unlock with the new password" "$K" sync unlock
expect 0 "sync now on B after unlock" "$K" sync now
export KEYLOOM_DB="$TMP/sa/keyloom.sqlite3" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-a.json"
expect 0 "sync disable --forget-key"  "$K" sync disable --forget-key
[ -e "$TMP/keys-a.json" ] && { echo "FAIL key not forgotten"; FAIL=1; } || echo "ok   key forgotten"
expect 1 "sync now after disable"     "$K" sync now
expect 2 "sync usage"                 "$K" sync bogus
unset KEYLOOM_SYNC_KEYSTORE; export KEYLOOM_DB=$SAVED_DB
expect 2 "agent: unknown action"      "$K" agent bogus
expect 1 "agent enable needs bundle"  "$K" agent enable
# read-only commands never create, migrate or write the database (hand-built v1 file; sha256 + mtime + directory listing)
SAVED_DB=$KEYLOOM_DB; export KEYLOOM_DB="$TMP/v1/keyloom.sqlite3" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-v1.json"
mkdir -p "$TMP/v1" "$TMP/v1out"
sqlite3 "$KEYLOOM_DB" <<'SQL'
CREATE TABLE snippets (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, shortcut TEXT NOT NULL, content TEXT NOT NULL, description TEXT,
  folder TEXT, trigger TEXT NOT NULL DEFAULT 'immediate' CHECK (trigger IN ('immediate','delimiter')),
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)), created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,
  revision INTEGER NOT NULL DEFAULT 1, device_id TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))) STRICT;
CREATE UNIQUE INDEX snippets_live_shortcut ON snippets(shortcut) WHERE deleted = 0;
CREATE INDEX snippets_live_folder ON snippets(folder) WHERE deleted = 0;
CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;
INSERT INTO meta VALUES ('device_id', 'v1device');
INSERT INTO snippets VALUES ('11111111-1111-1111-1111-111111111111', 'Sig', ';sig', 'Best, Ann {date}', NULL, 'Work', 'immediate', 1, 1000, 2000, 3, 'v1device', 0);
PRAGMA user_version = 1;
SQL
fp() { shasum -a 256 "$KEYLOOM_DB" | cut -d' ' -f1; stat -f %m "$KEYLOOM_DB"; ls -a "$TMP/v1"; }
V1=$(fp)
ro() { # ro <description> <command...>: any exit code; the database must be byte-for-byte unchanged
  what=$1; shift
  "$@" >/dev/null 2>&1 </dev/null
  [ "$(fp)" = "$V1" ] && echo "ok   read-only on v1: $what" || { echo "FAIL $what changed the v1 database"; FAIL=1; }
}
ro "list"               "$K" list
ro "list --folder"      "$K" list --folder Work
ro "show"               "$K" show ';sig'
ro "search"             "$K" search ann
ro "status"             "$K" status
ro "doctor"             "$K" doctor
ro "export keyloom"     "$K" export "$TMP/v1out/e.json"
ro "export csv"         "$K" export --format csv "$TMP/v1out/e.csv"
ro "export stdout"      "$K" export
ro "backup"             "$K" backup "$TMP/v1out/b.sqlite3"
ro "template check"     "$K" template check ';sig'
ro "var list"           "$K" var list
ro "counter list"       "$K" counter list
ro "exclude list"       "$K" exclude list
ro "folder list"        "$K" folder list
ro "sync status"        "$K" sync status
ro "sync devices"       "$K" sync devices
ro "sync conflicts"     "$K" sync conflicts
ro "import --dry-run"   "$K" import --dry-run "$TMP/min.json"
"$K" show ';sig' | grep -q '^folder: *Work$' && echo "ok   v1 folder read through the in-memory upgrade" || { echo "FAIL v1 folder"; FAIL=1; }
"$K" status | grep -q 'schema v1, upgraded to v3 by the next change' && echo "ok   status reports the file's schema" || { echo "FAIL status schema"; FAIL=1; }
[ "$(sqlite3 "$TMP/v1out/b.sqlite3" 'PRAGMA user_version')" = 1 ] && echo "ok   backup of v1 is a v1 copy" || { echo "FAIL backup schema"; FAIL=1; }
grep -q '"Work"' "$TMP/v1out/e.json" && echo "ok   export of v1 has its folder" || { echo "FAIL v1 export"; FAIL=1; }
expect 0 "write on v1 migrates"       "$K" add --shortcut ';new' --content x
KEPT=$(ls "$TMP/v1" | grep 'keyloom.sqlite3.before-v3-')
[ -n "$KEPT" ] && [ "$(sqlite3 "$TMP/v1/$KEPT" 'PRAGMA user_version')" = 1 ] && [ "$(stat -f %Lp "$TMP/v1/$KEPT")" = 600 ] \
  && echo "ok   migration kept the v1 original (0600)" || { echo "FAIL pre-migration copy"; FAIL=1; }
[ "$(sqlite3 "$KEYLOOM_DB" 'PRAGMA user_version')" = 3 ] && echo "ok   write path migrated to v3" || { echo "FAIL write migration"; FAIL=1; }
# missing database: read-only commands create neither the file nor its directory
export KEYLOOM_DB="$TMP/none/sub/keyloom.sqlite3"
expect 3 "list without a database"    "$K" list
"$K" status | grep -q 'no database yet' && echo "ok   status reports no database yet" || { echo "FAIL status no db"; FAIL=1; }
expect 0 "doctor without a database"  "$K" doctor
expect 3 "export without a database"  "$K" export
expect 0 "import --dry-run without a database" "$K" import --dry-run "$TMP/min.json"
[ ! -e "$TMP/none" ] && echo "ok   nothing created for a missing database" || { echo "FAIL read-only command created files"; FAIL=1; }
unset KEYLOOM_SYNC_KEYSTORE; export KEYLOOM_DB=$SAVED_DB
# Phase 10 security checks (Agent S)
# macOS Text Replacements: byte-for-byte copy of a real export (macOS 27.3, "property list.plist", 314 bytes)
printf '<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0">\n<array>\n\t<dict>\n\t\t<key>phrase</key>\n\t\t<string>Keyloom test phrase</string>\n\t\t<key>shortcut</key>\n\t\t<string>kltest</string>\n\t</dict>\n</array>\n</plist>\n' > "$TMP/property list.plist"
[ "$(wc -c < "$TMP/property list.plist" | tr -d ' ')" = 314 ] && echo "ok   macos fixture is 314 bytes" || { echo "FAIL macos fixture size"; FAIL=1; }
"$K" import --dry-run "$TMP/property list.plist" 2>&1 | grep -q 'would import 1 snippet(s), 0 folder(s), 0 warning(s), 0 skipped' && echo "ok   real macos export dry-run" || { echo "FAIL real macos dry-run"; FAIL=1; }
"$K" show kltest >/dev/null 2>&1 && { echo "FAIL macos dry-run imported"; FAIL=1; } || echo "ok   macos dry-run changed nothing"
expect 0 "import real macos export"   "$K" import "$TMP/property list.plist"
"$K" show kltest | grep -q '^trigger: *delimiter$' && "$K" show kltest | grep -q '^Keyloom test phrase$' && echo "ok   macos entry mapped exactly" || { echo "FAIL macos mapping"; FAIL=1; }
cat > "$TMP/dup.plist" <<'EOF2'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><array>
<dict><key>phrase</key><string>one</string><key>shortcut</key><string>kldup</string></dict>
<dict><key>phrase</key><string>two</string><key>shortcut</key><string>kldup</string></dict>
<dict><key>phrase</key><string>spaced</string><key>shortcut</key><string>on my way</string></dict>
</array></plist>
EOF2
expect 4 "macos rejected record fails import" "$K" import "$TMP/dup.plist"
expect 4 "macos duplicates fail even with --skip-invalid" "$K" import --skip-invalid "$TMP/dup.plist"
"$K" show kldup >/dev/null 2>&1 && { echo "FAIL duplicate partially imported"; FAIL=1; } || echo "ok   duplicates import nothing"
# failed real import against the temp DB leaves it unchanged
BEFORE=$("$K" list | wc -l)
printf 'shortcut,content\n/okz,fine\n/badz,"open\n' > "$TMP/trunc.csv"
expect 4 "truncated csv refused"      "$K" import "$TMP/trunc.csv"
[ "$("$K" list | wc -l)" = "$BEFORE" ] && echo "ok   failed import changed nothing" || { echo "FAIL failed import changed the database"; FAIL=1; }
# storage permissions and symlinks
[ "$(stat -f %Lp "$TMP/db")" = 700 ] && echo "ok   database directory is 0700" || { echo "FAIL db dir mode"; FAIL=1; }
[ "$(stat -f %Lp "$KEYLOOM_DB")" = 600 ] && echo "ok   database is 0600 (late check)" || { echo "FAIL db mode late"; FAIL=1; }
mkdir -p "$TMP/link"; ln -s "$KEYLOOM_DB" "$TMP/link/keyloom.sqlite3"
KEYLOOM_DB="$TMP/link/keyloom.sqlite3" "$K" list >/dev/null 2>&1 && { echo "FAIL symlinked database opened"; FAIL=1; } || echo "ok   symlinked database refused"
ln -s "$TMP/elsewhere.json" "$TMP/link/export.json"
expect 0 "export over a symlink"      "$K" export "$TMP/link/export.json"
[ ! -L "$TMP/link/export.json" ] && [ ! -e "$TMP/elsewhere.json" ] && [ "$(stat -f %Lp "$TMP/link/export.json")" = 600 ] && echo "ok   export replaced the symlink, didn't follow it" || { echo "FAIL export followed symlink"; FAIL=1; }
# secrets via stdin, not argv
printf 'tok-123\n' | expect 0 "var set from stdin" "$K" var set stdinsecret - --sensitive
"$K" var list | grep stdinsecret | grep -q '••••' && echo "ok   sensitive value masked in list" || { echo "FAIL sensitive mask"; FAIL=1; }
"$K" export --variables stdinsecret 2>/dev/null | grep -q '"stdinsecret" *: *"tok-123"' && echo "ok   stdin value stored exactly" || { echo "FAIL stdin value"; FAIL=1; }
head -c 8192 /dev/urandom > "$KEYLOOM_DB"
expect 5 "corrupt database detected"  "$K" list
expect 5 "doctor reports corruption"  "$K" doctor
expect 0 "doctor --repair"            "$K" doctor --repair
ls "$TMP/db" | grep -q corrupt- && echo "ok   damaged file kept aside" || { echo "FAIL damaged file not kept"; FAIL=1; }
expect 0 "usable after repair"        "$K" list
exit $FAIL
