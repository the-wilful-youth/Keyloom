# Background lifecycle validation (production identity com.keyloom.agent)

Date: 2026-12-07, 01:01–01:17. macOS Darwin 27.3.0, branch fix/launchd-lifecycle-signing (uncommitted tree).
Signing: "Keyloom Local Development" (self-signed, SHA-1 976BB0EF…), hardened runtime. Ids unchanged
(com.keyloom.app / com.keyloom.agent). Test database only: `launchctl getenv KEYLOOM_DB` =
/private/tmp/keyloom-session/db/keyloom.sqlite3 (7 snippets) throughout; app launched with `open --env KEYLOOM_DB=…`,
CLI with `KEYLOOM_DB=…`. The real database (~/Library/Application Support/Keyloom/keyloom.sqlite3, mtime
2026-12-06 01:59) was not opened. Every agent log line "index #1 loaded: 7 snippets" confirms the test DB.

Builds: v10–v18 are a copy of the repo with `-DKEYLOOM_NO_TAP` on the KeyloomAgent target only (no TCC needed),
packaged with `Scripts/package-app.sh` (v10, v11) or re-signed after a CFBundleVersion bump (v12–v18; agent first,
then app). v11 also changed a CLI string, so the CLI CDHash differs too (login-starter identity). The final build is
the real repo build (no NO_TAP), re-signed as CFBundleVersion 6. Install = `rm -rf` + `ditto` into /Applications,
`lsregister -u` on every build output (LaunchServices keeps only /Applications/Keyloom.app and its agent).
Evidence comes from `launchctl print gui/501/com.keyloom.agent` (state, pid, runs, last exit, BTM uuid, parent
bundle version), `/usr/bin/log show` (launchd, kernel/AMFI, backgroundtaskmanagementd, subsystem com.keyloom.agent)
and timings. `sfltool dumpbtm` was not usable (it blocked, probably waiting for authentication, and was stopped),
so BTM UUIDs come from launchctl and backgroundtaskmanagementd logs.
Helpers and builds: /private/tmp/claude-501/keyloom-A (bin/, dist-10 … dist-18, pausecli/).

## Results

