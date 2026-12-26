# Keyloom threat model

Status: written 2026-12-05 during the security phase, when IPC v2 forms, sync, migration and update manifests were still designs; all of them have been built since. The B/P/G markers below record the state at review time. Current status of every finding (`S-nn`): [security-review.md](security-review.md). Statements marked *verify* are expectations that still need testing on hardware. This document is the detailed model; [architecture.md](../development/architecture.md) §9 is the summary.

## 1. System and trust boundaries

```
 ┌──────────────────────────── one macOS user account (uid U), Aqua session ─────────────────────────────┐
 │                                                                                                         │
 │  KeyloomAgent.app (com.keyloom.agent)          Keyloom.app (com.keyloom.app)       keyloom CLI          │
 │  holds TCC: Input Monitoring, PostEvent        SwiftUI, forms, sync,                (com.keyloom.cli)   │
 │  listen-only session tap, RAM buffer ≤ 66 ch   update check (network)              DB writer            │
 │  reads DB, writes counters only                DB writer                                                │
 │        ▲  NSXPC (Mach service, launchd-owned)  │                                       │                 │
 │        └──── peer must satisfy app's DR ───────┘                                       │                 │
 │        ▲  Darwin notifications (unauthenticated, no payload): snippets.changed, agent.status,           │
 │        │                                                     agent.reloaded, agent.form                 │
 │        ▼                                                                                                │
 │  ~/Library/Application Support/Keyloom/  (0700): keyloom.sqlite3 (0600), agent.lock, agent-paused,     │
 │        agent-starts, agent-crash-loop, input-monitoring-requested                                       │
 │                                                                                                         │
 │  launchd gui/U: com.keyloom.agent (on demand, MachServices), com.keyloom.agent.login (runs CLI once)    │
 │  other same-user processes ◄── B3 (no isolation from Keyloom's files) ──►                               │
 └─────────────────────────────────────────────────────────────────────────────────────────────────────────┘
        B4: other macOS users / non-admin processes as other uids
        B5: sync folder provider (Dropbox, iCloud Drive, NAS…) sees only encrypted bundles
        B6: update host (GitHub Releases) serves a signed manifest + artifact
        B7: root, kernel, and whoever holds Accessibility / Input Monitoring for other apps
```

| ID | Boundary | What crosses it | Authentication today |
|---|---|---|---|
| B1 | App → agent (XPC) | `status`, `setPaused`, `requestPostEventAccess`; v2: form requests, field values, expanded text on `contextLost` | Agent: peer must satisfy the **enclosing Keyloom.app's designated requirement** (DR). App: agent must satisfy the embedded agent's DR. Max 4 connections |
| B2 | Any process → agent/app (Darwin notify) | "snippets changed", agent status (pid + flags), reload generation, "form waiting" | **None.** Any local process (any uid) can post and set state |
| B3 | Same-user processes ↔ Keyloom files | DB, support-dir marker files, exports, backups | **None.** POSIX permissions don't separate processes running as the same uid. macOS doesn't TCC-protect `~/Library/Application Support` for non-sandboxed apps |
| B4 | Other users ↔ Keyloom files | Same files | 0700 directory + 0600 files, but only when Keyloom created the directory (S-08) |
| B5 | Device ↔ sync folder | Encrypted bundles, manifests | AES-GCM with a key derived from a shared 256-bit secret |
| B6 | App ↔ update host | Manifest, detached Ed25519 signature, artifact | Ed25519 over the exact manifest bytes; manifest pins SHA-256 + size (implemented in `KeyloomUpdate`, not wired up) |
| B7 | OS / privileged | Everything | Out of scope (§6) |
| B8 | launchd → agent/CLI | `EnvironmentVariables` markers (`KEYLOOM_LAUNCHD_JOB`, `KEYLOOM_LOGIN_START`), `KEYLOOM_DB` | **None.** The environment is a hint, not an identity. Anyone who launches the binary can set it |

## 2. Assets

