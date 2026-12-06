# Release-signed runtime validation (v1.0.0-beta.1)

Date: 2026-12-07, 03:12–03:20. macOS Darwin 27.3.0, branch fix/launchd-lifecycle-signing (uncommitted tree).
Method as in docs/LIFECYCLE_VALIDATION.md (launchctl print, `/usr/bin/log show`, wall times).

Builds (both "Keyloom Release", cert SHA-1 BE887DBF…, nothing re-signed in this run):

| Build | Source | Agent CDHash | CLI CDHash |
|---|---|---|---|
| b9 | /private/tmp/claude-501/keyloom-dist/rel-b9 | ab401063… | b011f2c2… |
| b10 (canonical) | /private/tmp/claude-501/keyloom-dist/rel-b10 | e5806d96… | b011f2c2… (same) |
| b10-corrupt | copy of b10, agent byte 0x8000 XOR 0xFF (`codesign --verify`: invalid signature) | e5806d96… (signature unchanged) | b011f2c2… |

Isolation: `launchctl setenv KEYLOOM_DB /private/tmp/keyloom-session/db/keyloom.sqlite3` before the first start; every
agent log line reads "index #1 loaded: 7 snippets", `--diagnose` printed the test DB path, `lsof` on the app showed
only the test DB. Real DB mtime Dec 6 01:59:09 before and after. TCC grant (Input Monitoring + Accessibility) was
given by the maintainer to the b9 agent before the run; no re-grant during it.
Helpers: /private/tmp/claude-501/keyloom-rel (env.sh, logs.sh, xpc-probe, corrupt/).

## Results

| # | Item | Result | Evidence |
|---|---|---|---|
| 1 | Fresh launchd startup, b9 | **PASS** | Record was stale (6cdaae74…). `agent start` rc 0, 0.34 s: "removing service" 03:12:32.169 → "Successfully spawned KeyloomAgent[73208] because non-ipc demand" .303, no AMFI kill, record → ab401063…. pid 73208, runs 1, "(never exited)", same pid at 03:13:47 (75 s). |
| 2 | Permission attribution under launchd | **PASS** (b9 and b10) | Agent log "agent running, 7 snippet(s)" (03:12:32.427 b9, 03:14:48.549 b10), no "Input Monitoring not granted". `open -n -W --env KEYLOOM_DB=… KeyloomAgent.app --args --diagnose`: Input Monitoring preflight=true, tap created=true, PostEvent preflight=true (b9 03:13:07, b10 after upgrade without re-grant). |
| 3 | XPC | **PASS** | App 73390 (test DB only): agent accepted `com.keyloom.agent.xpc.peer[73390]` ×3 at 03:13:19.230 after a CodeSigningHelper check, served status (TCC preflight in the agent), client closed normally; no errors on those connections. `xpc-probe` (swiftc -O, unsigned): "REJECTED … Code=4097", "PASS", rc 0; agent "xpc_support_check_token … status: -67050", "Dropping check-in message due to code signing requirement". |
| 4 | Enable preserves agent state | **PASS** | Stopped → `agent enable`: rc 0, 18.9 s; starter AMFI c[5] kill 03:13:55.794 (stale BTM item) → invalidateLaunchItem 03:14:10.4 → re-register → starter 73684 spawned, started agent 73691 → CLI stopped it: "started to verify login start and stopped again"; agent not running, last exit 0; login record b011f2c2… written, starter last exit 0 (BTM 999D8CE4). Running (pid 73858) → `disable` + `enable`: 3.2 s, "agent running", same pid. `agent disable`: login job gone, login record removed. |
| 5 | Upgrade b9 → b10 | **PASS** | CLI, agent running: `agent start` rc 0, **0.79 s**, direct pass (no AMFI c[5], no repair), old agent "shutting down on signal 15", new 74013 "agent running", parent bundle version 10, record e5806d96…, permissions kept (item 2). GUI: b9 started (74191), b10 installed, `open` 03:15:29.77 → re-registered 03:15:30.80, new agent 74254 running, record written 03:15:31.04 (1.3 s); agent still running 10 s later (D2 fix holds). |
| 6 | Cross-process lock | **PASS** | Two concurrent `agent start` (b10→b9): rc 0/0, ended 03:15:49.727 / .777; exactly one "Submit job succeeded" and one "removing service: com.keyloom.agent"; single pid 74348. App launch + CLI racing (b9→b10): one re-registration (03:19:43.670), CLI rc 0 (1.9 s, waited), single pid 75827, kept running. |
| 7 | launchctl timeout | **UNIT-ONLY** | Not provoked live (absolute /bin/launchctl). AgentLifecycleTests passed: hungToolIsKilledAndReportedAsTimedOut, timedOutLaunchctlIsNeverAcceptedAsAStart, runTimesOutWhenAGrandchildKeepsThePipeOpen, unseenSpawnIsNotRecordedAsVerified (4/4, 1.04 s). |
| 8 | Corrupted build rejected | **FAIL – defect R1** | Corrupt build over running b9: `agent start` rc 0, 0.66 s, **"agent started"**; record written (e5806d96…). Launchd: xpcproxy 74610 at 03:16:55.872 (after the CLI had already returned), kernel "rejecting invalid page … offset 0x8000" .996, exit OS_REASON_CODESIGNING after 125 ms. Reproduced 6/6 (5 scripted retries, each b9 → corrupt). A second `agent start` on the corrupt build also printed "agent started", rc 0, runs 2, killed again. Good: no corrupted agent left running, no KeepAlive loop. Recovery: reinstall b10 → `agent start` rc 0, 0.39 s, running (record already matched, so plain kickstart). |
| 9 | Interrupted reconcile | **PASS** (throttle sleep: not reachable) | The throttle sleep follows only a `.rejected` spawn, which never occurred here (R1, and b9↔b10 upgrades pass directly). Substitute: CLI SIGKILLed at 0.15/0.25/0.35 s into `agent start`. At 0.35 s the job was unregistered and not re-registered (launchctl print: not found), record stale; next `agent start` rc 0, 0.18 s, running, record updated. Lock released by the kernel (no wait). Throttle-sleep interrupt covered by LIFECYCLE_VALIDATION item 12 (dev-signed). |

