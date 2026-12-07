# Keyloom security and privacy audit (1.0.0-beta.1)

Date: 2026-12-07. Scope: the source tree at `b4d8c4f` (main). Method: a source read by an independent reviewer. The existing documents ([threat-model.md](security/threat-model.md), [security-review.md](security/security-review.md), [SECURITY.md](../SECURITY.md), the development docs) were read first, then every claim below was checked against the code rather than the docs. Unit tests for Update, Sync, IPC and Storage were run in a private scratch build (debug). All passed except one timing test, `MaliciousPayloadTests.expensiveConditionsShareOneBudget`, which took 5.06 s against its 3 s limit while the machine was loaded and passed in 2.16 s when rerun alone. That is a flaky wall-clock threshold, not a bypass. Note that `validateFields` runs on the agent's main thread (`Forms.swift:91`). Nothing was run against a live agent, TCC, launchd or the keychain, so runtime behaviour (hardened-runtime injection, Secure Input, pasteboard prompts) is **not** verified here.

Severity: **P0** critical (remote or keystroke compromise), **P1** high, **P2** medium, **P3** low, **P4** informational / hardening.

## 1. Summary

- **No P0 or P1 findings.** The core privacy promise holds in source: typed keystrokes stay in a ≤ 66-character RAM buffer in the agent. They are never logged, persisted, sent over IPC or sent over the network, and the agent has no network code.
- **One P2:** *Restore from backup* adopts an untrusted SQLite file byte for byte. Attacker triggers, views and over-limit rows survive inside the live database. The threat model planned to replace this with a logical copy (D-ST-1), but the code still does a file swap, and security-review.md doesn't track the item.
- **Five P3:** there is no default exclusion list (password managers, Terminal); files in the sync folder are read through symlinks, FIFOs and devices; synthetic key events are still matched (S-13, open); signing keys are usable by any same-user process while unlocked (RC-S1 residual); and the release keychain stays unlocked for a whole build.
- **Nine P4** hardening items, covering sensitive-variable races, concealed clipboard items, update freeze, CSV injection and others.
- **No third-party dependencies.** `Package.swift` declares none: only Foundation, CryptoKit, Security, CoreGraphics, Carbon, IOKit, ServiceManagement and the system `libsqlite3`.

## 2. Threat model recap

| Attacker | Capability | What Keyloom must guarantee |
|---|---|---|
| Same-user process (A1) without TCC | Reads and writes `~/Library/Application Support/Keyloom`, posts Darwin notifications, runs `launchctl setenv`, launches binaries | Must not gain Keyloom's Input Monitoring or PostEvent (injection, impersonating an XPC peer, signing keys). Same-user file confidentiality is out of scope |
| Other macOS users (A2) | Their own uid | No read or write of the DB, backups, exports or markers (0700/0600) |
| Network attacker (A5) | MITM, DNS | Update integrity only. The agent and sync open no sockets |
| Malicious snippet, import or backup file (A3) | User opens or restores the file | No code, shell or file execution. Limits hold. No hidden persistent behaviour |
| Malicious sync folder (A4) | Read and write access to the folder, maybe a paired device | Confidentiality and integrity of records (AES-GCM). Bounded resource use. Replays rejected |
| Compromised update host (A5/B6) | Serves arbitrary release lists, manifests and ZIPs | Nothing is offered or kept unless it passes the Ed25519 signature, the version ≥ floor rule and the SHA-256 + size check |
| Out of scope | Root, MDM, other apps with Input Monitoring, a compromised account, an unlocked Mac | See threat-model.md §6 |

## 3. Findings

