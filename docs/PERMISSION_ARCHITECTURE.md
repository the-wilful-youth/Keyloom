# Permission architecture review (Agent E)

Date: 2026-12-06. Scope: whether the nested LoginItems agent + `SMAppService` design gives reliable TCC attribution, and what the alternatives would change. Read-only review: nothing was built, launched, registered or granted. Root-cause diagnostics belong to Agent A. This document only says which checks would decide between the options.

**Outcome (added 2026-12-07).** §§1–4 are the review as written on 2026-12-06. The architecture was kept. The TCC failure was environmental: TCC used the code requirement of another LaunchServices registration of `com.keyloom.agent` (stale ad-hoc copies); with one registration and a re-add, the agent's preflight was true (docs/PERMISSION_INVESTIGATION.md, docs/IMPLEMENTATION_TRACKER.md). TCC attribution of the **launchd-started** agent and grant persistence across an update are still pending RC validation. §5 describes the shipped update reconcile.

Notation: **[doc]** means documented Apple API or behaviour that this reviewer is confident about. ***verify*** means an expectation or community knowledge (DTS forum posts, observed behaviour) that has not been confirmed on this Mac or in Apple's documentation.

## 1. The symptom and the evidence

| Case | Signing | How it is launched | IM preflight |
|---|---|---|---|
| Phase 0/1 `KeyloomAgent.app` (`.build/…`) | ad-hoc, no runtime | **LaunchServices** (`open -n …`) | true (docs/PERMISSIONS.md) |
| `KeyloomBench.app` | ad-hoc + runtime (`bundle-bench.sh:24`) | **LaunchServices** (`open -n …`, `run-benchmarks.sh`, `bench-expansion.sh`) | true |
| `/Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app` | ad-hoc + runtime | **launchd**: job `com.keyloom.agent` registered by `SMAppService.agent`, `BundleProgram` = nested executable, `AssociatedBundleIdentifiers` = `com.keyloom.app` | **false**, although Input Monitoring shows KeyloomAgent ON |

Two points follow from this table.

1. **Hardened runtime is not the cause.** KeyloomBench has the runtime and works.
2. **Every working case was launched by LaunchServices. The only failing case is the only one launched by launchd.** The launch path decides who the *responsible process* is, and TCC checks the responsible process's grant. So "who is responsible for a launchd-spawned, BTM-associated agent?" is the open question. Being nested inside another bundle is secondary.

The current claim in docs/PERMISSIONS.md ("Launched by launchd as a login item, the agent is its own responsible process, the same as when launched with `open`") has **never been tested**. Every grant so far was given to LaunchServices launches. Treat that claim as *verify*.

There is a second suspect, from the environment rather than the architecture. With ad-hoc signing, the TCC grant matches the CDHash. `bundle-app.sh` copies the agent without re-signing it, but `package-app.sh` (KEYLOOM_SCRATCH path) **re-signs a freshly built agent** inside the scratch directory. If `/Applications/Keyloom.app` came from `package-app.sh`, its agent has a different CDHash from the `.build/…/KeyloomAgent.app` that was granted. The Settings row "KeyloomAgent ON" can then belong to the old binary (same name and bundle ID, different csreq). Agent A should confirm or rule this out.

### Decisive read-only checks (for Agent A or the maintainer, not run here)

| Check | What it shows |
|---|---|
| `codesign -dvvv` on the nested agent vs the granted build, compare `CDHash` | Rules the stale-csreq environment cause in or out |
| `log show --last 10m --predicate 'subsystem == "com.apple.TCC"'`, filtered for `keyloom`, around a `keyloom agent start` | tccd logs the attribution chain (`responsible=… / accessing=…`) for each ListenEvent check (*verify* exact wording on 27.3) |
| `sudo launchctl procinfo <agent pid>`: the "responsible" fields | Who launchd set as responsible (*verify*: field names vary between releases) |

**Decision rule.** If the responsible identity is `com.keyloom.agent` and the CDHash differs, the problem is the environment (§4). If the responsible identity is `com.keyloom.app`, the architecture assumption is wrong and §3 applies.

## 2. Options compared

