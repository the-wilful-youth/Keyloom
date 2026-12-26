# Sync format, version 1

What another app must read and write to take part in Keyloom sync, for example a Windows app signed in to the same
Google account. It describes what the macOS code does today; where this page and the code disagree, the code wins and
this page is wrong. Every value in [Test vectors](#test-vectors) is checked by `macos/Tests/KeyloomSyncTests/SyncFormatVectorTests.swift`:
an implementation that reproduces them interoperates at the byte level.

Sources (in `macos/`): `Sources/KeyloomSync/SyncCrypto.swift` (key, recovery code, envelope), `SyncPassword.swift` (sync password
and key file), `SyncEngine.swift` (run order),
`FolderTransport.swift`, `Sources/KeyloomCloud/*Transport.swift` (storage layout),
`Sources/KeyloomStorage/SnippetStore+Sync.swift` (records, hashing, merge rules), `SyncTypes.swift`.

## Overview

- A **sync group** shares one secret key. Each device (a Mac, or any other app) has a random **device id** and writes
  only its own files: one **manifest** and numbered **bundles**. It reads everyone else's.
- A bundle is an encrypted list of **records** (snippets, folders, variables), each the record's whole current state.
  Bundles are never edited after they're written.
- There is no server and no clock-based ordering: per-record revision numbers plus merge rules decide.

## Storage layout

All three storages hold the same files.

| Storage | Manifest | Bundle *n* | Key file |
|---|---|---|---|
| Folder | `<folder>/keyloom-sync/v1/devices/<id>/manifest.klsm` | `…/devices/<id>/bundles/<n>.klsb` | `<folder>/keyloom-sync/v1/sync-key` |
| Google Drive (`appDataFolder`, scope `drive.appdata`) | file named `devices.<id>.manifest.klsm` | `devices.<id>.bundles.<n>.klsb` | `sync-key` |
| OneDrive (`/me/drive/special/approot`, scope `Files.ReadWrite.AppFolder`) | `keyloom-sync/v1/devices/<id>/manifest.klsm` | `…/devices/<id>/bundles/<n>.klsb` | `keyloom-sync/v1/sync-key` |

- **Device id:** 1–64 bytes of `[A-Za-z0-9_-]`, not starting with `-`. Macs use 32 lowercase hex characters (16 random
  bytes). Ignore entries whose id is invalid.
- **Bundle file names:** exactly `<n>.klsb` where `<n>` is 1–18 ASCII digits without a leading zero. Skip anything
  else, such as temp files and provider conflict copies (`5 (conflicted copy).klsb`).
- **Google Drive** names are flat (Drive has no paths in `appDataFolder`). Two files with the same name can exist;
  use the one with the newest `modifiedTime`. Write with a resumable upload (`uploadType=resumable`) to
  `www.googleapis.com/upload/drive/v3/files`, with parent `appDataFolder`.
- **Folder storage:** write to a temporary name, then rename. Never follow symbolic links.
- **Size limit:** 8 MiB per file (manifest or bundle). Refuse to read or write anything larger.

## Key and recovery code

- **Group secret:** 32 random bytes, tagged with a **key id** (`u32`, starting at 1). Replacing the key adds a new
  secret with the next id; old ones are kept to read older bundles ("epochs"). The newest id encrypts; every id
  decrypts.
- **Recovery code:** 40 bytes, written as 64 Crockford base32 characters in 16 groups of 4 joined by `-`:

  | Bytes | Content |
  |---|---|
  | 0 | version, `1` |
  | 1–4 | key id, big-endian |
  | 5–36 | secret |
  | 37–39 | first 3 bytes of SHA-256 over bytes 0–36 |

  Alphabet `0123456789ABCDEFGHJKMNPQRSTVWXYZ`, 5 bits per character, most significant bit first (320 bits, no padding).
  On input: ignore `-` and whitespace, accept lower case, read `O` as `0` and `I` or `L` as `1`, and reject a wrong
  length, checksum or version.
- **Derived keys:** HKDF-SHA256, 32-byte output, with salt = UTF-8 `keyloom-sync` and info = UTF-8
  `keyloom.sync.v1.bundle.epoch<id>` or `keyloom.sync.v1.manifest.epoch<id>` (decimal id, no padding). Bundles and
  manifests use different keys.

The recovery code is an internal encoding: users never see it. It's what the key file seals.

## Sync password and key file

Users choose a **sync password** (at least 10 characters) when they set up sync. A new device needs only the storage
location and the password. The `sync-key` file holds the group's current recovery code, locked with the password; the
storage provider never sees the password or the key.

```json
{"iterations":600000,"kdf":"pbkdf2-sha256","salt":"<base64, 16 bytes>","sealed":"<base64>","version":1}
```

- **Password key:** PBKDF2-HMAC-SHA256 over the password's UTF-8 bytes **after Unicode NFC normalization**, with the
  file's `salt` and `iterations`, 32-byte output. New passwords use a fresh random 16-byte salt and 600 000 rounds.
- **`sealed`:** AES-256-GCM under the password key, nonce (12) ‖ ciphertext ‖ tag (16), additional authenticated data
  = UTF-8 `keyloom.sync-key.v1`. The plaintext is the recovery code as UTF-8 text.
- **Reading:** refuse files over 4 KiB, `version` other than 1, `kdf` other than `pbkdf2-sha256`, `iterations` outside
  100 000–10 000 000 or a salt outside 16–64 bytes, before deriving anything. A file that doesn't open with the typed
  password means "wrong password".
- **On each device** keep the derived password key with the keyring (never the password), so the password is typed
  once.
- **Setting up:** if the key file exists, open it with the password and join (adopt the code's key; a leftover key
  from another group is replaced). If it doesn't exist and the location has no device folders, start a group: new
  secret, key id 1, write the file. If device folders exist without a key file, refuse: that group predates passwords
  and must get one from a device already in it.
- **Before every run:** if the device has no password key, run only when there's no key file (a group from before
  passwords); otherwise ask for the password. If the file's salt differs from the kept key's, or it doesn't open, the
  password was changed elsewhere: stop and ask. Otherwise adopt a newer key id from the file, and rewrite the file if
  this device's key id is newer or the file is missing. Same id with a different secret: refuse ("another sync
  group").
