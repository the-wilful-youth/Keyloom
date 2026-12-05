# Troubleshooting

Keyloom is pre-release and not yet validated on real hardware, so some answers below describe expected behaviour. Permission details: [PERMISSIONS.md](PERMISSIONS.md). If something here turns out wrong, please report it.

## Quick checks

```sh
K=/Applications/Keyloom.app/Contents/MacOS/keyloom
$K agent status      # login item, launchd job, process
$K status            # database and agent
$K doctor            # database health
```

And the menu bar icon: is expansion running, paused or stopped?

## Nothing expands

| Cause | Fix |
|---|---|
| Agent stopped | Menu bar → Start Expansion Agent, or `keyloom agent start`. A clean stop stays stopped until you start it or log in with start at login on |
| Paused | Menu bar → Resume Expansion. Pause persists across restarts |
| No Input Monitoring | System Settings → Privacy & Security → Input Monitoring → turn on **KeyloomAgent**. Without it the agent exits and isn't restarted automatically; start it again after granting |
| Granted the wrong app | Grants belong to **KeyloomAgent**, not Keyloom, Terminal or your editor |
| Permission lost after an upgrade or rebuild | Releases and ad-hoc builds get a new signature each time. Remove the old KeyloomAgent entry with "−", add the new one, then restart the agent |
| App is excluded | Settings → Expansion (or `keyloom exclude list`) |
| Password field / Secure Input | By design. Some terminals keep Secure Keyboard Entry on; turn it off in the terminal's menu if you want expansion there |
| Input method selected (Japanese, Chinese, Korean…) | By design: matching pauses while an IME is active. Switch to a keyboard layout |
| Shortcut not typed in one go | Clicking, switching apps, Return or arrow keys reset what Keyloom remembers |
| Snippet disabled, or delimiter trigger without a following space/punctuation | Check the snippet in the app or `keyloom show REF` |
| Agent stopped after repeated crashes | After 5 launchd starts within 2 minutes it stays stopped. `keyloom agent start` clears this; please report the crash |

## Shortcut is recognised but nothing is typed

The agent lacks the **post keyboard events** permission and runs in degraded mode. On macOS 27 it may be listed under *System & App Protection Override* rather than Accessibility. Grant it to KeyloomAgent and restart the agent.

Diagnose without prompting (runs as its own app, not as Terminal):

```sh
open -n -W --stderr /tmp/k.err /Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app --args --diagnose; cat /tmp/k.err
```

Trust the `preflight` values; "tap created=true" alone doesn't mean keystrokes arrive.

## A template didn't expand

When a template can't be evaluated, nothing is typed and the shortcut stays. Common reasons: a `{var:…}` without a value or default, `{clipboard}` with no text and no fallback, a referenced snippet that was deleted, an output over the limits, or the database busy for a counter. Also: if you keep typing or click while a slow template evaluates, Keyloom drops the expansion rather than risk typing into the wrong place.

Check the template: `keyloom template check REF`. The editor's preview shows errors with line and column.

## A form says "Copy to Clipboard" instead of inserting

Keyloom couldn't confirm it was back in the same app and place after the form closed (you switched apps, typed there, or focus didn't return within about 1.5 seconds). Copy the text and paste it yourself. If this happens **every** time, please report your macOS version: it may be the open validation question P5-1 (docs/VALIDATION_BACKLOG.md).

## Counter skipped a number

Expected occasionally: a number is saved before the text is typed, so an expansion abandoned at the last moment uses one up. Numbers are never repeated. Reset or set counters in Settings → Templates or `keyloom counter set NAME VALUE`.

## Text lands wrong in some apps

Some apps (terminals, Electron apps, web editors) handle synthetic keystrokes, multiline text or ← cursor moves differently. See [COMPATIBILITY.md](COMPATIBILITY.md); per-app results will be filled in during validation. Workarounds: avoid `{cursor}` in that app, use a single-line snippet, or exclude the app.

## Import refused

Imports are all or nothing. The message names the record and line. Fix the file, or use `--skip-invalid` to import the rest. Shortcut conflicts with existing snippets also reject the import. Text Blaze isn't supported yet; export to CSV if you can. Details: [MIGRATION.md](MIGRATION.md).

## Restore refused

Stop the agent first (`keyloom agent stop`) and retry. Restore refuses a file that isn't a valid Keyloom backup, and refuses while a database journal is pending.

## Database damaged

The agent keeps its last good snippets in memory. Run `keyloom doctor --repair`: the damaged file is moved aside (never deleted) and readable snippets are recovered.

## Sync

- **Nothing arrives:** sync runs only while the Keyloom app is open. Click Sync Now. Check that both Macs use the same folder and that your file-sync tool has finished copying.
- **iCloud Drive:** files may be "evicted" (shown with a cloud icon). Keyloom retries on the next change; opening the folder in Finder can trigger the download.
- **Network shares** may not report changes; use Sync Now.
- **"The sync key isn't on this Mac"** (Settings → Sync): turn sync off and join again with the recovery code (Show Recovery Code… on another Mac).
- **Command line:** `keyloom sync status` shows the folder, last sync and issues; `keyloom sync now` runs once without the app.
- **"Unknown key":** another Mac rotated the key (a device was removed). Enter the new recovery code.
- **Conflicts:** resolve them in the app (keep mine, keep theirs, keep both). Nothing is overwritten silently.
- **Keychain prompt** after updating Keyloom: macOS asks because the app's signature changed; allow it for Keyloom.

## Update check says updates can't be verified

This build has no update signing key yet. Use **Open Releases Page** and follow [INSTALL.md](INSTALL.md) "Upgrade".

## macOS says Keyloom can't be opened

Keyloom isn't notarised. Use System Settings → Privacy & Security → **Open Anyway**, once per downloaded version. Never disable Gatekeeper. See [INSTALL.md](INSTALL.md).

## Don't

- `tccutil reset`, edit `TCC.db` or disable SIP: none of these are needed.
- Grant Input Monitoring to Terminal to run the agent from there.
- Put the Keyloom support folder inside a cloud-synced folder: the database isn't encrypted. Use Keyloom's own sync instead.
