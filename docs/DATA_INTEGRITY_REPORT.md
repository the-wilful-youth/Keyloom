# Data integrity report (Phase 10, Agent D)

Scope: synchronization and local data integrity (`KeyloomStorage`, `KeyloomSync`). Every check below ran as an
automated test against the real `SnippetStore`, `SyncEngine` and `FolderTransport`, with temp databases, temp sync
folders and `InMemoryKeyStore`. No real Keychain, no real sync provider and no Application Support data were touched.

**Every multi-device result is simulated (same Mac, separate databases/folders).** It is not real cross-device
validation: real iCloud Drive, Syncthing and Dropbox behaviour (late or partial delivery, eviction, provider-made
conflict copies) is still open in docs/VALIDATION_BACKLOG.md (P6-2, P6-3).

Tests: `Tests/KeyloomSyncTests/DataIntegrityTests.swift` (sync), `Tests/KeyloomStorageTests/DataIntegrityStorageTests.swift`
(single database). Command: `swift test --scratch-path /private/tmp/claude-501/keyloom-build-D --filter "KeyloomSyncTests|KeyloomStorageTests"`.

## Defects found

| ID | Class | Defect | Root cause | Fix | Regression test |
|---|---|---|---|---|---|
| D-1 | **P0** (data loss) | A Mac's unpushed edits could be silently overwritten and lost on every device. Example: A has two unpushed edits (revision 3), C makes its own revision 3, B builds revision 4 on C's. A pulls B first, applies it, and A's text exists nowhere afterwards. The same happened to an already-pushed version (L == S) whose revision number matched another lineage's. | Revisions are per-record counters that collide across devices; `applyRemote` treated `baseRevision == L` as "the author saw our version". | New `SyncRecord.baseHash` (content hash of the base version, from `sync_state.synced_hash`). `baseRevision == L` counts only when the hash matches: the synced hash when L == S, the current content when L != S. A nil hash (older senders) keeps the old rule. | `unpushedLocalEditsAreNeverOverwrittenByACollidingRevision` (sync), `collidingBaseRevisionWithAnotherBaseHashIsAConflict` (storage) |
| D-2 | P1 | Resolving a conflict didn't converge. "Keep mine" on the device with fewer edits (1 vs 3) made the other device report a new conflict; repeating it ping-ponged forever. With D-1's hash rule, a resolution made by a bystander (holding one version live and the other as a conflict) also re-conflicted on the device holding the other version. | `resolveConflict` didn't record that the remote version had been seen, so the next export still claimed the old base. | Resolving raises the synced revision to the remote one and records both fork hashes; the next export's `baseHash` lists both, so holders of either version apply it. | `oneVersusThreeEditsOnThreeDevicesKeepEveryTextAndConvergeAfterResolution` (all 3 resolutions × resolution on each of 3 devices), `deleteVersusEditKeepsTheEditAndResolvesEitherWay`, `folderRenameVersusMoveAndFolderDeleteVersusMoveConverge` |
| D-3 | P1 | If the author's newest bundle disappeared from the folder while its manifest stayed (provider loss, manual cleanup), peers waited at a `gap` forever. | The push trusted the own manifest's `latestSequence` without checking that the bundle exists. | `push` re-exports everything when the own folder lacks the bundle the manifest names (peers find the records unchanged). | `manifestWrittenButBundleLostIsRepairedByTheAuthor` |
| D-4 | P1 | After a backup was restored on a Mac with sync on, new edits could fail to sync until the journal sequence passed the old high-water mark. They were exported under sequence numbers peers had already passed, and earlier bundles of the same device could be overwritten. Restoring another Mac's backup cloned its device id. | `restore` kept the backup's `device_id` while rolling the change journal back. | `restore` gives the installed copy a fresh device id. The whole journal is re-exported under it, and peers find the records unchanged. | `restoredDatabaseGetsAFreshSyncIdentity` |
| D-5 | P2 | `SnippetStore.salvage` (used by `doctor --repair`) recovered snippets only. Empty folders, all variables (including synced/sensitive flags) and counters were lost. Losing counters restarts invoice-style numbers at 1, which produces duplicate numbers. | The salvage API read only the `snippets` table. | New `SnippetStore.salvageExtras(from:)` (folders, variables with flags, counters, read best-effort per table) and `adoptSalvage(snippets:extras:)` (fills the new database; counters only ever rise). **The CLI still needs a two-line change** (see below). | `salvageRecoversSnippetsFoldersVariablesAndCountersFromADamagedV3Database` |

