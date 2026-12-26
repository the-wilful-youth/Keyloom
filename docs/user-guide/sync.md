# Sync

Status: **implemented** (code and unit tests in `Sources/KeyloomSync`, `Tests/KeyloomSyncTests`). Not runtime validated
with real iCloud Drive, Syncthing or Dropbox folders yet (see the limitations below). **Sync is not part of the supported
1.0 scope:** it ships, is optional and off by default, and stays outside the supported feature set unless it is validated
and reinstated. The descriptions on this page, in [privacy.md](privacy.md) and in the
[threat model](../security/threat-model.md) describe the shipped code and remain accurate.

Keyloom sync is optional, local-first and end-to-end encrypted. Devices exchange encrypted files through a folder the
user chooses. Any file-sync tool can move that folder between Macs: iCloud Drive, Syncthing, Dropbox, a network share or
a USB disk. Keyloom has no server, no account, no network code and no CloudKit, and it needs no paid Apple service
([release-process.md](../development/release-process.md)). Only the app runs sync. The agent never does.

**Using your Apple, Google or Microsoft account.** Set Up Sync and Join offer one-click buttons for iCloud Drive and for each signed-in Google Drive for desktop, OneDrive and Dropbox account found on the Mac (`~/Library/Mobile Documents/com~apple~CloudDocs`, `~/Library/CloudStorage/GoogleDrive-<account>/My Drive`, `~/Library/CloudStorage/OneDrive-<account>`, `~/Library/CloudStorage/Dropbox[-<account>]`). Folders macOS keeps after an account is removed or re-added (named with a trailing date, e.g. `GoogleDrive-<account> (13-03-25 1:24 AM)`) are skipped. Each uses a `Keyloom Sync` folder there, created by Set Up; choose the same one on every Mac. With these folder buttons Keyloom doesn't sign in: the provider's own app moves the encrypted files.

**Signing in with Google or Microsoft.** Builds registered with Google and Microsoft also offer **Continue with Google** and **Continue with Microsoft** in Set Up Sync and Join. Keyloom then talks to Google Drive or OneDrive itself, without their desktop apps, and stores the encrypted files in its own app folder there (Google's hidden app data, OneDrive's *Apps/Keyloom*); it can't see your other files. Sign in to the **same account on every Mac** and enter your **sync password**. Google or Microsoft hold only encrypted files and a key file locked with that password, so they can't read your snippets. While Keyloom is open it checks for changes every 30 seconds; real push needs a server, which Keyloom doesn't run. Turning sync off signs out on that Mac. Apple (CloudKit) isn't offered because it needs the paid Apple Developer Program. Details and what is still untested: [cloud-sync.md](../development/cloud-sync.md).

**Sync encryption is not database encryption.** Keyloom doesn't encrypt its local SQLite database. FileVault and file
permissions protect it ([architecture.md](../development/architecture.md) §9). Sync encryption protects only the copies that leave the Mac through the
sync folder. The live database file is never written to that folder.

## Keys

- **Sync secret:** 256 random bits from CryptoKit `SymmetricKey(size: .bits256)`, which uses the system CSPRNG.
- **Per-purpose keys:** `HKDF<SHA256>(secret, salt: "keyloom-sync", info: "keyloom.sync.v1.<bundle|manifest>.epoch<N>")`,
  32 bytes each. A key never serves two purposes or two epochs.
- **Key epochs:** the keyring holds one secret per epoch (`keyID`, a UInt32 starting at 1). New files use the current
  epoch. Older epochs only decrypt. Every file names the epoch it was sealed with.
- **Storage:** `KeychainKeyStore` keeps the keyring as a generic-password item (service `com.keyloom.sync`, account
  `keyring`) with `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`. It isn't synchronised to iCloud Keychain and is
  never logged. `SyncKeyring.description` prints epoch ids only. Tests use `InMemoryKeyStore` and never touch the
  Keychain.

### Sync password

