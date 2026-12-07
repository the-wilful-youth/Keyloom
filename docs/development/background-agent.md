# Background agent

How `KeyloomAgent` is registered with macOS, how TCC attributes its permissions, and how Keyloom keeps it running across app updates. User-facing steps: [permissions.md](../user-guide/permissions.md), [troubleshooting.md](../user-guide/troubleshooting.md).

Evidence is from one Mac (macOS 27.3, 26C5056a, Apple M1) unless stated. "Observed" means seen in that Mac's logs; "Apple" means an Apple document or Apple DTS forum reply (sources at the end); everything else is inference. Parts of this design rely on **undocumented macOS behaviour** and may change with a macOS update.

## Layout and launch

- The agent is its own app bundle, nested unchanged inside the app: `Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app` (`com.keyloom.agent`). The grants belong to the agent, not to Keyloom.app or the CLI.
- Two launchd jobs, registered with `SMAppService.agent(plistName:)` from plists in `Contents/Library/LaunchAgents` ([architecture.md](architecture.md) ADR-1, ADR-9b):
  - `com.keyloom.agent`: the agent itself, on demand (`RunAtLoad false`), with the XPC Mach service `com.keyloom.agent.xpc` and crash-only `KeepAlive`.
  - `com.keyloom.agent.login`: runs the bundled CLI once at login to kickstart the agent; registered only while "start at login" is on.