### Not fixed (documented in docs/SYNC.md "Limitations")

| Class | Finding |
|---|---|
| P2 | Two libraries that each had a same-named folder before pairing: the second folder becomes a folder conflict that neither "keep mine" nor "keep theirs" merges (keep theirs is refused as a name clash), and that Mac's snippets arrive unfiled on the other one. No snippet is lost (`sameNamedFoldersCreatedBeforePairingLoseNoSnippets`). Merging needs a product decision (automatic merge by name vs. user choice). |
| P2 | Restoring a backup with sync on doesn't roll the group back. The old device folder becomes a peer, and newer versions return from it and from other Macs. Documented: pause sync to roll back. |
| P3 | A bystander keeps a conflict that was resolved on another Mac (live contents converge; the stale entry stays until dismissed). |
| P3 | A genuine bundle copied under a valid newer name (`9.klsb` containing sequence 5) halts that peer at `sequenceMismatch` until removed. Provider copy names are ignored (`redeliveredCopiedAndConflictedCopyBundlesNeverDuplicate`). |
| P3 | Joining with a valid code from another group isn't detected locally (that Mac writes unreadable files, reported as `authenticationFailed` elsewhere). |
| P3 | "Keep mine" for a conflict whose local side doesn't exist (a remote snippet clashing with a local shortcut) keeps nothing, so the remote record stays only on its author. "Keep both" is the useful choice there. |

### Changes needed outside this module (for their owners)

- **CLI `repair` (`Sources/KeyloomCLI/main.swift`)**: replace `for s in saved { if (try? store.insert(s)) != nil { restored += 1 } }`
  with `let extras = SnippetStore.salvageExtras(from: url)` (read **before** moving the file aside) and
  `restored = try store.adoptSalvage(snippets: saved, extras: extras).snippets`. Optionally print the recovered
  folder, variable and counter counts.
- **Contract (`SyncTypes.swift`)**: `SyncRecord` gained `baseHash: String?`. It is optional and old JSON still decodes.
  `FakeDatabase` in the sync tests doesn't model it (that is unchanged behaviour for the fake).

## Results

