# Permission failure report: "Allow typing expansions" (PostEvent) on a fresh Mac

Status: **resolved by the build-14 onboarding (2026-12-07)**: verified on the developer Mac after targeted resets; reported working on the external 27.2.1 Mac (diagnostic evidence requested). See §9.
Date: 2026-12-07. Build: release-signed 1.0.0-beta.1 build 10 (external test kit).

## 1. What happened

External tester, fresh Mac: **Mac16,12 (Apple Silicon), macOS 27.2.1 (26B131)**. Diagnostic step 1: checksums OK and quarantine present on both kit builds.

- Input Monitoring for KeyloomAgent: granted.
- Onboarding step 4, "Allow typing expansions": stayed **Not allowed**. "Ask macOS for Access" showed no visible effect.
- The tester found no KeyloomAgent row and no "+" in "Accessibility", and no "System & App Protection Override" pane.

The developer Mac (macOS 27.3, 26C5056a) works. There the PostEvent grant was made earlier through System Settings toggles.

Pending field evidence: diagnostic step 2 (agent status, launchd job, preflights, agent log lines), and which pane name the tester actually sees.

## 2. Sources

Raw notes are in `/private/tmp/claude-501/keyloom-perm/` (A–D).

**Official Apple sources** (each fetched by the research agent):