- TCC grants belong to the **responsible process**. Started by launchd (SMAppService) or LaunchServices (`open`), the agent is its own responsible process: verified on a fresh install with build 14, where the launchd-started agent reported both permissions granted. Run from a terminal, the terminal would be responsible, so never grant Terminal.
- Grants bind to the code's designated requirement (DR). With a certificate the DR is identifier + certificate leaf, so it survives rebuilds and updates signed by the same key. Ad-hoc code has a CDHash DR that changes with every build.
- TCC resolves `com.keyloom.agent` through LaunchServices and can store the requirement of a stale copy (an old build, a build folder). The build scripts unregister their scratch copies after verification; users should keep one installed copy ([troubleshooting.md](../user-guide/troubleshooting.md#permissions-are-on-but-not-working)).

### Permission requests

The app never requests permissions for itself; a grant goes to the requesting executable. "Allow Access" (`AgentMonitor.requestAccess`) makes sure the agent runs (on its first start it asks for Input Monitoring itself), asks the agent over XPC to request PostEvent access, and if that isn't granted opens the matching System Settings pane. macOS 27.3 shows no permission dialog to apps without an (unreleased) Apple entitlement and doesn't list the agent under "Recently Requested" (verified experimentally), hence the drag tile. Status comes only from the running agent; detection runs when the app becomes active and, while a request is pending, on privacy-setting changes plus a fallback check every 5 s for at most 60 s. macOS applies a new grant only after a relaunch, so the app restarts the agent once.

Pane names for the typing permission: Accessibility before macOS 27; Device Control and Data Access on 27.0–27.2; System & App Protection Override on 27.3 and later. These come from third-party reports, so Accessibility is always offered as a fallback (`AgentMonitor.typingPermissionPane`).

## Why updates break the launchd job

`SMAppService.agent(plistName:)` hands the job to backgroundtaskmanagementd (BTM). BTM stores the parent app's DR and, for a job whose executable has no Team ID, a launch constraint (LWCR) that pins the helper's **CDHash**. AMFI enforces it at spawn. Apple's header: *"If an app updates either the plist or the executable for a LaunchAgent or LaunchDaemon, the SMAppService must be re-registered or it may not launch. It is recommended to also call unregister before re-registering if the executable has been changed."* (SMAppService.h).

After `Keyloom.app` is replaced, the new agent is killed at spawn (`AMFI: Launch Constraint Violation c[5]p[1]m[1]e[0]`). Plain unregister → wait → register is **not** enough: BTM re-enables its stored record with the old LWCR. The LWCR is refreshed only after launchd's repair spawn (the first spawn after the 10 s throttle → BTM `invalidateLaunchItem`). Re-registration only succeeds when the registering app satisfies the DR BTM stored first, so an ad-hoc build (DR = `cdhash H"…"`) can never be repaired (measurements: [code-signing.md](code-signing.md)).

| Specific to | Verdict | Confidence |
|---|---|---|
| This Mac | No: the same AMFI violation after an upgrade is reported by others [F1]; `resetbtm` is used as a workaround on several machines [F2] | medium-high |
| Ad-hoc builds | Yes, root cause of an unrecoverable record: BTM validates re-registration against the first app's CDHash DR [F3] | high |
| SMAppService registration | Yes: launch constraints are enforced for SMAppService plists since macOS Sonoma [W1] | high |
| Self-signed apps | Partly: no Team ID → CDHash-pinned LWCR, so every update needs the repair below | high (one Mac) |
| macOS 26/27 vs 14/15 | No evidence of a change; not tested on 14/15 | low-medium |

## Repair-and-verify reconcile

`AgentService.reconcile` runs on app launch (`AgentMonitor.reconcileRegistration`), before `keyloom agent start|restart|enable`, and, for the agent job only, from the login starter:

- Only from an installed copy (`/Applications` or `~/Applications`, not App Translocation). A DMG, Downloads or build-folder copy never moves the registration.
- Each job's identity is its executable's CDHash (`KeyloomAgent.app` for `com.keyloom.agent`, `Contents/MacOS/keyloom` for `com.keyloom.agent.login`) plus its plist's SHA-256. The record `~/Library/Application Support/Keyloom/registered-<plist>` is written **only after a verified start**.
- Same identity: nothing happens. Different identity, or no record while the job is enabled: unregister, wait at most 10 s for the status to leave `enabled`, register, kickstart and watch the spawn for 3 s. Only exited or settled spawns are judged; launchd's in-between states are never accepted as a start.
- If the system killed the spawn: wait 11 s (launchd's throttle), kickstart once more (the repair spawn makes BTM replace its stale record), wait 1 s, re-register and verify again. At most one repair cycle, about 15–25 s, once per update.
- A failure throws, leaves the old record, and is shown by the app or the CLI (whose wait is bounded at 45 s); the next run retries. A cross-process lock keeps concurrent app and CLI reconciles from interleaving. `launchctl` calls run off the main thread with a 5 s timeout each.
- The login starter is reconciled only while the user has it on, re-registered and spawn-verified; `requiresApproval` (switched off in Login Items) is reported, never re-enabled. The app keeps the verification-started agent running only if it was running before or login start is on.

Evidence: 5/5 consecutive upgrades of a test identity; 7/7 upgrades of Keyloom with the development certificate; release-signed upgrades 9 → 10 and 14 → 15 with permissions kept; `AgentLifecycleTests` with a fake service. Limits: undocumented launchd/BTM behaviour, macOS 27.3 only; ad-hoc builds aren't recovered; a real logout/login after an update is untested. Known defect (P3): when the installed build didn't change, `keyloom agent start` can report success for an agent macOS kills right after the kickstart.

## Recovery

In order of preference, for users whose agent won't start:

1. **Open the installed app** (or `keyloom agent start`) and wait: the reconcile above.
2. **Let BTM garbage-collect the record** (observed, not documented by Apple). BTM logged `Garbage Collection` and removed records of apps whose bundles had been deleted, without a reboot, when the System Settings Login Items pane connected to it. `sfltool dumpbtm` did not trigger it. Procedure:
   1. Quit Keyloom and run `keyloom agent uninstall` (or switch it off in Allow in the Background).
   2. Move **every** copy of Keyloom.app to the Trash and empty it (build folders too).
   3. Open System Settings → General → Login Items & Extensions; close and reopen it.
   4. Check: `sfltool dumpbtm | grep -i keyloom` prints nothing (read-only).
   5. Install the new build and open it once.

   Untested on Keyloom's own records; unknown whether a reboot alone triggers it.
3. **`sfltool resetbtm`**: Apple documents it only as "Resets login and background item data", for testing, with a restart recommended [S1]. It wipes **every** app's login and background items. Last resort, the user's own decision.

Not recovery: switching Allow in the Background off and on, `lsregister -u`, deleting the app without a GC pass, `register()` without unregister (all observed to keep the record or fail).

## Identity and update outcomes

| Identity | First install | Update | Agent across update | TCC across update |
|---|---|---|---|---|
| Ad-hoc (unsupported) | Open Anyway | uninstall agent, delete app, GC pass, install | broken until the record is gone | re-grant |
| Self-signed release certificate (current) | Open Anyway | replace in place, open once (~15–25 s reconcile) | recovers through the reconcile | kept (verified 14 → 15) |
| Developer ID + notarised | normal | replace in place | expected Team ID-based handling; untested (no membership) | expected kept |

Keep the helper's signing identifier (`com.keyloom.agent`) constant forever [F1].

## Alternatives considered

| Option | Verdict |
|---|---|
| Nested `KeyloomAgent.app` launched by the `SMAppService.agent` job (current) | kept: separate TCC identity for the only process that sees keystrokes |
| Standalone agent outside the app with a plain `~/Library/LaunchAgents` plist | rejected: installer/version-matching code, agent in a user-writable location |
| Job that runs `open -a KeyloomAgent.app` | rejected: breaks the XPC Mach service check-in and crash restart |
| `BundleProgram` pointing at a plain executable (grants go to Keyloom.app) | rejected: the GUI, which parses imports and talks to the network, would share the keyboard-reading identity |
| `SMAppService.loginItem` helper | rejected: same pinning; registering it *is* start at login, conflicting with the on-demand job |
| Input Method (InputMethodKit) | narrowest permissions, but the user must switch input source; possible future opt-in mode |

## Unknown

- Whether a reboot or logout triggers BTM garbage collection, and whether Apple will keep this behaviour.
- Whether the reconcile and TCC persistence hold on macOS 14, 15 or 26, or on Intel.
- The meaning of `smd: 22` (EINVAL) in launchd's own LWCR repair message.

## Sources

- SMAppService.h, macOS 27.2 SDK.
- [S1] Apple Platform Deployment, "Manage login items and background tasks on Mac": https://support.apple.com/guide/deployment/manage-login-items-background-tasks-mac-depdca572563/web
- [W1] WWDC23 "Protect your Mac app with environment constraints": https://developer.apple.com/videos/play/wwdc2023/10266/
- [F1] "Upgrading an SMAppService daemon …" (Apple DTS): https://developer.apple.com/forums/thread/795022
- [F2] "macOS 26 Launch Constraints" (Apple DTS): https://developer.apple.com/forums/thread/799933
- [F3] "Unable to test macOS apps after updating to Sonoma" (Apple DTS): https://developer.apple.com/forums/thread/739988