| Asset | Where it lives | Sensitivity | Who can read it today |
|---|---|---|---|
| Keystrokes | Agent tap callback | Highest: passwords typed outside Secure Input, private messages | Agent only, in RAM. Never logged, persisted or sent over IPC |
| Typed buffer | `KeystrokeEngine` ring buffer (≤ 66 characters) | High | Agent RAM only. Reset on focus change, click, caret key, chord, Secure Input |
| Snippet bodies and shortcuts | SQLite DB, agent RAM, exports, backups, CLI stdout, sync bundles | Medium to high: users store addresses, account numbers, canned replies, sometimes secrets | Any same-user process (clear text on disk; only FileVault protects it at rest) |
| Variables, including `sensitive = 1` | DB `variables`, agent RAM (`templateVariables`), sync (if `synced = 1`) | Potentially high | Same as snippets. "Sensitive" is a UI/sync flag, **not encryption** |
| Counters | DB `counters` | Low (integrity matters: invoice numbers) | Same-user; the agent writes them |
| Clipboard | System pasteboard; read by the agent only during an evaluation that reaches `{clipboard}`; by the app for live preview | High (passwords copied from managers) | Every process that can read the pasteboard |
| Expanded text | Posted as synthetic key events; returned over XPC for `contextLost` | Same as its inputs | The focused app, and any process with Input Monitoring or an event tap |
| Sync secret | Keychain (`SyncKeyStore`); in the sync location only inside the password-locked `sync-key` file | Highest: decrypts all synced data and forges bundles | Keychain ACL; anyone with the key file and the sync password |
| Sync password | Never stored; each device keeps the PBKDF2-derived key next to its keyring | Opens the key file | Whoever the user tells; offline guessing against a copied key file |
| Backups, exports, `.before-restore-*`, `.corrupt-*` | User-chosen paths, support dir | Same as the DB, plus deleted content in corrupt copies | Same-user; other users if the path or its permissions allow |
| Update channel | Release signing key (maintainer, offline), public key in the app bundle | Integrity of every future install | Maintainer |
| Code-signing identity | Ad-hoc: none. Apple Development: maintainer keychain. Project self-signed: maintainer or CI secret | TCC grants and XPC trust are bound to it | Holder of the private key |
| TCC grants | System TCC database, bound to the agent's DR | Highest: they are what makes the agent a keyboard monitor | The OS; inherited by any code that runs **inside** the agent process |

## 3. Attackers

| ID | Attacker | In scope? |
|---|---|---|
| A1 | Malicious app or script running **as the same user**, without TCC grants | Partly: we must not **give** it privileges it lacks (keystrokes, TCC-held abilities), but we can't protect same-user files from it |
| A2 | Process running as **another macOS user** (non-admin) | Yes: must not read or alter Keyloom data |
| A3 | Author of a malicious **archive, CSV/YAML import, backup file, or shared template** the user opens | Yes |
| A4 | **Sync folder provider** or anyone with write access to the sync folder | Yes: confidentiality and integrity of records |
| A5 | **Network attacker** or compromised update host / CDN | Yes |
| A6 | Holder of a **stolen/old device** that was once paired | Partly: forward secrecy after removal needs key rotation |
| A7 | Root, kernel, admin installing profiles, MDM | No (§6) |
| A8 | Another app holding Input Monitoring / Accessibility | No (§6) |

## 4. Threats, mitigations and residual risk

Status: **B** = built (in source today), **P** = planned at review time (built since; see the security review for status), **G** = gap (finding in the security review).

### 4.1 Keystroke confidentiality

| Threat | Mitigation | Status | Residual |
|---|---|---|---|
| Keyloom persists or exfiltrates keystrokes | Buffer ≤ 66 characters in RAM. No logging of content. No network code in the agent (ADR-7). No IPC method exposes the buffer | B | Verify with `nettop`/`fs_usage` in Phase 10 |
| **Same-user code runs inside the agent and inherits its Input Monitoring grant** (`DYLD_INSERT_LIBRARIES` through `open --env` / `launchctl setenv`, because the agent is signed without hardened runtime) | Hardened runtime on every bundle, including ad-hoc builds. No `allow-dyld-environment-variables` / `disable-library-validation` entitlements | **G (S-01, high)** | After the fix: only code that can re-sign or replace the bundle (then TCC re-prompts for ad-hoc; for certificate builds it needs the signing key) |
| Same-user process asks the agent for its buffer over XPC | No such method. Peer must satisfy the DR | B | — |
| Keystrokes logged by another tap | Not preventable by Keyloom | Out of scope (A8) | — |
| Password fields | `IsSecureEventInputEnabled()` checked per keystroke → reset and skip. macOS also withholds events from taps under Secure Input | B | Apps that implement their own password fields without Secure Input are visible to every tap, including ours. We never persist them, but matching runs |