- **Apple Developer News, 2026-11-16** (<https://developer.apple.com/news?id=oqng0zjk>):
  - macOS 27.3 splits "Device Control and Data Access" into **System & App Protection Override** and **Accessibility**.
  - Permissions are granted "by selecting the requesting app from a list".
  - Existing grants stay effective, and "known apps aren't affected".
  - Entitlement details are "available soon"; none are named. The macOS 27.3 beta 3 release notes repeat this.
- **Apple DTS (forum thread 857997):**
  - PostEvent is a separate TCC service that was "always accounted for under Accessibility".
  - From 27.3, non-assistive products are listed under System & App Protection Override.
  - There is a PostEvent bug in 27.3 beta 2.
- **Apple DTS (forum thread 720840):** repeat `CGRequestPostEventAccess` calls "silently return the previous result". A grant needs the app to relaunch.
- **support.apple.com/149699** ("Starting in macOS 27.3"): apps are re-added with the Add (+) button. It doesn't mention posting events.
- **Mac User Guide mh43185** (macOS 27): Privacy & Security → Accessibility, with an Add button below the list. It doesn't cover point releases.
- **"Resetting access to protected resources"** (Xcode docs): PostEvent is its own service ("sending keystrokes"), separate from Accessibility and ListenEvent.
- **Forum thread 842985:** an Accessibility grant made through device management did not cover PostEvent on 27.0 betas. Apple: "sounds like a bug". This is supporting evidence only.
- **`CGRequestPostEventAccess` documentation:** declaration only. There is **no documented entitlement** for synthetic keyboard input.

**Third-party sources** (not Apple):

- **Microsoft Learn** (endpoint-dlp-macos-27-changes) and **lapcatsoftware** (Dec 2026): on macOS 27.0–27.2.x the old Accessibility pane is named **"Device Control and Data Access"**.
- **mjtsai.com** (2026-11-17): describes the System & App Protection Override flow.
- **Forum thread 860768** (developer, 27.3 beta 3):
  - `CGRequestPostEventAccess` shows **no prompt**. It adds the app to "+ → Recently Requested" in System & App Protection Override.
  - A limited "Choose Apps" grant didn't allow a consuming event tap.

## 3. Root cause: ranked, not yet confirmed in the field

1. **Wrong pane names in Keyloom's onboarding and docs (very likely).**
   - On 27.0–27.2.x, PostEvent lives under "Device Control and Data Access" (third-party sources; Apple confirms that setting existed before 27.3).
   - Keyloom told the user "Accessibility" or "System & App Protection Override", and neither exists by that name on 27.2.1. That fits "no Accessibility option / no System & App Protection Override".
2. **The request was dropped before it reached tccd (likely; code-confirmed defects).**
   - The step-4 row reads "Not allowed" only while the agent is running, so the agent was probably running. Agent B's audit found three defects:
   - (a) `AgentMonitor.requestPostEventAccess` required `canControl` (running **and** job enabled) while the button only checked `isRunning`, so the request could return nil silently.
   - (b) The XPC call had a **2 s timeout**, but the agent calls `CGRequestPostEventAccess` synchronously. A system prompt could outlast the timeout, and the app then wrongly said "Start the agent first".
   - (c) After a manual grant, the status row didn't refresh until the next shortcut match or agent restart. Per Apple DTS, the grant needs a **relaunch** to take effect anyway.
   - Also: the request path had **never been exercised** on any Mac. On the developer Mac the grant came from toggles: 24 h of TCC logs show only preflight checks, never a request.
3. **Platform behaviour of a launchd-spawned helper on 27.2.x (possible, unverified).** No source says self-signed, Team-ID-less or nested LoginItems helpers are treated differently. Packaging audit (C): no packaging or signing defect; the agent is a proper APPL bundle with hardened runtime and no entitlements needed.
4. **Hypotheses ruled out or weakened:**
   - The earlier launchd/LWCR registration issue is unrelated: the agent ran.
   - App-vs-agent attribution: TCC logs on the developer Mac show the launchd agent is its own requester and subject (`com.keyloom.agent`, release certificate requirement).

## 4. Immediate workaround for the affected user (no Terminal)

1. Make sure Keyloom is in Applications and opened from there. Menu-bar icon → **Start Expansion Agent**; Settings → Startup & Agent should show "Agent version".
2. Click **Ask macOS for Access** (welcome window or Settings → Permissions).
3. System Settings → Privacy & Security → **Device Control and Data Access** (27.0–27.2.x) → switch **KeyloomAgent** on. If it isn't listed:
   - click **+**, press ⌘⇧G, enter `/Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app`, click Open, and switch it on;
   - don't add Terminal or Keyloom.app.
4. Settings → Startup & Agent → **Restart** (a grant needs a relaunch), then test `;ktest` in TextEdit.

## 5. Permanent fix (implemented, unit-tested; not field-verified)

Files: `Sources/KeyloomAppModel/AgentMonitor.swift`, `Sources/KeyloomApp/OnboardingView.swift`, `Sources/KeyloomApp/SettingsView.swift`; tests in `Tests/KeyloomAppModelTests/PostEventAccessFlowTests.swift` (12).

- **Asking:**
  - A running agent is asked directly.
  - A stopped agent is started first and waited for (≤ 10 s, event-driven via its status notifications, no polling), then asked.
  - A failed start never sends the request. It shows a specific next step: Input Monitoring missing, Login Items approval needed, could not start, or timed out.
- **XPC timeout:** the request has a **60 s timeout**. A timeout says "No answer yet… Check Again", never "start the agent first".
- **Version-specific pane names:**
  - before 27: "Accessibility";
  - 27.0–27.2: "Device Control and Data Access (or Accessibility)";
  - 27.3 and later: "System & App Protection Override (or Accessibility)", with "+ → Recently Requested → KeyloomAgent".
  - Instructions include the "+" route with the real agent path, and never promise that a prompt will appear.
- **Check Again:** if typing is still denied, restarts the agent off the main thread (a grant needs a relaunch) and rechecks its live status. Returning to the app only rechecks; it never restarts.
- **Done:** while typing is denied, Done reads **"Finish in Limited Mode"** with a note that Keyloom detects shortcuts but can't type them. The menu bar keeps "Detecting shortcuts; typing not allowed yet".
- **Unchanged:** permission requests still happen only on an explicit click. No new background processes, timers or entitlements.

## 6. Compatibility matrix

| Environment | macOS | Requester | Input Monitoring | PostEvent | Pane seen | Prompt | Expansion |
|---|---|---|---|---|---|---|---|
| Developer Mac, release build 10/11, launchd agent | 27.3 (26C5056a), arm64 | KeyloomAgent (launchd) | granted | granted (via toggles; request path never exercised) | System & App Protection Override | not tested | **PASS** (1k bench, lifecycle runs) |
| External fresh Mac, release build 10 | 27.2.1 (26B131), arm64 (Mac16,12) | KeyloomAgent | granted | **not granted** | tester reports no Accessibility "+", no SAPO; "Device Control and Data Access" **unconfirmed** | none seen | **FAIL / BLOCKED** |
| External fresh Mac, build 11 upgrade | 27.2.1 | – | – | – | – | – | untested |
| Fixed onboarding build (not yet built/signed) | any | – | – | – | – | – | untested |
| macOS < 27, Intel, other 27.x | – | – | – | – | – | – | untested |

## 7. Remaining limitations

- The 27.x pane names and the 27.3 "Recently Requested" route come from third-party and beta-era reports. Apple's docs don't name them per point release.
- Whether a limited "Choose Apps" grant suffices for plain `CGEventPost` typing is unknown. Keyloom's instructions don't ask for broad "Override System Protections" by default, but 27.3 may require it.
- No documented entitlement exists for synthetic keyboard input. None is used or invented.
- The tester's "no + button" report is unexplained. No source says "+" was removed on 27.0–27.2.

## 8. Next steps

1. Field evidence from the tester: pane name, whether "+"/KeyloomAgent is visible in Device Control and Data Access, and diagnostic step 2.
2. Independent audit of the fix (in progress), then a new release-signed build (two signing runs) and an updated kit.
3. Re-test on the external Mac: fresh onboarding, typing, upgrade, permission persistence.

**Public beta: NO-GO** until a fresh Mac completes onboarding and expands text.

## 9. Resolution (2026-12-07, build 14)

Foreground experiment (`/private/tmp/claude-501/keyloom-permtest/`, disposable identities `com.keyloom.permtest.*`, macOS 27.3): every request returned
"does not allow prompting", from the main app, the nested helper, the helper in the foreground and the launchd helper alike:
- `AXIsProcessTrustedWithOptions(prompt)`: `noShow` / `notEntitled`;
- `CGRequestListenEventAccess` and `CGRequestPostEventAccess`: `authValue=0, authReason=5`.

So no native dialog is available to these apps on 27.3; grants always go to the requesting executable.

Fix (build 14):
- a single permission screen with two rows, each with Allow Access, which opens `?Privacy_ListenEvent` or `?Privacy_Accessibility`;
- a draggable Keyloom Agent tile, with "+" as the fallback in Need help;
- automatic detection through a fresh agent process, triggered on app activation, on `com.apple.tcc.access.changed`, and by a bounded 5 s / 60 s fallback;
- one automatic agent restart after a grant;
- Get Started only when both permissions are verified, otherwise Limited Mode.

Developer Mac (27.3, after targeted `tccutil reset` of ListenEvent, PostEvent and Accessibility for com.keyloom.agent and com.keyloom.app):
- the quarantined build 14 install completed onboarding through System Settings only;
- the launchd agent is running;
- `--diagnose` reports Input Monitoring and PostEvent preflight true;
- the agent logged expansions;
- **PASS**.

External Mac (27.2.1): the maintainer reports it worked; the diagnostic report is pending.