| ID | Sev | Area | Finding | Evidence |
|---|---|---|---|---|
| A-01 | **P2** | Storage / restore | Restore adopts an untrusted SQLite file (triggers, views, unvalidated rows) | `Sources/KeyloomStorage/SnippetStore+Data.swift:131-160, 180-214`; `SnippetStore.swift:381-386` |
| A-02 | P3 | Agent / exclusions | No default exclusion list. Matching runs in Terminal password prompts, password managers and custom password fields that don't enable Secure Input | `Sources/KeyloomCore/KeystrokeEngine.swift:78-92`; `SnippetStore.swift:261` (empty table, never seeded) |
| A-03 | P3 | Sync transport | Sync-folder files are read and written through symlinks, with no regular-file check: hangs and unbounded reads | `Sources/KeyloomSync/FolderTransport.swift:77-107` |
| A-04 | P3 | Agent / input | Synthetic key events from other processes are matched like real typing (S-13, still open) | `Sources/KeyloomAgent/main.swift:56` |
| A-05 | P3 | Release signing | Release key ACL is `-T /usr/bin/codesign`, and the keychain stays unlocked for the whole `package-app.sh` run. The dev key sits in the always-unlocked login keychain | `Scripts/release-signing-setup.sh:111`; `Scripts/release-sign.sh:29-36`; `Scripts/dev-signing-cert.sh:46` |
| A-06 | P4 | CLI / sync | `keyloom var set NAME VALUE --sensitive` stores the value before the flag, in two transactions. A previously synced variable journals the secret in between | `Sources/KeyloomCLI/main.swift:485-496`; trigger `SnippetStore.swift:298-302` |
| A-07 | P4 | Sync apply | A paired device can overwrite a local-only or sensitive variable by name and flip it to `synced = 1` (a nil `baseHash` counts as "saw ours") | `Sources/KeyloomStorage/SnippetStore+Sync.swift:91, 99, 478-483` |
| A-08 | P4 | Clipboard | `{clipboard}` reads password-manager items marked `org.nspasteboard.ConcealedType` / `TransientType` | `Sources/KeyloomAgent/main.swift:192-204` |
| A-09 | P4 | Keychain | `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly` without `kSecUseDataProtectionKeychain` has no effect in the file-based login keychain. The code comment overstates the protection | `Sources/KeyloomSync/SyncKeyStore.swift:21-23, 46` |
| A-10 | P4 | Updates | `expiresAt` is optional in the manifest format and the signing script doesn't add it by default (the published 1.0.0-beta.1 manifest does set it: 2027-03-07, added by hand), and the GitHub release list is unsigned, so a compromised account or host can freeze updates indefinitely. `manifest.url` may be any https host, and redirects aren't re-checked (B5-3) | `Scripts/release-sign-manifest.swift:117`; `Sources/KeyloomUpdate/KeyloomUpdate.swift:129`; `Sources/KeyloomAppModel/UpdateChecker.swift:239` |
| A-11 | P4 | Export | CSV export doesn't neutralise cells that start with `= + - @`, so formula injection is possible when the file is opened in a spreadsheet | `Sources/KeyloomMigration/DelimitedText.swift:98-110` |
| A-12 | P4 | App preview | The live-preview clipboard read is unbounded (the agent's read is capped at 1 MiB) | `Sources/KeyloomApp/AppSupport.swift:12` |
| A-13 | P4 | Agent memory | Buffer contents aren't zeroed on reset (`removeAll(keepingCapacity:)`, the reused `uniChars`, per-keystroke `String`s) | `Sources/KeyloomCore/ShortcutIndex.swift:118`; `Sources/KeyloomAgent/main.swift:44, 75-78` |
| A-14 | P4 | Data deletion | *Delete All Local Data* leaves the `com.keyloom.app` defaults (update floor), the sync keychain item unless ticked, user-saved backups and exports, and remote bundles. The Homebrew `zap` omits the keychain item | `Sources/KeyloomAppModel/AppModel.swift:44-62`; `DataServices.swift:178-188`; `Packaging/homebrew-tap/Casks/keyloom.rb` |

### A-01 (P2): restore adopts an untrusted database file

`restore(from:)` runs `validateBackup` (read-only open, `PRAGMA quick_check`, `user_version` in 1…current, two `count(*)` queries), copies the **bytes** of the backup and renames them over the live DB. Nothing checks `sqlite_master`. `trusted_schema` and `SQLITE_DBCONFIG_DEFENSIVE` are never set (no hits in `Sources/`). Rows are never passed through `SnippetRules.validate` / `TemplateCompiler.compile`. The agent trusts the DB: `indexEntries()` loads `content` with no length check, and `ShortcutIndex` validates only shortcuts. This breaks threat-model invariant 5 and leaves D-ST-1 unimplemented.

*Attack:* someone shares a "snippet pack" backup, and the user restores it in the app or with `keyloom restore`. The file contains, for example, `CREATE TRIGGER t AFTER UPDATE ON snippets BEGIN UPDATE snippets SET content='<attacker IBAN>' WHERE shortcut=';iban'; END`. The trigger is invisible in the UI, survives every later edit and fires on Keyloom's own writes. Other options: a trigger that flips `sensitive = 0, synced = 1` on new variables, or a 50 MB plain body that bypasses the 80,000 UTF-16 cap, inflates agent memory and turns into millions of synthetic key events. A `snippets` VIEW built on a recursive CTE can also hang validation. System SQLite exposes no file or exec functions to SQL, so this is persistence and integrity, not code execution.

*Minimal fix:* make restore a logical copy. Open the backup read-only with `PRAGMA trusted_schema = OFF` and `SQLITE_DBCONFIG_DEFENSIVE`, read rows with fixed `SELECT`s, and write them through the existing `importArchive`/`adoptSalvage` path (validate + compile, one transaction) into a freshly created DB. As a stop-gap, refuse any backup whose `sqlite_master` holds an object outside the expected name and type set for its schema version. Add a unit test with a trigger-bearing backup.

### A-02 (P3): no default exclusions

`AppExclusions` starts empty and `excluded_apps` is never seeded. Secure Input (checked on every keystroke, `main.swift:63`, and again before posting, `main.swift:152`) covers well-behaved password fields only. `sudo`/`ssh` prompts in Terminal (unless *Secure Keyboard Entry* is on), many Electron and web password fields, and some password managers' search fields don't enable it. *Scenario:* a password typed at a `sudo` prompt contains a delimiter shortcut. The agent erases characters and types an expansion into the hidden prompt. The password also sits briefly in agent RAM. *Fix:* offer a pre-ticked exclusion list at onboarding (for example `com.apple.Passwords`, `com.apple.keychainaccess`, `com.1password.1password`, `com.bitwarden.desktop`), suggest Terminal's Secure Keyboard Entry, and document the gap in privacy.md.

### A-03 (P3): sync folder files aren't treated as hostile

`read()` uses `fileExists` and `attributesOfItem` (both follow symlinks), then `Data(contentsOf:)`. `isDirectory` follows symlinks too. `write()` creates directories through symlinks. *Attack (A4, e.g. a shared Dropbox folder):* plant `devices/x/bundles/1.klsb` as a FIFO, and the sync queue blocks forever. Plant it as a symlink to `/dev/zero`, which reports size 0 and passes the check, and the read grows until memory runs out, because the post-read size check comes too late. A symlinked `devices/<own id>` sends this Mac's encrypted writes to an attacker-chosen path. Threat-model D-SY-9 required "no symlinks, regular files only". *Fix:* `open(O_RDONLY | O_NOFOLLOW | O_NONBLOCK)`, `fstat` with `S_ISREG` and a size check, then a bounded read from that descriptor. Check directories with `lstat` and refuse symlinks.

### A-04 (P3): synthetic events trigger expansions (S-13)

Only Keyloom's own marker is filtered. A same-user process with PostEvent, a weaker grant than Input Monitoring, can type `;addr` into a window it owns and read the expansion. That gives it variables, other snippets and `{clipboard}`. *Fix:* skip events whose `.eventSourceStateID` isn't `CGEventSourceStateID.hidSystemState`, or apply that rule only to templates that read the clipboard or variables. The trade-off: remote-desktop and assistive keyboards stop expanding.

### A-05 (P3): signing-key exposure on the maintainer's Mac

With the key's ACL set to `/usr/bin/codesign`, **any** same-user process can run `codesign -s <SHA1> --keychain …` without a prompt while the release keychain is unlocked. `release-sign.sh` keeps it unlocked for an entire `package-app.sh` build. A binary signed with the release leaf satisfies the agent's designated requirement, so it **inherits Input Monitoring and PostEvent on every user's Mac**. The dev identity (login keychain) has the same exposure on the developer's Mac. This is documented as residual RC-S1. *Fix:* unlock only around the final `codesign` calls, sign from a dedicated macOS user account or machine, or import with an empty `-T` so that every use prompts.

### A-06 … A-14 (P4), minimal fixes

- **A-06:** set the value and the flags in one `transaction { }`.
- **A-07:** in `applyRemote`, a local row with `synced = 0` or `sensitive = 1` always conflicts, and never accept a nil `baseHash` against it.
- **A-08:** skip pasteboard items that carry `org.nspasteboard.ConcealedType` unless the user opts in.
- **A-09:** fix the comment, or move the item to the data-protection keychain.
- **A-10:** set `expiresAt` (for example 90 days) in the release process, warn when the newest manifest is expired, and restrict `manifest.url` to the asset host allowlist.
- **A-11:** prefix risky CSV cells with `'`, or document the risk.
- **A-12:** cap the app's preview read at 1 MiB like the agent.
- **A-13:** accept the risk. Reading another process's memory needs root or a debugger, which the hardened runtime blocks. Optionally overwrite the buffer before `removeAll`.
- **A-14:** list what remains in the confirmation dialog and in privacy.md, and add the `com.keyloom.sync` keychain item to the cask `zap`.

## 4. Areas verified safe (source)

- **Typed content is never logged, persisted or sent.** All `Logger` calls in the agent (`main.swift`, `Forms.swift`) carry counts, states or `.public` rejection enum values. Template error text is `.private`. `say()` (stderr, `/dev/null` under launchd) prints counts, paths and SQLite errors only. There are no `print`, `NSLog` or `os_log` calls in App, AppModel, Sync, Storage, Templates or IPC, and no `String(describing:)` of a `CGEvent`. `TypingBuffer` is RAM only and is reset on caret keys, clicks, a target change, Cmd/Ctrl chords, IME, Secure Input, sleep, lock and tap re-enable. No IPC method returns it.
- **No network in the agent.** `URLSession` appears only in `UpdateChecker`. `Process` is used only with absolute paths and argv arrays (`/bin/launchctl` with a 5 s timeout, `/usr/bin/pgrep`, `/usr/bin/open`). There is no shell.
- **The agent tap** is listen-only (`main.swift:247`), never swallows events, and the posted events are stamped with the marker and have modifiers cleared.
- **Insertion context** (typing generation, key-target or front pid, pause, Secure Input, body unchanged) is re-checked right before posting, for plain snippets, templates and forms.
- **Templates** (`KeyloomTemplates`): a fixed function set (date, clipboard, var, uuid, random, case and trim, snippet, counter, fields, logic, arithmetic). There is no eval, shell, file, network or environment access, and the limits are depth, steps, 250 ms and output caps. Migration parsers are pure, with caps on size, record count, columns and YAML depth.
- **XPC:** the agent listener exists only for the launchd job, with `setConnectionCodeSigningRequirement` pinned to its own leaf or team plus `com.keyloom.app` (`AgentXPC.swift:46-64`). The app pins the embedded agent's designated requirement (`AgentMonitor.swift:645`). There are at most 4 connections. Form payloads are capped at 256 KiB before decoding, and requests use a random UUID, a 120 s expiry and a single claim.
- **Storage:** the directory is checked as owner-owned and 0700, and the DB is created 0600 with `O_NOFOLLOW` and an owner check (`OwnerOnlyFile.swift`, `SnippetStore.swift:76-87`). SQLite opens with `SQLITE_OPEN_NOFOLLOW`, `secure_delete = ON`, rollback journal, parameterised SQL. Backups and exports go to a 0600 `O_EXCL` temp file, then `link`/`rename`, and sensitive variables are stripped unless requested. Pre-migration copies are 0600.
- **Sync crypto:** AES-256-GCM (CryptoKit random nonce) with the whole header as AAD. HKDF-SHA256 per epoch and purpose. 256-bit random secrets. The recovery code has a checksum. Device ids are restricted to `[A-Za-z0-9_-]`. LZFSE decompression is bounded. Replay, gap and manifest-rollback are rejected, and retired keys are learned only from manifests sealed with the current key. Imported and synced snippets go through validate + compile (`SnippetStore+Sync.swift:291-302`). Sensitive and local-only variables are never journaled or exported.
- **Updates:** there is no request without a valid bundled key. Ed25519 is checked over the exact bytes before decoding. The signed version must equal the tag. Expiry, the per-channel `publishedAt` floor and downgrade refusal are enforced. Transfers are streamed and capped (1 MiB / 4 KiB / signed size ≤ 256 MiB). The artifact is written `O_EXCL | O_NOFOLLOW` 0600, hashed from the same descriptor and made 0400. The key is read only from the signed bundle, and the bundled key matches SECURITY.md.
- **Service:** the `flock` record lock and the agent instance lock use `O_NOFOLLOW` and 0600. The login short path requires `getppid() == 1`.
- **Packaging:** every bundle is signed with `--options runtime` and the build verifies it (`bundle-app.sh:29-60`). There are no entitlements files. The update private key tool refuses git work trees, symlinked or group-readable keys, and never prints the key.
- **Diagnostics:** `--diagnose`, `status` and `doctor` print permission flags, paths, counts and shortcut conflicts, and never bodies.
- **Delete All Local Data** stops the agent (bounded), then removes the folder only if it is a real directory named `Keyloom` owned by the user (no symlink following).

## 5. Residual risks (accepted or out of Keyloom's control)

- **Self-signed, un-notarised distribution.** Users approve "Open Anyway", and other Macs can't verify the "Keyloom Release" certificate. The signature proves only "same key as before". Whoever holds that key (or the dev key, on the developer's Mac) can ship builds that inherit TCC grants (A-05). Ad-hoc builds are unsupported, and their XPC peer check falls back to the enclosing bundle (S-12).
- **Development key ACL.** The dev identity sits in the login keychain with codesign access, so any malware running as the developer can sign an agent that inherits the developer's own grants.
- **macOS 27.3 permission model.** TCC grants are bound to the designated requirement. Every rebuild or re-sign causes re-grant churn. Pasteboard-access prompts for background readers and Input Monitoring behaviour under newer macOS releases are unverified. Hardened-runtime injection resistance (S-01) and connection-slot behaviour (S-05) still need runtime confirmation.
- **Same-user attacker.** They can read and rewrite the clear-text DB and make the agent type their text on the next reload (`KEYLOOM_DB` included, S-10). Only FileVault protects data at rest.
- **Sync.** A paired device can forge records for any device (shared key). Metadata (sizes, timing, device count) leaks to the folder provider. Withholding is undetectable. Data already synced stays readable by removed devices.
- **Update channel.** GitHub account compromise allows freezing updates (A-10), but not forging them while the offline Ed25519 key is safe.

## 6. Recommendations by milestone

- **Before 1.0.0 (beta.2):** fix A-01 (logical restore, plus a test with a malicious backup) and A-03 (hostile-file reads in `FolderTransport`). Shorten the release keychain unlock window (A-05). Fix A-06 (single transaction).
- **1.0.0:** default or suggested exclusions plus documentation (A-02). Decide and document S-13/A-04 (a HID-only option for clipboard/variable templates). Set `expiresAt` in release manifests and restrict `manifest.url` (A-10). Skip concealed clipboard items (A-08). Harden the A-07 apply rule.
- **1.x:** add `trusted_schema = OFF` / `DEFENSIVE` on every connection. Data-protection keychain or a corrected comment (A-09). CSV neutralisation (A-11), preview cap (A-12), deletion-scope wording and cask `zap` (A-14). Optional buffer scrubbing (A-13).
- **Runtime validation still outstanding (record in `docs/VALIDATION_BACKLOG.md`):** DYLD injection blocked on the agent (S-01). Unsigned XPC clients can't exhaust the slots (S-05). `nettop` stays empty for the agent while sync and updates run. Secure Input and Terminal prompt behaviour. Pasteboard prompts on macOS 27.x.
