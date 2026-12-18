# TE-01 Option A: temporary launchd test job

**Proposed; not executed. Nothing here authorises any step.** Each runtime step needs its own maintainer approval
(see [Approvals](#approvals)). Defect: TE-01 in [VALIDATION_BACKLOG.md](../VALIDATION_BACKLOG.md#test-environment-defects).

**Purpose:** verify that the TE-01 source fix stops an isolated Keyloom.app from activating the production
`com.keyloom.agent.xpc` service, while the candidate agent runs against a disposable database.

**Candidate requirement:** a release-signed build that includes the 2026-12-18 fixes (build ≥ 24): the TE-01 guard,
the CLI isolation policy (TE-02) and the text-substitution change. That change makes the app write six keys into
`com.keyloom.app` at every launch (`NSAutomaticQuoteSubstitutionEnabled`, `…DashSubstitution…`, `…TextReplacement…`,
`…SpellingCorrection…`, `…Capitalization…`, `…PeriodSubstitution…`), so the preference backup and restore (P9, T8)
are **mandatory**, not optional.

## 1. Specification (as given, amended 2026-12-18)

**Candidate artifacts.** App `<OUT>/Keyloom.app`; agent
`<OUT>/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app/Contents/MacOS/KeyloomAgent`; CLI
`<OUT>/Keyloom.app/Contents/MacOS/keyloom`. Never substitute `/Applications/Keyloom.app`.

**Isolation.** Marker `~/Library/Application Support/Keyloom/test-isolation`, format and validation exactly as
`Sources/KeyloomStorage/TestIsolation.swift`: first line an absolute path to an existing regular file, link count 1,
outside the real data folder; `KEYLOOM_DB` unset or equal. Invalid marker → every Keyloom process exits 78. A process
that has resolved the marker stays bound to that database. The production database must stay unchanged.

**Temporary job.** Plist `$TMPDIR/com.keyloom.agent.test.te01.plist` in `gui/$(id -u)`: `Label`
`com.keyloom.agent.test.te01`, `ProgramArguments` = the candidate agent path, `RunAtLoad` true, `KeepAlive` false,
`ProcessType` Interactive. Not configured: `MachServices`, `EnvironmentVariables` (so no `KEYLOOM_LAUNCHD_JOB`, no
`KEYLOOM_DB`), `BundleProgram`, `AssociatedBundleIdentifiers`. Without `KEYLOOM_LAUNCHD_JOB` the agent starts no XPC
listener and no crash-loop guard (`Sources/KeyloomAgent/main.swift`).

**Amendments from the compatibility review (G1–G3) and the CLI fix (TE-02):**
- **G1 — the production job stays loaded.** No bootout or disable of `com.keyloom.agent`. "Stopped and stays
  stopped" is established by: no installed build-23 app or CLI running or opened during the session (the marker is
  global and build 23 lacks the fix), and the test agent holding `agent.lock`, so any demand-started production copy
  exits 0 and isn't restarted. Evidence: `runs` from `launchctl print gui/$(id -u)/com.keyloom.agent` before and after,
  plus the launchd log for the window **filtered to exclude `com.keyloom.agent.test.te01` and
  `com.keyloom.agent.login`** (otherwise the test job matches `com.keyloom.agent`).
- **G2 — shared state.** The agent keeps `agent.lock`, `agent-paused`, `input-monitoring-requested` and
  `agent-crash-loop` in the real support folder whatever the marker says. List them (existence + checksum) before
  and after.
- **G3 — LaunchServices.** Opening `<OUT>/Keyloom.app` registers it; TCC resolves `com.keyloom.agent` through
  LaunchServices ([background-agent.md](background-agent.md)). Teardown unregisters the candidate copies with
  `lsregister -u` as a **separate approved step** (T10).
- **CLI during the session.** No `keyloom sync` commands, and no `keyloom agent` subcommands except `status`.
  The one exception is the conditional `agent stop` in T4, from the **candidate** CLI. After the TE-02 fix the CLI
  still allows `status` and `stop` under isolation (only `start`, `restart`, `enable`, `disable`, `uninstall` are
  refused), so T4 remains valid.

**Explicit limitations.** No production Mach service is registered by the test job; XPC-backed UI (pause, details,
forms, permission request) is unavailable; `com.keyloom.app` preferences are not isolated by TestIsolation (hence
P9/T8); TCC inheritance must be verified, not assumed; this does not replace V-28 or validate production launchd
installation or DMG packaging.

## 2. Execution checklist

Record `T0` before R1. The maintainer runs every step.

### Preflight (stop at the first failure)

| # | Check | Stop if |
|---|---|---|
| P1 | Candidate app, agent and CLI exist; `codesign --verify --strict --deep` passes; record identifier, CDHash and authority of each; leaf = `Packaging/release-signing-sha1.txt` | missing, invalid or other leaf |
| P2 | `launchctl print gui/$(id -u)/com.keyloom.agent`: not running; record `runs = N₀` (no bootout) | running or unreadable |
| P3 | No installed build-23 Keyloom app, CLI or agent running; none will be opened | any running or not excludable |
| P4 | Disposable DB: absolute path outside the real data folder, regular file, link count 1, test snippets only; marker first line = that path; `KEYLOOM_DB` unset | any rule fails |
| P5 | `input-monitoring-requested` exists in the real support folder | missing (the agent would prompt) |
| P6 | `agent-paused` absent | present |
| P7 | Record existence and checksum of `agent.lock`, `agent-paused`, `input-monitoring-requested`, `agent-crash-loop` | can't record |
| P8 | SHA-256 of production `keyloom.sqlite3` (and `-wal`/`-shm` if present) | unreadable |
| P9 | **Mandatory:** `defaults export com.keyloom.app <backup>` (or record that the domain is absent) and its checksum | export fails |
| P10 | `lsof` on the real `agent.lock` shows no holder | held |
| P11 | Write the marker; candidate CLI `agent status` does not exit 78 and names no production database | exit 78 or production reference |

### Runtime

| # | Step | Stop if |
|---|---|---|
| R1 | Bootstrap only `$TMPDIR/com.keyloom.agent.test.te01.plist` into `gui/$(id -u)` | bootstrap error |
| R2 | Identity: `launchctl print …test.te01` running with candidate path and pid; `ps` ppid 1 and candidate path; `codesign -dvvv <pid>` CDHash = P1 (confirm codesign accepts a pid on the day); `lsof -p <pid>` shows the disposable DB and real `agent.lock`, not the production DB | any mismatch → F3 |
| R3 | Agent still running; its log has no "Input Monitoring not granted" | exit 77 or denial: failed precondition, go to teardown; never grant or prompt |
| R4 | Open only `<OUT>/Keyloom.app` by path; `codesign -dvvv <app pid>` = P1 | mismatch or build 23 opens |
| R5 | ≥ 2 min status path: menu bar menu, main window, Settings → Background Agent, permissions screen, Check Again once; app shows the agent running with the R2 pid | different pid or error naming the production job |
| R6 | Plain-text snippet present only in the disposable DB expands in TextEdit (no form templates) | record expansion FAIL (TE-01 still decidable) |
| R7 | Record `T1`; `runs = N₁`; `log show --start T0 --end T1 --predicate 'process == "launchd" AND eventMessage CONTAINS "com.keyloom.agent"'`, then drop `.test.te01` and `.login` lines | log not capturable → INCONCLUSIVE |

R5 note (2026-12-19): the test job has no `MachServices`, so the agent runs no XPC listener, and an isolated app opens
no XPC connection anyway (`AgentMonitor.swift:882`). The running status doesn't come over XPC: `readStatus`
(`AgentMonitor.swift:371-385`) reads the agent's Darwin notification state and accepts it only for a live pid that
passes the identity check, so source predicts the app shows the agent running with the R2 pid (evidence class 1, not
yet runtime-verified). Record exactly what the app shows. The TE-01 verdict rests on R2, R4, the full R5 window and the
R7 log, not on that display.

### Teardown (marker stays until T6 passes)

| # | Step | Stop if |
|---|---|---|
| T1 | Quit the candidate app (⌘Q); `ps` shows it gone | still running → F2 |
| T2 | `launchctl bootout gui/$(id -u)/com.keyloom.agent.test.te01`; wait for launchd's default exit timeout | bootout fails → F2 |
| T3 | `launchctl print …test.te01` not found; R2 pid gone | still present → F2 |
| T4 | Only if R7 found a spawn, N₁ > N₀ or production shows running: candidate CLI `keyloom agent stop`, marker still present | stop fails → F2 |
| T5 | Production job not running; `runs` unchanged since R7/T4 | running or restarting → F2 |
| T6 | `ps` shows no Keyloom process from any path; `lsof` on `agent.lock` empty | non-empty → F2 |
| T7 | Remove the marker; remove the temporary plist | — |
| T8 | **Mandatory:** `defaults import com.keyloom.app <backup>` (or `defaults delete` if absent at P9); export again and compare with P9 | mismatch → F4 |
| T9 | Compare production DB with P8 and shared-state files with P7 | DB changed → TE-01 FAIL; record any other difference |
| T10 | **Separate approval:** `lsregister -u` the candidate agent and app | not approved → record that the registration remains |

### Failure handling

- **F1 preflight:** stop; if no Keyloom process ran, remove the marker.
- **F2 process or job won't go away:** stop; keep the marker; no `pkill`, no `kill <pid>`; capture `launchctl print`
  (both labels), `ps`, `lsof`; escalate.
- **F3 identity uncertain:** stop immediately; no broad cleanup; boot out only the exact test label if its identity is
  confirmed; keep the marker; record the mismatch.
- **F4 preference restore failed:** keep the P9 backup and the post-session export; no automatic retry; escalate.
- Never remove the marker while a Keyloom process may run. Never grant, reset or prompt for TCC.

## 3. Verdicts

- **TE-01 PASS:** P1–P11 passed; R2 and R4 identities verified; full R5 window; filtered R7 log shows **no**
  `com.keyloom.agent` spawn in T0–T1; N₁ = N₀; production DB matches P8; T1–T6 clean. A successful test-agent launch
  alone is never a PASS.
- **TE-01 FAIL:** any `com.keyloom.agent` spawn in the window, **even if it exits immediately**; N₁ > N₀; production DB
  checksum changed.
- **TE-01 INCONCLUSIVE:** a failed precondition (including R3); uncertain identity; R5 cut short; missing or incomplete
  log; test agent not running during R5; teardown stopped at F2/F3 before T9.

**Recorded separately (don't decide TE-01):** no permission prompt (P5 satisfied, no TCC prompt seen); TCC inheritance
(R3 result); plain-text expansion (R6); preference restore (T8); shared-state differences (P7 vs T9). V-28 stays its own
17-check gate.

## Approvals

Each separately, at the point it is needed: (1) build and sign the candidate; (2) create the disposable DB, write and
later remove the marker; (3) preference export and import; (4) create the plist, bootstrap and bootout the test job;
(5) open the candidate app and use TextEdit; (6) conditional candidate `keyloom agent stop` (T4); (7) `lsregister -u`
(T10); (8) record results in `testing.md` and `VALIDATION_BACKLOG.md`.