### 4.2 IPC (XPC and Darwin notifications)

| Threat | Mitigation | Status | Residual |
|---|---|---|---|
| Unauthorized caller pauses the agent or triggers the PostEvent prompt | `setConnectionCodeSigningRequirement` = enclosing app's DR (CDHash for ad-hoc, identifier + certificate otherwise). App pins the agent's DR | B | The agent trusts **whatever bundle encloses it** (S-12). Same-user code can pause anyway by creating `agent-paused` (takes effect on the next start) |
| Connection-slot exhaustion (4 slots) by unauthenticated peers | Slot counter in `shouldAcceptNewConnection` | **G (S-05, verify)**: it's not established whether the requirement is enforced before the delegate runs | Status/pause/form unavailable until peers disconnect |
| Replay/flood of XPC calls by an authorized peer | Calls are O(1). v2: one active request, random UUID, 120 s expiry, duplicate/late responses rejected, 256 KB payload cap | B / P | Design notes D-IPC-1…10 |
| `snippets.changed` flood | Coalesced (one running + one pending). `lstat` stamp skips unchanged files | B | One `lstat` per batch |
| `agent.status` spoofing (pid + flags) | Documented as informational | B, with gaps | Misleading UI. Spoofed "running" makes the app open an XPC connection, which **launches the stopped agent on demand**, and can trigger one `kickstart -k` per app session. pid ≤ 0 passes the `kill(pid, 0)` liveness test (S-06) |
| `agent.form` spoofing/flood | The notification carries nothing. The app must fetch via authenticated `pendingForm` and coalesce | P | D-IPC-6 |
| Agent launches "Keyloom.app" for a form by bundle ID and gets an impostor with the same ID | Launch the **enclosing** app by URL | P (D-IPC-7) | — |

### 4.3 Insertion integrity (wrong window, stale context, IME)

| Threat | Mitigation | Status | Residual |
|---|---|---|---|
| Expansion typed into a different window than the one the shortcut was typed in (focus moved by a trackpad gesture, a programmatically activated window, a notification taking key focus) | Templates: `typingGeneration` unchanged and the front window owner unchanged (`InsertionContext`, added during this review). Plain snippets: none beyond the next-runloop dispatch | B for templates, **G for plain snippets (S-04, medium)**. The front window owner isn't always the key-event target | Even with a check, events posted at the HID tap go to whatever has focus at delivery. Long texts take a while to post. Accepted, documented |
| Erasing the wrong text (backspaces after the caret moved without a key/click: dictation, another process typing) | Buffer reset on caret keys and clicks | B, partial | Residual. Per-app strategies in Phase 8 |
| IME composition: Latin keys that never reach the document trigger expansions and backspaces into the composition | Input-source guard (`TISCopyCurrentKeyboardInputSource`, refreshed on input-source change) | B (added during this review; S-17 *verify*) | Input methods that report themselves as plain keyboard layouts aren't covered |
| Synthetic events from another process trigger expansions (a same-user process with PostEvent types `/addr` into a field it controls) | None. The self-marker only filters our own events | G (S-13, low) | Turns PostEvent-only malware into a reader of snippet/variable/clipboard output. That malware can usually read the DB directly anyway. It matters once "sensitive" variables or clipboard templates exist |
| Expansion inside Keyloom's own windows (form or snippet editor) changes `typingGeneration` and can expand recursively | Keyloom.app (`com.keyloom.app`) is always excluded from matching, on top of the user's exclusions (`AppExclusions.keyloomApp`) | B (D-IPC-9) | — |

### 4.4 Templates (malicious or careless content)

