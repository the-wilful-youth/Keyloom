# Runtime procedures for S3 and S4 (DRAFT, not reviewed)

**Draft, 2026-12-19, corrected after a second audit the same day. Nothing here authorises any step, and every item stays BLOCKED until the maintainer reviews and
approves it.** Drafted from a source review; the `file:line` references come from that review. Independently re-checked
on 2026-12-19: an isolated app opens no XPC connection (`AgentMonitor.swift:882`) and the running status comes from the
Darwin notification state (`AgentMonitor.swift:371-385`). Everything else is evidence class 1 (source) until run.

Rules for every procedure: no `pkill`, no `kill <pid>`, no bootout or disable of `com.keyloom.agent`; agents stop only
by `launchctl bootout` of the exact test label, apps only by ⌘Q; disposable databases only; production database,
preferences and TCC untouched unless a step says otherwise and is approved.

## Facts that shape the design

- The Mach service name is fixed (`AgentIPC.machServiceName = "com.keyloom.agent.xpc"`, `AgentXPC.swift:21`), with no
  override, and an isolated app never connects (`AgentMonitor.swift:882`). **No setup in the maintainer's own account
  can test XPC-backed flows** (forms, Pause, details, permission request, the XPC peer check). Dropping the marker
  would connect to the production service and allow production login-item changes: not acceptable.
- The agent listens only with `KEYLOOM_LAUNCHD_JOB=1` inside a `com.keyloom.app` bundle (`KeyloomAgent/main.swift:44`,
  `:695-703`); that variable also enables the crash-loop guard (`:621-635`), nothing else.
- Database choice: valid marker, else `KEYLOOM_DB`, else the real database (`SnippetStore.swift:47-55`). `agent.lock`
  always lives in the real support folder; a second agent exits 0 (`main.swift:573-582`).

## Building blocks

**TJ — temporary test job** (generalises [te01-option-a.md](te01-option-a.md) §1; use its preflight P1–P11 and
teardown T1–T10 unchanged). Label `com.keyloom.agent.test.<id>`; the R7 log filter must drop every line containing
`.test.` and `.login`. Plist `$TMPDIR/<label>.plist`:

```xml
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>Label</key><string>LABEL</string>
  <key>ProgramArguments</key><array><string>OUT/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app/Contents/MacOS/KeyloomAgent</string></array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><false/>
  <key>ProcessType</key><string>Interactive</string>
  <key>StandardErrorPath</key><string>W/agent-stderr.log</string>
</dict></plist>
```

Bootstrap `launchctl bootstrap gui/$(id -u) "$TMPDIR/LABEL.plist"`; teardown `launchctl bootout gui/$(id -u)/LABEL`.
Stderr shows "index #N loaded", "cold start", "PostEvent not granted; running degraded" (stop for any expansion item)
and "another KeyloomAgent is already running" (stop: something holds `agent.lock`, go to F3). Approvals: create,
bootstrap and bootout the label; marker; preference backup and restore.

