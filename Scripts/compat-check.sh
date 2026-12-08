#!/bin/sh
# Prepares a MANUAL compatibility session (docs/MACOS_COMPATIBILITY_MATRIX.md Part 3). It never types, launches,
# installs or grants anything, and never touches your real database.
#
# Usage: Scripts/compat-check.sh [OUT_DIR]     seed a test database + write versions and a result template
#        Scripts/compat-check.sh --verify-long  check the clipboard holds an intact ;klong / ;kmax expansion
# Env:   KEYLOOM_CLI (default: the CLI bundled in /Applications/Keyloom.app)
# OUT_DIR must be under /private/tmp or ~/KeyloomTest (persistent; default: /private/tmp/keyloom-compat-YYYYmmdd-HHMMSS).
set -eu

# Long bodies: numbered tokens, so a dropped or reordered event shows up as a gap (P1-1).
tokens() { awk -v n="$1" 'BEGIN { for (i = 1; i <= n; i++) printf "%05d ", i }'; }

if [ "${1:-}" = "--verify-long" ]; then
  # Select the expanded text in the app, ⌘C, then run this. Reads the clipboard only.
  pbpaste | tr -s ' \n\t' '\n\n\n' | awk '
    NF == 0 { next }
    { n++; if ($0 + 0 != n) { printf "FAIL at token %d: got \"%s\"\n", n, $0; bad = 1; exit 1 } }
    END { if (!bad) printf "ok   %d tokens in order (;klong = 400, ;kmax = 3333)\n", n }'
  exit
fi

K=${KEYLOOM_CLI:-/Applications/Keyloom.app/Contents/MacOS/keyloom}
[ -x "$K" ] || { echo "keyloom CLI not found at $K (set KEYLOOM_CLI)"; exit 1; }
OUT=${1:-/private/tmp/keyloom-compat-$(date +%Y%m%d-%H%M%S)}
case "$OUT" in /private/tmp/*|"$HOME"/KeyloomTest/*) ;; *) echo "OUT_DIR must be under /private/tmp or ~/KeyloomTest"; exit 2 ;; esac
[ ! -e "$OUT" ] || { echo "$OUT already exists; pick a new directory"; exit 2; }
mkdir -p "$OUT"
export KEYLOOM_DB="$OUT/keyloom.sqlite3"

add() { "$K" add --folder Compat "$@" >/dev/null; }
add --shortcut ';kplain' --name 'plain' --content 'Keyloom plain OK'
add --shortcut 'kdel' --name 'delimiter (for ⌥⌫)' --trigger delimiter --content 'delimiter OK'
add --shortcut ';kml' --name 'multiline' --content 'line 1\nline 2\nline 3'
# Decomposed e + U+0301 (one cluster, two scalars) next to the precomposed é.
add --shortcut ';kuni' --name 'unicode' --content "café ☕️ 👩🏽‍💻 日本語 $(printf 'e\314\201') ñ 🇮🇳 👨‍👩‍👧‍👦 end"
add --shortcut ';ktpl' --name 'template date/counter' --template --content 'date={date:yyyy-MM-dd} time={time:HH:mm} n={counter:compat}'
add --shortcut ';kcur' --name 'cursor' --template --content '<b>{cursor}</b>'
add --shortcut ';kclip' --name 'clipboard' --template --content 'clip=[{clipboard:EMPTY}]'
add --shortcut ';kform' --name 'form' --template --content 'Hello {field:name|Guest}, priority {select:priority|Normal|Urgent}'
tokens 400 | "$K" add --folder Compat --shortcut ';klong' --name 'long 2,000 chars' --content - >/dev/null
tokens 3333 | "$K" add --folder Compat --shortcut ';kmax' --name 'long 19,998 chars' --content - >/dev/null
"$K" exclude add com.apple.Stickies Stickies >/dev/null
[ "$("$K" list | grep -c ';k\|kdel')" = 10 ] || { echo "seeding failed"; "$K" list; exit 1; }

ver() { plutil -extract "$2" raw "$1/Contents/Info.plist" 2>/dev/null || echo "?"; }
APPS="$OUT/apps.txt"; : > "$APPS"
record() { # record <label> <candidate bundle paths...>
  label=$1; shift
  for p in "$@"; do
    [ -d "$p" ] || continue
    printf '%-22s %s (%s) %s\n' "$label" "$(ver "$p" CFBundleShortVersionString)" "$(ver "$p" CFBundleVersion)" "$p" >> "$APPS"
    return
  done
  printf '%-22s MISSING (untested)\n' "$label" >> "$APPS"
}
record TextEdit /System/Applications/TextEdit.app
record Notes /System/Applications/Notes.app
record Terminal /System/Applications/Utilities/Terminal.app
record Safari /Applications/Safari.app
record "Google Chrome" "/Applications/Google Chrome.app"
record "Visual Studio Code" "/Applications/Visual Studio Code.app"
# shellcheck disable=SC2046
record "JetBrains IDE" /Applications/IntelliJ*.app /Applications/PyCharm*.app /Applications/WebStorm*.app \
  /Applications/CLion*.app /Applications/GoLand*.app /Applications/Rider*.app /Applications/Android\ Studio*.app \
  "$HOME"/Applications/IntelliJ*.app "$HOME"/Applications/PyCharm*.app "$HOME"/Applications/WebStorm*.app
record Slack /Applications/Slack.app
record Discord /Applications/Discord.app
record Mail /System/Applications/Mail.app
record "Microsoft Word" "/Applications/Microsoft Word.app"
record "Stickies (excluded)" /System/Applications/Stickies.app
record Keyloom /Applications/Keyloom.app

RES="$OUT/results.md"
{
  echo "# Keyloom manual compatibility session"
  echo
  echo "- Date: $(date '+%Y-%m-%d %H:%M %Z')"
  echo "- macOS: $(sw_vers -productVersion) ($(sw_vers -buildVersion)), $(sysctl -n hw.model), $(uname -m)"
  echo "- Test database: $KEYLOOM_DB"
  echo "- Keyboard layout / input source: (fill in)"
  echo
  echo "## Apps"
  echo
  echo '```'
  cat "$APPS"
  echo '```'
  echo
  echo "## Results (PASS / FAIL / N/A + what appeared on screen)"
  echo
  echo "| App | ;kplain | ;kml | ;kuni | ;ktpl | ;kcur | ;kclip | ;kform + focus switch | rapid ×5 | ⌥⌫ then kdel␣ | ;klong verify | ;kmax verify | Notes |"
  echo "|---|---|---|---|---|---|---|---|---|---|---|---|---|"
  grep -v MISSING "$APPS" | grep -v -e '^Keyloom' -e '^Stickies' | cut -c1-22 | sed 's/ *$//' |
    while IFS= read -r a; do echo "| $a |  |  |  |  |  |  |  |  |  |  |  |  |"; done
  echo
  echo "Excluded app (Stickies, ;kplain must NOT expand): "
  echo
  echo "Untested (not installed):"
  grep MISSING "$APPS" | sed 's/ *MISSING.*//; s/^/- /'
} > "$RES"

echo "Seeded $KEYLOOM_DB (10 snippets, Stickies excluded)"
cat "$APPS"
echo
echo "Result template: $RES"
echo "Point the agent at the test database yourself (this script never launches it):"
echo "  pkill -x KeyloomAgent; open -n --env KEYLOOM_DB=\"$KEYLOOM_DB\" /Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app"
echo "Afterwards, back to your own snippets:"
echo "  pkill -x KeyloomAgent; open -n /Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app"