| Threat | Mitigation | Status | Residual |
|---|---|---|---|
| Code execution, file or network access through templates | Fixed function registry. No eval, shell, file, network or environment access. Unknown names rejected at save | B | — |
| Resource exhaustion: recursion, fan-out | Expression depth 16, snippet depth 8, 10,000 evaluated expressions, cycle detection, 250 ms deadline checked every 32 steps, output 20,000 | B | — |
| **Limits counted in grapheme clusters**: one "character" can be thousands of combining scalars, so a 20,000-"character" body, variable, clipboard or output can be megabytes and millions of key events | — | **G (S-02, medium)** | Agent footprint budget, app hang while thousands of events are posted |
| Unbounded clipboard read (any size is copied into the agent before limits apply) | Read only on demand | G (S-03) | — |
| A shared archive contains a template that silently types `{clipboard}` (e.g. `/addr` → `{clipboard}`) | Imports run the compile/validate step | G (S-14, low): no UX distinction | Social engineering: clipboard contents (perhaps a password) typed into a chat |
| Counter integrity: duplicates or overflow | `BEGIN IMMEDIATE`, reservation committed only after a successful evaluation, gaps allowed | B | Overflow at `Int64.max` fails the expansion (S-21, info). Counters are device-local, so two devices issue duplicate invoice numbers by design (document it) |

### 4.5 Clipboard

| Threat | Mitigation | Status | Residual |
|---|---|---|---|
| Keyloom monitors or stores the clipboard | Read once, only during an evaluation that reaches `{clipboard}`. Never stored or logged. Preview reads it only on an explicit toggle | B | — |
| Reading concealed items (password-manager copies marked `org.nspasteboard.ConcealedType`) | None | G (info, S-03) | The user's template asked for it. Offer "skip concealed items" |
| Clobbering the user's clipboard | Agent never writes it. v2 copy fallback only on an explicit click (contract) | B / P | Paste strategy in Phase 8: restore only if `changeCount` is unchanged |
| macOS pasteboard-access prompts for background readers | — | *verify* (P4-6) | Expansion fails or uses the fallback |

### 4.6 Storage, files and backups

| Threat | Mitigation | Status | Residual |
|---|---|---|---|
| Other users read the DB | DB `chmod 0600`; directory created 0700 | B, partial | Pre-existing directory not re-checked (S-08). File exists under umask mode until `chmod` (S-08) |
| Symlink swap of the DB file | `SQLITE_OPEN_NOFOLLOW` after `realpath` of the directory | B | **Directory** symlinks are followed by design. A user who symlinks the folder into a cloud or shared location exposes it (S-08) |
| Same-user replacement or corruption of the DB → agent types attacker text | None possible (B3) | Accepted | Documented in PHASE1 |
| Corrupt DB | `quick_check`, keep last good index, `doctor --repair` moves it aside and salvages | B | `.corrupt-*` copies keep deleted content indefinitely |
| **Restoring an untrusted DB file** (`restore(from:)`): crafted schema, triggers, views, huge pages | — | P, design D-ST-1 | Restore must be a logical copy, not an adoption of the file |
| Exports/backups readable by others | Exports requested 0600 | B, partial | Written then chmodded by Foundation? *verify* (S-07). Backups land wherever the user puts them, including cloud folders |
| Support-dir marker files (`agent-paused`, `agent-starts`, `input-monitoring-requested`, `agent.lock`) | `agent.lock` uses `O_NOFOLLOW`, 0600 | B, partial | Others go through Foundation path APIs. `agent-starts` is read unbounded and follows symlinks (S-09). Same-user only |
| Deleted content lingering | Tombstones erase content. `secure_delete = ON` | B | Rollback-journal files are unlinked, not scrubbed (S-22, info). `sync_conflicts` keeps JSON copies after a delete (S-19) |
| `KEYLOOM_DB` redirects the release agent/CLI to another DB | — | G (S-10, low) | Same-user power only |

### 4.7 Sync (FolderTransport + AES-GCM)