You choose a sync password (at least 10 characters) when you set up sync on the first device. It locks the group's key
in a `sync-key` file stored with the encrypted files (in the sync folder, or in the account's app folder). Another device
needs only the same folder or account and the password: it opens the file, keeps the key in its Keychain together with
a key derived from the password (never the password itself), and doesn't ask again. Keyloom and the storage provider
never see the password. Exact format: [sync-format.md](../development/sync-format.md#sync-password-and-key-file).

- **The password is only as strong as you make it:** anyone who copies the key file can try passwords offline.
  PBKDF2-SHA256 with 600 000 rounds slows that down. Use a password you don't use elsewhere.
- **Forgot it?** On any device that still syncs, choose **Change Sync Password…**. No old password is needed. Your
  other devices then ask for the new one once.
- **Older epochs** travel in each device's manifest, sealed with the current key, so a device that joins after a key
  change can still read old bundles. Retired keys are accepted only from current-key manifests and only for ids below
  the current one, so a removed device, which lacks the new key, can't plant keys.
- **Groups set up before sync passwords** keep working. Settings offers **Set Sync Password…**; once a device sets one,
  the others ask for it once. A new device can't join such a group until one has been set.

### Device removal and password changes

**Remove…** marks the peer `removed` (its folder is ignored from then on) and replaces the key, then Settings asks for
a new sync password. Changing the password replaces the key again and locks the key file with the new password, so the
removed device can't open it. Every other device asks for the new password once and then catches up.

What this guarantees:
- The removed device can't read anything sealed after the change, or forge new-key files, once you've chosen a new
  password it doesn't know.
- Once a device knows a peer uses the new key, it rejects that peer's later bundles sealed with an older key
  (`retiredKey`), so the removed device can't plant records in that peer's folder. The epoch is kept per peer and never
  goes back.

What it doesn't guarantee:
- The removed device still knows everything it saw before, and can still decrypt old bundles left in the folder.
- Until every remaining device has entered the new password and synced once, its old-key bundles are still accepted
  (they can't be told apart from the removed device's). Enter the new password on your other devices promptly.
- If you skip the new password, the removed device can still open the key file with the old one.

Old keys stay readable indefinitely: re-encrypting history and pruning old epochs isn't implemented. If the old data
matters, delete the removed device's folder and start a fresh sync folder: each device re-exports everything into an
empty folder.

## File format (`.klsb` bundles, `.klsm` manifests)

```
"KLSB" | version u8 = 1 | kind u8 (1 bundle, 2 manifest) | flags u8 (bit 0 = LZFSE) | deviceID length u8
keyID u32 | sequence u64 | previous u64 | createdAt ms since 1970 i64 | deviceID (UTF-8, [A-Za-z0-9_-]{1,64})
AES-GCM: nonce (12, random) | ciphertext | tag (16)
```

- Integers are big-endian. The whole header (everything before the nonce) is the AES-GCM additional authenticated
  data, so changing any header field (sequence, device, epoch, flags) breaks authentication.
- The AES key is 256-bit and comes from the epoch and purpose.
- **Bundle payload:** a JSON array of `SyncRecord`. It's compressed with Apple's Compression framework (LZFSE) only when
  that makes it smaller. Decompression is bounded: output past the limit is rejected, so a compressed payload can't
  expand without limit.
- **Manifest payload:** JSON `{deviceID, name, latestSequence, retiredKeys}`, with its header sequence equal to
  `latestSequence`.
- **Limits (`SyncLimits`):** file ≤ 8 MiB, plaintext ≤ 8 MiB, ≤ 10,000 records per bundle. If a batch is too big, the
  pusher halves it.
- **Strict decoding:** each failure has its own error: `badMagic`, `unsupportedVersion`, `wrongKind`, unknown flags,
  `unknownKey(id)`, `authenticationFailed` (wrong key or any modified byte), `oversize`, `malformed(…)`.

## Folder layout (`FolderTransport(url:)`)

```
<chosen folder>/keyloom-sync/v1/devices/<deviceID>/manifest.klsm
<chosen folder>/keyloom-sync/v1/devices/<deviceID>/bundles/<sequence>.klsb
```

- Each device writes only its own folder. Every write goes to a hidden temp file `.<name>.<uuid>.tmp` in the same
  directory, followed by `rename(2)`, so readers see the old file or the new one, never half a file.
- Readers accept only names matching `^[1-9][0-9]{0,17}\.klsb$`. They skip temp files, provider conflict copies
  (`5 2.klsb`, `5 (conflicted copy).klsb`), `.icloud` placeholders and anything else.
- Device ids are validated before they become path components.
- **Change detection is event-driven, with no polling or timers.** `startWatching(onChange:)` opens vnode
  `DispatchSource` file-system sources (`O_EVTONLY`) on the chosen folder, the sync tree, every device folder and every
  `bundles` folder. Any event re-scans which directories exist, re-arming after a rename or delete and arming new device
  folders, then calls `onChange` on a private serial queue. Events arrive in bursts, so the app should coalesce them:
  one sync running and at most one pending. Writing the manifest only when something changed keeps two devices from
  waking each other in a loop.

## Engine (`SyncEngine.syncOnce()`)

1. **Pull.** For each device folder except this device and removed peers:
   - **Manifest.** Read and authenticate the manifest. A device is adopted only once its manifest authenticates. A
     tampered manifest is reported, and its data isn't used. A manifest whose `latestSequence` is below what was
     applied is reported as `manifestRollback`. Peer state never comes from manifests, so a rollback can't move it.
   - **Bundles.** List bundles above the peer's `lastSequence` and process them in order. A bundle is applied only if:
     - it authenticates;
     - its header device equals the folder name (else `deviceMismatch`);
     - its header sequence equals the file name (else `sequenceMismatch`, which catches renamed old bundles);
     - its sequence is above `lastSequence` (else `replay`);
     - its `previous` ≤ `lastSequence` (else `gap`). On a gap the engine stops for that peer and retries next run,
       because a sync provider may deliver files out of order;
     - its key epoch isn't older than the one the peer is known to use (else `retiredKey`, see rotation above).
   - **Apply.** Apply every record with `applyRemote` (folder records before snippet records, so a snippet filed in a
     folder created or renamed in the same bundle finds it), then `markSynced` the applied and unchanged ones, and only then
     save `lastSequence`. An interrupted run re-applies the bundle next time, and re-applied records come back
     `.unchanged`. Any error stops that peer for this run without advancing state.
2. **Push.** Read this device's own manifest to find the last exported journal sequence. Export `localChanges(after:)`
   in bundles named by the journal sequence of their last record, with `previous` set to the prior export. Write the
   bundle, `markSynced` its records, then write the manifest once at the end.
   - **Crash.** A crash between the two writes re-exports the same range next run. That's idempotent, and the file is
     overwritten.
   - **Missing or unreadable manifest.** If the own manifest is missing, unreadable, or ahead of the local database
     (wiped folder, new folder, another database), the engine exports everything again. Peers skip bundles at or below
     what they already applied. Bundles may overlap (`previous < lastSequence`), which is harmless.
   - **Own newest bundle missing.** If the manifest names a bundle that is no longer in the device's own folder
     (provider loss, manual cleanup), peers would wait at a `gap` forever, so the engine exports everything again.

**Why pull comes before push:** after a push, `markSynced` records "this revision is shared" (S = L). If a device
pushed first, a remote edit made concurrently would be compared against a local copy that already looks synced, and the
order of operations would decide whether it is a conflict. Pulling first compares remote edits against the true last
shared state. Bundles that arrive later (provider delay) are covered by `baseRevision`, described below.

**Bounded work:** ≤ 16 bundles pushed and ≤ 64 pulled per run. `hasMore` asks the caller to run again.

**Results:** `SyncRunResult` counts pushed, applied, unchanged, ignored and conflicting records and lists per-device
issues. `SyncStatus` reports the last attempt, the last success (a run without issues), the last error and the number
of pending conflicts. `syncOnce()` throws only when sync can't start: no key, an invalid device id, or the keychain or
database being unavailable.

### Conflict rules (`baseRevision`)

`SyncDatabase` (implemented by `SnippetStore`, see `KeyloomStorage/SnippetStore+Sync.swift`) owns the rules. The engine
only carries records and counts outcomes.

**Record fields:**
- `revision` (L on the receiving side) is bumped by every local edit.
- `baseRevision` is the sender's synced revision S for that record when it was exported: the last version the author
  knew was shared. It travels inside the encrypted bundle JSON and is `nil` for a record that had never been synced.
- `baseHash` is the content hash of that base version. Revision numbers are per-record counters, so two Macs can each
  make a different "revision 3". `baseRevision == L` therefore counts as "the author saw our version" only when
  `baseHash` matches too: the synced hash when L == S, the current local content when L != S. After a conflict is
  resolved, the next export acknowledges both versions of the fork (`baseHash` is then a comma-separated list), so
  devices holding either version apply the resolution. A nil `baseHash` (older senders) falls back to the revision.

**What `applyRemote` does on the receiving side,** checked in order:

1. **Same content:** returns `unchanged` (revisions are aligned).
2. **No local copy:** returns `applied`.
3. **L == S (unchanged since the last sync):**
   - a lower revision is `olderIgnored`;
   - a newer remote whose author saw our version (`baseRevision == L` and a matching `baseHash`) or a later one
     (`baseRevision > L`) is `applied`;
   - anything else (the same revision with different content, `baseRevision < L`, or a nil base) is a `conflict`.
4. **L != S (changed since the last sync):**
   - `remote.baseRevision == L` with a matching `baseHash` (the author saw our version) is `applied`;
   - a remote revision ≤ S is `olderIgnored`;
   - anything else, including a nil `baseRevision`, is a `conflict`.

Why the hash matters (found in Phase 10, P0): A has two unpushed edits (revision 3). C makes its own revision 3, B
builds revision 4 on C's. When B's record reached A, `baseRevision == L` alone made A apply it and A's edits were lost
on every device (`unpushedLocalEditsAreNeverOverwrittenByACollidingRevision`).

On a conflict the local copy is kept and the remote one is stored for the user. Conflicts are deduplicated, so
re-delivery doesn't create duplicates. The engine calls `markSynced` for `applied` and `unchanged` records, never for
conflicts.

**Example: A edits once (revision 2), and B edits three times (revision 4) from the same base (1).** Both sides record a
conflict, keep their own text, and hold the other's version. A higher revision count never silently wins. Sequential
edits always carry `baseRevision == L`, so they apply cleanly.

**Out-of-order delivery** between peers is tolerated. Example: B's revision 3 (base 2) reaches C, which still has
revision 1, before A's revision 2. Because 2 >= 1, C fast-forwards to revision 3 and later ignores A's older
revision 2.

**No relaying:** remote-applied records aren't re-journaled, so each device's own bundles stay in the folder as the
only source of its edits.

**Resolving:** `resolveConflict` marks the remote version as seen (synced revision raised to it, both hashes
acknowledged), so the author of the other version applies the resolution instead of reporting a new conflict. A
device that resolves while another device resolves the same conflict differently gets a new conflict (nothing is lost).
A bystander that still lists a conflict resolved elsewhere keeps it until the user dismisses it.

**Restore and repair:** a restored backup gets a new device id (its journal was rolled back, and reusing the old id
would reuse sequence numbers peers already passed). Its old device folder is then treated as a peer, so with sync on,
records changed after the backup come back from it and from the other Macs: pause sync if the goal is to roll back.
`doctor --repair` creates a new database (new device id) the same way.

## What is and isn't protected

| Protected | Not protected |
|---|---|
| Record contents, names, folder structure and device names inside bundles and manifests (confidentiality and integrity against anyone without the code) | Metadata visible in the folder: device ids, the number, sizes and timestamps of bundles, sequence numbers, key epoch ids |
| Tampering, truncation, renaming, replaying an old bundle under a new name, or moving a bundle between device folders | Deletion or withholding of files by the provider or anyone with folder access: sync stalls at a reported `gap` and data isn't lost or corrupted, but availability isn't guaranteed |
| Rolling back peer state with an old manifest | Group members impersonating each other: one shared symmetric key, so any Mac holding the code can write files that look like another device's. There are no per-device signatures. |
| Reading new data after a rotation, by a removed Mac, and writing into the folder of a Mac known to use the new key | A removed Mac reading what it already had or old bundles, or writing as a Mac that hasn't entered the new code yet |
| | The local database (not encrypted at rest: FileVault and permissions), and malware running as the user, which can read the Keychain item after unlock and the database |

## Limitations and assumptions

- **File-sync providers:**
  - They may deliver files late, out of order, partially (handled by temp file + rename and the gap check) or as
    conflict copies (ignored).
  - iCloud Drive may evict files to `.icloud` placeholders. Reading an evicted file can fail until macOS downloads it;
    the engine reports the error and retries next run.
  - Syncthing and Dropbox may surface their own temp names, which are ignored.
  - Google Drive for desktop in streaming mode keeps files online-only, like an evicted iCloud file. Making the `Keyloom Sync` folder available offline avoids slow or failed reads. Not yet tested with real Google Drive.
  - The two-writers-one-file problem never arises, because each device writes only its own folder.
- **Clocks:** ordering never depends on clocks. `createdAt` and `modifiedAt` are informational, and the order comes from
  per-device sequences. Conflict detection uses revisions.
- **Conflict detection** depends on `baseRevision`. A record from a client without it (nil) is a conflict whenever the record
  already exists locally with different content.
- **Journal compaction:** re-export into a new folder relies on `localChanges(after: 0)` still returning every live
  record (at least its latest journal entry), tombstones included.
- **Same-named folders before pairing:** two libraries that each created "Work" (different ids) before pairing get a
  folder conflict that neither "keep mine" nor "keep theirs" merges; the other Mac's snippets arrive unfiled there.
  No snippet is lost (`sameNamedFoldersCreatedBeforePairingLoseNoSnippets`). Merging same-named folders is not
  implemented.
- **A bundle copied under a valid newer name** (`9.klsb` holding sequence 5) stops that peer at `sequenceMismatch`
  until the file is removed or overwritten by the author's real bundle 9. Providers name their copies differently
  (`5 2.klsb`), which is ignored.
- **Joining with a valid code from another group** isn't detected locally: that Mac writes files nobody else can read
  (reported as `authenticationFailed` on the others) and reads nothing. Mistyped codes fail the checksum.
- **Pruning:** old key epochs are never pruned, and history isn't re-encrypted.
- **Removing old data:** device folders and bundles are never garbage-collected. Deleting old bundles from the folder
  is safe only once every peer has applied them.
- **Keychain:** `KeychainKeyStore` uses the default (file-based) macOS keychain, without `kSecUseDataProtectionKeychain`, so
  unsigned and ad-hoc-signed builds work. On that keychain `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` may be
  honoured only partly. The item isn't synchronisable, but its access control follows the legacy ACL model: macOS may
  prompt when a differently signed binary reads it, for example after a re-sign. Moving to the data-protection keychain
  needs a keychain-access-groups entitlement, which needs a signed build. The unit tests don't exercise this path; it
  needs a manual check on a signed build ([testing.md](../development/testing.md#outstanding)).
- **Provider specifics, not validated:** Syncthing's `.stversions` and `.syncthing.*.tmp` files, Dropbox's
  "conflicted copy" names, and iCloud's `.icloud` placeholders and delayed downloads are all handled by the strict
  file-name filter plus retry on the next event. None of this has been tried against the real services yet. Some
  providers deliver vnode events late or in batches, and network volumes (SMB/AFP) may deliver none. The app should
  also sync at launch and on "Sync Now".
