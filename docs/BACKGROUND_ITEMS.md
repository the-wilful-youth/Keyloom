# Background items (SMAppService / BTM): why the agent stops launching, and recovery

Status: research note, 2026-12-07 (§4 refreshed for 1.0.0-beta.1), macOS 27.3 (26C5056a), Apple M1, SDK 27.2. Read-only: nothing was
reset, registered or launched. §3.1 and §4 were updated later the same day with the repair-and-verify reconcile
([SIGNING.md](SIGNING.md) §7). Experiments it builds on are in [SIGNING.md](SIGNING.md). "Observed" means
seen in this Mac's logs; "Apple" means an Apple document or an Apple DTS forum reply that was actually
fetched (sources at the end). Everything else is marked as inference.

## 1. Mechanism in one paragraph

`SMAppService.agent(plistName:)` hands the job to backgroundtaskmanagementd (BTM). BTM stores the parent
app's designated requirement (DR) and, for a job whose executable has no Team ID, an LWCR that pins the
helper's **CDHash** (`launchctl print`: `reqs => { cdhash => { $in => [...] } }`). AMFI enforces that LWCR at
spawn (`c[5]` = LWCR spawn constraint, per Quinn in [F1]). Apple's header says: *"If an app updates either
the plist or the executable for a LaunchAgent or LaunchDaemon, the SMAppService must be re-registered or it
may not launch. It is recommended to also call unregister before re-registering if the executable has been
changed."* (SMAppService.h). Re-registration only refreshes the LWCR when the registering app satisfies the
DR BTM stored first (inference from SIGNING.md §3d, `BTMCodeSignInfo.validateRequirement ... status=-67050`).
An ad-hoc DR is `cdhash H"..."`, so only the byte-identical first build ever satisfies it.

## 2. Hypotheses: is the problem specific to ...?

| Specific to | Verdict | Evidence | Confidence |
|---|---|---|---|
| This Mac | **No** (mechanism is general) | Same AMFI `Launch Constraint Violation` after upgrade reported by Mozilla VPN (Developer ID, signing identifier changed) [F1]; resetbtm used as workaround on several machines [F2] | Medium-high |
| Previous ad-hoc builds | **Yes, root cause of the stuck record** | BTM validates re-registration against the first app's `cdhash` DR (SIGNING.md §3d); Apple DTS: ad-hoc code means "macOS is unable to track the code's identity" [F3]; ad-hoc never recovered, cert did (SIGNING.md §3a/3b) | High |
| SMAppService registration | **Yes** (the LWCR exists because of it) | WWDC23: for SMAppService-registered plists "the OS will enforce that only a process that meets the constraint will be launched" [W1]; header requires re-registration on executable change | High |
| Self-signed apps | **Partly**: no Team ID → CDHash-pinned LWCR, so every update breaks the job until it is re-registered after launchd's repair spawn (§3.1) | SIGNING.md §3b; BTM log "Bundle identifiers ... ignored because the executable doesn't have a Team ID" | High (one Mac, test app) |
| Keyloom's packaging / update | **Contributing only** | Manual replace-in-place is exactly the "executable changed" case; Keyloom's `reconcile` does unregister→wait→register, which is the documented recovery. Changing a helper's signing identifier would also change the DR [F1] (Keyloom keeps `com.keyloom.agent`) | Medium-high |
| macOS 26/27 vs 14/15 | **No evidence of a change** | Launch constraints for SMAppService plists enforced "starting in macOS Sonoma" [W1]; the macOS 26 thread [F2] has no Apple statement on a behaviour change; macOS 26+ adds a user prompt for app-started background tasks [S1]. Not tested on 14/15 | Low-medium |

## 3. Recovery mechanisms (per item first)

1. **Repair-and-verify reconcile from the app** (Keyloom `AgentService.reconcile`, [SIGNING.md](SIGNING.md) §7).
   Plain unregister → wait → register is **not** enough: BTM re-enables its stored item with the old LWCR. The LWCR
   is refreshed only after launchd's repair spawn (first spawn after the 10 s throttle → BTM `invalidateLaunchItem`).
   Keyloom's reconcile re-registers, verifies the spawn, and if AMFI killed it, triggers that repair spawn and
   re-registers once more. Measured 5/5 on a test identity and on Keyloom itself (self-signed, macOS 27.3);
   undocumented behaviour. Does not help ad-hoc builds.
   A forum report says register right after unregister can fail with "Operation not permitted" without a short delay (not Apple-confirmed).