| Threat | Mitigation (contract) | Residual / design notes |
|---|---|---|
| Provider reads records | AES-GCM-256, key from HKDF over a random 256-bit secret | Metadata leaks: file names, sizes, timing, device count (D-SY-8) |
| Provider modifies or forges bundles | GCM tag. Header bound as AAD (D-SY-2) | Any **paired** device can forge records "from" another device: the key is shared, with no per-device signatures (D-SY-6) |
| Replay of an old bundle | Per-device sequence, `sync_peers.last_sequence` | Must be checked inside the same transaction that applies the bundle (D-SY-4) |
| **Withholding/rollback** (provider deletes newest bundles or serves an old manifest) | — | Undetectable without a hash chain or a monotonic manifest per device (D-SY-5) |
| Malicious payload from a paired device or a forged bundle (oversized, invalid templates, `{clipboard}` traps) | Same validation as imports | D-SY-7 |
| Sensitive variables leave the device | `variables.synced` defaults to 0 | v3 triggers log `synced = 1` rows **regardless of `sensitive`** (S-18) |
| Lost/stolen device keeps decrypting new data | Key epochs + rotation | Old data stays readable by that device. Say so in the UI (D-SY-3) |
| Weak or leaked sync password | PBKDF2-SHA256, 600 000 rounds, random salt; at least 10 characters; the key file's round count is bounded on read | A copied key file can be attacked offline; a short or reused password falls. Changing the password replaces the key for new data only |
| Sync folder is shared with other users (Dropbox shared folder) | — | Treat every file as hostile: no symlinks, regular files only, size and count caps (D-SY-9) |

### 4.8 Update channel 

| Threat | Mitigation | Residual |
|---|---|---|
| Tampered manifest | Ed25519 over the exact bytes, decoded only after verification. https URL required | — |
| Tampered artifact | SHA-256 + size pinned in the signed manifest; an in-app install also requires the running app's designated requirement (same certificate) for app and agent | TOCTOU between verification and install (D-UP-3); in-app installs skip Gatekeeper's first-launch prompt (no quarantine), relying on the signer pin |
| Downgrade to an older signed release | `UpdatePolicy.evaluate` refuses versions ≤ the running one | Freeze attack: an old valid manifest served forever hides updates (D-UP-1). Prerelease offered to stable users (D-UP-4) |
| Release key compromise | Key kept offline (Packaging/update-public-key.txt instructions) | Rotation means a manual reinstall. No key-rotation chain |
| Public key swapped | Key must be read from the signed app bundle, never from a user-writable path | Ad-hoc builds: anyone who can modify the bundle can swap it (and anything else) |
| Placeholder key | `.noPublicKey` → "open releases page" only | — |
| Sign-in sync: stolen refresh token | Keychain item (`com.keyloom.cloud`, this-device accessibility), access tokens in memory only, scopes limited to the app folder (`drive.appdata`, `Files.ReadWrite.AppFolder`); the key file in that folder is locked with the sync password, so a token lets an attacker delete or replay files and try passwords offline, not read the snippets | Token valid until revoked in the account; sign-out deletes it locally only |
| Sign-in sync: provider or account takeover | The app folder is readable only by Keyloom's OAuth client. End-to-end against the provider: the key file is locked with the sync password, which never leaves the devices (since 2026-12-26; briefly the key was stored unlocked) | Offline password guessing against the key file; deleting or rolling back files |
| Sign-in sync: OAuth redirect interception | PKCE (S256), random `state`, loopback listener bound to 127.0.0.1 only, one redirect accepted | Another local process could race the port; PKCE makes a stolen code useless |
| Sign-in sync: provider or server-supplied links | HTTPS only; Graph `nextLink`/`deltaLink` followed only on `graph.microsoft.com`; Drive upload `Location` only on `googleapis.com` (it carries the token); OneDrive upload URLs get no token | OneDrive upload-session host not pinned beyond HTTPS |

### 4.9 Logging

| Threat | Mitigation | Status | Residual |
|---|---|---|---|
| Content in logs | Agent logs counts and events. Template errors are logged `.private` | B | The same template error is also written **unredacted to stderr** (`say`). It contains shortcut and variable names, not values (S-15). When launched by launchd stderr goes to `/dev/null` (no `StandardErrorPath`). When launched with `open --stderr FILE` it goes to that file |
| SQLite error text logged `.public` | Reload/initial-load failures | B | Messages are SQLite/quick_check text, not row content. Keep it that way |

### 4.10 Launch, signing and packaging

