# Manual validation session (Phase 10)

One ordered session for the maintainer, on the **release-candidate (RC) build**. It is ordered to need as few grants and interruptions as possible: every grant is given once, the step that can change the forms design runs first, and anything that breaks later steps (revocations, crash loops, layout changes) runs late.

**Nothing in this document has been run.** The results table at the end is empty on purpose. Record only what you observe. Label anything you report from memory as "reported".

Related: [VALIDATION_PLAN.md](VALIDATION_PLAN.md) (whole campaign, automated part), [VALIDATION_BACKLOG.md](VALIDATION_BACKLOG.md) (row IDs used below), [PERMISSIONS.md](PERMISSIONS.md), [COMPATIBILITY.md](COMPATIBILITY.md).

Contents: [0 Preconditions](#0-preconditions) · [1 Grants](#1-grants) · [2 Session steps](#2-session-steps) · [3 Results](#3-results) · [Text Replacement export](#export-one-dummy-macos-text-replacement)

## Rules for the whole session

- **Confirm before synthetic typing.** Every step marked **⏸ CONFIRM** types into the frontmost window, either through Keyloom or through KeyloomBench. Before you continue, check that the frontmost window is the dedicated test document or field, that no other app is in front, and that no notification is about to take focus.
- **Only type into test targets.** Use the dedicated test document (`Keyloom Test.rtf`) or a new blank document or field created for the step. Never use personal documents, your normal browser windows, terminals with history you care about, chats or mail drafts addressed to anyone.
- **Only disposable snippets.** The session uses a separate test database (§0.4). Your real library stays untouched.
- **Don't rebuild or re-sign anything during the session.** A new signature invalidates the grants (PERMISSIONS.md). If a fix is needed, finish the session, then the lead rebuilds once and you re-grant once.
- **Never** run `tccutil reset`, edit `TCC.db`, disable SIP or grant Terminal/VS Code/iTerm anything.
- State-changing actions in `Scripts/validate-lifecycle.sh` ask before they act. Its default (`status`) is read-only.

## 0. Preconditions

### 0.1 Supplied by the lead (fill in before the session)

| Item | Value |
|---|---|
| RC commit | uncommitted working tree on `feat/complete-keyloom-v1` (base `2bde1b5`); the maintainer commits after validation |
| RC version (`CFBundleShortVersionString` / `CFBundleVersion`) | app 1.0.0 (3), agent 1.0.0 (3) |
| Signing identity (ad-hoc / Apple Development / self-signed) | ad-hoc + hardened runtime (no Apple Development certificate on this Mac) |
| Keyloom.app CDHash | `62d0dfd31f353914e842eb8316457de5b909a7f7` (CLI `68d5a314cddc7451572c5da79449b9b4519b6ba6`) |
| KeyloomAgent.app CDHash | `75baabb3f262b4f94a6479d5d6c09a09fc348078` |
| KeyloomBench.app path and CDHash | `/Users/Anurag/Anurag/Projects/Keyloom/.build/arm64-apple-macosx/release/KeyloomBench.app`, `9f9bbc30993cab047838b38258bc7d82dc2fb5d5` |
| RC artifacts folder (DMG, ZIP, `SHA256SUMS.txt`) | `/private/tmp/claude-501/keyloom-dist/rc-1.0.0` (ZIP `4f0ea46a…2707`, DMG `6f68ab3c…fecb4`; temp folder, rebuilt if a reboot clears it) |
| `Scripts/run-benchmarks.sh` (Agent G) present, and it targets the RC agent, not `.build/…/KeyloomAgent.app` | yes: run with `KEYLOOM_AGENT_APP="$AGENT"` (exported below) |
| KeyloomBench `--probe-targets SECONDS` (Agent G, in the working tree; listen-only, needs only Input Monitoring) built into the RC bench | yes (bench rebuilt from the working tree) |
| `Scripts/xpc-probe.swift` (Agent S) present; usage | `swiftc -O Scripts/xpc-probe.swift -o /tmp/xpc-probe && /tmp/xpc-probe` (expected: REJECTED, PASS) |
| `docs/UI_WALKTHROUGH.md` (Agent B) present | yes |

### 0.2 Machine

- [ ] Mac on AC power, no heavy builds, indexing or backups running (benchmarks and idle numbers are meaningless otherwise).
- [ ] Do Not Disturb / Focus on, so no notification banner takes focus during typing.
- [ ] Close every app you don't need for the current step. Keep personal browser windows, chats and terminals with work in them **closed** during typing steps.
- [ ] macOS version and build recorded: `sw_vers` → macOS 27.3 (26C5056a) at preparation time; re-check on the day.

### 0.3 Session shell variables

Open **one** Terminal window for commands only. Never type a shortcut into it except in step 8's Terminal row.

```sh
export RC=/private/tmp/claude-501/keyloom-dist/rc-1.0.0
export APP=/Applications/Keyloom.app                    # after installing from the DMG in step 1
export AGENT="$APP/Contents/Library/LoginItems/KeyloomAgent.app"
export K="$APP/Contents/MacOS/keyloom"                  # the bundled CLI (needed for login-item commands)
export BENCH=/Users/Anurag/Anurag/Projects/Keyloom/.build/arm64-apple-macosx/release/KeyloomBench.app
export T=/private/tmp/keyloom-session                   # all session data lives here
mkdir -p "$T/db" "$T/results" "$T/docs"
```

### 0.4 Data isolation (choose one)

**Option A (recommended): a fresh macOS user account** used only for this session. Its Keyloom library is disposable by definition, so `KEYLOOM_DB` isn't needed; seed the snippets below into its default database. TCC grants may have to be given again in that account.

**Option B: your main account with a temporary database.**

1. Back up the real library first (with `KEYLOOM_DB` unset): `"$K" backup ~/keyloom-before-rc-$(date +%Y%m%d).sqlite3`.
2. Point every Keyloom process at the test database. The CLI reads `KEYLOOM_DB` from the shell. The launchd-started agent and Keyloom.app read it from launchd's user environment, which `launchctl setenv` changes for processes started **afterwards**:
   ```sh
   export KEYLOOM_DB="$T/db/keyloom.sqlite3"
   launchctl setenv KEYLOOM_DB "$T/db/keyloom.sqlite3"     # undone in step 10
   ```
   Do this **before** Keyloom.app or the agent starts in this session (quit both if they're running). Forms, Pause and the app need the **launchd** agent: only it listens on the XPC service, so an agent started with `open --env KEYLOOM_DB=…` can't serve forms.
3. Verify (expected: the test path and the test snippet count, 7): `"$K" status`; `open -n -W --stderr "$T/diag.err" "$AGENT" --args --diagnose; cat "$T/diag.err"` shows `[store] …/keyloom-session/db/keyloom.sqlite3: 7 enabled snippet(s)`. If the launchd agent doesn't pick it up (check `launchctl print gui/$(id -u)/com.keyloom.agent | grep -A5 environment`), stop and use Option A.

### 0.5 Seed the test snippets (no permissions needed)

```sh
"$K" add --shortcut ';klt' --content 'Keyloom plain test'
"$K" add --shortcut ';klm' --content "$(printf 'line one\nline two')"
"$K" add --shortcut ';klu' --content "$(printf 'caf\303\251 – na\303\257ve – 👋🏽 – e\314\201')"   # precomposed é, ï, emoji with skin tone, e + combining acute; check with `show`
"$K" add --shortcut 'klw'  --content 'Keyloom delimiter test' --trigger delimiter
"$K" add --shortcut ';kld' --content 'Today is {date}' --template
"$K" add --shortcut ';klc' --content '[{cursor}]' --template
"$K" add --shortcut ';klf' --content 'Hello {field:name}, priority {select:priority|Normal|Urgent}.' --template
for s in ';kld' ';klc' ';klf'; do "$K" template check "$s"; done    # all must compile
"$K" list
```

### 0.6 The test document

```sh
mkdir -p "$T/docs" && printf '{\\rtf1\\ansi Keyloom test document\\par}' > "$T/docs/Keyloom Test.rtf"
open -a TextEdit "$T/docs/Keyloom Test.rtf"
```

Use this document for every TextEdit step. Turn off TextEdit's smart quotes, smart dashes and text replacement (Edit → Substitutions) so they don't alter results; note that you did.

## 1. Grants

Give each grant **once**, in this order, when the step that needs it starts. Exactly these and nothing else:

| # | App | Grant | Why | When | Removed at the end? |
|---|---|---|---|---|---|
| G1 | KeyloomAgent (inside Keyloom.app, `com.keyloom.agent`) | **Input Monitoring** | listen-only event tap: see keystrokes to match shortcuts | step 1 (onboarding) | no, unless you uninstall |
| G2 | KeyloomAgent | **Post events** (PostEvent) | type the expansion (`CGEvent.post`) | step 1 (onboarding, on an explicit click) | no, unless you uninstall |
| G3 | Keyloom | **Login Items** approval: the two Keyloom background items (`com.keyloom.agent`, `com.keyloom.agent.login`); System Settings may group them under one "Keyloom" entry | launchd job for the agent, and the optional "start at login" starter | step 1 (agent job); the login starter is registered only when start at login is turned on (step 5b) and may ask for approval again | step 10 if you don't keep Keyloom |
| G4 | KeyloomBench (`com.keyloom.bench`) | **Input Monitoring** | the probe and benchmarks read events | step 1 (before the probe) | **yes, step 10** |
| G5 | KeyloomBench | **Post events** | benchmarks type into TextEdit | step 1 | **yes, step 10** |

**Not granted:**
- **Accessibility API: no.** Keyloom calls no Accessibility (AX) API. On some macOS versions the PostEvent toggle is *displayed* in the Accessibility list; turning on KeyloomAgent there is G2, not an AX grant. Don't add anything else to that list.
- **Screen Recording: no.** The agent reads only the owner pid and layer of the frontmost window, which is expected to work without it. **Verify:** no Screen Recording prompt appears during the whole session, and Privacy & Security → Screen & System Audio Recording (Screen Recording on macOS 14) has no Keyloom entry (P8-6). If a prompt appears: deny it, note the step and the exact text.
- Keyloom.app, the `keyloom` CLI, Terminal: nothing.

**The hardened-runtime build needs one re-grant.** Hardened runtime changed the CDHash (S-01, P8-7), so an older KeyloomAgent entry in Input Monitoring or the PostEvent list no longer matches. If an old **KeyloomAgent** entry is listed, remove it (select, **−**) before granting the RC, then grant the RC once. Same for an old KeyloomBench entry.

### Where the toggles are (macOS 14–27)

Paths differ between versions; use **whichever list shows KeyloomAgent** after onboarding requests it.

| Grant | macOS 14 Sonoma | macOS 15 Sequoia, 26 | macOS 27.x |
|---|---|---|---|
| Input Monitoring | System Settings → Privacy & Security → Input Monitoring | same | same |
| Post events | Privacy & Security → Accessibility (the entry appears there after the app requests it) | same | reported by the maintainer on 27.3: **Privacy & Security → System & App Protection Override**; check Accessibility too. Use whichever list shows KeyloomAgent |
| Login Items | System Settings → General → Login Items → "Allow in the Background" | General → **Login Items & Extensions** → "Allow in the Background" (names vary by version) | same as 15 |
| Remove an entry | select it → **−** (or turn the switch off to keep it listed but denied) | same | same |

If KeyloomAgent isn't listed after onboarding asked for it, use **+**, press ⇧⌘G, paste `/Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app`, and add it. Grants are read at launch: after a change, restart the agent (`"$K" agent restart`).

Record any wording or location that differs from this table in the results (R-1) and in PERMISSIONS.md "observations".

## 2. Session steps

Each step lists commands, the expected result, the backlog rows it covers and where to record (R-n, §3). Run them in this order.

### Step 1 — Install, onboarding, grants (P9-2, P2-1, P3-1, P8-7)

1. Verify the artifacts: `cd "$RC" && shasum -a 256 -c SHA256SUMS.txt` → all `OK` (P9-8).
2. Open the DMG, drag Keyloom to Applications, eject. Open Keyloom from Applications; on the Gatekeeper block use System Settings → Privacy & Security → **Open Anyway** (record the exact wording).
3. Follow onboarding: Login Items approval (G3), Input Monitoring (G1), Post events (G2). Choose **start at login: off** for now (step 5 turns it on).
4. Grant KeyloomBench G4 + G5 now, so the probe and benchmarks need no more interruptions: `open "$BENCH"` once if needed to make it appear, or add it with **+**.
5. Check:
   ```sh
   Scripts/validate-lifecycle.sh status      # read-only
   for b in "$APP" "$AGENT" "$APP/Contents/MacOS/keyloom"; do codesign -dv --verbose=4 "$b" 2>&1 | grep -E 'Identifier|flags|CDHash'; done
   ```
   Expected: the agent job loaded, process running, CDHashes equal to §0.1, `flags` include `runtime` on all three. No Screen Recording prompt.

Record: R-1.

### Step 2 — Click/key target-pid probe (P5-1, P1-9) — decides forms behaviour

The highest-risk question: do keyDown and mouse-down events carry a non-zero target pid at the session tap? If not, forms can't verify the original app and always end in **Copy**.

1. Quit Keyloom.app's windows; leave the agent running (it doesn't matter for the probe).
2. The probe only listens (keyDown and left/right mouse-down; it records target pid, front-window owner and bundle IDs, no characters) and types nothing, so no typing checkpoint is needed. Don't type anything private while it runs anyway.
3. Run it through LaunchServices, never from Terminal (Terminal would become the responsible process):
   ```sh
   open -n -W --stdout "$T/results/probe.out" --stderr "$T/results/probe.err" "$BENCH" --args --probe-targets 60
   ```
4. During the 60 s: type a few keys in `Keyloom Test.rtf`, click in it, click in another app's window (e.g. Finder) and type there, and click a button in a Keyloom window if one is open.
5. `grep -E '^PROBE_(RESULT|TARGET)' "$T/results/probe.out"; cat "$T/results/probe.err"`. Exit 77 means KeyloomBench lacks Input Monitoring.

Expected (to find out, not assumed): per event type, the share with a non-zero target pid (`nonzero_target`) and whether it matches the front-window owner (`match_front`, `match_front_later`); `PROBE_TARGET` lines show which bundle the events were aimed at (TextEdit for keys typed there).
**Decision:** if keys carry the pid but clicks don't (or neither do), **stop and report to the lead before step 4**; the forms steps still run but their expected result becomes "Copy". Record: R-2.

### Step 3 — Agent diagnose and core correctness (P0-6 static half, P1-4, P1-12, P4-1, P4-2, P4-5)

1. `open -n -W --stderr "$T/diag.err" "$AGENT" --args --diagnose; cat "$T/diag.err"` → `[listen] … preflight=true`, `[post] … preflight=true`, `[store] <test db>: 7 enabled snippet(s)`. It never prompts. (It exits immediately; it isn't a second agent.)
2. **⏸ CONFIRM**, then in `Keyloom Test.rtf` type each, on its own line:

   | Type | Expected text |
   |---|---|
   | `;klt` | `Keyloom plain test` |
   | `;klm` | two lines `line one` / `line two` |
   | `;klu` | `café – naïve – 👋🏽 – é` (combining accent kept) |
   | `klw` then space | `Keyloom delimiter test ` |
   | `;kld` | `Today is ` + today's date |
   | `;klc` | `[]` with the caret between the brackets |
   | `;kl` then ⌫, then `t` | no expansion (P1-4 style edge case) |

   Note whether the shortcut visibly flashes before it is erased (ADR-2).
3. Bench edge cases and templates (KeyloomBench drives TextEdit): **⏸ CONFIRM** that only `Keyloom Test.rtf` (or the bench's own document) is open, then run the edge-case and template cases as provided by Agent G (`KEYLOOM_AGENT_APP="$AGENT" Scripts/run-benchmarks.sh datasets` runs the edge cases and templates with the 10-snippet dataset first). Expected: 13/13 edge cases PASS (P1-4), template cases as their expectations.
4. Failure safety (P4-2, sample): `"$K" add --shortcut ';klx' --content '{var:missing}' --template` (if save-time validation refuses it, record that and skip), type `;klx` → the shortcut stays as typed, nothing else inserted; `"$K" delete ';klx'`.

Record: R-3.

### Step 4 — Interactive forms (P5-2, P5-3, P5-5, P5-6, P5-7)

Expected in every case: the result is **inserted** in place of the shortcut, **or** the form explicitly offers **Copy to Clipboard**. Never erased or lost text, never text in the wrong window.

1. **Form with the app not running** (P5-2): quit Keyloom.app (the agent keeps running). **⏸ CONFIRM**, type `;klf` in `Keyloom Test.rtf`. Expected: Keyloom.app opens a form; `;klf` stays in the document.
2. **Keyboard-only fill** (P5-6): Tab to Name, type `Ada`, Tab, choose `Urgent` with the keyboard, Return (Insert). Expected: `Hello Ada, priority Urgent.` replaces `;klf`.
3. **Fill with clicks** (the click-back case): type `;klf` again; click into the Name field, type, click **Insert**. Expected: inserted, or **Copy** if step 2 showed clicks carry no pid. Record which.
4. **Click back into the document before Insert**: type `;klf`, then click into `Keyloom Test.rtf` (don't type), click back into the form, Insert. Expected: inserted at the original caret or **Copy**; never text typed elsewhere.
5. **Context lost** (P5-5): type `;klf`, switch to another window and type a character in the test document, then Insert. Expected: nothing typed; **Copy to Clipboard** offered; the document unchanged apart from what you typed.
6. **Cancel** (Esc): document untouched, `;klf` stays.
7. **Expiry** (P5-7): type `;klf`, wait 2 min 10 s, Insert → "This form has expired".
8. **Form with the app running** (P5-2): repeat 2 with Keyloom.app open.

Record: R-4 (one line per sub-step: inserted / Copy / other).

### Step 5 — Lifecycle (P2-2…P2-6, P2-9, P2-10, P3-5, P3-11, P3-12, P0-3, P0-4, P0-5, P8-1, P8-2, P8-3, P0-6, P2-5)

`Scripts/validate-lifecycle.sh guide` walks through 5a–5h and shows the status between steps; each state-changing action asks first. After each sub-step, verify expansion with `;klt` in the test document (**⏸ CONFIRM** each time).

| # | Action | Command / how | Expected |
|---|---|---|---|
| 5a | Manual start | `"$K" agent stop`, then `"$K" agent start` | `state = running`, new pid; `;klt` expands |
| 5b | Login start on | `"$K" agent enable` (or Settings); log out and in | login item enabled; agent running after login without opening the app (P2-2, P3-11) |
| 5c | Login start off | `"$K" agent disable`; log out and in | agent **not** running after login; `"$K" agent start` works (P2-9, P3-11) |
| 5d | Pause persists | Pause in the menu bar; `"$K" agent restart`; `validate-lifecycle.sh status`; type `;klt`; then Resume | after the restart still paused, `agent-paused` exists, `;klt` not expanded; after Resume the file is gone and `;klt` expands (P3-12) |
| 5e | Stop / restart, `kill -9` | `"$K" agent stop`; `"$K" agent start`; then `validate-lifecycle.sh kill9` | after stop: not restarted, last exit 0 (P2-4); after `kill -9`: restarted by launchd within ~10 s (P2-3); the menu bar status follows each change (P3-5) |
| 5f | Second instance | `open -n "$AGENT"` while the job runs → the second exits 0 ("another KeyloomAgent is already running"), one expansion per shortcut (P2-6) |
| 5g | Crash-loop guard | `validate-lifecycle.sh crash-loop` (asks first; sends `SIGSEGV` to the running agent and waits for each launchd restart). The external signal is a real crash for launchd; no special build is needed. Crash reports land in `~/Library/Logs/DiagnosticReports`. Expected: the manual start counts as launchd start 1; after the 4th kill, the 5th launchd start within 120 s exits 0, `agent-crash-loop` exists, no further restarts; the menu bar shows the crash-loop state; `"$K" agent start` clears it (P2-10) |
| 5h | Sleep/wake, screen lock | type `;kl` (no `t`), sleep (Apple menu → Sleep), wake, type `t` → **no** expansion; then `;klt` → expands (P8-2, P0-5). Same with ⌃⌘Q lock/unlock (P8-3) |
| 5i | Keyboard layout | add German (System Settings → Keyboard → Text Input → Edit…), switch to it, type `;klt` (`;` is ⇧, on German) and a shortcut using `/` = ⇧7 if you add one; switch back (P0-3) |
| 5j | Dead keys | with US International or ABC Extended: type `;kl`, ⌥e e, then `t` → no expansion; `;klt` afterwards expands (P0-3) |
| 5k | Input method | add Japanese – Romaji; switch to it; type `;klt` while composing → **no** expansion; switch back → `;klt` expands (P0-4, P8-1). Optional: Pinyin, 2-Set Korean, Vietnamese Telex |
| 5l | Revoke PostEvent | turn KeyloomAgent's Post events switch **off** (don't remove it); type `;klt` → nothing typed, agent still running (degraded); switch on → `;klt` expands without relaunch (P0-6) |
| 5m | Revoke Input Monitoring | switch KeyloomAgent's Input Monitoring **off**; `"$K" agent restart` → exit 77, **no** restart loop (`validate-lifecycle.sh status`: last exit 77, `runs` stops growing) (P2-5); switch on → `"$K" agent start` → running, expands |

Remove the input sources you added (5i–5k) at the end of step 8, after the compatibility checks.

Record: R-5 (one line per row).

### Step 6 — Security at runtime (P0-2, P8-12, P8-4, P8-5, P3-6, P8-7)

1. **Secure Input, local test page** (P0-2, P8-12). Ask yourself first whether you agree to use Safari for this; use a **new private window** with a local file only:
   ```sh
   printf '<!doctype html><title>Keyloom test</title><input type=password autofocus>' > "$T/docs/pw.html"
   open -a Safari "$T/docs/pw.html"
   ```
   **⏸ CONFIRM**, type `;klt` in the password field → no expansion. `Scripts/validate-lifecycle.sh status` shows which process holds Secure Input while the field is focused.
2. **Terminal Secure Keyboard Entry** (only if you agree): open a **new, dedicated** Terminal window with nothing running, Terminal → Secure Keyboard Entry **on**, type `;klt` (don't press Return) → no expansion. Turn it **off** again, close the window.
3. **Exclusions** (P8-4): `"$K" exclude add com.apple.TextEdit TextEdit`; `;klt` in the test document → no expansion; `"$K" exclude remove com.apple.TextEdit` → expands again, no restart needed.
4. **Unauthorized XPC caller** (P8-5, P3-6): run Agent S's probe as documented in `Scripts/xpc-probe.swift` (usage: `swiftc -O Scripts/xpc-probe.swift -o /tmp/xpc-probe && /tmp/xpc-probe`). Expected: the connection is rejected; ≥ 5 idle connections refused or harmless; the agent keeps running and expanding.
5. **Injection blocked** (P8-7): `open -n --env DYLD_INSERT_LIBRARIES=/path/to/test.dylib "$AGENT"` (harmless test dylib: `/private/tmp/claude-501/keyloom-dist/rc-1.0.0/inject-test.dylib`, prints `KEYLOOM-INJECTION-TEST: dylib loaded` to stderr if it ever loads). Expected: not loaded (no log line); the second instance exits 0 anyway.

Record: R-6.

### Step 7 — App UI walkthrough (P3-2…P3-4, P3-9, P3-15, P3-16, P4-9, P5-9, P5-10)

Follow docs/UI_WALKTHROUGH.md (Agent B) against the test database. Typing steps in it still need **⏸ CONFIRM**. Record: R-7 (and the walkthrough's own checklist).

### Step 8 — Compatibility spot checks (P0-1, P4-5, P5-3; COMPATIBILITY.md)

For each installed app below, create a **new blank document or field** used only for this check. **⏸ CONFIRM** for each app. Type `;klt`, `;klm`, `;klu`, `klw␣`, `;klc` and (where useful) `;klf`, then record per column in COMPATIBILITY.md and R-8.

| App | Dedicated target |
|---|---|
| TextEdit | `Keyloom Test.rtf`, and a new plain-text document (Format → Make Plain Text) |
| Notes | a new note, deleted afterwards |
| Safari | private window, the local `$T/docs/pw.html` edited to add a `<textarea>` and `<input>`, or a blank `about:blank` address bar test (don't press Return) |
| Chrome / Firefox (if installed) | a new guest/private window with the same local page |
| Mail | a new message with no recipient, discarded afterwards |
| VS Code | a new untitled file, closed without saving |
| Terminal | a new dedicated window; **don't press Return** after `;klm` (multiline sends Return) |
| An Electron app (Slack/Discord or other) | a draft in a private test channel or your own notes-to-self, deleted afterwards; never a real conversation |
| A SwiftUI app | Keyloom's own editor in a scratch snippet, or System Settings search field |

Then remove any input sources added in step 5. Record: R-8.

### Step 9 — Benchmarks (RC-1, P1-1…P1-8, P1-13, P2-8, P3-8, P4-8)

Sequential, nothing else running, on AC (and once on battery for idle, if wanted). Keyloom.app closed during idle measurements.

1. **⏸ CONFIRM**: only the bench's TextEdit document is open; notifications off; do not touch the keyboard or trackpad while it runs.
2. `Scripts/run-benchmarks.sh` (Agent G; default steps `preflight probe datasets stress storm flood dbstress idle`, optional `extended appmem restore`; leaks: run `sudo leaks <agent pid>` once when the script asks, because hardened runtime may refuse it without root). It must run the bench against isolated datasets (`KEYLOOM_DB`) and write raw files to `Benchmarks/results/`.
3. Afterwards restart the session agent normally: `"$K" agent restart`, and check with `status` that it uses the expected database.

Record: R-9; numbers go to docs/BENCHMARKS.md "Phase 10 (RC)" with the build, CDHash, machine and macOS version.

### Step 10 — Cleanup (ask before each item)

| # | Action | How | Default |
|---|---|---|---|
| C1 | Remove KeyloomBench grants | Input Monitoring and the PostEvent list: select KeyloomBench → **−** | **do it** |
| C2 | Restore the agent to the real database (Option B) | `launchctl unsetenv KEYLOOM_DB`; `unset KEYLOOM_DB`; quit Keyloom.app; `"$K" agent restart`; `"$K" status` shows the real library and its count | do it |
| C3 | Delete temporary data | `rm -rf "$T"` after the results are copied out (`$T/results`) | after copying results |
| C4 | Unregister the test login items | `"$K" agent uninstall` (both jobs) — only if you don't keep Keyloom installed | ask |
| C5 | Remove added input sources and layouts | System Settings → Keyboard → Text Input → Edit… | do it |
| C6 | Restore TextEdit substitutions, Terminal Secure Keyboard Entry, Focus | as before the session | do it |
| C7 | Old crash reports | `~/Library/Logs/DiagnosticReports/KeyloomAgent-*` from 5g: keep for the lead or delete | ask |
| C8 | Option A account | delete the test account when done | ask |

Record: R-10.

## 3. Results

Fill one line per step (add lines per sub-step as needed). Result: **pass**, **fail** (with a defect note), or **observed** (for questions such as R-2). Copy pass/fail per row into VALIDATION_BACKLOG.md afterwards.

| R | Step | Backlog rows | Result | Observation (what you saw, exact messages) | macOS / app versions |
|---|---|---|---|---|---|
| R-1 | Install, onboarding, grants | P9-2, P9-8, P2-1, P3-1, P8-7 (static) | | | |
| R-2 | Target-pid probe | P5-1, P1-9 | | keys: pid ? / clicks: pid ? | |
| R-3 | Diagnose, core correctness, edge cases, templates | P1-4, P1-12, P4-1, P4-2, P4-5 | | | |
| R-4 | Forms | P5-2, P5-3, P5-5, P5-6, P5-7 | | | |
| R-5 | Lifecycle 5a–5m | P2-2…P2-6, P2-9, P2-10, P3-5, P3-11, P3-12, P0-3…P0-6, P8-1…P8-3 | | | |
| R-6 | Security runtime | P0-2, P8-12, P8-4, P8-5, P3-6, P8-7 | | | |
| R-7 | App UI walkthrough | P3-*, P4-9, P5-9, P5-10 | | | |
| R-8 | Compatibility | P0-1, P4-5, P5-3 | | | |
| R-9 | Benchmarks | RC-1, P1-*, P2-8, P3-8, P4-8 | | | |
| R-10 | Cleanup | – | | | |
| – | Screen Recording prompt seen at any point? | P8-6 | | | |

Not in this session (separate runs, VALIDATION_PLAN.md): two-Mac sync (P6-*), import of a real Espanso config and the Text Replacements file below (P7-4, P7-5), update check with a real key (P9-4), Intel (P9-1), long runs and energy (P0-8…P0-10).

## Export one dummy macOS Text Replacement

Needed for P7-5: the Text Replacements importer's file structure is an assumption until one real export is checked. Export **only a dummy entry**, never your own replacements.

1. System Settings → Keyboard → (Text Input) **Text Replacements…**
2. **+** → Replace: `kltest`, With: `Keyloom test phrase` → Done/Add.
3. Create a temporary folder in Finder (e.g. `/private/tmp/kl-textrep`; ⇧⌘G in Finder to open it).
4. In the Text Replacements list, select **only** the `kltest` row (check that nothing else is highlighted) and drag it into that folder. Finder creates a `.plist` file (named "Text Substitutions.plist" on some versions, "property list.plist" on others).
5. Back in Text Replacements, select `kltest` and press **−** to delete the dummy entry.
6. Check the file holds only the dummy: `plutil -p "/private/tmp/kl-textrep/"*.plist` → one entry with `kltest` / `Keyloom test phrase`.
7. Send that file to the lead. Delete the folder afterwards.
