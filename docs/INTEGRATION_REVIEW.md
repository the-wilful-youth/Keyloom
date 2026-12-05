# Integration review (Agent I)

Scope: cross-module seams on the uncommitted `feat/complete-keyloom-v1` tree. This was a static read only: nothing was built, tested or run. Line numbers refer to the tree as reviewed.

## P1 suspected blockers

### I-1 (P1): the form copy fallback can produce a duplicate counter number

- **Where:** `Sources/KeyloomAgent/Forms.swift:113-117` (the pre-commit `formRejection` branch). The contract text in `Sources/KeyloomIPC/InteractiveXPC.swift:82-84` describes the same behaviour.
- **What happens:** when the context check fails *before* the commit, the agent rolls the counter transaction back (`store.rollback()`) and still returns `.contextLost` with `out.text`. The app then offers "Copy" for that text (`FormWindow.swift:225`, `:263-269`). The copied text contains counter value N, but N was never committed, so the next expansion also reserves N. The user can end up with two pasted results that both say N.
- **Why it matters:** this breaks ADR-12 and the invariant in TEMPLATE_LANGUAGE.md:200 and PHASE5.md:24 ("gaps are possible, duplicates impossible"). The code contradicts itself: the comment at `Forms.swift:131` says an uncommitted number is "not offered for copying either".
- **Smallest fix:** when `store != nil`, a pre-commit rejection should commit and then return `.contextLost` with the text. The cost is a gap if the user doesn't copy, which matches the post-commit path at `:133-135`. If the commit fails, return `.failed` with no text. Templates without counters can keep the current behaviour. The contract comment at InteractiveXPC.swift:82-84 needs the same update.
- **Test gap:** the agent has no unit-test target, so this path is untested. The fix belongs in a testable helper, or at least needs a manual-session row.

No P0 found.

## P2 notes

- **I-2: the counter write lock is held during the focus wait.** On the form path, the `BEGIN IMMEDIATE` transaction opened in `evaluateTemplate` (`main.swift:163-167`) stays open while `waitForFocus` runs on main, for up to 1.5 s (`Forms.swift:113`, `:159`).
  - A counter template expanded in that window opens a second connection with a 200 ms busy timeout. It fails with SQLITE_BUSY, which surfaces as an evaluation failure.
  - The app and CLI (5 s busy timeout) only stall.
  - The I-1 fix doesn't change this. Committing earlier (before the focus wait) would fix both, at the cost of a gap whenever the form is abandoned after submit.
- **I-3: a second form request is invisible while the first is open.** If a new match replaces a request in the agent (`Forms.swift:47`), the app ignores the notification because a session is open (`FormSession.swift:199-203`). The old submit then answers `.unknownRequest` and shows "expired". After that, nothing calls `checkPending` again, so the new request stays hidden until the next notification, the next launch, or its 120 s expiry. Fix: call `checkPending()` when a session leaves an open phase, or when the panel closes.
  - **Status: fixed (Agent D), unit-tested.** `FormCoordinator.checkPending` now swaps an open, editing form for a newer request id (old session marked expired, new one shows a "replaced" note), re-checks after a submit answered `.unknownRequest`, and checks again when the panel closes. `submit(id:)` sends nothing if the panel's id is no longer current. Tests: `coordinatorKeepsOneFormAtATime`, `aRequestReplacedDuringSubmitIsShownAfterwards`. Not validated at runtime.
- **I-4: the app's sync settings can go stale after CLI changes.** `SyncCoordinator` caches `settings` and the folder watcher. It reloads `sync.json` only in `refresh()`/`finish()` (`SyncCoordinator.swift:146`, `:230`).
  - After `keyloom sync disable` or a CLI re-setup to another folder, the next app trigger runs once with the stale enabled flag and folder (`requestSync`, about line 207). It may push one round to the old folder, and the watcher stays on the old folder until the app restarts.
  - There is no cross-process lock between app and CLI sync runs. The runs look benign, since records are idempotent and `lastSequence` never moves backwards, but the same bundle sequence can be written twice with different nonces.
  - Fix: reload settings at the start of `requestSync`. That is one line.
  - **Status: fixed (Agent D), unit-tested.** `requestSync` reloads `sync.json` before each run (an unreadable file stops the run with an error), stops the watcher when sync was disabled or the folder changed, and starts watching the new folder. The missing cross-process app/CLI lock is unchanged. Test: `requestSyncRereadsSettingsAndRewatchesTheFolder`.

## P3 notes

- **I-5: the app can report failure after the agent typed.** On a submit timeout (5 s, `AgentIPC.formSubmitTimeout`), the app shows "No answer… Nothing was typed" (`FormSession.swift:161`). The agent may still type afterwards if `templateQueue` was backed up. The worst case the agent budgets for is about 2 s, so this is unlikely, but the message overstates what the app knows.
  - **Status: fixed (Agent D), unit-tested.** A submit timeout is now its own phase, `.noReply`, titled "No reply in time" with "No reply from Keyloom's agent in time; the text may still be typed — check before retrying." No Copy button is offered, so a counter number can't be duplicated. Test: `formSessionOutcomes`.