| # | Check | Result | Tests |
|---|---|---|---|
| 1 | Offline: every local API (CRUD, folders, variables, counters, search, index, export, backup) without folder or key; sync refuses with `noKeys` and writes nothing | passed | `offlineEverythingLocalWorksWithoutSyncSetup` |
| 2 | Pairing on 3 Macs via recovery code: lowercase, spaces instead of hyphens, no separators, `O`/`L` look-alikes, surrounding whitespace. Wrong character, truncated or foreign-alphabet code refused before anything is stored; no keyring means no files | passed, simulated | `pairingAcceptsCodeVariantsAndRejectsAWrongCodeWithoutSideEffects` |
| 3 | Folder files contain no snippet content, name, shortcut, description, folder name, variable name/value or device name (byte search in UTF-8/UTF-16LE/BE); a modified bundle is rejected, nothing is applied, and sync recovers once the file is restored | passed, simulated | `folderFilesHoldNoPlaintextAndTamperingIsDetected` (plus existing `tamperingAnywhereFailsAuthentication`) |
| 4a | Colliding revisions across 3 Macs (unpushed edits) | failed → fixed (D-1), simulated | `unpushedLocalEditsAreNeverOverwrittenByACollidingRevision` |
| 4b | 1-vs-3 edits; every text survives (live or conflict); keep-local/keep-remote/keep-both on any of the 3 Macs converges | failed → fixed (D-2), simulated | `oneVersusThreeEditsOnThreeDevicesKeepEveryTextAndConvergeAfterResolution` |
| 4c | Delete vs edit: edit preserved; both resolutions converge | passed after D-1/D-2, simulated | `deleteVersusEditKeepsTheEditAndResolvesEitherWay` |
| 4d | Folder rename vs move (no conflict, converges); folder delete vs move (snippet conflict only, bystander resolution converges) | passed after D-2, simulated | `folderRenameVersusMoveAndFolderDeleteVersusMoveConverge` |
| 4e | Concurrent variable edits preserved and converge; a local-only variable is never overwritten by a synced one of the same name | passed, simulated | `concurrentVariableEditsArePreservedAndConverge` |
| 5 | Re-delivered bundles, provider conflict copies, temp/`.icloud` names, old bundle under a new name, bundle copied into another device's folder: no duplicates, bad files reported | passed, simulated | `redeliveredCopiedAndConflictedCopyBundlesNeverDuplicate` |
| 6 | Tombstone meets untouched stale copy (applied) and edited stale copy (kept, conflict); re-created shortcut after delete; folder deletion with snippets keeps them, unfiled, everywhere | passed, simulated | `tombstonesPropagateAndMeetStaleLiveCopiesSafely` |
| 7a | Crash before bundle write, between bundle and manifest, leftover temp file; crash between apply and peer-state save; crash before `markSynced`; transient read failure: no duplicates, no losses, no conflicts | passed, simulated (throwing fakes, not a killed process) | `interruptedRunsRecoverWithoutDuplicatesOrLosses` |
| 7b | Manifest present but newest bundle lost | failed → fixed (D-3), simulated | `manifestWrittenButBundleLostIsRepairedByTheAuthor` |
| 8 | v1 and v2 databases built with the real old migration SQL plus hand-written data (templates, folders incl. empty/whitespace-variant/tombstoned, counters, variables, tombstones, unicode, timestamps, revisions) open as v3 with full fidelity; log seeded once (folders first, tombstones included, variables not); reopen is idempotent; integrity ok | passed | `v1DatabaseMigratesToV3WithFullFidelityAndSeedsTheLogOnce`, `v2DatabaseMigratesToV3WithFullFidelityAndSeedsTheLogOnce` |
| 9a | Backup/restore round trip of every record kind (snippets, template, tombstone, folders incl. empty, synced/sensitive variables, counters, excluded apps, peers, conflicts, journal); original kept; default backup drops only sensitive variables | passed | `backupAndRestoreRoundTripEveryRecordKind` |
| 9b | Restored database's sync identity | failed → fixed (D-4) | `restoredDatabaseGetsAFreshSyncIdentity` |
| 9c | 15 backups taken while another connection writes continuously: each copy passes `integrity_check` and is transaction-consistent | passed | `backupUnderConcurrentWritersIsAlwaysConsistent` |
| 9d | Truncated, page-corrupted and newer-schema backups refused; live file byte-identical; no temp or `.before-restore` leftovers | passed | `restoreRejectsCorruptNewerAndTruncatedBackupsWithoutTouchingLiveData` |
| 10 | Damaged leaf page in a v3 database: `salvage` recovers the readable snippets with folder names. Folders, variables (with flags) and counters were lost before the fix. Rows on the damaged page are still lost (by design), and sync state, excluded apps and tombstones are not recovered | failed → fixed (D-5, CLI wiring pending) | `salvageRecoversSnippetsFoldersVariablesAndCountersFromADamagedV3Database`, existing `corruptDatabaseIsDetectedAndSalvageable` |
| 11 | Counters: 8 connections × 50 reservations with 20 % rollbacks: no repeats, no holes, never journaled, absent from every decrypted bundle, import max-merge and opt-in | passed | `countersAreAtomicAcrossConnectionsRollBackAndNeverJournal`, `countersNeverLeaveTheDevice` |
| 12 | 8 parallel connections: snippets, folders, variables, remote applies, plus an optimistic race on one snippet. `integrity_check` ok, final revision = 1 + successful updates (lost updates surface as `.conflict`), all counts exact | passed | `parallelWritersAndSyncAppliesKeepTheDatabaseConsistent` |

