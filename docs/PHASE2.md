# Phase 2 — Agent lifecycle

> **Changed in Phase 4:** the agent job is now on demand (`RunAtLoad false`) and login start is the separate `com.keyloom.agent.login` job; launchd starts are detected through `KEYLOOM_LAUNCHD_JOB` (plist `EnvironmentVariables`) instead of `XPC_SERVICE_NAME`. See docs/PHASE4.md and ARCHITECTURE.md ADR-9.

Status: **implementation complete; runtime validation deferred to Phase 10** (docs/VALIDATION_BACKLOG.md, P2-*). Not validated. Builds and unit tests pass (CI: `.github/workflows/build.yml`). Login-item registration, launchd restarts, the crash-loop guard and permission behaviour have **not** been exercised on this machine.

## Bundle layout (`Scripts/bundle-app.sh`)

```
Keyloom.app                                     com.keyloom.app
└─ Contents/
   ├─ Info.plist                                Configuration/Keyloom-Info.plist (LSUIElement for now)
   ├─ MacOS/KeyloomApp                          app executable: Phase 2 shell, Phase 3 SwiftUI app
   ├─ MacOS/keyloom                             CLI (com.keyloom.cli)
   └─ Library/
      ├─ LaunchAgents/com.keyloom.agent.plist   Configuration/com.keyloom.agent.plist
      └─ LoginItems/KeyloomAgent.app            the agent bundle, copied unchanged (com.keyloom.agent)
```

- **The agent keeps its own bundle and identifier** (`com.keyloom.agent`). TCC grants belong to it, not to Keyloom.app, and the separation between the GUI and the process that sees keystrokes stays intact. The agent links neither AppKit nor ServiceManagement.
- **The CLI lives in `Contents/MacOS`** because `SMAppService` finds the plist through `Bundle.main`. An executable in `Contents/MacOS` resolves `Bundle.main` to Keyloom.app. Outside the bundle, `keyloom agent enable/disable` refuses with a clear message; the other `agent` actions use `launchctl` and work anywhere.
- **The executable is `KeyloomApp`, not `Keyloom`**, because `Keyloom` and `keyloom` are the same file on a case-insensitive disk.
- **Signing** (`Scripts/sign-id.sh`): `$SIGN_ID`, else the first "Apple Development" certificate, else ad-hoc. Signing is inside-out: the agent first (by `bundle-agent.sh`), then the CLI, then the app. With a certificate the designated requirement no longer contains the CDHash, so grants survive rebuilds. There is no certificate on this machine yet, so builds are ad-hoc for now. Hardened runtime and entitlements come in Phase 9.

## Lifecycle

| Event | Behaviour | Where |
|---|---|---|
| Enable | *(Phase 3: from onboarding or Settings → Startup & Agent, the user's choice; launching the app no longer enables it.)* Originally launching Keyloom.app (or `Keyloom.app/Contents/MacOS/keyloom agent enable`) calls `SMAppService.agent(plistName:).register()`. launchd starts the agent now (`RunAtLoad`) and at every login. If macOS wants approval, System Settings → Login Items opens | `KeyloomApp/main.swift`, `KeyloomService/AgentService.swift` |
| Disable | `KeyloomApp --disable` / `keyloom agent disable` → `unregister()`; launchd stops the agent | same |
| Login | launchd starts it in the Aqua session (`LimitLoadToSessionType`) | plist |
| Single instance | The agent takes an exclusive `flock` on `~/Library/Application Support/Keyloom/agent.lock` (0600) before anything else. A second agent (manual `open -n`, a bench run, a stray launch) exits 0. The kernel drops the lock on exit or crash, so a stale lock can't block a restart | `KeyloomCore/InstanceLock.swift`, agent `main.swift` |
| Graceful shutdown | SIGTERM/SIGINT/SIGHUP → dispatch signal source on the main queue → tap disabled and invalidated, notification cancelled, `exit(0)`. It runs between events, so an expansion is never cut off mid-post. No timers | agent `main.swift` |
| `keyloom agent stop` | `launchctl kill SIGTERM gui/<uid>/com.keyloom.agent` → clean exit, **not** restarted until login, `agent start` or opening Keyloom.app | `AgentService.stop` |
| `agent start` / `restart` | `launchctl kickstart [-k]` | `AgentService` |
| Crash | `KeepAlive = {Crashed = true}`: launchd restarts after a crash signal, at most every 10 s (`ThrottleInterval`). Nothing to recover: the buffer is RAM-only and the database is the source of truth | plist |
| Crash loop | On each launchd start (`XPC_SERVICE_NAME == com.keyloom.agent`) the agent appends the time to `agent-starts` (≤ 5 entries, 0600). The 5th start within 120 s means it keeps crashing: it writes `agent-crash-loop`, logs, and exits 0, which launchd doesn't restart. It stays stopped until the user starts it (Keyloom.app, `keyloom agent start/restart`), which clears both files. A normal later start removes the marker. Evaluated once per start: no timers | `KeyloomCore/StartHistory.swift`, agent, `AgentService` |
| Permission missing | Exit 77, **not** restarted (not a crash), so there is no restart loop or periodic wakeup while ungranted. After the grant, opening Keyloom.app calls `kickstart` (Phase 3 onboarding will do it automatically) | agent, `KeyloomApp` |
| Duplicate / stopped | Exit 0, not restarted | plist |
| Process priority | `ProcessType = Interactive`: not CPU/IO-throttled like Background jobs, so the tap callback stays responsive. The agent is idle between events anyway | plist |

Exit codes: 0 clean (stop, duplicate), 77 Input Monitoring missing, 1 tap creation failed. A crash is a signal.

## Tests (Phase 2)

- `LifecycleTests.secondInstanceLockIsRefusedUntilTheFirstIsReleased`: lock exclusion, release on close, mode 0600.
- `LifecycleTests.launchAgentRestartsOnlyAfterCrashes`: the plist restarts only crashes, uses `BundleProgram`, has no periodic triggers.
- `LifecycleTests.appBundleConfigurationIsConsistent`: bundle IDs, executable name, embedded agent path.
- `StartHistoryTests` (3): loop detection at 5 starts in 120 s, spread-out starts and clock jumps aren't loops, bounded history, parsing.
- `Scripts/test-cli.sh`: `agent` usage errors and the refusal outside the bundle (38 checks in total).

## Known limitations

- **Not run on hardware yet:** registration, approval flow, login start, crash restart, SIGTERM path (backlog P2-1 … P2-7).
- The lock lives in the real Application Support folder even when `KEYLOOM_DB` points elsewhere (deliberate: the benchmark agent and the login agent exclude each other).
- When the agent runs as a login item, its stderr goes nowhere; diagnostics are in the unified log (`log stream --predicate 'subsystem == "com.keyloom.agent"'`). Content is never logged.
- `SMAppService` reports `notFound` for a never-registered agent; `keyloom agent status` words it as "not registered (or Keyloom.app is incomplete)".
- The crash-loop guard counts launchd starts, so a few legitimate restarts close together (e.g. several crashes caused by one bad snippet import) also count. Five within two minutes is deliberately generous. A user start always resets it.
- `XPC_SERVICE_NAME` identifying launchd starts is observed behaviour, not documented API (*verify*, P2-10). If it's absent, the guard simply never triggers and launchd's 10 s throttle applies.
- Moving Keyloom.app after registration invalidates the registration until the app is opened again (macOS behaviour, *verify*).
- No XPC yet: the app talks to the agent only through the database + change notification and launchd. Authenticated XPC arrives with the Phase 3 app.