| # | Option | Who appears in Input Monitoring / needs the grant | Grants across updates | Apple docs status | Effort | Risk | Agent/GUI separation and code impact |
|---|---|---|---|---|---|---|---|
| 1 | **Current**: nested `KeyloomAgent.app` in `Contents/Library/LoginItems`, launched by the `SMAppService.agent` job `BundleProgram` | Intended: KeyloomAgent. Actual for launchd starts: **unknown**, either KeyloomAgent or Keyloom.app (*verify*, §1) | Ad-hoc: lost on every build (CDHash). With a certificate: kept (*verify*, P2-7) | `SMAppService.agent(plistName:)`, plist in `Contents/Library/LaunchAgents`, `BundleProgram` relative to the bundle: **[doc]** (macOS 13). TCC attribution of SMAppService jobs: **not documented** | none | Attribution may differ between `open` and launchd starts, which would show up as exactly this symptom | Full separation if attribution goes to the agent |
| 2 | Standalone `KeyloomAgent.app` installed outside the app (next to it or in `~/Library/Application Support/Keyloom`), plain LaunchAgent plist in `~/Library/LaunchAgents` loaded with `launchctl bootstrap` | Expected: KeyloomAgent (a launchd job without BTM association is usually its own responsible process, *verify*). Still a **launchd** launch, so the evidence in §1 doesn't cover it either | Same as 1. The app must also copy the agent out on each update and keep the absolute `Program` path correct | Plain launchd plists: **[doc]** (`launchd.plist(5)`). macOS 13+ still shows a Background Items notification for them (*verify* wording) | Medium–high: installer/uninstaller code, copying and version-matching the agent, absolute paths, Homebrew uninstall steps, loss of `SMAppService` status/approval UX, rewrite of `AgentService`, `LifecycleTests`, `bundle-app.sh`, docs | A second copy of the agent can drift from the app (version mismatch, P3-13). More attack surface: the agent lives in a user-writable location outside the signed app | Keeps separation. Large code churn for a hypothesis that is still unproven |
| 2b | Variant: keep the job, but have it run `open -W -a …/KeyloomAgent.app` (LaunchServices launch, which matches every working case) | KeyloomAgent (same path as Phase 0/1) | Same as 1 | `open(1)` **[doc]**. Supported launchd usage of it: not documented | Small | **Breaks the `MachServices` XPC endpoint**: the process started by LaunchServices is not the launchd job, so it can't check in. Breaks on-demand XPC start and launchd crash restart (KeepAlive watches `open`, not the agent) | Not acceptable without redesigning XPC (ADR-9b) |
| 3 | `SMAppService.agent` with `BundleProgram` pointing at a **plain executable** (for example `Contents/MacOS/KeyloomAgent` or `Contents/Helpers/`), no nested `.app` | **Keyloom** (the parent app) appears in Settings and needs IM + PostEvent (*verify*: widely reported for SMAppService helpers, not confirmed here) | Same signing rules, applied to Keyloom.app's identity | Plist layout **[doc]**. Attribution to the parent: *verify* | Small: move the binary, change one plist key, update `bundle-app.sh`, `LifecycleTests.appBundleConfigurationIsConsistent`, docs/onboarding text. No Swift logic changes (the gate uses `CGPreflight…` either way) | **Security trade-off:** the GUI (a SwiftUI app that parses imports, talks to the network for sync and updates) shares the keyboard-reading identity, so code running under Keyloom.app's responsibility could create a listen tap. That contradicts F1/ADR-1 and the S-01 reasoning | Process separation stays (still two processes, still no AppKit in the agent), but **TCC separation is lost**. One clear Settings entry ("Keyloom") is simpler for users |
| 4 | `SMAppService.loginItem(identifier:)` helper app in `Contents/Library/LoginItems` | Expected: the helper (KeyloomAgent), because it is launched as an app (*verify*) | Same as 1 | **[doc]** (macOS 13). The helper's Mach service named after its bundle ID: long-standing `SMLoginItemSetEnabled` behaviour, *verify* for `SMAppService` | Medium–high: registering it *is* "start at login", which conflicts with the two-job model (ADR-9b: on-demand job always registered, login start optional). No `KeepAlive`/`ThrottleInterval`/`ProcessType` control, so the crash-only restart and crash-loop guard need rework, as does the XPC endpoint name | Loses on-demand start without login start, and crash semantics | Keeps TCC separation. Reopens ADR-1/ADR-9b |
| 5 | Explicit LaunchServices registration (`LSRegisterURL` / `lsregister`) of the nested agent | Doesn't change who is responsible for a launchd launch. At most it helps Settings resolve the bundle's name and icon (*verify*) | No effect | `LSRegisterURL` **[doc]**. Any effect on TCC: undocumented, none expected | Tiny | Low, but a false sense of a fix. Running `lsregister -f` on the user's machine is an environment change, not a product change | None. **Not a fix**, at most a cosmetic aid |
| 6 | Free **Apple Development** certificate (none on this Mac) | Same holder as whichever of 1–4 is chosen. Doesn't change attribution | Designated requirement becomes identifier + certificate instead of CDHash, so grants are expected to survive rebuilds (*verify*, P2-7). Certificate renewal or a different Mac/certificate means a new grant (*verify*) | Designated requirements and `codesign -d -r-`: **[doc]**. Free personal-team certificates: Apple account docs (*verify* validity period) | Small: Xcode → Accounts → Manage Certificates. `sign-id.sh` already picks it up | Low. Not for distribution (Gatekeeper still blocks it on other Macs) | None. **Removes the whole "stale CDHash" failure class** during development, which is the likely environment cause in §1 |