## Not testable here

- Real providers (iCloud eviction and late download, Syncthing/Dropbox temp and conflict naming, network volumes without
  vnode events) and real separate Macs: P6-2, P6-3.
- A process killed by the OS mid-write (SQLite atomic commit and `rename(2)` atomicity are relied on, not re-proven).
  The tests simulate crashes with throwing fakes at each step boundary.
- The Keychain-backed key store (P6-1).
- CLI `doctor --repair` end to end with the new salvage extras (blocked on the CLI change above).

## RC re-verification (2026-12-07)

Agent D, code reading plus `swift test` (330/330) and `Scripts/test-cli.sh` (210/210) in a separate scratch path. Throwaway databases only.

| Item | Status | Evidence |
|---|---|---|
| I-1 (P1) counter reuse via form Copy fallback | fixed: counters commit in `FormCompletion.settle` before the focus wait. `.contextLost` carries only committed text, and a failed commit exposes nothing (`Forms.swift` `submitPendingForm`) | `contextLostFormTextIsCommittedSoTheNextExpansionGetsANewNumber`, `commitFailureExposesNothingAndRollsBack`, `focusNeverReturningStillExposesOnlyCommittedText`, `noWriteLockIsHeldDuringTheFocusWait` (I-2) |
| Non-interactive templates | commit before typing, roll back on the first rejected check (no gap) | `nonInteractiveDropBeforeCommitRollsBackWithoutGap`, `concurrentReservationWhileLockedIsBusyNotDuplicate` |
| Read-only commands migrated the DB (sprint P3) | fixed: `OpenMode.readOnly` (SQLITE_OPEN_READONLY, snapshot migrated in memory, `query_only`). `scratchCopy` is used for dry runs | `readOnlyOpenLeavesAnOldDatabaseUntouched(1,2)`, `readOnlyNeverCreatesAMissingDatabase`, `readOnlyRefusesANewerSchemaWithoutChangingIt`, CLI "read-only on v1: …" ×19 (hash + mtime + dir listing) |
| Migration safety | the write path keeps `before-v3-*` (0600, never deleted) | `migrationOnWriteKeepsTheOriginal(1,2)`, CLI "migration kept the v1 original (0600)" |
| Backup/restore, doctor --repair | live file kept as a `before-restore-*` hard link, atomic rename, refuses with a pending journal. Repair keeps the damaged file | `backupAndRestoreRoundTripEveryRecordKind`, `restoredDatabaseGetsAFreshSyncIdentity` (D-4), CLI "damaged file kept aside", "usable after repair" |
| Sync D-1…D-4 | fixed, tests pass | as in the table above |
| I-6 comma-joined `synced_hash` | fixed in code (`SnippetStore+Sync.swift:88-90` splits both lists). **No dedicated regression test found** | suggest: keepRemote on a remote tombstone, then a remote edit on that tombstone must apply, not conflict |
| User preferences across reconcile | `requiresApproval` returns before any change. With no record and no job, login start stays off. The paused file isn't touched by reconcile | `loginItemTurnedOffByUserIsNotReenabled`, `loginStarterDisabledByPreferenceStaysOff`, `enabledLoginStarterIsPreservedAcrossUpdate` |
| Preference edge (P3) | `setStartAtLogin(false)` unregisters, then deletes the record with `try?` (`AgentService.swift:81-83`). If the delete fails, the leftover record makes the first reconcile after the next app update re-register the login starter, turning the preference back on | delete the record first, or make the removal `try` |

> 2026-12-07: I-6 regression test exists: Tests/KeyloomStorageTests/StorageV3Tests.swift `keepRemoteOfADeletedRecordThenAnEditOnItAppliesWithoutAConflict` (fails if the hash split is reverted).
