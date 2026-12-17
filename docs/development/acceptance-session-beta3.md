# Beta.3 runtime acceptance session (build 23)

**Status: prepared 2026-12-15, not run. Needs the maintainer's explicit approval (see "Approvals") before any step.**
One batched session for everything build 23 changed that unit tests can't reach. Results go into
[VALIDATION_BACKLOG.md](../VALIDATION_BACKLOG.md) and the "Validation status" section of [testing.md](testing.md).

| Block | Covers | Isolation | Time |
|---|---|---|---|
| S | setup: baseline, rollback copy, release-signed build 23 installed in place, harness bundles | none needed (no data opened) | about 15 min |
| D | V-26 benchmark (and V-33 regression: every expansion goes through the new all-or-nothing insertion) | `bench-isolated.sh` (own marker) | about 5 min, hands off |
| E | V-03 stress at 12 ms/key, long bodies, V-04 Terminal multi-line regression | `compat-run.sh` (own marker) | a few min, hands off |
| M | plan A1 and B, V-31, V-32, V-27 opt-in, forms regression (V-33) | manual test-isolation marker | about 25 min |
| L | V-09: Restore and Delete All with the launchd agent | separate disposable macOS user account | about 30 min, **optional, separate approval** |
| T | teardown and verification | | about 5 min |

Already done, not repeated: cross-process plan steps 1 to 3 (CLI, 52/52, 2026-12-14); the agent's load path for invalid
bodies (V-32, 7/7); app-side maintenance with real child processes (`MaintenanceCrossProcessTests`, 10/10 runs).

## Approvals

The session needs a "yes" to each of these, in this form:

1. **Release-sign build 23:** run `Scripts/release-sign.sh` (it asks for the release keychain password itself). The output
   is a local `Keyloom.app`; nothing is packaged (`package-dist.sh` is not run) or published.
2. **Install it over `/Applications/Keyloom.app`** (beta.2 build 22), after a rollback copy. Same release certificate
   (leaf `be887dbf…`), so the designated requirement is unchanged and the existing Keyloom grants still match; this is also
   the in-place upgrade path (release checklist item 4). Rollback restores build 22 the same way.
3. **Harness grants:** build `KeyloomBench.app` (`Scripts/bundle-bench.sh`) and `KeyloomCompat.app`
   (`Scripts/bundle-compat.sh`), signed with the local development identity, and grant KeyloomBench Input Monitoring and
   Accessibility, and KeyloomCompat Accessibility. Removed again in T.
4. **Keyloom grants only if missing:** if build 23's agent reports Input Monitoring or Accessibility missing, grant them in
   System Settings. With approval 2 they should already match; nothing is changed if they do.
5. **A test-isolation marker** in `~/Library/Application Support/Keyloom/test-isolation` during M (the mechanism every
   Keyloom process uses to open a test database instead of the real one; fail-closed). D and E create and remove their own.
6. **Temporary changes, restored in T:** the clipboard (saved first, text only), and the agent preference
   `AdditionalTerminalBundleIDs` (step M7; deleted afterwards if it didn't exist before).
7. **Optional, L:** create and later delete a standard macOS user account for V-09.

Not involved: the real snippet database (checksummed before and after, never opened), the Keychain sync key, login
items, packaging, publishing, the CHANGELOG version or the build number.

## S. Setup

```sh
W=~/KeyloomTest/beta3-accept; mkdir -p "$W"; cd ~/Anurag/Projects/Keyloom
SUP="$HOME/Library/Application Support/Keyloom"
# S1 nothing Keyloom running, no marker
pgrep -lx KeyloomAgent; pgrep -lx KeyloomApp; ls "$SUP/test-isolation"      # expect: nothing
# S2 baseline (compared in T)
{ shasum -a 256 "$SUP/keyloom.sqlite3"; shasum -a 256 ~/Library/Preferences/com.keyloom.app.plist ~/Library/Preferences/com.keyloom.agent.plist 2>&1
  defaults read com.keyloom.agent AdditionalTerminalBundleIDs 2>&1; codesign -dvvv /Applications/Keyloom.app 2>&1 | grep -E "CDHash|Authority"; } > "$W/baseline.txt"
# S3 rollback copy of build 22
ditto /Applications/Keyloom.app "$W/Keyloom-build22.app"
# S4 release-signed build 23 (approval 1)
Scripts/release-sign.sh --out "$W/dist"
codesign -dr - "$W/dist/Keyloom.app" | grep be887dbf && plutil -extract KeyloomVersion raw "$W/dist/Keyloom.app/Contents/Info.plist"   # expect 1.0.0-beta.3
plutil -extract CFBundleVersion raw "$W/dist/Keyloom.app/Contents/Info.plist"                                                         # expect 23
# S5 install in place (approval 2)
rm -rf /Applications/Keyloom.app && ditto "$W/dist/Keyloom.app" /Applications/Keyloom.app
# S6 harnesses (approval 3), then grant them in System Settings → Privacy & Security
Scripts/bundle-bench.sh; Scripts/bundle-compat.sh
```

Expected: S4 prints the release leaf, `1.0.0-beta.3` and `23`. Stop if not.

## D. V-26 benchmark (hands off)

Do Not Disturb on, nothing else open in front, don't touch keyboard or mouse (the build 22 attempt was invalidated by a
focus change).

