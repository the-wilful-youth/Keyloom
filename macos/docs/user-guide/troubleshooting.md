# Troubleshooting

Keyloom 1.1.0 is the current release ([release notes](../releases/1.1.0.md)). 1.1.1 is in preparation and not yet runtime-tested ([draft notes](../releases/1.1.1.md)). Some answers below describe expected behaviour that hasn't been exercised at runtime yet. Permission details: [permissions.md](permissions.md). If something here turns out wrong, please report it.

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
| No Input Monitoring | Settings → Permissions → **Allow Access**, or System Settings → Privacy & Security → Input Monitoring → turn on **Keyloom Agent** ([permissions.md](permissions.md)). Without it the agent exits and isn't restarted automatically; Keyloom starts it again when it detects the grant |
| Granted the wrong app | Grants belong to **KeyloomAgent**, not Keyloom, Terminal or your editor |
| Permission lost after an upgrade or rebuild | Ad-hoc builds get a new identity every time (unsupported). Release-signed upgrades keep the grants (verified for build 14 → 15 on macOS 27.3). Remove the old Keyloom Agent entry with "−", add the new one, then restart the agent. Shown on but still not working: see *Permissions are on but not working* |
| App is excluded | Settings → Expansion (or `keyloom exclude list`) |
| Password field / Secure Input | By design. Some terminals keep Secure Keyboard Entry on; turn it off in the terminal's menu if you want expansion there |
| Input method selected (Japanese, Chinese, Korean…) | By design: matching pauses while an IME is active. Switch to a keyboard layout |
| Shortcut not typed in one go | Clicking, switching apps, Return or arrow keys reset what Keyloom remembers |
| Snippet disabled, or delimiter trigger without a following space/punctuation | Check the snippet in the app or `keyloom show REF` |
| Agent stopped after repeated crashes | After 5 launchd starts within 2 minutes it stays stopped. `keyloom agent start` clears this; please report the crash |

## Shortcut is recognised but nothing is typed

The agent lacks the **Text Expansion** (post keyboard events) permission and runs in degraded mode. It lives under *System & App Protection Override* on macOS 27.3 and later, *Device Control and Data Access* on 27.0–27.2, and Accessibility before macOS 27 ([permissions.md](permissions.md)). On 27.3 typing may also need *Override System Protections* (third-party reports, unverified). Grant it to Keyloom Agent, then click **Check Again** in Settings → Permissions.

Diagnose without prompting (runs as its own app, not as Terminal):

```sh
open -n -W --stderr /tmp/k.err /Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app --args --diagnose; cat /tmp/k.err
```

Trust the `preflight` values; "tap created=true" alone doesn't mean keystrokes arrive.

## Permissions are on but not working

System Settings shows KeyloomAgent ON, yet nothing expands or `--diagnose` reports `preflight=false`. Usual cause: several copies of `KeyloomAgent.app` are known to macOS (old builds, a build folder, a second download), and the permission was recorded for another copy than the one that runs.

1. List the copies macOS knows:
   ```sh
   LSR=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
   $LSR -dump | grep -E '^path:.*Keyloom(Agent)?\.app'
   ```
2. Delete every copy except the one in Applications, or unregister it: `$LSR -u /path/to/old/Keyloom.app` (and its `…/Contents/Library/LoginItems/KeyloomAgent.app`). Never unregister the copy in Applications.
3. In System Settings → Privacy & Security → Input Monitoring and the typing pane ([permissions.md](permissions.md)): remove the Keyloom Agent row with "−", add `/Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app` with "+", turn it on, then restart the agent.

## Background agent won't start (after an update)

Symptom: after replacing `Keyloom.app`, expansion doesn't start, `keyloom agent status` shows the job but no process, or Console shows `Launch Constraint Violation` for KeyloomAgent. Cause: macOS still holds the launch constraint of the previous build ([background-agent.md](../development/background-agent.md)). Keyloom repairs this itself when the installed app opens or `keyloom agent start` runs: it re-registers the agent, checks that it starts, and if macOS kills it, waits for launchd's repair and registers once more. That takes about 15–25 s, once, after an update.