- **Replacing the key** (device removal): write the new code into the file with the same password key.
- **Changing the password:** replace the key (next key id) **and** the password key (new salt), then write the file.
  Every other device is asked for the new password once. Any device in the group can do this without the old
  password, which is also the way back from a forgotten one.

## Envelope (manifests and bundles)

```
offset size  field
0      4     magic "KLSB"
4      1     version = 1
5      1     kind: 1 = bundle, 2 = manifest
6      1     flags: bit 0 = payload is LZFSE-compressed; other bits must be 0
7      1     device id length L
8      4     key id            (u32, big-endian)
12     8     sequence          (i64, big-endian)
20     8     previous          (i64, big-endian; 0 in manifests)
28     8     createdAt         (i64 ms since 1970-01-01 UTC; informational only)
36     L     device id (UTF-8)
36+L   12    AES-GCM nonce (random)
…      …     ciphertext
end-16 16    AES-GCM tag
```

- Encryption is AES-256-GCM with the derived key for (kind, key id). The **additional authenticated data is bytes
  0 … 36+L-1**, everything before the nonce, so the header can't be changed.
- **Compression:** the payload is compressed with **LZFSE** before encryption when that makes it smaller (flag set).
  Macs compress almost every bundle, so a reader *must* support LZFSE. Outside Apple platforms, use the reference
  implementation (github.com/lzfse/lzfse, BSD licence). A writer may always send uncompressed (flag 0). When
  decompressing, cap the output at 8 MiB.
- **Reject** a wrong magic, version, kind or unknown flags, an invalid device id, an unknown key id, a failed tag
  check, or a file over 8 MiB.

## Payloads

The decrypted payload is JSON (UTF-8). Readers must accept keys in any order: Macs write them in no fixed order.

**Manifest:** `{"deviceID": "<id>", "name": "<device name>", "latestSequence": <i64>, "retiredKeys": [{"id": <u32>, "secret": "<base64>"}]}`