2. **Let BTM garbage-collect the record (per item, no reset). Observed here, not documented by Apple.**
   BTM has a `gc` log category. On 2026-12-07 00:09:10 it logged `Garbage Collection` and
   `removing uuid=..., name=SignTestHelper, type=agent, identifier=8.com.keyloom.signtest.agent` (and the
   `2.com.keyloom.signtest*` parents) for apps whose bundles had been deleted, **without a reboot**
   (boot 2026-12-04). The trigger was the System Settings `LoginItems` extension connecting to BTM half a
   second earlier (pid 6121 `LoginItems ... viewBridgeUI launched`). An earlier run (2026-12-06 02:04) also
   pruned a CleanMyMac record whose URL was in `~/.Trash`. `sfltool dumpbtm` did not trigger GC.
   This matches the user-found recipe in [F1] (disable, delete app, empty Trash, reopen Login Items until the
   entry disappears, reinstall). Procedure for a user:
   1. Quit Keyloom, `keyloom agent uninstall` (or turn it off in Allow in the Background).
   2. Move **every** copy of Keyloom.app to the Trash and empty it (build folders too; GC only prunes items whose bundle is gone).
   3. Open System Settings › General › Login Items & Extensions; close and reopen it.
   4. Check: `sfltool dumpbtm | grep -i keyloom` prints nothing (read-only).
   5. Install the new build and open it once.
   Limits: undocumented, may change; untested on Keyloom's own records; unknown whether a reboot alone triggers GC.
3. **`sfltool resetbtm`**: Apple documents it only as "Resets login and background item data", for testing, with
   a restart recommended [S1]. It wipes **every** app's login/background item state; Apple DTS asked for a
   sysdiagnose before using it [F2]. Last resort, user's own decision.
4. **Not recovery:** Allow in the Background off/on, `lsregister -u`, deleting the app without a GC pass,
   `register()` without unregister (all observed to keep the record or fail, SIGNING.md).

`sfltool` subcommands on this Mac (usage output): `csinfo|dumpbtm|archive|clear|resetbtm|resetlist|list|list-info`.
The man page (dated 2012) documents only `archive`. Only `dumpbtm` is known to be read-only; none is a
documented per-item delete.

## 4. Installation / update guidance

| Identity | First install | Update | Agent across update | TCC across update |
|---|---|---|---|---|
| Ad-hoc (unsupported for releases) | Open Anyway | Must not reuse the old BTM record: uninstall agent, delete app, GC pass (§3.2), install | Broken until record is gone | Re-grant |
| Stable self-signed (one release key, backed up; the 1.0.0-beta.1 choice, [RELEASE_SIGNING.md](RELEASE_SIGNING.md)) | Open Anyway | Replace in place, open app once (reconcile re-registers, ~15–25 s) | Recovers via the repair-and-verify reconcile (test app 5/5; Keyloom 7/7 on one Mac, [LIFECYCLE_VALIDATION.md](LIFECYCLE_VALIDATION.md)) | Held across 3 upgrades on one Mac (development certificate) |
| Developer ID + notarized | Normal | Replace in place | Expected: Team ID-based handling, `AssociatedBundleIdentifiers` honoured; untested (no membership) | Survives (DR is team-based) |

Moving existing ad-hoc users to a self-signed key needs the §3.2 procedure once (or a new job label).
Keep the helper's signing identifier constant forever [F1].

## 5. Unknown

- Whether a reboot or logout triggers BTM GC; what else triggers it; whether Apple will keep this behaviour.
- Whether BTM prunes the child agent record if the parent app record survives (e.g. app still in /Applications).
- Whether self-signed recovery and TCC persistence hold on another Mac, on macOS 14/15/26, or with the release certificate (SIGNING.md §5, §7).
- How other free, non-notarized apps with SMAppService helpers handle updates: no documented approach found.
- Meaning of `smd: 22` (EINVAL) in the LWCR repair; no Apple source found.

## Sources (fetched 2026-12-07)

- SMAppService.h, MacOSX27.2 SDK (`xcrun --show-sdk-path`).
- [S1] Apple Platform Deployment, "Manage login items and background tasks on Mac": https://support.apple.com/guide/deployment/manage-login-items-background-tasks-mac-depdca572563/web
- [W1] WWDC23 "Protect your Mac app with environment constraints": https://developer.apple.com/videos/play/wwdc2023/10266/
- [F1] "Upgrading an SMAppService daemon ..." (Quinn, DTS): https://developer.apple.com/forums/thread/795022
- [F2] "macOS 26 Launch Constraints" (Quinn, DTS): https://developer.apple.com/forums/thread/799933
- [F3] "Unable to test macOS apps after updating to Sonoma" (Quinn, DTS): https://developer.apple.com/forums/thread/739988
- Local: `sfltool` usage, `man sfltool`, `sfltool dumpbtm`, `log show` (backgroundtaskmanagementd, category `gc`).
