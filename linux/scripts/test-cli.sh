#!/bin/sh
# End-to-end CLI check against a throwaway database (never touches the real one). Port of macos/Scripts/test-cli.sh.
# Runs the debug build (KEYLOOM_SYNC_KEYSTORE is honoured by debug builds only) with KEYLOOM_HOME in a temp directory,
# so the database, agent socket, state files and keyring stay inside it. POSIX sh; works on Linux and macOS.
set -u
cd "$(dirname "$0")/.." || exit 1
cargo build -q -p keyloom-cli || exit 1
K="${CARGO_TARGET_DIR:-$PWD/target}/debug/keyloom"
TMP=$(mktemp -d); export KEYLOOM_HOME="$TMP/home" KEYLOOM_DB="$TMP/db/keyloom.db"
unset KEYLOOM_SYNC_KEYSTORE
trap 'rm -rf "$TMP"' EXIT
mode() { stat -c %a "$1" 2>/dev/null || stat -f %Lp "$1"; }     # permission bits (GNU, then BSD stat)
mtime() { stat -c %Y "$1" 2>/dev/null || stat -f %m "$1"; }
exists() { [ -e "$1" ]; }  # exists <glob>: an unmatched glob stays literal and doesn't exist
sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1; }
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
if "$K" show /ml | grep -q '^line 2$'; then echo "ok   multiline content preserved"; else echo "FAIL multiline"; FAIL=1; fi
expect 3 "show missing"               "$K" show /nope
expect 0 "add with escapes"           "$K" add --shortcut /esc --content 'C:\\new\\tools\q|a\tb'
if "$K" show /esc | grep -qxF 'C:\new\tools\q|a	b'; then echo "ok   --content escapes decoded"; else echo "FAIL --content escapes"; FAIL=1; fi
expect 0 "edit"                       "$K" edit /sig --content 'Regards'
expect 2 "edit without changes"       "$K" edit /sig
expect 0 "disable"                    "$K" disable /sig
expect 0 "enable"                     "$K" enable /sig
if "$K" search REGARDS | grep -q /sig; then echo "ok   search"; else echo "FAIL search"; FAIL=1; fi
expect 0 "export"                     "$K" export "$TMP/out.json"
if [ "$(mode "$TMP/out.json")" = 600 ]; then echo "ok   export is 0600"; else echo "FAIL export mode"; FAIL=1; fi
if [ "$(mode "$KEYLOOM_DB")" = 600 ]; then echo "ok   database is 0600"; else echo "FAIL db mode"; FAIL=1; fi
expect 0 "delete"                     "$K" delete /sig
expect 4 "import dry-run reports id clash" "$K" import --dry-run "$TMP/out.json"
expect 4 "import conflicting ids"     "$K" import "$TMP/out.json"
echo '{"format":"keyloom","version":1,"snippets":[{"shortcut":"/j","content":"json"}]}' > "$TMP/min.json"
expect 0 "import dry-run ok"          "$K" import --dry-run "$TMP/min.json"
if "$K" show /j >/dev/null 2>&1; then echo "FAIL dry-run imported"; FAIL=1; else echo "ok   dry-run changed nothing"; fi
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
if "$K" show /tpl | grep -q '^folder: *Archive$'; then echo "ok   move applied"; else echo "FAIL move"; FAIL=1; fi
expect 3 "move to missing folder"     "$K" move /tpl Nowhere
expect 0 "move --unfiled"             "$K" move /tpl --unfiled
expect 2 "move usage"                 "$K" move /tpl
expect 0 "folder rename"              "$K" folder rename Archive Old
expect 3 "folder rename missing"      "$K" folder rename Archive X
expect 0 "folder delete"              "$K" folder delete Old
expect 2 "folder usage"               "$K" folder bogus
# variables, counters
expect 0 "var set"                    "$K" var set name 'Ann Lee'
if "$K" var list | grep -q 'Ann Lee'; then echo "ok   var list"; else echo "FAIL var list"; FAIL=1; fi
expect 4 "var invalid name"           "$K" var set '1bad' x
expect 0 "var unset"                  "$K" var unset name
expect 3 "var unset missing"          "$K" var unset name
expect 0 "counter set"                "$K" counter set invoice 41
if "$K" counter list | grep -q 'invoice *41'; then echo "ok   counter list"; else echo "FAIL counter list"; FAIL=1; fi
expect 2 "counter set non-number"     "$K" counter set invoice x
expect 0 "counter reset"              "$K" counter reset invoice
expect 3 "counter reset missing"      "$K" counter reset invoice
# template check
expect 0 "template check ref"         "$K" template check /tpl
printf 'Hi\n{nope}' > "$TMP/t.txt"
if "$K" template check --file "$TMP/t.txt" 2>&1 | grep -q 'line 2, column 1'; then echo "ok   template error has line/column"; else echo "FAIL template location"; FAIL=1; fi
expect 4 "template check invalid"     "$K" template check --file "$TMP/t.txt"
expect 3 "template check missing ref" "$K" template check /nope
expect 2 "template usage"             "$K" template bogus
# adapters
printf 'shortcut,content,folder\n/c1,"a, ""b""",Imported\n/c2,"two\nlines",\n' > "$TMP/in.csv"
expect 0 "import csv dry-run"         "$K" import --dry-run "$TMP/in.csv"
expect 0 "import csv"                 "$K" import "$TMP/in.csv"
if "$K" show /c1 | grep -q '^a, "b"$'; then echo "ok   csv quoting preserved"; else echo "FAIL csv content"; FAIL=1; fi
printf 'shortcut,content\n/ok1,x\na b,x\n' > "$TMP/bad.csv"
expect 4 "import csv invalid record"  "$K" import "$TMP/bad.csv"
if "$K" show /ok1 >/dev/null 2>&1; then echo "FAIL partial csv import"; FAIL=1; else echo "ok   invalid record imports nothing"; fi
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
if "$K" import "$TMP/base.yml" 2>&1 | grep -q 'plain text'; then echo "ok   espanso unmappable warned"; else echo "FAIL espanso warning"; FAIL=1; fi
if "$K" show :esp | grep -q '{date:yyyy-MM-dd}{cursor}'; then echo "ok   espanso date mapped"; else echo "FAIL espanso mapping"; FAIL=1; fi
if "$K" show :sh | grep -q '^{{out}}$'; then echo "ok   espanso original kept"; else echo "FAIL espanso plain"; FAIL=1; fi
cat > "$TMP/repl.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><array><dict><key>phrase</key><string>On my way!</string><key>shortcut</key><string>omw</string></dict></array></plist>
PLIST
expect 0 "import macos plist"         "$K" import "$TMP/repl.plist"
expect 4 "import textblaze rejects a keyloom archive" "$K" import --format textblaze "$TMP/min.json"
echo '{"version":7,"folders":[{"name":"TB","snippets":[{"name":"Hi","shortcut":"/tbhi","type":"text","text":"Hello from Text Blaze"}]}]}' > "$TMP/tb.json"
expect 0 "import textblaze detected"  "$K" import "$TMP/tb.json"
if "$K" show /tbhi | grep -q 'Hello from Text Blaze'; then echo "ok   textblaze snippet imported"; else echo "FAIL textblaze snippet"; FAIL=1; fi
expect 2 "import bad format"          "$K" import --format bogus "$TMP/min.json"
echo 'hello' > "$TMP/what.txt"
expect 4 "import undetectable"        "$K" import "$TMP/what.txt"
expect 0 "export csv"                 "$K" export --format csv "$TMP/out.csv"
if [ "$(mode "$TMP/out.csv")" = 600 ]; then echo "ok   csv export is 0600"; else echo "FAIL csv export mode"; FAIL=1; fi
expect 0 "export overwrites"          "$K" export --format csv "$TMP/out.csv"
printf 'shortcut,content,template\n/clip,"{clipboard}",true\n' > "$TMP/clip.csv"
if "$K" import --dry-run "$TMP/clip.csv" | grep -q 'reads the clipboard'; then echo "ok   import flags clipboard templates"; else echo "FAIL clipboard note"; FAIL=1; fi
if head -1 "$TMP/out.csv" | grep -q '^shortcut,content,name,folder,description,trigger,template,enabled'; then echo "ok   csv header"; else echo "FAIL csv header"; FAIL=1; fi
expect 2 "export bad format"          "$K" export --format xml
# variable flags, archive v2 export/import
expect 0 "var set --sensitive"        "$K" var set apikey s3cret --sensitive
if "$K" var list | grep 'apikey' | grep -q 'sensitive'; then echo "ok   var flags listed"; else echo "FAIL var flags"; FAIL=1; fi
if "$K" var list | grep -q 's3cret'; then echo "FAIL sensitive value shown"; FAIL=1; else echo "ok   sensitive value masked"; fi
expect 0 "var set keeps flags"        "$K" var set apikey s3cret2 --synced
if "$K" var list | grep apikey | grep -q 'synced,sensitive'; then echo "ok   flags kept and added"; else echo "FAIL flag merge"; FAIL=1; fi
expect 2 "var set exclusive flags"    "$K" var set apikey x --synced --no-synced
expect 0 "var set plain"              "$K" var set city Pune
expect 0 "counter for export"         "$K" counter set inv 7
expect 0 "export selective"           "$K" export "$TMP/sel.json" --snippets /c1 :esp --variables city --counters
if grep -q '"city"' "$TMP/sel.json" && grep -q '"inv"' "$TMP/sel.json" && ! grep -q 'apikey' "$TMP/sel.json" && ! grep -q '"/c2"' "$TMP/sel.json"; then echo "ok   selective export contents"; else echo "FAIL selective export"; FAIL=1; fi
expect 3 "export unknown variable"    "$K" export "$TMP/x.json" --variables nope
expect 3 "export unknown snippet"     "$K" export "$TMP/x.json" --snippets /nope
expect 2 "export csv with variables"  "$K" export --format csv --variables city
expect 0 "export everything"          "$K" export "$TMP/all.json" --variables city apikey --counters
# backup and restore
expect 0 "backup"                     "$K" backup "$TMP/b.sqlite3"
if [ "$(mode "$TMP/b.sqlite3")" = 600 ]; then echo "ok   backup is 0600"; else echo "FAIL backup mode"; FAIL=1; fi
expect 4 "backup refuses existing"    "$K" backup "$TMP/b.sqlite3"
expect 0 "backup --include-sensitive" "$K" backup "$TMP/b2.sqlite3" --include-sensitive
expect 0 "delete after backup"        "$K" delete /c1
expect 2 "restore needs --yes"        "$K" restore "$TMP/b.sqlite3" </dev/null
expect 3 "restore missing file"       "$K" restore "$TMP/none.sqlite3" --yes
expect 4 "restore non-database"       "$K" restore "$TMP/what.txt" --yes
expect 0 "restore --yes"              "$K" restore "$TMP/b.sqlite3" --yes
if "$K" show /c1 >/dev/null 2>&1; then echo "ok   restore brought snippet back"; else echo "FAIL restore"; FAIL=1; fi
if "$K" var list | grep -q apikey; then echo "FAIL sensitive var in default backup"; FAIL=1; else echo "ok   default backup omits sensitive"; fi
if exists "$TMP/db"/*before-restore-*; then echo "ok   previous database kept"; else echo "FAIL before-restore copy"; FAIL=1; fi
# import archive v2 opt-ins (fresh database)
SAVED_DB=$KEYLOOM_DB; export KEYLOOM_DB="$TMP/db2/keyloom.db"
if "$K" import "$TMP/all.json" | grep -q 'not imported (pass --include-variables)'; then echo "ok   variables not imported by default"; else echo "FAIL variables note"; FAIL=1; fi
if "$K" var list | grep -q city; then echo "FAIL variables imported without opt-in"; FAIL=1; else echo "ok   no variables without opt-in"; fi
export KEYLOOM_DB="$TMP/db3/keyloom.db"
expect 0 "import --include-variables --include-counters" "$K" import --include-variables --include-counters "$TMP/all.json"
if "$K" var list | grep -q 'city' && "$K" counter list | grep -q 'inv *7'; then echo "ok   variables and counters imported"; else echo "FAIL opt-in import"; FAIL=1; fi
export KEYLOOM_DB="$SAVED_DB"
# exclusions
expect 0 "exclude add"                "$K" exclude add org.gnome.Terminal Terminal
if "$K" exclude list | grep -q 'org.gnome.Terminal'; then echo "ok   exclude list"; else echo "FAIL exclude list"; FAIL=1; fi
expect 4 "exclude invalid id"         "$K" exclude add 'bad id'
expect 0 "exclude remove"             "$K" exclude remove org.gnome.Terminal
expect 3 "exclude remove missing"     "$K" exclude remove org.gnome.Terminal
expect 2 "exclude usage"              "$K" exclude bogus
# forms in template check
printf '{field:who|label=Customer|required} {select:p|Low|High}' > "$TMP/form.txt"
if "$K" template check --file "$TMP/form.txt" | grep -q 'field: *who (text; required) — Customer'; then echo "ok   template check lists fields"; else echo "FAIL fields"; FAIL=1; fi
expect 0 "export --help"              "$K" export --help
if "$K" export --help | grep -q 'formulas'; then echo "ok   export help warns about formulas"; else echo "FAIL export help"; FAIL=1; fi
# S-11: the Mac login-start marker means nothing on Linux (systemd starts the agent); it must change nothing.
if KEYLOOM_LOGIN_START=1 "$K" version | grep -q keyloom; then echo "ok   login-start marker ignored"; else echo "FAIL S-11"; FAIL=1; fi
# sync: two databases through a temp folder; KEYLOOM_SYNC_KEYSTORE (debug builds only) keeps keys out of the Keychain
SAVED_DB=$KEYLOOM_DB; mkdir -p "$TMP/syncdir"
export KEYLOOM_DB="$TMP/sa/keyloom.db" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-a.json"
expect 0 "sync status (not set up)"   "$K" sync status
expect 1 "sync now before setup"      "$K" sync now
expect 3 "sync setup missing folder"  "$K" sync setup "$TMP/nowhere"
PW='correct horse battery'; PW2='a brand new password'
echo short | expect 4 "setup rejects a short password" "$K" sync setup "$TMP/syncdir"
echo "$PW" | expect 0 "sync setup (password on stdin)" "$K" sync setup "$TMP/syncdir" --name "Mac A"
if [ -f "$TMP/syncdir/keyloom-sync/v1/sync-key" ]; then echo "ok   key file in the sync folder"; else echo "FAIL no key file"; FAIL=1; fi
if grep -qF "$PW" "$TMP/syncdir/keyloom-sync/v1/sync-key" "$TMP/keys-a.json"; then echo "FAIL password stored"; FAIL=1; else echo "ok   password never stored"; fi
expect 4 "sync setup twice"           "$K" sync setup "$TMP/syncdir"
if "$K" sync status | grep -q '^password: *set$'; then echo "ok   status shows the password is set"; else echo "FAIL status password"; FAIL=1; fi
if [ "$(mode "$TMP/sa/sync.json")" = 600 ]; then echo "ok   sync.json is 0600"; else echo "FAIL sync.json mode"; FAIL=1; fi
expect 0 "add on A"                   "$K" add --shortcut /sync1 --content 'from A'
expect 0 "sync now on A"              "$K" sync now
export KEYLOOM_DB="$TMP/sb/keyloom.db" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-b.json"
expect 3 "join a folder without a group" "$K" sync join "$TMP"
echo 'not the password' | expect 4 "join with wrong password" "$K" sync join "$TMP/syncdir"
echo "$PW" | expect 0 "join with password on stdin" "$K" sync join "$TMP/syncdir" --name "Mac B"
expect 0 "sync now on B"              "$K" sync now
if "$K" show /sync1 | grep -q '^from A$'; then echo "ok   snippet synced A → B"; else echo "FAIL sync A→B"; FAIL=1; fi
expect 0 "edit on B"                  "$K" edit /sync1 --content 'from B'
expect 0 "sync now on B (push)"       "$K" sync now
if "$K" sync devices | grep -q 'Mac A'; then echo "ok   devices lists peer"; else echo "FAIL devices"; FAIL=1; fi
export KEYLOOM_DB="$TMP/sa/keyloom.db" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-a.json"
expect 0 "sync now on A (pull)"       "$K" sync now
if "$K" show /sync1 | grep -q '^from B$'; then echo "ok   edit synced B → A"; else echo "FAIL sync B→A"; FAIL=1; fi
expect 0 "sync conflicts"             "$K" sync conflicts
expect 3 "resolve missing conflict"   "$K" sync resolve abcd1234 keep-local
expect 2 "resolve bad resolution"     "$K" sync resolve abcd1234 keep-neither
expect 3 "remove unknown device"      "$K" sync remove-device nope
B_ID=$("$K" sync devices | grep 'Mac B' | awk '{print $1}')
if [ -n "$B_ID" ]; then echo "ok   peer id found"; else echo "FAIL peer id"; FAIL=1; fi
if "$K" sync remove-device "$B_ID" | grep -q 'change-password'; then echo "ok   remove-device points to change-password"; else echo "FAIL remove-device"; FAIL=1; fi
printf '%s\n' "$PW2" | expect 0 "change-password"   "$K" sync change-password
export KEYLOOM_DB="$TMP/sb/keyloom.db" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-b.json"
expect 4 "B asks for the new password" "$K" sync now
echo "$PW" | expect 4 "unlock with the old password" "$K" sync unlock
echo "$PW2" | expect 0 "unlock with the new password" "$K" sync unlock
expect 0 "sync now on B after unlock" "$K" sync now
export KEYLOOM_DB="$TMP/sa/keyloom.db" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-a.json"
expect 0 "sync disable --forget-key"  "$K" sync disable --forget-key
if [ -e "$TMP/keys-a.json" ]; then echo "FAIL key not forgotten"; FAIL=1; else echo "ok   key forgotten"; fi
expect 1 "sync now after disable"     "$K" sync now
expect 2 "sync usage"                 "$K" sync bogus
unset KEYLOOM_SYNC_KEYSTORE; export KEYLOOM_DB="$SAVED_DB"
expect 2 "agent: unknown action"      "$K" agent bogus
expect 1 "agent enable refused under isolation" "$K" agent enable
expect 1 "agent start refused under isolation"  "$K" agent start
expect 1 "agent uninstall refused under isolation" "$K" agent uninstall
# read-only commands never create, migrate or write the database (hand-built v1 file; sha256 + mtime + directory listing)
SAVED_DB=$KEYLOOM_DB; export KEYLOOM_DB="$TMP/v1/keyloom.db" KEYLOOM_SYNC_KEYSTORE="file:$TMP/keys-v1.json"
mkdir -p "$TMP/v1" "$TMP/v1out"
# The hand-built v1 file needs the sqlite3 shell (preinstalled on macOS; apt install sqlite3 on Linux).
if command -v sqlite3 >/dev/null; then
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
fp() { sha256 "$KEYLOOM_DB"; mtime "$KEYLOOM_DB"; ls -a "$TMP/v1"; }
V1=$(fp)
ro() { # ro <description> <command...>: any exit code; the database must be byte-for-byte unchanged
  what=$1; shift
  "$@" >/dev/null 2>&1 </dev/null
  if [ "$(fp)" = "$V1" ]; then echo "ok   read-only on v1: $what"; else echo "FAIL $what changed the v1 database"; FAIL=1; fi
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
if "$K" show ';sig' | grep -q '^folder: *Work$'; then echo "ok   v1 folder read through the in-memory upgrade"; else echo "FAIL v1 folder"; FAIL=1; fi
if "$K" status | grep -q 'schema v1, upgraded to v3 by the next change'; then echo "ok   status reports the file's schema"; else echo "FAIL status schema"; FAIL=1; fi
if [ "$(sqlite3 "$TMP/v1out/b.sqlite3" 'PRAGMA user_version')" = 1 ]; then echo "ok   backup of v1 is a v1 copy"; else echo "FAIL backup schema"; FAIL=1; fi
if grep -q '"Work"' "$TMP/v1out/e.json"; then echo "ok   export of v1 has its folder"; else echo "FAIL v1 export"; FAIL=1; fi
expect 0 "write on v1 migrates"       "$K" add --shortcut ';new' --content x
KEPT=""; for f in "$TMP/v1"/keyloom.db?before-v3-*; do [ -e "$f" ] && KEPT=$KEPT$f; done
if [ -n "$KEPT" ] && [ "$(sqlite3 "$KEPT" 'PRAGMA user_version')" = 1 ] && [ "$(mode "$KEPT")" = 600 ]; then echo "ok   migration kept the v1 original (0600)"; else echo "FAIL pre-migration copy"; FAIL=1; fi
if [ "$(sqlite3 "$KEYLOOM_DB" 'PRAGMA user_version')" = 3 ]; then echo "ok   write path migrated to v3"; else echo "FAIL write migration"; FAIL=1; fi
else
  echo "SKIP read-only v1 checks: sqlite3 is not installed"
fi
# missing database: read-only commands create neither the file nor its directory
export KEYLOOM_DB="$TMP/none/sub/keyloom.db"
expect 3 "list without a database"    "$K" list
if "$K" status | grep -q 'no database yet'; then echo "ok   status reports no database yet"; else echo "FAIL status no db"; FAIL=1; fi
expect 0 "doctor without a database"  "$K" doctor
expect 3 "export without a database"  "$K" export
expect 0 "import --dry-run without a database" "$K" import --dry-run "$TMP/min.json"
if [ ! -e "$TMP/none" ]; then echo "ok   nothing created for a missing database"; else echo "FAIL read-only command created files"; FAIL=1; fi
unset KEYLOOM_SYNC_KEYSTORE; export KEYLOOM_DB="$SAVED_DB"
# Phase 10 security checks (Agent S)
# macOS Text Replacements: byte-for-byte copy of a real export (macOS 27.3, "property list.plist", 314 bytes)
printf '<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0">\n<array>\n\t<dict>\n\t\t<key>phrase</key>\n\t\t<string>Keyloom test phrase</string>\n\t\t<key>shortcut</key>\n\t\t<string>kltest</string>\n\t</dict>\n</array>\n</plist>\n' > "$TMP/property list.plist"
if [ "$(wc -c < "$TMP/property list.plist" | tr -d ' ')" = 314 ]; then echo "ok   macos fixture is 314 bytes"; else echo "FAIL macos fixture size"; FAIL=1; fi
if "$K" import --dry-run "$TMP/property list.plist" 2>&1 | grep -q 'would import 1 snippet(s), 0 folder(s), 0 warning(s), 0 skipped'; then echo "ok   real macos export dry-run"; else echo "FAIL real macos dry-run"; FAIL=1; fi
if "$K" show kltest >/dev/null 2>&1; then echo "FAIL macos dry-run imported"; FAIL=1; else echo "ok   macos dry-run changed nothing"; fi
expect 0 "import real macos export"   "$K" import "$TMP/property list.plist"
if "$K" show kltest | grep -q '^trigger: *delimiter$' && "$K" show kltest | grep -q '^Keyloom test phrase$'; then echo "ok   macos entry mapped exactly"; else echo "FAIL macos mapping"; FAIL=1; fi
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
if "$K" show kldup >/dev/null 2>&1; then echo "FAIL duplicate partially imported"; FAIL=1; else echo "ok   duplicates import nothing"; fi
# failed real import against the temp DB leaves it unchanged
BEFORE=$("$K" list | wc -l)
printf 'shortcut,content\n/okz,fine\n/badz,"open\n' > "$TMP/trunc.csv"
expect 4 "truncated csv refused"      "$K" import "$TMP/trunc.csv"
if [ "$("$K" list | wc -l)" = "$BEFORE" ]; then echo "ok   failed import changed nothing"; else echo "FAIL failed import changed the database"; FAIL=1; fi
# storage permissions and symlinks
if [ "$(mode "$TMP/db")" = 700 ]; then echo "ok   database directory is 0700"; else echo "FAIL db dir mode"; FAIL=1; fi
if [ "$(mode "$KEYLOOM_DB")" = 600 ]; then echo "ok   database is 0600 (late check)"; else echo "FAIL db mode late"; FAIL=1; fi
mkdir -p "$TMP/link"; ln -s "$KEYLOOM_DB" "$TMP/link/keyloom.db"
if KEYLOOM_DB="$TMP/link/keyloom.db" "$K" list >/dev/null 2>&1; then echo "FAIL symlinked database opened"; FAIL=1; else echo "ok   symlinked database refused"; fi
ln -s "$TMP/elsewhere.json" "$TMP/link/export.json"
expect 0 "export over a symlink"      "$K" export "$TMP/link/export.json"
if [ ! -L "$TMP/link/export.json" ] && [ ! -e "$TMP/elsewhere.json" ] && [ "$(mode "$TMP/link/export.json")" = 600 ]; then echo "ok   export replaced the symlink, didn't follow it"; else echo "FAIL export followed symlink"; FAIL=1; fi
# secrets via stdin, not argv
printf 'tok-123\n' | expect 0 "var set from stdin" "$K" var set stdinsecret - --sensitive
if "$K" var list | grep stdinsecret | grep -q '••••'; then echo "ok   sensitive value masked in list"; else echo "FAIL sensitive mask"; FAIL=1; fi
if "$K" export --variables stdinsecret 2>/dev/null | grep -q '"stdinsecret" *: *"tok-123"'; then echo "ok   stdin value stored exactly"; else echo "FAIL stdin value"; FAIL=1; fi
head -c 8192 /dev/urandom > "$KEYLOOM_DB"
expect 5 "corrupt database detected"  "$K" list
expect 5 "doctor reports corruption"  "$K" doctor
expect 0 "doctor --repair"            "$K" doctor --repair
if exists "$TMP/db"/*corrupt-*; then echo "ok   damaged file kept aside"; else echo "FAIL damaged file not kept"; FAIL=1; fi
expect 0 "usable after repair"        "$K" list
exit $FAIL