- `deviceID` must equal the header's device id and the folder or file name it was found under.
- `latestSequence` must equal the header's `sequence`.
- `retiredKeys` lists the device's older epochs, so a device that joined later can read older bundles. Trust them only
  from a manifest sealed with your *current* key id, and only for ids below it.
- `name` is shown in "Connected Macs" (128 characters at most).

**Bundle:** a JSON array of records. A bundle with header (`sequence` = *s*, `previous` = *p*) covers the sender's
changes after *p* up to *s*, and is stored as file *s*. *s* > *p* ≥ 0. At most 10,000 records per bundle.

**Record:**

| Key | Type | Notes |
|---|---|---|
| `kind` | `"snippet"`, `"folder"` or `"variable"` | |
| `id` | string | snippets and folders: an upper-case UUID; variables: the variable name |
| `revision` | integer ≥ 1 | per-record counter, raised by every change |
| `modifiedAt` | number | **seconds since 2001-01-01 00:00:00 UTC** (Apple reference date), which may have a fraction |
| `deviceID` | string | the device that made this version |
| `deleted` | bool | tombstone; then `payload` is absent |
| `payload` | string | **base64** of the record's JSON (below) |
| `baseRevision` | integer, optional | the revision the author last agreed with peers before this change |
| `baseHash` | string, optional | content hash of that base version; may be several hashes joined by `,` |

Omit optional keys that have no value; don't write `null`.

**Record payloads** (decoded from base64). Dates here are **milliseconds since 1970**. Macs write them with sorted keys.

- **Snippet:** `{"id", "name", "shortcut", "content", "description"?, "folder"?, "folderID"?, "isTemplate", "trigger", "enabled", "createdAt", "modifiedAt", "revision"}`.
  `trigger` is `"immediate"` or `"delimiter"`. `folderID` (a folder record's UUID) decides the folder; `folder` (its
  name) is informational. `content` is template source when `isTemplate` is true: a reader that doesn't run
  templates must still keep it unchanged.
- **Folder:** `{"id", "name", "createdAt", "modifiedAt", "revision"}`.
- **Variable:** `{"name", "value", "sensitive"?}`. Macs never send sensitive variables. Treat `sensitive: true` as
  sensitive if one arrives anyway.

## Content hash

Used to tell whether two versions differ (revision numbers collide across devices). It is SHA-256 of canonical JSON,
as lowercase hex:

- **Tombstone:** the exact bytes `{"deleted":true,"kind":"<kind>"}`.
- **Snippet:** `{"content", "description"?, "enabled", "folderID"?, "isTemplate", "name", "shortcut", "trigger"}`.
- **Folder:** `{"name"}`.
- **Variable:** `{"name", "sensitive", "value"}`, with `sensitive` defaulting to `false`.