| Threat | Mitigation | Status | Residual |
|---|---|---|---|
| Binary swapped to inherit TCC grants | TCC binds grants to the DR (CDHash for ad-hoc) | B | Ad-hoc: a modified binary has a new CDHash, so no inherited grant. With a project self-signed or Apple Development certificate, **whoever holds the private key** can sign an agent that inherits grants on every Mac that trusts it. Keep it out of CI unless needed |
| In-process injection | Hardened runtime | **G (S-01)** | — |
| Environment markers spoofed (`KEYLOOM_LAUNCHD_JOB`, `KEYLOOM_LOGIN_START` via `launchctl setenv`) | They gate only convenience behaviour | B | `launchctl setenv KEYLOOM_LOGIN_START 1` makes every CLI invocation just kick the agent and exit (S-11, info) |
| Crash-loop guard abused to keep the agent stopped | Guard runs only for launchd starts after lock + permission gate | B | Same-user can write `agent-crash-loop`/`agent-paused`. Accepted |

## 5. Security invariants (must stay true; check in every review)

1. The agent links no networking code and never opens a socket. Sync and update run in the app; sign-in sync (KeyloomCloud) is linked only by the app, never by the agent or the CLI.
2. Keystrokes and the typed buffer never leave agent RAM: no log, file or IPC.
3. Every IPC method is authenticated by code signature. Darwin notifications carry no data that is trusted.
4. Templates have no I/O beyond the clock, the clipboard (on demand), variables, other snippets and counters.
5. All imported, restored, migrated or synced content goes through `SnippetRules.validate` + `TemplateCompiler.compile` before it is stored, inside one transaction.
6. Every file Keyloom creates with user content is 0600 from creation (not chmodded afterwards), in a directory Keyloom verified as owner-only.
7. Every limit is enforced in a unit that bounds memory and work: bytes or UTF-16 units, not only grapheme clusters.
8. Nothing is typed unless the insertion context (front process, no intervening input) still matches the match context.
9. The agent and all bundles run with hardened runtime, with no DYLD or library-validation exceptions.

## 6. What Keyloom cannot protect against

- **A compromised user account.** Any process running as you can read and rewrite the database, the exports and the support files, and can make the agent type whatever it wants on the next reload. 0600 is access control against other users, not against your own processes. The DB isn't encrypted at rest; only FileVault protects it when the Mac is off.
- **Root, kernel or admin-level attackers**, configuration profiles, MDM-granted TCC (PPPC) rights, or anyone who can disable SIP.
- **Other apps holding Input Monitoring, Accessibility or an event tap.** They see what you type and what Keyloom types, regardless of Keyloom.
- **A modified Keyloom binary on an unsigned or ad-hoc install.** Users who build from source or accept an ad-hoc build trust whoever produced it. For ad-hoc builds TCC binds grants to the exact CDHash, so a swapped binary doesn't inherit them, but a user who re-grants a malicious build gives it everything.
- **Whoever holds a signing key** (project self-signed or Developer ID in future) or the update signing key. They can produce builds that macOS and Keyloom trust.
- **Apps that don't use Secure Input for password entry.** Every event tap, including Keyloom's, sees those keystrokes. Keyloom only promises not to keep them.
- **The focused app itself.** Text Keyloom types belongs to that app once delivered.
- **Clipboard readers.** Anything Keyloom (or the user) puts on the pasteboard is visible to every process that reads it.
- **A paired sync device that turns malicious**, and metadata visible to the sync folder provider. Data already synced to a removed device stays readable there.
- **Physical access to an unlocked session.**

## 7. Runtime checks derived from this model

Outstanding unless listed as verified in [testing.md](../development/testing.md#validation-status):

- `codesign -dv --verbose=4` shows `flags=0x10000(runtime)` on the agent, app and CLI. Launching the agent with `open --env DYLD_INSERT_LIBRARIES=…` doesn't load the library (S-01).
- An unsigned XPC client opening 4+ connections doesn't block the app (S-05).
- Template with 20,000 combining-mark graphemes and a 100 MB clipboard: bounded memory and event count (S-02, S-03).
- Trackpad Space switch during a slow template: nothing is typed in the new Space (S-04).
- IME (Pinyin, Kotoeri, 2-Set Korean): no expansion mid-composition (S-17).
- Export to a directory with `umask 022`: file is never observed at 0644 (S-07).
- `nettop -p <agent pid>` stays empty with sync and update checks on.