## Defects

- **R1 (P1): the spawn check accepts a spawn that hasn't run yet, so AMFI/code-signing kills after re-registration go
  undetected and the identity is recorded.** Sources/KeyloomService/AgentService.swift:265-267: after the kickstart,
  `runs > before` is already true while launchd's state is `spawn scheduled`/`spawning`/`xpcproxy`; `spawnState`
  (:288) sets `running` only for `state = running`, so `!s.running` returns `.accepted` within ~10 ms, before exec.
  Seen on every reconcile in this run (CLI returned before "xpcproxy spawned"). Consequences: the corrupted build is
  reported "agent started" and recorded; the AMFI launch-constraint repair cycle (`.rejected` → throttle → re-register)
  can no longer trigger for the agent job, so a stale-LWCR upgrade would be recorded as verified and every later
  `agent start` would kickstart a job AMFI kills (only the login starter, whose RunAtLoad spawn dies before kickstart,
  still reached the repair path in item 4). Fix direction: treat only "not running with runs > before and a
  `last exit` field from this run" as exited; keep polling while state is spawn scheduled/spawning/xpcproxy; add a
  unit test with those intermediate `launchctl print` states (none exist in AgentLifecycleTests).
- **R2 (P3, related):** `AgentService.start()` (AgentService.swift:339) reports success on kickstart rc 0, so with an
  up-to-date record the CLI prints "agent started" for an agent killed 125 ms later. Optionally check the state
  briefly before printing.
- Note (not a defect): the identity uses the signature's CDHash, so the byte-flipped copy has the same identity as
  good b10; reinstalling b10 therefore recovered without a re-registration.

Observation: kernel "AMFI: code signature validation failed." (no process named) appears on every launch of these
self-signed binaries (app, agent, probe) without any kill; treated as benign.

## Final state (03:20)

/Applications/Keyloom.app = rel-b10 (`diff -rq` identical, CFBundleVersion 10, agent e5806d96…, `codesign --verify
--deep --strict` OK). Agent job registered (BTM 18D4ED71, parent bundle version 10), not running, last exit 0;
record e5806d96…. Login starter not registered, no login record. Keyloom.app not running. `launchctl getenv
KEYLOOM_DB` empty. LaunchServices: only /Applications/Keyloom.app (+ its agent) and the KeyloomBench dev app.
Real DB mtime Dec 6 01:59:09 2026 (unchanged).

## Re-run after the R1 fix (2026-12-07 03:39–03:41, lead)

Corrected build 10 re-signed by the maintainer (`Keyloom Release`; app 5f1caa4e…, CLI 165577fb…, agent unchanged e5806d96…). Test DB only.

| # | Item | Result | Evidence |
|---|---|---|---|
| 8 | Corrupted build rejected (byte-flipped agent copy of corrected b10, installed over release b9) | **PASS** | `agent start` rc 1 after 14 s: "macOS refused to start the updated background agent…"; record stayed `ab401063` (b9); no agent running; launchd `last exit reason = OS_REASON_CODESIGNING` |
| 9 | Interrupted reconcile during the repair wait | **PASS** | CLI SIGKILLed 5 s into the corrupted-build reconcile (throttle sleep); record unchanged `ab401063`; good b10 installed → `agent start` rc 0 in 2 s, record `e5806d96`, one agent running, log "agent running, 7 snippet(s)" (permissions held) |

R1 status: fixed (`spawnInProgressIsNotAcceptedBeforeAMFIDecides`). R2 (P3, "agent started" printed when identity is unchanged and the agent dies right after kickstart): open, documented.
Final state: /Applications = corrected rel-b10, agent registered and stopped, login start off, KEYLOOM_DB unset, real DB untouched.
