# Security review

Source-level security findings and their current status. Assets, trust boundaries and residual risks: [threat-model.md](threat-model.md). Reporting a vulnerability: [SECURITY.md](../../../SECURITY.md).

Scope and method: a source review of the whole tree (2026-12-05), a permission-free security pass with fuzzing (2026-12-06), a release-candidate re-check and a beta re-audit (2026-12-07). No external audit; no CVEs or advisories are cited. "Fixed" means fixed in code with unit tests; runtime confirmation is listed in [testing.md](../development/testing.md#validation-status).

## Status summary (1.0.0-beta.1; later changes are noted per finding, e.g. B5-1)

- **No open P0–P2 (critical, high or medium) findings.**
- Open: low/informational items listed under *Open and accepted* below.
- Checked and found sound: all SQL is parameterised; plain snippets never reach the template engine; template side effects (clipboard, counter, random) are lazy; counter reservation is transactional; no content is logged except template error text marked private; the app's XPC client pins the embedded agent's requirement; the update verifier checks the Ed25519 signature before decoding anything; Darwin "changed" notification floods are coalesced.
- Fuzzing: 100,000 random and mutated templates through compile and evaluate, and about 30,000 import cases, without a crash or hang after nesting and condition limits were added.

## Source review findings (S-)

| ID | Severity | Finding | Status |
|---|---|---|---|
| S-01 | High | Bundles were signed without the hardened runtime, so `DYLD_INSERT_LIBRARIES` could inject code into the agent that holds Input Monitoring and PostEvent (a same-user keylogger). | **Fixed:** every bundle is signed with `--options runtime` for every identity; `bundle-app.sh` refuses a bundle without it; no DYLD or library-validation exceptions. Injection test on hardware outstanding. |
| S-02 | Medium | Size limits counted grapheme clusters only, so combining-mark strings were unbounded in bytes and key events. | **Fixed:** second caps in UTF-16 units for content, variables, template output, clipboard and form values. |
| S-03 | Low | The clipboard was copied in full before any limit applied. | **Fixed:** clipboard text over 1 MiB is treated as empty (fallback or failure). |
| S-04 | Medium | Plain snippets were typed without re-checking the insertion context; the template check compared a front window that wasn't always the key target. | **Fixed:** plain snippets use the template check (key-target pid, typing generation, front app, pause, Secure Input) right before posting. Measured p95 after the change: 8.76 ms. |
| S-05 | Low | Possible exhaustion of the agent's 4 XPC connection slots by unauthenticated peers. | Per the SDK header, peers failing the code-signing requirement are rejected before the delegate. Runtime check outstanding. |
| S-06 | Low | The app trusted the spoofable status notification's pid (pid 0 or reused pids passed). | **Fixed:** pid ≤ 0 rejected; the pid is trusted only after a SecCode check against the embedded agent's requirement. |
| S-07 | Low | Exports were created with umask permissions before the 0600 mode was applied. | **Fixed:** `OwnerOnlyFile.write` (0600 temp file with `O_EXCL`/`O_NOFOLLOW`, then rename). |
| S-08 | Low | Existing support folders and new databases could be world-readable for a moment. | **Fixed:** owner-only folder and database creation. |
| S-09 | Low | Agent marker files followed symlinks and had no size bound. | **Fixed:** bounded, no-follow `AgentStateFile`. |
| S-10 | Low | `KEYLOOM_DB` is honoured in release builds. | **Accepted:** same-user processes can edit the database anyway. |
| S-11 | Info | The login-start environment marker could be set by anyone. | **Fixed:** the short path also requires `getppid() == 1`. |
| S-12 | Low (Medium with forms) | The agent trusted whichever bundle enclosed it as its XPC peer. | **Fixed for certificate-signed builds:** the peer requirement pins the agent's own certificate leaf (or team) plus `com.keyloom.app`; `package-dist.sh` accepts only the release certificate. Residual for ad-hoc builds (unsupported). |
| S-13 | Low | Synthetic key events from other processes are matched like real typing. | Open (documented in the threat model). |
| S-14 | Low | Imports didn't disclose templates that read the clipboard, counters or other snippets. | **Fixed:** CLI and app previews list them. |
| S-15 | Info | Template error text (names, never values) went to stderr when the agent ran with `open --stderr`. | **Fixed:** the agent no longer prints template error text to stderr. |
| S-16 | Low | `keyloom reload --wait nan` could crash the CLI. | **Fixed:** finite 0 < v ≤ 600 only. |
| S-17 | Info | The input-method guard's notification can be posted by any process (effect: a recheck). | Accepted; IME behaviour runtime check outstanding. |
| S-18 | Medium | Variables marked sensitive could still sync. | **Fixed:** sensitive variables are never journaled or synced, and are excluded from exports and backups unless chosen. |
| S-19 | Low | Conflict rows kept copies of deleted content. | **Fixed:** triggers erase conflict JSON on delete. |
| S-20 | Low | A stale `sync_applying` marker could silently stop sync journaling. | **Fixed:** set and cleared in one transaction; cleared at open. |
| S-21 | Info | Counter overflow at `Int64.max`; negative counter values. | Open (no safety impact). |
| S-22 | Info | `secure_delete` doesn't scrub the rollback journal; recovery copies keep content. | Open; documented in [privacy.md](../user-guide/privacy.md). |
| S-23 | Info | CLI argument parsing quirks (`--`, repeated options, import size checked by path). | Open (self-inflicted only). |

## Release-candidate and beta findings

| ID | Severity | Finding | Status |
|---|---|---|---|
| RC-S1 | P2 | A signing key in an unlocked keychain lets any same-user process sign as the agent and inherit its grants. | **Release side resolved by design:** separate locked keychain, non-extractable key, codesign-only ACL ([release-process.md](../development/release-process.md#why-the-release-key-needs-protecting)). The development identity stays in the login keychain by choice (developer Mac only). |
| RC-S2 | P2 | A spawn whose outcome couldn't be verified was recorded as verified, so a killed agent was never repaired. | **Fixed:** such spawns are never recorded; in-between launchd states aren't accepted as a start. |
| RC-S3 | P3 | `keyloom agent enable` left a verification-started agent running. | **Fixed:** restores the prior state. |
| RC-S4 | P3 | `launchctl` calls had no timeout; output could race with its reader. | **Fixed:** 5 s timeout per call, output collected under a lock. |
| RC-S5 | P3 | Update size caps were checked after buffering. | **Fixed:** streamed downloads with hard caps (manifest 1 MiB, signature 4 KiB, artifact stops past the signed size). |
| RC-S6 | P3 | `.gitignore` didn't cover certificate and key files. | **Fixed.** |
| B5-1 | P3 | Delete All Local Data could erase while the agent was still stopping. | **Fixed in code (beta.3):** Delete All and restore wait, bounded, until they can hold the agent's single-instance lock (proof that no agent process is alive) and refuse otherwise; covered by unit tests with a real child process (`MaintenanceCrossProcessTests`). Live launchd check pending (V-09). |
| B5-2 | P3 | Reconcile and login-start verification ran outside the app's serial `launchctl` queue. | **Fixed in code (2026-12-18):** a launch-time reconcile no longer stops an agent the user started while it ran, and user starts, restarts and start-at-login changes wait for an in-flight reconcile (`RegistrationOrderingTests`). Not checked with a real app update. |
| B5-3 | P3 / info | Redirect targets of update downloads aren't re-checked against the GitHub host allowlist. Impact is limited: manifests are signature-checked and the artifact is hash-checked. | Accepted. |

## Stable-audit findings (2026-12-18)

Source review of the changes since the 2026-12-07 re-audit (storage, maintenance lock, isolation, agent, CLI, editor). No P0 findings.

| ID | Severity | Finding | Status |
|---|---|---|---|
| SA-1 | P1 | Under test isolation, CLI sync commands used the real Keychain keyring (overwrite on `setup`/`join`, delete on `disable --forget-key`). | **Fixed in code:** in-memory keyring when isolated (`IsolationPolicy`, unit-tested). Test sessions only. |
| SA-2 | P2 | Under test isolation, `keyloom agent enable/disable/uninstall/start/restart` changed the production agent job and login items. | **Fixed in code:** only `status` and `stop` allowed when isolated, and the login starter skips the production job when isolated. |
| SA-3 | P2 | A replacing backup could be renamed over the real database (from an isolated app) or over a held lock file, breaking the lock's "never unlinked while held" rule. | **Fixed in code:** backups into the source database's folder or the real data folder are refused (`backupTargetProblem`, unit-tested). |
| SA-5 | P2 | Sync folder reads followed symlinks and accepted non-regular files (threat model D-SY-9): a planted `manifest.klsm -> /dev/zero` or FIFO could exhaust memory or hang the sync queue (and with it Restore and Delete All); symlinked folders let writes land outside the sync folder. | **Fixed in code:** `O_NOFOLLOW`/`O_NONBLOCK` open, regular files only, size checked on the open file and bounded read, symlinked subfolders refused (`FolderTransportHostileFileTests`, 7 tests). Residual: a symlink created between the folder check and the write isn't caught. |
| SA-4 | P3 | An isolated restore briefly leaves the test database hard-linked, which `TestIsolation` refuses (sub-millisecond window, exit 78 for a process starting then). | Open, documented (TE-03). |

Update-path findings UP-1 … UP-10 (replay and freeze protection, prerelease channel, key-file handling, download naming) are fixed; details and residuals are in [updates.md](../development/updates.md#security-review-of-the-update-path).