```sh
Scripts/bench-isolated.sh
```

Expected: the output folder is `~/KeyloomTest/bench/1.0.0-beta.3-23-<time>` (proves the build); 1,000/1,000 expanded;
edge cases all PASS; templates 0 failures, counter strictly increasing; **plain p95 < 20 ms** (hard ceiling; < 10 ms
preferred); 0 Keyloom leaks; footprint < 10 MiB; idle 0 % and 0 wakeups; "real database sha256: before X, after X".
Run once. Re-run only if it aborted or reports another build (invalid run). If p95 ≥ 20 ms: stop, keep the output, and
profile before changing anything (no speculative changes).

## E. Compatibility harness (hands off)

```sh
Scripts/compat-run.sh --apps textedit,chrome,vscode,terminal
```

Expected: plain, multiline, unicode, template, cursor, rapid, long and max cases verified in TextEdit, Chrome and VS Code;
**stress (12 ms/key)** "expanded or left exactly as typed" with no erased or interleaved characters (V-03; beta.2 VS Code
2/26 failed); Terminal **multi-line refused** with no submitted line (V-04 regression); real-DB checksum unchanged.

## M. Manual block under a test-isolation marker

```sh
K=/Applications/Keyloom.app/Contents/MacOS/keyloom
AGENT=/Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app
DB="$W/db/keyloom.sqlite3"; mkdir -p "$W/db"
pbpaste > "$W/clipboard-saved.txt"                                          # approval 6
# M0 seed (before the marker, per-process KEYLOOM_DB)
KEYLOOM_DB=$DB $K add --shortcut ';kok' --content 'plain ok'
KEYLOOM_DB=$DB $K add --shortcut ';kclip' --content '[{clipboard}]' --template
KEYLOOM_DB=$DB $K add --shortcut ';ktab' --content "$(printf 'a\tb')"
printf 'line 1\nline 2\n' | KEYLOOM_DB=$DB $K add --shortcut ';kml' --content -
KEYLOOM_DB=$DB $K add --shortcut ';kform' --content '{field:name|label=Name} done' --template
/usr/bin/python3 -I - "$DB" <<'EOF'
import sqlite3, sys, uuid
db = sqlite3.connect(sys.argv[1]); dev = db.execute("SELECT value FROM meta WHERE key='device_id'").fetchone()[0]
for sc, body in [(";kempty", ""), (";khuge", "x" * 20001)]:
    db.execute("INSERT INTO snippets (id,name,shortcut,content,created_at,modified_at,device_id) VALUES (?,?,?,?,0,0,?)",
               (str(uuid.uuid4()).upper(), sc, sc, body, dev))
db.commit()
EOF
KEYLOOM_DB=$DB $K backup "$W/b5.sqlite3"
KEYLOOM_DB=$DB $K add --shortcut ';kextra' --content 'extra'; KEYLOOM_DB=$DB $K backup "$W/b6.sqlite3"
# M1 marker (approval 5) and the agent, started directly (not the launchd job)
printf '%s\n' "$DB" > "$SUP/test-isolation"
open -n "$AGENT"; sleep 2; $K status                                        # expect: database = $DB, agent running
```