- **I-6: a comma-joined `synced_hash` can cause a spurious conflict.** `resolveConflict` keepRemote with `local == nil && remote.deleted` writes at `remote.revision` and stores a comma-joined hash (`SnippetStore+Sync.swift:145-157`). Then `synced == local.revision`, so `expected` becomes the whole list (`:88`) and never equals a single element of `baseHash`. A later remote edit built on that tombstone becomes a conflict instead of applying. No data is lost; the user sees an extra conflict. Fix: compare `baseHash` elements against the elements of `state.hash`.
- **I-7: form focus compares two different pids.** The focus check compares the key event's target pid with `frontWindowOwnerPID()` (`Forms.swift:149-151`, `:164`). Whether these agree in real apps is the open runtime question P5-1/P1-9 (MANUAL_SESSION step 2). If they differ, every form ends in the copy fallback, which makes I-1 more likely to bite.
  - **Status: probe result recorded (maintainer's run, not repeated here).** The click-attribution probe passed: 11/11 keys and 3/3 clicks carried a non-zero target pid equal to the front window owner. This supports the pid comparison, but it doesn't prove that end-to-end form insertion is safe. That still needs a runtime form test (MANUAL_SESSION step 2).
- **Docs:** UP-1 is still open ("first check has no floor", IMPLEMENTATION_TRACKER.md:157). The agent version is 0.1.0 and the app is 0.2.0, to be aligned at the RC bump.

## No blocker found

1. **Forms ↔ FormSession ↔ InteractiveXPC contract** (apart from I-1, I-3 and I-5):
   - Ids are UUIDs and single-use (claim/reopen/finish).
   - `formTimeout` is 120 s. The agent uses a monotonic clock and the app uses the wall-clock `expiresAt`, plus a local `now >= expiresAt` check on submit.
   - `FormOutcome` raw values are mapped exhaustively on the app side, and `.contextLost` without text falls back to `.failed`.
   - The payload cap is checked in the app, at the XPC entry (`main.swift:410`) and in `submitPendingForm` (S10-09).
   - The panel uses `orderOut` and does not close on submit, so `windowWillClose` doesn't cancel an in-flight request.
   - The agent never writes the clipboard. The app writes it only on click, marked concealed.
2. **SyncTypes `baseRevision`/`baseHash` ↔ engine:**
   - `localChanges` fills both fields from `sync_state`.
   - The engine passes records through unchanged: the Codable round-trip keeps the optional `baseHash`.
   - `apply` → `markSynced` never lowers the synced revision.
   - `push` re-exports when the manifest's bundle is missing (D-3), and `.unchanged` raises the synced state.
3. **Commit-before-post:** the template path (`main.swift:96-135`) evaluates, checks, rolls back or commits, re-checks, then types, and never exposes uncommitted text. On the form path the post-commit ordering is correct. Only the pre-commit copy branch (I-1) is wrong.
4. **App ↔ CLI `sync.json`:** both use `KeyloomSync.SyncSettings`. The CLI's `SyncConfig` is a typealias with wrapped errors. There is one URL (next to the DB), one encoding (ISO 8601, sorted keys), 0600 via `OwnerOnlyFile`, and a 64 KiB read cap. When `finish` records the last run, it re-reads the file first, so a CLI `enabled=false` is not overwritten.
5. **S-12 requirements:**
   - The agent listener uses `AgentIPC.appPeerRequirement`: pinned to the same team, or the same leaf certificate, plus `identifier "com.keyloom.app"` (`main.swift:569-576`).
   - The app pins the embedded agent's designated requirement (`AgentMonitor.swift:197`, `:232`).
   - `bundle-app.sh:34`/`:52` signs the agent and the app with the same `SIGN_ID` and with matching identifiers, so the two sides are consistent.
   - The ad-hoc residual is documented as accepted. Test: `peerRequirementPinsTheSignerAndParses`.
6. **Regression tests for previously fixed defects:** all found by name.

   | Defect | Test(s) |
   |---|---|
   | D-1 | `unpushedLocalEditsAreNeverOverwrittenByACollidingRevision` (KeyloomSyncTests/DataIntegrityTests), `collidingBaseRevisionWithAnotherBaseHashIsAConflict` (KeyloomStorageTests/DataIntegrityStorageTests) |
   | D-2 | `oneVersusThreeEditsOnThreeDevices…`, `deleteVersusEdit…`, `folderRenameVersusMove…` |
   | D-3 | `manifestWrittenButBundleLostIsRepairedByTheAuthor` |
   | D-4 | `restoredDatabaseGetsAFreshSyncIdentity` |
   | UP-1 | `policyRejectsReplayedOlderManifest`, `policyRejectsExpiredManifest` (UpdateVerifierTests), `replayedOlderManifestIsRejectedAfterANewerOneWasSeen` (UpdateCheckerSecurityTests) |
   | B quit-draft | `quittingAsksAboutADraftStashedWhenTheWindowClosed` (UsabilityTests:35) |
   | S10-01 | `structuralLimits` uses `fieldConditionDepth + 1` (TemplateFuzzTests:50-60) |

   The gap is the agent-side form and counter logic (I-1, I-2), which has no test target.

Not checked: runtime behaviour of any kind; the bundle-app.sh signing conditionals in depth; CLI `sync` subcommands beyond settings I/O; and whether the regression tests assert the exact failure mode (only their names and placement were checked).