**B0 — disposable macOS account ("account B")**, needed for XPC-backed checks. The candidate is the only Keyloom
install there, with no marker and a disposable "production" database. **Permission scope (audit 2026-12-19):**
Accessibility is system-wide per Apple staff (hedged, <https://developer.apple.com/forums/thread/853725>); Input
Monitoring is widely reported as system-wide; the 27.3 PostEvent pane's scope is unknown. Grants are keyed by identifier
plus code requirement, so **granting or removing a Keyloom Agent permission in B probably changes account A's grant**.
1. **Hard stop:** `codesign -d -r-` of the candidate agent must be textually identical to account A's installed agent,
   and both leaves must equal `Packaging/release-signing-sha1.txt`. Otherwise stop. A must already hold both grants.
2. Create a standard user; log in once. In B: `ditto <OUT>/Keyloom.app ~/Applications/Keyloom.app` (not
   `/Applications`, which A shares).
3. **Before any onboarding in B**, read the grants without prompting: `open -n -W --stderr ~/k.err
   ~/Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app --args --diagnose; cat ~/k.err`
   (`[listen] Input Monitoring preflight=…`, `[post] PostEvent preflight=…`, agent `main.swift:564-568`).
   `preflight=true` on both: grants are machine-wide, proceed with **no permission action in B at all**. `false`:
   stop and re-plan (fresh approval).
4. **Never** click "−" or switch a Keyloom Agent permission row off in B; B's teardown leaves permissions untouched.
5. From A, before and after: `launchctl print gui/<uidA>/com.keyloom.agent` (runs), production database SHA-256, the
   te01 P7 checksums; afterwards, A's agent still expands and A's diagnose still shows both `preflight=true`.
6. Quit A's Keyloom.app while B is active: the Darwin status name is shared by all users (`notify(3)`), so A's app may
   read B's agent pid, fail `kill(pid, 0)` with EPERM and show "not running" (source prediction). Count agents per user
   with `pgrep -U <uid> -x KeyloomAgent`.
7. Teardown in B: Delete All Local Data (with login items) last, quit, delete `~/Applications/Keyloom.app`; delete the
   account from A (Users & Groups). Permission records stay: they are the ones A uses.
Isolated by B: home folder, launchd `gui/<uid>` domain, preferences, LaunchServices database, login Keychain,
pasteboard. Not isolated: `/Applications`, Darwin notification names, (probably) permission records. Approvals: create
and delete account B; install into B's `~/Applications`; the diagnose run.

## Procedures

| Item | Where | Status |
|---|---|---|
| V-31 terminal control characters | TJ, own account | DRAFT |
| SA-3 save panel refuses data-folder backup | S2 window (isolated app) | DRAFT |
| TE-02 CLI refusals | marker + CLI only | DRAFT |
| V-19a sleep/wake, screen lock | TJ | DRAFT |
| S-05a `DYLD_INSERT_LIBRARIES` | TJ with environment | DRAFT |
| V-21 no network with sync on | S2 window + TJ | DRAFT (in-memory sync running: not verified) |
| V-09 restore / Delete All | part 1 isolated, part 2 account B | DRAFT |
| V-33 forms | account B | DRAFT (replacement, not a true concurrent race) |
| V-19b logout/login, fast user switching | account B | DRAFT |
| S-05b non-matching XPC client | account B | DRAFT |
| V-14 idle | TJ or installed candidate | DRAFT |
| V-15 100k snippets | TJ on a dataset database | DRAFT |
| V-12 tap timeout | — | BLOCKED: no reviewed procedure |

### V-31
Setup: S2's `$W`; with no marker, `KEYLOOM_DB="$W/db/keyloom.sqlite3" "$K" list` shows `;kclip` = `[{clipboard}]`;
te01 P1–P11, R1–R3 with label `com.keyloom.agent.test.v31`; skip R4–R6 (no app). Record `T=$(date '+%Y-%m-%d %H:%M:%S')`.
Afterwards R7, then T2–T10.
1. Clipboard backup (approval): `pbpaste > "$W/clip-backup.txt"`. Plain text only: an image or RTF can't be restored;
   accept that or stop.
2. Terminal frontmost (the refusal covers the built-in terminal bundle IDs, `TerminalSafety.swift:12-16`); run `cat -v` (echo only, no shell executes typed text). For each payload set the clipboard, then type
   `;kclip`: `printf 'a\017b' | pbcopy` (⌃O), `printf 'a\004b' | pbcopy` (⌃D), `printf 'a\033b' | pbcopy` (Esc),
   `printf 'a\tb' | pbcopy` (Tab). Repeat in iTerm if installed. Don't type `;kform` (forms open the app).
3. Expected: ⌃O, ⌃D, Esc: beep, `;kclip` stays, nothing erased or inserted (`main.swift:139-143`, `:259-281`;
   `TerminalSafety.swift:49-51`); Tab expands to `[a<TAB>b]`. `log show --start "<T>" --predicate 'subsystem ==
   "com.keyloom.agent"'` shows "expansion with a line break or control character not typed" per refusal.
4. Teardown: `pbcopy < "$W/clip-backup.txt"`, TJ teardown. Stop if anything is erased or inserted.

### SA-3 (inside the S2 window, after R4)
`mkdir -m 700 "$W/backups"`. Settings → Data & Backups → **Back Up Now…** (`SettingsView.swift:490`; ⌘⇧G in the panel) into: the real support folder (any name); `…/Keyloom/agent.lock` (accept Replace); `$W/db/x.sqlite3`;
control `$W/backups/`. Expected: the first three show the alert "Choose another folder." (`ArchiveTransfer.swift:101`) before anything is written
(`ArchiveTransfer.swift:83`, `:98-114`; `SnippetStore+Data.swift:159-180`); the control saves a file with mode 600 (`stat -f %Lp`). Stop if any
file in the real support folder changes (compare `ls -la` and P7/T9).

### TE-02
Setup: `W="$HOME/KeyloomTest/v100-te02"` (must not exist); `mkdir -m 700 "$W" "$W/db"`;
`KEYLOOM_DB="$W/db/keyloom.sqlite3" "$K" add --shortcut ';kok' --content 'plain ok'`; te01 P1–P4, P7, P8, P10, P11. No job,
no app. Needs a written amendment of te01's "no `keyloom sync`" rule.
1. `for a in start restart enable disable uninstall; do "$K" agent $a; echo "exit=$?"; done`: each prints "refusing
   `agent <a>` during a test-isolation session…" with `exit=1`, before any reconcile (CLI `main.swift:695-698`).
2. `"$K" agent status`: allowed, read-only.
3. Keychain baseline: `security find-generic-password -s com.keyloom.sync -a keyring; echo $?` (record exit code and
   `mdat`).
4. `mkdir "$W/syncdir"; "$K" sync setup "$W/syncdir"`: in-memory keyring under isolation, `sync.json` under `$W/db`.
5. `"$K" sync status`: `key:        none on this Mac` (`SyncCommands.swift:139-140`).
6. Repeat 3: unchanged. Optional, separate approval: `"$K" agent stop` (signals only the production label; record its
   output verbatim; from source a loaded-but-not-running job gives `launchctl failed (<n>): …`, exit 1). Teardown: `"$K" sync disable`; te01 T6, T7, T9; `rm -rf "$W"`.

### V-19a (TJ `…test.v19`, S2's database)
Before: System Settings → Lock Screen → "Require password immediately" (approval; restore afterwards). `;kok` expands.
In Terminal `sleep 15; pmset displaysleepnow`; click into TextEdit, type `;ko`, touch nothing; after the display sleeps,
unlock with **Touch ID** (no keystrokes) and type `k`: no expansion. Without Touch ID record NOT VERIFIED: typing the
password, ⌃⌘Q or a click resets the buffer by itself (`main.swift:297-313`), so they can't isolate the lock
notification (`SystemEvents.swift:48`). Then Sleep 2 min, wake, `;kok` expands. `launchctl print
gui/$(id -u)/com.keyloom.agent.test.v19` shows the same pid and `runs = 1`; `pgrep -U "$(id -u)" -x KeyloomAgent`
prints one pid. Teardown T1–T10.

### S-05a (TJ `…test.dyld`)
Static: `codesign -dvvv --entitlements - <agent bundle>` shows `flags=…runtime` and no
`allow-dyld-environment-variables` / `disable-library-validation`. Runtime: add `EnvironmentVariables` with
`DYLD_INSERT_LIBRARIES=$W/does-not-exist.dylib` and `DYLD_PRINT_LIBRARIES=1` (absolute paths; still no
`KEYLOOM_LAUNCHD_JOB`). Evidence that launchd passed them: the `environment` block of `launchctl print`. Expected: normal
start ("event tap created"), no `dyld[` lines; a honoured missing library would abort the launch. Limitation: can't tell
"launchd stripped them" from "dyld ignored them".

### V-21 network (S2 setup through R4, plus sync set up in the app with folder `$W/syncdir`)
The app makes no automatic update check (the only call site of `updates.check()` is `ArchiveTransfer.swift:247`). Save
an edit every few minutes; `APP_PID=<R4 pid>; AGENT_PID=<R2 pid>; for i in $(seq 1 20); do Scripts/measure-network.sh
"$APP_PID" app-sync-$i; Scripts/measure-network.sh "$AGENT_PID" agent-sync-$i; sleep 30; done` (read-only;
writes git-ignored `Benchmarks/results`). Expected `sockets=0 nettop_flows=0`; snapshots can miss short connections.
Confirm `sync.json`'s last success changes; if it doesn't, the network part is INCONCLUSIVE.

### V-09
Part 1 (S2 window): Settings → Data & Backups → Back Up Now… to `$W/backups/b1.sqlite3`; Restore from Backup… with the test agent running: no freeze, windows reload;
under isolation the agent is not stopped, by design (`AppModel.swift:138-141`); Delete All is refused
(`AppModel.swift:79`). Part 2 (account B): `log stream --level info --predicate 'subsystem == "com.keyloom.agent"' >
~/v09-log.txt` (stop it with ⌃C afterwards); Back Up Now…, then Restore from Backup…: the log shows "shutting down on
signal 15" before the database replacement (`stat -f '%.6Fm'`), windows reload; start the agent, then Delete All (with login items): same stop proof, then the empty
library. Read-only extras: `APP="$HOME/Applications/Keyloom.app" Scripts/validate-lifecycle.sh status` only (never `kill9` or
`crash-loop`); its `pgrep -x KeyloomAgent` counts every user's agents. Delete All last (it is also B0 teardown).

### V-33 (account B; TextEdit D1 and D2)
Setup: `K="$HOME/Applications/Keyloom.app/Contents/MacOS/keyloom"; "$K" add --shortcut ';kform' --template --content
'{field:name|label=Name} done'; "$K" add --shortcut ';kok' --content 'plain ok'`.
`;kform` in D1 (panel opens, nothing erased); without submitting, `;kform` in D2: the first request is replaced (one form
at a time, `Forms.swift:50-52`) and submitting it types nothing; submit
`Zoë 👩🏽‍💻`: only D2 gets `Zoë 👩🏽‍💻 done`. Esc cancels. Fill, click another window, submit: typed in the original
target, or nothing typed and Copy offered (`.contextLost`, `Forms.swift:153-165`). A form left open > 120 s expires. Limitation: a replacement, not a truly concurrent submission race.

### V-19b (account B)
Start at login on; log out and in: one agent for B's uid, `;kok` expands. Fast user switching A → B → A, expanding in
each: at most one agent per uid (`pgrep -U <uid> -x KeyloomAgent`). Predicted from source: A's app may show "not running"
while B's agent publishes last (shared notification name, EPERM from `kill`); record what it shows.

### S-05b (account B, B's agent running)
Run a small Swift probe that opens `NSXPCConnection(machServiceName: "com.keyloom.agent.xpc")` and calls `status`.
Expected: an error or invalidation, never a reply (the listener enforces the code requirement,
`main.swift:492-494`, `:695-699`). Probe text: in the audit record; not yet compiled. Positive control: the app shows the agent version.

### V-14
Setup: te01 P1–P11, R1–R3 (`…test.v14`), skip R4 (no app); `ps -o command= -p <R2 pid>` is the candidate. Then
`KEYLOOM_PID=<R2 pid> KEYLOOM_AGENT_APP="<OUT>/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app"
Scripts/measure-idle.sh 1800 30`; hands off. Expected: mean CPU < 0.1 %, 0 idle wakeups, end footprint ≈ start. Stop on
"agent exited during the run". Teardown R7, T2–T10. The test-job agent has no XPC listener: record that difference.

### V-15 (without `bench-dataset.sh`) — BLOCKED: no KeyloomBench.app exists
KeyloomBench needs Input Monitoring and PostEvent; without them it **requests access and exits 77**
(`Benchmarks/KeyloomBench/main.swift:165-167`). It doesn't identify the agent it measures, so identity comes from R2.
0. Maintainer: `Scripts/bundle-bench.sh` (release build, maintainer only); record `codesign -dvvv` and `-d -r-` of
   `KeyloomBench.app`; check in System Settings, launching nothing, that it is listed and on in both panes; else grant
   (approval).
1. Dataset, no marker, production agent not running: `W="$HOME/KeyloomTest/v100-v15"; test ! -e "$W" && mkdir -m 700
   "$W" "$W/db"`; `python3 -I Scripts/gen-dataset.py 100000 "$W/ds-100000.json" 0 2> "$W/dataset-stats.txt"`;
   `KEYLOOM_DB="$W/db/keyloom.sqlite3" "$K" import "$W/ds-100000.json"`; `stat -f %z "$W/db/keyloom.sqlite3"`.
2. te01 P1–P11 (marker = `$W/db/keyloom.sqlite3`); TJ `…test.v15` with `StandardErrorPath` `$W/agent-stderr.log`;
   R1–R3 incl. `lsof -p $PID` showing `$W/db` and the real `agent.lock`. Stop on "running degraded", "another
   KeyloomAgent", exit 77, or more than one `pgrep -U "$(id -u)" -x KeyloomAgent`.
3. Startup and memory: `grep -m1 'index #1'` and `grep -m1 'cold start'` in the stderr log; `sleep 2; footprint -p $PID`;
   `ps -o rss= -p $PID`.
4. Reloads: `for i in 1 2 3 4 5; do touch "$W/db/keyloom.sqlite3"; "$K" reload --wait 30; done`; footprint again.
5. Expansions: memory as in `bench-expansion.sh:18-19`; `: > "$W/bench-target.txt"; open -a TextEdit
   "$W/bench-target.txt"; sleep 3`; `top -c d -l 100000 -s 1 -pid $PID -stats pid,cpu,idlew,power > "$W/cpu.raw" &
   TOP=$!`; `open -g -W -n --stdout "$W/bench.log" --stderr "$W/bench.log" "<KeyloomBench.app>" --args --iterations 1000
   --gap-ms 40 --template-iterations 20`; `kill "$TOP"` (this procedure's own child only); memory again. Invalid on
   `ABORT`, exit 77 or any input during the run.
6. Teardown: ⌘Q TextEdit (Don't Save); `launchctl bootout gui/$(id -u)/com.keyloom.agent.test.v15`; te01 T3, T5–T9;
   record, then `rm -rf "$W"`.

### V-12 — BLOCKED
The re-enable path is `main.swift:305-342` (backoff unit-tested). A SIGSTOP/SIGCONT probe of the test job was
considered but not adopted: it isn't known that macOS times out a listen-only tap, and a failed SIGCONT leaves a
stopped process. Needs review before any attempt.

## Open questions

1. Are TCC records for `com.keyloom.agent` per user or machine-wide? Settled at runtime by B0 step 3 before any grant.
2. Does A's app react to B's global status notifications?
3. Does in-app sync complete with an in-memory key under isolation (V-21)?
4. What does `keyloom agent stop` print when the production job is loaded but not running?
5. Is there an existing, granted KeyloomBench.app for V-15, and what is its CDHash?
6. The te01 session rules forbid `keyloom sync`; V-21 and TE-02 need their own sessions or an amendment.