1. Open Keyloom from `/Applications` (or `~/Applications`) and wait about 30 seconds. Or run `/Applications/Keyloom.app/Contents/MacOS/keyloom agent start` (waits up to 45 s).
2. If it says "macOS refused to start the updated background agent", wait a minute and run `keyloom agent start` again.
3. Make sure you opened the installed copy. A copy run from the DMG, from Downloads (App Translocation) or from a build folder never changes the registration. Keep one copy.
4. Check the signature: `codesign -dvv /Applications/Keyloom.app 2>&1 | grep -E 'Signature=adhoc|Authority'`. **Ad-hoc builds can't be repaired** this way (macOS pins them to the exact build). Remove Keyloom's background item record with the Keyloom-only procedure in [background-agent.md](../development/background-agent.md#recovery) (uninstall the agent, trash every Keyloom copy, empty the Trash, reopen Login Items), then install and open the current build. A fresh registration works; an ad-hoc build hits this again at its next update, so prefer a certificate-signed build (from source: [installation.md](installation.md#build-from-source)). That procedure relies on undocumented macOS behaviour and is untested on Keyloom's own records.
5. Still failing: please report it with your macOS version, the output of `keyloom agent status`, and `/usr/bin/log show --last 15m --predicate 'eventMessage CONTAINS "Launch Constraint"'`.

Not needed and not recommended: turning Keyloom off and on in **Allow in the Background** (observed not to replace the record), `sfltool resetbtm` (resets background items for **every** app; Apple documents it for testing only), and never SIP or AMFI changes.

The repair relies on undocumented launchd behaviour, verified on macOS 27.3 with self-signed builds ([code-signing.md](../development/code-signing.md#7-update-2026-12-07-the-launchd-repair-spawn-and-the-repair-and-verify-reconcile)). A future macOS may change it.

## Keyloom is switched off in Login Items

Symptom: Settings → Background Agent says "Approve Keyloom in System Settings → General → Login Items", or `keyloom agent status` shows "waiting for approval in System Settings → General → Login Items". You (or a cleanup tool) turned Keyloom off under System Settings → General → **Login Items & Extensions** → *Allow in the Background*. Turn it back on, then start the agent from the menu bar or with `keyloom agent start`. This path is unit-tested; it hasn't been exercised by switching the setting off on a real Mac yet.

## A template didn't expand

When a template can't be evaluated, nothing is typed and the shortcut stays. Common reasons: a `{var:…}` without a value or default, `{clipboard}` with no text and no fallback, a referenced snippet that was deleted, an output over the limits, or the database busy for a counter. Also: if you keep typing or click while a slow template evaluates, Keyloom drops the expansion rather than risk typing into the wrong place.

Check the template: `keyloom template check REF`. The editor's preview shows errors with line and column.

## A form says "Copy to Clipboard" instead of inserting

Keyloom couldn't confirm it was back in the same app and place after the form closed (you switched apps, typed there, or focus didn't return within about 1.5 seconds). Copy the text and paste it yourself. If this happens **every** time, please report your macOS version and the app (forms were checked in TextEdit only; [testing.md](../development/testing.md#validation-status)).

## Counter skipped a number

Expected occasionally: a number is saved before the text is typed, so an expansion abandoned at the last moment uses one up. Numbers are never repeated. Reset or set counters in Settings → Templates or `keyloom counter set NAME VALUE`.

## Text lands wrong in some apps

Some apps (terminals, Electron apps, web editors) handle synthetic keystrokes, multiline text or ← cursor moves differently. See [compatibility.md](compatibility.md): beta.2 (build 22) was checked automatically in TextEdit, Xcode, Safari, Chrome, VS Code, Word and Terminal; other apps are untested, so reports are welcome. Workarounds: avoid `{cursor}` in that app, use a single-line snippet, or exclude the app.

## Import refused

Imports are all or nothing. The message names the record and line. Fix the file, or use `--skip-invalid` to import the rest. Shortcut conflicts with existing snippets also reject the import. Text Blaze isn't supported yet; export to CSV if you can. Details: [migration.md](migration.md).

## Restore refused

Stop the agent first (`keyloom agent stop`) and retry. Restore refuses a file that isn't a valid Keyloom backup, and refuses while a database journal is pending.

## Database damaged

The agent keeps its last good snippets in memory. Run `keyloom doctor --repair`: the damaged file is moved aside (never deleted) and readable snippets are recovered.

## Sync

Sync is not part of the supported 1.0 scope and hasn't been tested with real sync providers ([sync.md](sync.md)).

- **Nothing arrives:** sync runs only while the Keyloom app is open. Click Sync Now. Check that both Macs use the same folder and that your file-sync tool has finished copying.
- **iCloud Drive:** files may be "evicted" (shown with a cloud icon). Keyloom retries on the next change; opening the folder in Finder can trigger the download.
- **Network shares** may not report changes; use Sync Now.
- **"Sync isn't set up on this Mac anymore"** (Settings → Sync): turn sync off and set it up again with your sync password.
- **Command line:** `keyloom sync status` shows the folder, last sync and issues; `keyloom sync now` runs once without the app.
- **"Password needed"** or **"The sync password was changed on another device":** enter the new password in Settings → Sync (CLI: `keyloom sync unlock`). Forgot it? Choose Change Sync Password… on a Mac that still syncs.
- **Conflicts:** resolve them in the app (keep mine, keep theirs, keep both). Nothing is overwritten silently.
- **Keychain prompt** after updating Keyloom: macOS asks when the app's signing identity changed (always with ad-hoc builds); allow it for Keyloom.

## Update check messages

Check for Updates runs when you click it, and once a day in the background unless **Check for updates automatically** is off; the background check stays silent when it fails ([updates.md](../development/updates.md#channels-and-release-discovery)).

- **"GitHub's limit for update checks was reached"**: the unauthenticated GitHub API allows about 60 requests per hour per network address. Try again later.
- **"…incomplete (manifest or signature missing)"** or **"doesn't match release …"**: the newest release is published wrongly. Keyloom refuses it rather than offering an older one. Download manually from the releases page and report it.
- **"points outside GitHub"** or **"isn't signed by Keyloom's key"**: nothing was downloaded. Report it.
- **Up to date, but a newer beta exists**: stable builds ignore pre-releases. Opt in with `defaults write com.keyloom.app updateIncludePrereleases -bool true`.

## macOS says Keyloom can't be opened

Keyloom isn't notarised. Use System Settings → Privacy & Security → **Open Anyway**, once per downloaded version. Never disable Gatekeeper. See [installation.md](installation.md).

## Reporting a problem

Open an issue at <https://github.com/the-wilful-youth/Keyloom/issues> with `keyloom version`, your macOS version and build, Mac model, the app you typed into, and the output of `keyloom agent status`. Don't paste real snippet content or secrets. Security problems go through private vulnerability reporting instead ([SECURITY.md](../../../SECURITY.md)).

## Don't

- `tccutil reset`, edit `TCC.db`, `sfltool resetbtm`, or disable SIP/AMFI: none of these are needed.
- Grant Input Monitoring to Terminal to run the agent from there.
- Put the Keyloom support folder inside a cloud-synced folder: the database isn't encrypted. Use export or backup to move snippets between Macs.