| Step | Do | Expected |
|---|---|---|
| M2 (A1) | `KEYLOOM_DB= T=$(mktemp -d); env KEYLOOM_DB=$T/none/k.sqlite3 $AGENT/Contents/MacOS/KeyloomAgent --diagnose; ls $T/none` (run before M1, or it reports the marker's DB) | "[store] … no database yet"; `$T/none` doesn't exist |
| M3 (V-32) | `$K status`; in a new TextEdit document type `;kok`, `;kempty`, `;khuge` | index counts 6 (or 5 + 1 after `;kextra`) and excludes the two bad rows; `;kok` expands; `;kempty` and `;khuge` stay exactly as typed, nothing erased, TextEdit stays responsive; `log show --last 5m --predicate 'process == "KeyloomAgent"' \| grep skipped` shows "index skipped 2 invalid entries" |
| M4 (V-31) | Terminal: run `cat > /dev/null` (sink: nothing typed can run). `printf '\017' \| pbcopy` (⌃O), type `;kclip`. Then `printf '\033' \| pbcopy` (Esc) and `printf 'x\004y' \| pbcopy` (⌃D), `;kclip` each | each refused **before erasing**: beep, `;kclip` stays visible, cat keeps running; log shows "expansion with a line break or control character not typed: the target is a terminal" |
| M5 (V-31 Tab) | still in the sink: `printf 'a\tb' \| pbcopy`, `;kclip`; then `;ktab` | both typed (`[a<Tab>b]`, `a<Tab>b`), nothing refused. In TextEdit, `;kclip` with the ⌃O clipboard expands (refusal is terminal-only) |
| M6 (V-04, V-31 menu text) | Terminal sink: `;kml` | refused as before. Menu-bar wording ("line breaks or control characters") is checked only if the app is opened under the marker; that writes the app's normal preferences domain, so back up `~/Library/Preferences/com.keyloom.app.plist` first or skip |
| M7 (V-27) | `defaults write com.keyloom.agent AdditionalTerminalBundleIDs -array-add "com.microsoft.vscode "` (wrong case, trailing space); `pkill -x KeyloomAgent; open -n "$AGENT"`; VS Code integrated terminal running `cat > /dev/null`: `;kml`, then `;kok` | `;kml` refused, `;kok` expands; then `defaults delete com.keyloom.agent AdditionalTerminalBundleIDs` (only if S2 showed it absent) and restart the agent |
| M8 (B1, B2) | agent running: `$K restore "$W/b5.sqlite3" --yes; $K reload --wait 5; $K status`, then b6, five times alternating; then `$K doctor --repair` | each time the index count matches the restored backup (b5 vs b6 differ by `;kextra`), and only the restored snippets expand (`;kextra` in TextEdit); repair keeps the count. **Fixture error:** b5/b6 contain `;kempty`/`;khuge`, and restore rejects such backups (correct). Delete those two rows after M3 and back up clean copies first (session record: c5/c6) |
| M9 (V-33 regression) | open Keyloom.app under the marker (see M6 caveat); in TextEdit type `;kform`, enter a name, submit | form opens, submitted text is inserted once; the shortcut is erased only on insertion. The two-form race itself (second form within the 1.5 s focus wait) and a failed event creation can't be staged by hand: they stay code-reviewed and compiled only |

iTerm is not installed on this Mac: its control-character behaviour stays untested (documented, not assumed equal to
Terminal's).

## L. V-09 with the launchd agent (optional, separate approval)

Delete All is refused under test isolation by design, and Restore under isolation skips the agent stop, so the live
launchd path can only run against non-isolated data. Use a throwaway macOS account so no real data is involved.

1. System Settings → Users & Groups → add a Standard user `kltest`; log in to it (fast user switching).
2. Open `/Applications/Keyloom.app`, complete onboarding, grant the permissions it asks for in that account, start the
   agent from the app, add three snippets, Data & Backups → Back Up.
3. Add a fourth snippet. With the agent running, Restore the backup: the agent stops (menu status), the restore completes,
   the agent starts again and only the three restored snippets expand.
4. During a restore of a large backup (`keyloom` in Terminal: generate 20,000 snippets as in `cli-lock-e2e.sh`), run
   `launchctl kickstart gui/$(id -u)/com.keyloom.agent`: it exits 0 at once (`launchctl print gui/$(id -u)/com.keyloom.agent`
   "last exit code = 0") and the restore completes.
5. While `keyloom add` loops in Terminal, start Restore in the app: the loop reports the busy message, nothing is
   corrupted (`keyloom doctor` integrity passed).
6. Delete All Local Data with the agent running: the agent stops first, `~/Library/Application Support/Keyloom` is gone,
   no `.Keyloom-deleting-*` folder remains, and opening Settings → Permissions doesn't recreate the folder.
7. Log out, delete `kltest` with its home folder.

## T. Teardown and verification

```sh
pkill -x KeyloomAgent; osascript -e 'quit app "Keyloom"' 2>/dev/null; sleep 2
pgrep -lx KeyloomAgent; pgrep -lx KeyloomApp            # expect nothing; only then:
rm -f "$SUP/test-isolation"
pbcopy < "$W/clipboard-saved.txt"
defaults read com.keyloom.agent AdditionalTerminalBundleIDs   # must match baseline.txt
shasum -a 256 "$SUP/keyloom.sqlite3"                          # must equal baseline.txt
```

Then: remove KeyloomBench and KeyloomCompat in System Settings → Privacy & Security ("−") and delete their bundles.
Keep build 23 installed if the session passed; otherwise roll back:
`rm -rf /Applications/Keyloom.app && ditto "$W/Keyloom-build22.app" /Applications/Keyloom.app`.
Record every result (pass, fail, not run, with the output folder) in VALIDATION_BACKLOG.md (V-03, V-04, V-09, V-26,
V-27, V-31, V-32, V-33) and testing.md.

## Pass criteria for release preparation

D: plain p95 < 20 ms, 1,000/1,000. E: no stress failure, Terminal refusal intact. M3 to M5, M8: as expected. Any
failure stops release preparation until the cause is found. L is required for V-09 unless the maintainer accepts the
live launchd path as a disclosed beta limitation (unit tests with real child processes cover the logic).

## Session record: 2026-12-15 (build 23, release-signed)

Workspace `~/KeyloomTest/beta3-accept/` (baseline.txt, logs, scripts). Real database SHA-256 before the session
`48ed6b42…b30c4`; checked unchanged before every isolated operation. **Status key:** PASS = verified by tool output or
log; USER-OBSERVED = reported by the maintainer, not corroborated; NOT VERIFIED = the evidence is missing or contradicts
the observation.

| ID | Check | User-observed | Log / tool evidence | Status |
|---|---|---|---|---|
| S | Rollback copy of build 22; build 23 installed | – | `Keyloom-build22.app` diff-identical, deep verify ok; installed `1.0.0-beta.3` (23), Authority Keyloom Release, agent DR leaf `be887dbf…` | PASS |
| A1/M2 | `--diagnose` creates nothing | – | "no database yet", folder absent, exit 0 (A1-diagnose.txt) | PASS |
| D (V-26) | Benchmark, build 23 | – | 1,000/1,000, p50 6.27, **p95 11.55**, p99 12.59 ms, max 59.0; 18/18 edge; 0 leaks; agent CDHash `6d6c5a3f…` = installed; on battery. `~/KeyloomTest/bench/1.0.0-beta.3-23-20261215-014625` | PASS (< 20 ms ceiling; above the 10 ms preference) |
| E (V-03, V-04) | Compat: TextEdit, Chrome, VS Code, Terminal | – | 47 verified, 1 failed: Terminal unicode (zsh draws ZWJ as `<200d>`; same in every run since build 18; documented). Stress 12 ms/key 5/5 in all four (V-03; VS Code was 2/26 failing in beta.2). Terminal multi-line: blocked flag set, 0 lines submitted (V-04). `~/KeyloomTest/compat/1.0.0-beta.323-20261215-014952` | PASS (known zsh display limit) |
| M1 | Isolation | – | marker → test DB; `keyloom status` resolves it; agent pid 99756 started with `open -n` | PASS |
| M3 (V-32) | Load path | – | log 01:56:11 "index skipped 2 invalid entries", "index #1 loaded: 6 snippets" (6 of 8 rows) | PASS |
| M3 (V-32) | Keystroke path: `;kok` expands, `;kempty`/`;khuge` stay, TextEdit responsive | reported as expected (`;kok` reported as "ok"; the body is "plain ok") | one key-post burst at 02:11:15; no per-expansion record (logged at debug level, not persisted) | USER-OBSERVED |
| M4 (V-31) | ⌃O, Esc, ⌃D via `;kclip` refused in Terminal sink | reported as expected | **no** "control character not typed" notice from pid 99756 (notice level is persisted: the same notice appears at 01:54:35 from block E's agent); status flag clear | NOT VERIFIED (contradicting evidence) |
| M5 (V-31) | Tab expands in Terminal; ⌃O expands in TextEdit | reported as expected | no record (debug level) | USER-OBSERVED |
| M6 (V-04) | `;kml` refused in Terminal sink | reported as expected | no refusal notice from pid 99756 | NOT VERIFIED (contradicting evidence); block E verified the same refusal automatically |
| M8 (B1, B2) | 5 × alternating restore with the agent running, then repair | – | runbook fixtures b5/b6 were **rejected** by restore ("`;kempty`: content is empty", rc 4, nothing replaced): correct fail-closed backup validation, runbook fixture error. Rerun with clean c5 (5) / c6 (6) built on the test DB: 10/10 restores rc 0, index count matched each time (5/6), `;kextra` present only after c6, integrity passed, no journal, agent pid unchanged, 10 kept copies; repair clean. M8.log | PASS (with fixture deviation) |
| M8 | `;kextra` expands after restoring c6 (TextEdit) | maintainer replied "done"; outcome not described | live debug stream (live-agent.log, 02:35 → 20:50): no entry; no agent activity in the system log after 02:34 | USER-OBSERVED, NOT VERIFIED |
| M7, M9, L | V-27, V-33, V-09 | – | maintainer directed teardown after M8 (no agent restart) | NOT RUN |
| T | Teardown | – | agent stopped by name, no Keyloom process; marker removed; clipboard restored (RTF + text, text SHA-256 identical); `com.keyloom.agent` domain still absent; real DB `48ed6b42…b30c4`, 110592 bytes, mtime Dec 7 20:32 = baseline; `com.keyloom.app.plist` `95a0d9c7…` = baseline; launchd job not running = baseline | PASS (harness grants and bundles: pending) |

Observation (not a defect): `keyloom doctor` reports "index 6 vs 8 enabled in database (try `keyloom reload`)" when
rows the agent deliberately skips (empty, over-limit) are present; reload doesn't change it. Wording could name skipped rows.

Evidence gap: from 02:11 on, the agent (pid 99756) logged no expansion, refusal or other keystroke event, although the maintainer reports M3–M6 and M8 behaved as expected; block E's agent logged refusals normally. Cause unknown (not investigated in this session). Before release, repeat M4/M6 and one plain expansion with `log stream --level debug` running, so each event has a log line.

**Decision (maintainer, 2026-12-15):** keep build 23 installed; no rollback. Release status: **not ready** until V-31 has
log evidence or is explicitly accepted as an open limitation. Code reading: plain and template expansions both reach
`blockedInTerminal`, which logs every refusal at notice level, so the missing lines point to no match reaching that check
in pid 99756, not to a logging gap; confirm with a narrow M4/M6 repro under `log stream --level debug`.

## Session record: 2026-12-16 (release decision)

Checked before the decision: build 23 (`1.0.0-beta.3`, 23, Keyloom Release, agent CDHash `6d6c5a3f…`) installed; no
Keyloom process, no test-isolation marker, `com.keyloom.agent` domain absent; real DB `48ed6b42…b30c4` = baseline.
The persisted 2026-12-15 agent log lines were no longer in the unified log, so the session record above can't be
re-checked. `live-agent.log` (2026-12-15) holds only its header for 18 h, not even the agent's shutdown line at teardown:
the stream itself probably wasn't recording, so its silence is inconclusive.

The narrow repro `~/KeyloomTest/beta3-accept/repro-v31.sh` (R1 `;kml` and R2 `;kclip` with ⌃O in the Terminal sink,
R3 `;kok` in TextEdit, R4–R5 the M7 steps in the VS Code integrated terminal) was prepared with agent-identity,
isolation and live-log checks, and **never run**: no `repro-*` output exists. The maintainer stopped testing.

| ID | Check | Evidence | Status |
|---|---|---|---|
| V-31 / V-04 (M4, M6) | Terminal refusal of control characters and line breaks, manual | unit test `controlCharactersAreRefusedInTerminals`; block E (2026-12-15) refused multi-line in Terminal automatically (blocked flag, 0 lines submitted); manual repeat user-observed only, the 2026-12-15 logs inconclusive, the repro not run | NOT VERIFIED (manual); **accepted limitation** |
| V-27 (M7) | VS Code integrated terminal opt-in | unit tests (case and whitespace matching) only | NOT RUN; **accepted limitation** |
| V-33 (M9) | Two-form race, all-or-nothing insertion | compiled; source review of `Sources/KeyloomAgent/Forms.swift` (`submittedTargets` keeps the first form's app counted after a second form opens). The race needs a second form within the ≤ 1.5 s focus wait: not stageable by hand | NOT RUN; **accepted limitation** |
| V-09 (L) | Restore and Delete All with the launchd agent | supporting, incomplete: `MaintenanceCrossProcessTests` (real child processes, 10/10 runs), `Scripts/test-cli.sh`, M8 10/10 restores with a running agent (isolated path, which skips the agent stop) | NOT RUN; **accepted limitation** |

**Decision (maintainer, 2026-12-16):** stop testing; accept V-31, V-27, V-33 and V-09 as known limitations of
1.0.0-beta.3, disclosed in the release notes. None of them is described as passed. The release notes stay a draft until
the maintainer approves publication; packaging, tagging and publishing are the maintainer's.

## Session record: 2026-12-17 (V-28 attempt)

`~/KeyloomTest/beta3-accept/v28-session.sh` (output `v28-20261217-004536`): checked build 23 (app CDHash `be9c672f…`,
agent `6d6c5a3f…`) and the real DB baseline, set the marker, started the agent (`open -n`, pid 34233, test DB, 6 snippets)
and Keyloom.app (pid 34254) from `/Applications`. Session 00:45:42–00:47:29.

| ID | Check | Evidence | Status |
|---|---|---|---|
| U1–U3, E1–E4, S1–S2, O1, P1, M1, K1, VO1–VO4 | V-28 window, editor, Settings, welcome guide, permissions, menu bar, keyboard, VoiceOver (17 checks) | `results.md` identical to the blank template; no screenshots; maintainer confirmed none was performed | NOT RUN |
| T | Teardown | marker removed; app preferences restored (export identical; plist SHA-256 `95a0d9c7…` = baseline); real DB `48ed6b42…b30c4` unchanged | PASS |
| TE-01 | Isolation of the app's agent status check | launchd started the production job on demand every ~10 s while the isolated app ran, and the 00:47:41 start stayed running on the real database after the marker was removed ([backlog](../VALIDATION_BACKLOG.md#test-environment-defects)) | FAIL (test-environment defect) |

Recovery (maintainer-approved): `keyloom agent stop` (rc 0). Afterwards: no KeyloomAgent or KeyloomApp process, also 15 s
later; launchd job `com.keyloom.agent` "not running", last exit code 0 (baseline: not running); no marker;
`com.keyloom.agent` domain absent; real DB `48ed6b42…b30c4` = baseline.

**Decision (maintainer, 2026-12-17):** V-28 stays NOT RUN and an accepted beta limitation; TE-01 is a test-environment
defect, not a user-facing beta.3 defect; no rerun and no code fix in this round.

## TE-01 fix (2026-12-17, source only)

Root cause: `AgentMonitor.refreshDetails` (and the pause, permission-request and form calls) connect to the Mach service
`com.keyloom.agent.xpc` whenever the published status says an agent runs. Under the marker that status comes from the
test agent (`open -n`, not a launchd job), but the Mach service belongs to the production launchd job, so the connection
made launchd start it on demand. Each copy exited at once because the test agent held `agent.lock` (exit 0), and launchd
retried the unanswered request about every 10 s; after the marker was removed, a retry stayed up on the real database.

Change: `AgentClient.connect` checks the existing `TestIsolation.isActive` gate (process-latched) before creating any
connection; the connection itself moved to `AgentClient.openProductionConnection` (unchanged behaviour), injectable for
tests. `TestIsolation.isActive` gained an internal overload with injectable home and latch (same logic). Files:
`Sources/KeyloomAppModel/AgentMonitor.swift`, `Sources/KeyloomStorage/TestIsolation.swift`,
`Tests/KeyloomAppModelTests/IsolationSideEffectTests.swift`.

| Evidence | Result | Kind |
|---|---|---|
| `swift build` (all targets) | passed | compile |
| 4 new tests in `IsolationSideEffectTests` | passed | unit, counting connection seam; no real XPC, launchd or marker |
| same tests with the guard removed | `isolatedAppNeverOpensTheAgentService` and `removingTheMarkerKeepsTheAppIsolated` fail | mutation check |
| `IsolationSideEffectTests`, `PostEventAccessFlowTests`, `TestIsolationTests` | 33 passed | unit |
| `KeyloomAppModelTests` (module directly affected) | 192 passed | unit |
| Real launchd: isolated app no longer wakes the job | NOT RUN | needs a signed build with the fix installed |

Build 23 as installed still has TE-01. V-28 stays NOT RUN.