**Canonical JSON** means keys sorted by byte order; no whitespace; absent optionals omitted; UUIDs in upper case.
Strings are escaped exactly like Apple's `JSONEncoder`:
- `"` becomes `\"`, `\` becomes `\\`, and **`/` becomes `\/`**.
- `\b \f \n \r \t` use those short forms.
- Other characters below U+0020 become `\u00xx`, with lower-case hex.
- Everything else, including U+007F and all non-ASCII, is written as raw UTF-8.

A hash computed any other way silently turns every received edit into a conflict.

## Sync run

One run pulls, then pushes. It never happens in parallel on one device.

**Pull**, for each device id found except your own and devices you marked removed:
1. Open its manifest. Don't accept a new device until its manifest opens. Merge `retiredKeys` as described above. If
   `latestSequence` is lower than what you already applied, report a rollback and continue.
2. List its bundle numbers greater than the last one applied from it, and apply them in ascending order. The header's
   device id must match, and its sequence must match the file name. Stop at the first failure and retry from there on
   the next run. Reject:
   - `sequence ≤ last applied`: a replay.
   - `previous > last applied`: a gap, so wait for the missing bundle. Overlap (`previous` below the last applied) is
     fine.
   - A key id lower than one already seen from that device: it can only come from a removed device.
3. Within a bundle, apply **folders first**, then everything else. Only after the whole bundle has applied, record
   *s* as that device's last applied sequence.

**Push:**
1. Read your own manifest for the last exported sequence *e*. If it's unreadable, start from 0. Also start from 0 if
   your newest bundle file is gone.
2. Send your changes after *e* as bundle files numbered by your own change-journal sequence. Each record carries its
   current state and `baseRevision`/`baseHash` set to your last agreed version.
3. Rewrite the manifest only if something changed, so other devices' watchers stay quiet.

## Merge rules

For an incoming record *R*, with your copy at revision *L* and *S* = the revision you last agreed with peers:

1. Same content hash as yours: unchanged (raise your revision to *R*'s if lower).
2. You have no copy: apply.
3. Yours is unchanged since sync (*L* = *S*):
   - *R* is older (*R*.revision < *L*): ignore.
   - *R* is newer and its author saw your version (`baseRevision` > *L*, or = *L* with a matching or absent `baseHash`): apply.
   - Anything else: conflict.
4. Yours changed since sync (*L* ≠ *S*):
   - *R* was built on your current version (`baseRevision` = *L*, *R*.revision > *L*, hash matches): apply.
   - *R*.revision ≤ *S*: ignore.
   - Anything else: conflict.
5. A version that would break local rules (duplicate shortcut, duplicate folder name) becomes a conflict, never an
   overwrite.

On a **conflict**, keep yours, store *R*, and let the user choose. Conflicts are deduplicated by (revision, hash). The
user's choices are:
- **Keep local:** re-send yours with a revision above *R*'s.
- **Keep remote:** write *R*'s content as a new local edit, with a revision above both.
- **Keep both** (snippets only): keep local, plus a disabled copy with a new id and shortcut `conflict-xxxxxxxx`.

## What never syncs

Typed text, the clipboard, counters, sensitive variables, permissions, settings and logs.

## Test vectors

Secret = bytes `00 01 02 … 1f`, key id 1, device id `0123456789abcdef0123456789abcdef`, createdAt 2026-01-01T00:00:00Z.

| Value | Expected |
|---|---|
| Recovery code | `0400-0001-000G-40R4-0M30-E209-185G-R38E-1W81-24GK-2GAH-C5RR-34D1-P70X-3RFX-2C76` |
| Password key: `correct horse battery`, salt bytes `00 01 … 0f`, 100 000 rounds | `c8d122ecdb9477cd48a6b1750c5985c0b8b05158d040d20517ccdb49865de436` |
| Key file with that password key and nonce `2a`×12 | in the test file (`keyFile`); opens to the recovery code above |
| Bundle key, epoch 1 | `cbba90ff2ef3d1b7d7d7ad5ba05580233e48b5f3336bc3b60d49c4e30fee9db8` |
| Manifest key, epoch 1 | `faea813acff452182053dd053c87033d61f4e6e90dd346c932c47d4a726df42e` |
| Tombstone hash (folder) | `e8078f5a6be4c077aa2236c78564ce5882de35fb7db8ac64231dfdd7cd0ec163` |
| Snippet content hash | in the test file (`contentHashAndJSONEscaping`) |
| `{"a": s}` with s = `x/y`, LF, TAB, `"`, `✓`, U+0001, U+001F, U+007F, `é`, BS, FF, CR | `{"a":"x\/y\n\t\"✓\u0001\u001f` + raw U+007F + `é\b\f\r"}` |

The test file also holds two complete envelopes as base64, to decrypt and compare field by field:
- A **bundle**: LZFSE-compressed, sequence 7, previous 3, one snippet record with `baseRevision` 1.
- A **manifest**: uncompressed, `latestSequence` 8, name "Example Mac".

To check a writer, encrypt with your own nonce, then decrypt with this format's reader; GCM nonces are random, so
ciphertexts never match byte for byte.

## Not covered

How a new app expands text and runs templates. Templates (`{field}`, dates, counters, forms) have their own syntax
and behaviour (docs/user-guide); an app that doesn't implement them must still carry `content` through unchanged.