## 3. Verdict

**The architecture is reasonable but rests on one untested assumption:** that a launchd/`SMAppService`-spawned agent is its own responsible process. Nothing in this repository's evidence supports or refutes it, because every granted run used LaunchServices. The present failure is consistent with two explanations: a stale ad-hoc CDHash (environment) or attribution to Keyloom.app (architecture). The evidence doesn't decide between them, so **no architecture change is recommended yet.**

Recommended order:

1. **Fix the environment first (no code):** run the CDHash and tccd-attribution checks in §1. If the CDHash differs, remove the stale KeyloomAgent row in System Settings with "−", grant the binary that is actually installed in `/Applications`, then `keyloom agent restart`. Don't use `tccutil reset` (docs/PERMISSIONS.md). Create a free Apple Development certificate (option 6) so the next rebuild doesn't repeat this. It also lets P2-7 be validated.
2. **Only if tccd shows `responsible=com.keyloom.app`:** the minimal change is to stop pretending the agent has its own identity. Either
   - accept option 3's model with no code change: grant Keyloom.app and update docs/PERMISSIONS.md, onboarding text and the threat model (THREAT_MODEL / ADR-1 / F1 rationale), or
   - first try the cheapest experiment that might keep separation: remove `AssociatedBundleIdentifiers` from `com.keyloom.agent.plist` and re-check attribution. Whether that key drives TCC responsibility is *verify*. It also affects how Login Items groups the job, and Apple recommends it (*verify*).

   Options 2 and 4 keep TCC separation but cost a large redesign (installer, or loss of the on-demand/crash model). Consider them only if the maintainer decides TCC separation is a hard requirement *and* the experiment above fails.
3. Reject 2b (it breaks XPC and crash restart) and 5 (not a fix).

## 4. Documentation fixes owed regardless of outcome

- docs/PERMISSIONS.md "Signing identity and Keyloom.app": mark "launched by launchd … is its own responsible process" as *verify* until the tccd check above confirms it.
- docs/PERMISSIONS.md "Identity": note that `package-app.sh` re-signs the agent (new CDHash), unlike `bundle-app.sh`. An ad-hoc packaged build always needs a fresh grant for the copy in `/Applications`.
- docs/VALIDATION_BACKLOG.md: add an item "TCC attribution of the launchd-started agent (tccd responsible identity) matches the `open`-started agent" next to P2-7 and P8-7.

## 5. Re-registration after an app update (implemented)

launchd/BTM pins a registered job to the code it was registered with (an LWCR that lists the executable's CDHash, because there is no Team ID). A replaced Keyloom.app then sees its agent killed at spawn (`AMFI: Launch Constraint Violation c[5]p[1]m[1]e[0]`). `AgentService.reconcile` runs on app launch (`AgentMonitor.reconcileRegistration`), before `keyloom agent start|restart|enable`, and for the agent job only from the login starter:

- Only from an installed copy: `/Applications` or `~/Applications`, not App Translocation. A DMG, Downloads or build-folder copy never moves the registration.
- Each job's identity is its executable's CDHash (`KeyloomAgent.app` for `com.keyloom.agent`, `Contents/MacOS/keyloom` for `com.keyloom.agent.login`) plus its plist's SHA-256. The record `~/Library/Application Support/Keyloom/registered-<plist>` is written **only after a verified start**.
- Same identity: nothing happens. Different identity, or no/unreadable record while the job is enabled (or `agent start` of a never-registered job): unregister, wait at most 10 s for the status to leave `enabled`, register, then kickstart and watch the spawn for 3 s.
- If the system killed the spawn: wait 11 s (launchd's throttle), kickstart once more (launchd's repair spawn makes BTM replace its stale record), wait 1 s, re-register, verify again. Plain re-registration alone is not enough: BTM re-enables its stored record (docs/SIGNING.md §7). At most one repair cycle, about 15–25 s.
- A failure throws, leaves the old record, and is shown by the app (`lastError`) or the CLI (whose wait is bounded at 45 s); the next run retries. Verification starts the new agent; the app keeps it running only if it was running before or login start is on.
- The login starter is reconciled only while the user has it on, and is re-registered but **not** spawn-verified. `requiresApproval` (turned off in Login Items) is reported, never re-enabled.

Evidence: 5/5 consecutive upgrades of a test identity and two upgrades of Keyloom on the maintainer's Mac (self-signed, macOS 27.3), plus `AgentLifecycleTests` with a fake service. Limits: the repair path is undocumented launchd/BTM behaviour; ad-hoc builds are not recovered; a real logout/login after an update and other macOS versions are untested.
