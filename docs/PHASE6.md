# Phase 6 — Optional encrypted folder sync

Status: **implemented, not runtime validated.** Engine, crypto, folder transport and storage rules are implemented and unit-tested, including integration tests between real `SnippetStore`s in temporary folders. The **sync UI** (Settings → Sync, `SyncSettingsView` / `SyncCoordinator`) and the **sync CLI** (`keyloom sync …`, `SyncCommands.swift`) are implemented; both share `sync.json` (0600, `KeyloomSync/SyncSettings.swift`). Sync runs in the app only while it is open: at launch, on folder-watcher events, after local writes (one-shot debounce) and on Sync Now. User steps: docs/USER_GUIDE.md "Sync". Deferred tests: docs/VALIDATION_BACKLOG.md P6-*.

Full specification: [SYNC.md](SYNC.md).

## What was built

| Area | What | Owner |
|---|---|---|
| Crypto | AES-GCM-256 bundles and manifests with an authenticated header; HKDF-SHA256 keys per purpose and epoch from a random 256-bit secret; 64-character Crockford base32 recovery code with checksum; key epochs and rotation | F |
| Transport | `FolderTransport`: per-device subfolders in a user-chosen folder, temp file + `rename(2)`, strict file-name filter, vnode `DispatchSource` watchers (no polling) | F |
| Engine | `SyncEngine.syncOnce()`: pull before push, replay / gap / rollback / misplaced-file detection, bounded work per run, re-export into a wiped folder, device removal with key rotation | F |
| Storage v3 | `sync_log` journal (triggers), `sync_peers`, `sync_conflicts`, device name, `applyRemote` with `baseRevision` conflict rules, conflict resolution (keep local / remote / both), sensitive variables never journaled (S-18), conflict copies erased on delete (S-19), stale `sync_applying` marker cleared (S-20) | B |
| Keys at rest | `KeychainKeyStore` (generic password `com.keyloom.sync`, this device only, not synchronised) | F |

## Decisions

1. **Folder sync instead of CloudKit.** No server, no account, no paid Apple program, no network code in Keyloom. Any file-sync tool moves the folder. CloudKit remains only a possible future optional adapter (ARCHITECTURE.md §8).
2. **Sync runs only in the app** (ADR-7). The agent doesn't link `KeyloomSync`.
3. **`baseRevision` conflict rules in storage** (ADR-13). A revision-only comparison could silently drop a concurrent edit; that data-loss defect was found and fixed during this phase.
4. **Pull before push**, so remote edits are compared with the true last shared state.
5. **Each device writes only its own folder**, so two writers never touch one file.
6. **Counters are device-local** and never synced; sensitive variables never leave the Mac.
7. **Pairing is manual** with the recovery code; the code is the only secret.

## Limitations

- Not tried with real iCloud Drive, Syncthing, Dropbox or network shares (P6-2, P6-3). Network volumes may deliver no file events.
- No per-device signatures: any Mac holding the code can write files that look like another device's.
- Rotation doesn't re-encrypt history; old epochs are never pruned; old bundles are never garbage-collected.
- The keychain item uses the legacy file-based keychain (works for ad-hoc builds); macOS may prompt after a re-sign (P6-1).
- Folder metadata (device ids, file counts, sizes, timestamps) is visible to the provider.
- Sync happens only while the app is open (or when `keyloom sync now` runs).
- The recovery code is shown in the app on request and printed by the CLI only with `--show-recovery-code`.

## Tests (automated, by target)

| Target | Relevant tests |
|---|---|
| `KeyloomSyncTests` (28) | crypto round trip and tampering, wrong key/epoch, size limits, recovery code, key derivation, device ids, temp/foreign files ignored, manifest tampering and rollback, replay and misplaced bundles, gaps, three devices converge, bounded work, wiped folder, key rotation and removed device, watcher fires on peer writes, `baseRevision` scenarios, two real stores preserving concurrent edits |
| `KeyloomStorageTests` (49 total) | v2 → v3 migration, journaling, revision rules, conflict resolution, sensitive variables, conflict copies erased, `sync_applying` never survives |

## Deferred validation

P6-1 … P6-10: real Keychain, real sync providers on two Macs, watcher energy, conflict UI, pairing and rotation across Macs, tampering in a real folder, sensitive data, agent network check, wiped folder.