| # | Item | Result | Evidence |
|---|---|---|---|
| 1 | Fresh installation (`agent uninstall` → v10 → `agent start`) | **PASS** | Job gone after uninstall (no record). `agent start` rc 0, 15.2 s. BTM still had the old item 42DAA00D (uninstall doesn't remove BTM items) → AMFI c[5]p[1]m[1]e[0] 01:01:50.8 → "Requesting repair LWCR update" 01:02:02.5 → invalidateLaunchItem 42DAA00D → new item 56A48A70. pid 20947 runs=1, record = 65a99ad2… (agent CDHash) written after the verified start. On a Mac with no earlier Keyloom BTM item this path has no repair (not tested here). |
| 2 | launchd-managed startup | **PASS** | pid 20947, state running, runs=1, last exit "(never exited)", no exit reason; still the same pid after 67 s; RSS 9.5 MB, 0.0 % CPU. Agent log "agent running, 7 snippet(s)". |
| 3 | XPC authentication | **PASS** | App (KEYLOOM_DB in its environment, only the test DB open per lsof): agent accepted peer connections `com.keyloom.agent.xpc.peer[21675]` and ran `status` (tccd preflight lookup) at 01:03:43. `Scripts/xpc-probe.swift` (unsigned): "REJECTED … Code=4097", exit 0; agent side "xpc_support_check_token … status: -67050", "Dropping check-in message due to code signing requirement". Note: any binary signed by the same certificate with identifier com.keyloom.app is accepted (by design of the DR); the test client in item 4 relies on that. |
| 4 | Pause/resume | **PASS** (test XPC client) | The CLI has no pause command and the app needs clicks, so a test client (`pausecli`, cert-signed as com.keyloom.app, outside the repo) sent `setPaused`. pause → paused=true, `agent-paused` file created; `agent restart` (pid 20947 → 22035) → status paused=true (persisted); resume → paused=false, file removed. UI toggle itself: MANUAL. |
| 5 | Stop/restart | **PASS** | `agent restart`: new pid, runs 1→2, last exit 0. `agent stop` 01:04:53: state not running, last exit 0, still not running 22 s later (no KeepAlive restart). `agent start` afterwards: 0.22 s (record current, no re-registration). |
| 6 | Crash recovery | **PASS** | `kill -SEGV`: launchd restarted the agent at 10 s spawn spacing (agent-starts 1796585722.5 / 732.8 / 743.6), sig "Segmentation fault: 11", runs 3→4→5. Two crashes only; no crash-loop marker (limit 5 in 120 s). Crash-loop guard itself: StartHistory unit tests 3/3 (not exercised live). History cleared by the next `agent start`. |
| 7 | Duplicate prevention | **PASS** | `open -n --env … KeyloomAgent.app` while the job ran: still one KeyloomAgent pid (23045). Direct second run: "another KeyloomAgent is already running; exiting.", rc 0. |
| 8 | Start-at-login preference | **PARTIAL – defect D1** | `agent enable`: login job registered and record written, but its RunAtLoad spawn was killed: BTM reused stale item EFB723B0 → AMFI c[5] → OS_REASON_CODESIGNING. `disable`+`enable` recovered (new item 0F7D461E, last exit 0). Upgrade v10→v11 (CLI changed) kept the login job registered (record updated to d65512e5…) but its spawn was AMFI-killed again (01:07:50.8); record written anyway. `agent disable` then upgrades v11→v12…v18: login job **not** re-enabled (PASS). Real logout/login: MANUAL. |
| 9 | Background execution switched off (requiresApproval) | **MANUAL** | Needs the user to switch it off in Login Items. Code path covered by AgentLifecycleTests (`FakeJob(.requiresApproval)` → `.requiresApproval`, no re-registration); suite 15/15 passed. |
| 10 | App quit | **PASS** | ARCHITECTURE.md: agent is independent of the app. `kill -TERM` on KeyloomApp: agent pid 20947 kept running (runs=1). The app has no terminate hook that stops the agent. Cmd-Q/menu quit not driven (no UI automation): MANUAL. |
| 11 | Upgrade reconciliation | **PASS for the agent job, 7/7** (plus 1 intended corrupt build); **defect D2** on the app path | See the upgrade table. Each AMFI-pinned upgrade was fixed with one repair cycle (~14.5 s). The app-triggered upgrade with a running agent re-registered and verified correctly, then **stopped** the agent (D2). |
| 12 | Interrupted reconciliation | **PASS** | v15→v16: CLI SIGKILLed 5 s in (during the throttle sleep). State afterwards: job registered with stale LWCR ("needs LWCR update"), not running, record still v15 (ae4e7098…), no CLI left. Next `agent start`: rc 0, 14.2 s, repair → item 788063AA, pid 25885 running, record 9e691538…. |
| 13 | Corrupted executable | **PASS** | v17: one byte flipped at offset 0x8000 after signing. `agent start`: rc 1, 13.5 s, "macOS refused to start the updated background agent; run `keyloom agent start` again in a minute or reinstall Keyloom." Kernel "rejecting invalid page … offset 0x8000"; record stayed 9e691538… (v16); no KeyloomAgent process; no further spawns after 20 s (no KeepAlive loop). Good v18 afterwards: rc 0, 2.7 s, running. |
| 14 | Boundedness | **PASS** | Every CLI run exited (no `keyloom` process left, also after the interrupt). App idle (launch +10 s, then 60 s): 0 child processes in 386 samples, CPU time unchanged (0:00.80), top 0.0 % CPU / 0 idle wakeups, **zero** `launchctl` invocations in the unified log (launchctl logs every call). Code: only bounded loops/one-shot `asyncAfter`; no repeating timers in AgentService/AgentMonitor/agent. |

## Upgrades (agent job com.keyloom.agent)

| Step | Agent CDHash | Agent before | Trigger | Result | Wall | Evidence (BTM) |
|---|---|---|---|---|---|---|
| b5 → v10 (fresh registration) | 65a99ad2 | not registered | CLI `agent start` | PASS, repair | 15.2 s | 42DAA00D → 56A48A70 |
| v10 → v11 (CLI changed too) | 5b0c9304 | running | CLI | PASS, repair (login job: D1) | 14.8 s | AMFI 01:07:37.2, repair 01:07:48.6, 56A48A70 → 0F583915 |
| v11 → v12 | 4f28a547 | stopped | CLI | PASS, repair | 14.8 s | AMFI 01:08:23.4, repair 01:08:35.1, → 4283F862 |
| v12 → v13 | 40e32bfd | running | **GUI app launch** | repair PASS (14.4 s), but agent left **stopped** (D2) | 14.4 s | AMFI 01:08:55.5, repair 01:09:07.2, → 11D678EB; new agent 24964 up 01:09:08.5, SIGTERM 01:09:09.5 |
| v13 → v14 | 60f565a0 | running | CLI | PASS, repair | 14.6 s | AMFI 01:09:56.1, repair 01:10:07.6, → F6835B26 |
| v14 → v15 | ae4e7098 | stopped | **GUI app launch** | PASS (verified, then stopped as wanted) | 15 s (record) | AMFI 01:10:28.2, repair 01:10:40.0, → 4F129CC8 |
| v15 → v16 | 9e691538 | running | CLI, killed, then CLI | PASS after interruption | 14.2 s | → 788063AA |
| v16 → v17 (corrupted) | 4100975c | running | CLI | expected FAIL, rc 1 | 13.5 s | → 18D4ED71, record kept 9e691538 |
| v17 → v18 | 3c8ecf80 | not running | CLI | PASS, no repair needed | 2.7 s | 18D4ED71 reused, no AMFI |
| v18 → final (real build, b6) | 58bc9d3c | running | CLI | PASS, no repair needed | 2.3 s | 18D4ED71 reused, no AMFI |

Observation: the BTM item created after the corrupted-build cycle (18D4ED71) shows no "has LWCR" property in
`launchctl print`, and the next two upgrades spawned without AMFI kills. This is undocumented launchd/BTM behaviour.
The next upgrade may hit the AMFI kill again (the repair path still covers it).

## Defects found

- **D1 (P1, FIXED 2026-12-07, re-verified b7–b9; see IMPLEMENTATION_TRACKER): the login starter is never verified, so start-at-login can break silently after an update.**
  `AgentService.setStartAtLogin` (Sources/KeyloomService/AgentService.swift:76-78) registers the login job and writes
  its record right away. `reconcile` (AgentService.swift:112-114) re-registers the login starter without
  `spawnRejected`. When BTM reuses a stale item (CLI CDHash changed, which happens in every real release, or an
  earlier disabled item exists), launchd kills the login job with AMFI c[5] (OS_REASON_CODESIGNING). The record is
  written anyway, so later reconciles report `upToDate` and never repair it. Reproduced on `agent enable` and on the
  v10→v11 upgrade. Workaround: `agent disable && agent enable` after launchd's repair spawn. Fix direction: verify the
  login job like the agent job. `spawnRejected` is hard-wired to the agent label (`target`), so it needs a label
  parameter. Kickstarting the login job is harmless: it only starts the agent.
- **D2 (P1/P2, FIXED 2026-12-07, re-verified b9 via GUI launch): opening the updated app stops a running agent.**
  `AgentMonitor.reconcileRegistration` (Sources/KeyloomAppModel/AgentMonitor.swift:137) computes
  `wanted = status.running || startsAtLogin`. After Keyloom.app is replaced, `readStatus` (AgentMonitor.swift:83)
  marks the still-running old agent as not running, because `AgentIdentity.check` returns `.unverified`
  (`codesign --verify <pid>`: "the code on disk does not match what is running"). So `wanted` is false, and after a
  successful re-registration the app calls `AgentService.stop()`. Expansion stays off after an update until the user
  presses Start (unless start-at-login is on). Fix direction: treat a published-running pid that is a signed
  com.keyloom.agent from this bundle path as running for `wanted` (or check `launchctl print` state before
  reconciling).
- **D3 (P3, observability):** `log.info("expansion \(value ? "paused" : "resumed")")` (Sources/KeyloomAgent/main.swift:365)
  is logged as `<private>`. Mark it `privacy: .public` (it carries no user data).

## Follow-ups (reconcile hardening, 2026-12-07, code + unit tests only, not re-validated live)

- **RC-S4 fixed:** every `launchctl` call is bounded (5 s; the process is killed and `AgentService.launchctlTimedOut`
  is returned). `spawnCheck` returns `.unverified` on any timed-out call, so a hung launchctl never records an identity.
- **Concurrent reconciles serialised:** each job's reconcile holds an exclusive `flock` on
  `registered-<plist>.lock` next to its record (app at launch, login starter, `keyloom agent start|restart|enable`).
  Bounded wait of 60 s, then "Another Keyloom process is updating the background agent". The record is read after
  the lock is taken, so the second reconcile is a no-op. Per-job locks: the login starter's own agent-job reconcile
  never waits for a lock held while the starter is being verified. The CLI's overall bound is now 105 s.
- **RC-S3 fixed:** `keyloom agent enable` and the app's start-at-login switch verify the new starter and then stop
  the agent again if it was not running before (registering the starter runs it once, RunAtLoad, and verification
  kickstarts it). The app keeps the agent if the user started it meanwhile (onboarding does). The CLI prints which
  case happened. Residual race: a starter still running after the 1 s acceptance can start the agent after the stop.
- **Silent failures removed:** `start()` reports a failed registration instead of a misleading kickstart error;
  `uninstall()` fails if the record can't be removed (a stale record would re-register the agent); the login
  starter exits 1 (visible in `launchctl print`) when its reconcile failed, but still starts the agent.
- Live re-validation (upgrade with app and CLI racing, `agent enable` with the agent stopped): not done.

## Reliance on undocumented macOS behaviour

The repair cycle depends on behaviour observed here, not documented by Apple: BTM reusing a stored item (and its
launch constraint) across a re-registration; launchd repairing that item ("Requesting repair LWCR update") only on
the first spawn after its ~10 s throttle; the repaired item being accepted by a re-registration ≈ 1 s later; and the
`launchctl print` text (`runs =`, `state = running`, `last exit reason = OS_REASON_*`) the spawn check parses. A macOS
update can change any of these. The failure mode is bounded and visible (`.rejected`/`.unverified` errors, the
record stays stale and the next run retries), never a silently recorded broken registration.

## Final state

/Applications/Keyloom.app = real repo build (no NO_TAP), CFBundleVersion 6, cert-signed. Agent CDHash
58bc9d3c9083276b4aeaabf8047722a36931edba, app CDHash ab97cf3f…. Source: /private/tmp/claude-501/keyloom-dist/rc-final
(build 4, agent 04a3e59e…), re-signed as /private/tmp/claude-501/keyloom-dist/rc-final-b6. `agent start` verified it
(pid 29767, 2.3 s, XPC status: 7 snippets, listen=true, post=true, version 1.0.0 (6)), then `agent stop`. Now
registered (BTM 18D4ED71), not running, last exit 0. Login starter not registered. Record 58bc9d3c…. KEYLOOM_DB still
set. LaunchServices: only /Applications/Keyloom.app (+ its agent) and the bench app are registered. Leftover:
disabled BTM items from earlier iterations (no resetbtm).

Not covered: real logout/login, the Login Items switch-off, menu-based app quit, the pause UI, and the live
crash-loop guard (5 crashes).

## Leak check note (XPC)

`leaks` on the launchd-started agent reported one ROOT LEAK: `OS_xpc_rich_error`, 368 B, allocated in libxpc. It was
unchanged over ~2 minutes; direct-launch runs reported 0 leaks. Not attributable to Keyloom code (no Keyloom frames).
Re-check during the 30-minute idle run; investigate only if it grows.
