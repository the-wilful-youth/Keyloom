# Manual acceptance — v1.0.0-beta.1

Only what automation couldn't cover (see docs/RUNTIME_VALIDATION_RC.md and docs/LIFECYCLE_VALIDATION.md for what already passed).
Run it on the beta candidate build installed in `/Applications`. Use the dedicated test database and test document unless a step says otherwise.
Mark each row **P** (pass), **F** (fail, with a note) or **S** (skipped/deferred). A skipped or deferred row is never counted as passed; it goes back to docs/VALIDATION_BACKLOG.md. **Nothing here starts without the maintainer's go-ahead.**

Which build: record the signer (`codesign -dvv /Applications/Keyloom.app 2>&1 | grep Authority`) in the result notes. A run on a development-signed build (`Keyloom Local Development`) does **not** count as release-signed validation (docs/RELEASE_CHECKLIST.md B5, still pending).

## Session 1: ≤ 5 minutes of maintainer time (items 1–7)

The maintainer only clicks and types in the UI; the assistant does everything before and after.

**Test snippet** (seeded by the lead in db-b, as in docs/RUNTIME_VALIDATION_RC.md): `/kcnt` = form with
`name` (text, default `Ana`), `prio` (select `Low`/`High`), `qty` (number, default `3`), body
`Hi {name}, prio {prio}{if:{eq:{value:prio}|High}| URGENT|}, total {mul:{number:qty|3}|2.5} #{counter:formcnt}.`
The default of `prio` is whatever the lead seeded; the assistant prints it before the session.

**Before (assistant, automated):**
1. `launchctl setenv KEYLOOM_DB /private/tmp/keyloom-session/db-b/keyloom.sqlite3`; start the agent; open Keyloom.app with the same `KEYLOOM_DB`.
2. `keyloom show /kcnt` (confirm fields and the `prio` default above) and `keyloom counter list` (record `formcnt` = *N*).
3. Open the empty `Keyloom Test.rtf` in TextEdit, frontmost, only window. Record the signer (see above).

**After (assistant, automated):** read the document back with AppleScript; `keyloom counter list`; `pgrep -x KeyloomAgent`; `keyloom agent status`; `launchctl print gui/$(id -u)/com.keyloom.agent | grep -E 'state|runs'`; delete the item-5 test folder/snippet with the CLI; fill in the evidence column. Then the teardown below.

| # | Maintainer does (≈ time) | Expected | Assistant checks | Result |
|---|---|---|---|---|
| 1 | In the test doc type `/kcnt`; in the form panel press **Esc** (15 s) | Panel closes; `/kcnt` stays as typed; nothing inserted | doc text ends in `/kcnt`; `formcnt` still *N* | |
| 2 | Type `/kcnt`; set name `Zoë 😀`, pick **Low**, set quantity `4`; press **Insert** (30 s) | `/kcnt` replaced by `Hi Zoë 😀, prio Low, total 10 #N+1.` (no ` URGENT`); caret back in the doc | doc text; `formcnt` = *N*+1 | |
| 3 | Type `/kcnt`; click the **Finder desktop** (focus away from TextEdit); then click **Insert** in the panel (20 s) | Nothing typed into Finder or TextEdit; the Keyloom Copy panel appears with the expansion | doc unchanged since item 2; `formcnt` = *N*+2 (consumed once) | |
| 4 | In that panel click **Copy**; click into the test doc; **⌘V** (20 s) | Panel text = `Hi Ana, prio <default>…, total 7.5 #N+2.`; pasted text identical | pasted line matches the panel; next number not reused | |
| 5 | UI short path (docs/UI_WALKTHROUGH.md): open the main window → new folder `Accept` → new snippet `;acc` = `ok` in it → search `acc` → edit the content, close the window without saving → **Cancel/Save** prompt appears → Settings: click through each tab → Startup & Agent shows the agent running → try to save a second snippet `;acc` (≈ 2 min) | Each screen works; unsaved-change prompt appears; duplicate shortcut refused with a clear message; agent status matches | `keyloom list --folder Accept` (one `;acc`); `keyloom agent status` running | |
| 6 | Menu bar icon → **Quit Keyloom** (5 s) | App quits; the agent keeps running | `pgrep -x Keyloom` empty; `pgrep -x KeyloomAgent` one pid | |
| 7 | System Settings → General → Login Items & Extensions → *Allow in the Background* → **Keyloom off**; open Keyloom.app, read Startup & Agent; switch **Keyloom on** again (≈ 1 min) | App says it is waiting for approval; it does not re-enable the item or loop; after switching on, the agent can start | `keyloom agent status` shows "waiting for approval" while off; after on, `keyloom agent start` succeeds | |

**Teardown (assistant, automated):** quit the app, stop the agent; `launchctl unsetenv KEYLOOM_DB`; turn login start off unless the maintainer wants it on; clear the test document (close with `saving no`).

## Session 2: about 5 minutes plus one logout (items 8–9)

| # | Step | Expected | Result |
|---|---|---|---|
| 8 | Enable start at login (`keyloom agent enable`). **This step uses your real database**, because launchd's environment is cleared at logout. Make a backup first: `keyloom backup ~/keyloom-before-beta.zip`. Log out, log in. | Agent running within ~10 s of login (`keyloom agent status`); one agent process; expansion works in TextEdit | |
| 9 | Compatibility: in each of your main apps (list them, e.g. Safari, Chrome, Notes, Mail, VS Code, Terminal, Slack), type one plain snippet and one template in a scratch field/document | Expanded correctly; no stray characters; Secure Input fields (password boxes) never expand | |

## Session 3: clean account, about 15 minutes (item 10)

Needs the **release-signed** build (keys pending the maintainer ceremony, docs/KEY_CEREMONY.md). Until then this session can't count toward B5/B6.

| # | Step | Expected | Result |
|---|---|---|---|
| 10a | New standard macOS user. Download the beta ZIP or DMG via a browser (quarantine on). Move to /Applications, open | Gatekeeper blocks; **Open Anyway** in Privacy & Security works; onboarding asks for Input Monitoring + Accessibility for **KeyloomAgent** | |
| 10b | Grant, enable, expand one snippet | Works | |
| 10c | Upgrade: replace with the next candidate build signed by the same release certificate, open it | First launch takes ~15–25 s to re-register; agent running; **no re-grant needed** | |
| 10d | Uninstall per docs/INSTALL.md | No agent, no Login Items entry, no launchd job (`launchctl print gui/$(id -u)/com.keyloom.agent` fails); data removed only if chosen | |

## Separate session: 30-minute idle stability (not part of the above)

`Scripts/measure-idle.sh 1800 30` on the running launchd agent with the 1k-snippet dataset (`Scripts/bench-dataset.sh 1000 0` first, without its expansion run if preferred). Don't type during the run. Acceptance: mean CPU < 0.1 %, 0 idle wakeups, footprint flat (no linear growth), `leaks` unchanged (the known one-time 368-byte libxpc `OS_xpc_rich_error`, docs/LIFECYCLE_VALIDATION.md "Leak check note", is acceptable unless it grows).
