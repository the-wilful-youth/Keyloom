# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions will follow [Semantic Versioning](https://semver.org/).

No version has been released yet. Runtime validation is noted where it was done; everything else is unit-tested only. The release gates are in docs/RELEASE_CHECKLIST.md.

## [1.0.0-beta.1] — unreleased

First public beta. It contains everything listed under the 1.0.0 release-candidate history below, plus the changes in this section. Release notes, validation evidence and known limitations: docs/RELEASE_NOTES_1.0.0-beta.1.md.

### Changed
- Check for Updates discovers releases through the GitHub Releases API (user-initiated only, at most 5 pages of 30): beta builds see later betas and the final release, stable builds only stable releases; drafts are ignored; nothing equal or older is offered; the signed manifest's version must equal the release tag; asset URLs must be https on GitHub's hosts (docs/UPDATES.md "Channels and release discovery").
- Update downloads are streamed with hard caps (release list pages, manifest 1 MiB, signature 4 KiB, artifact stops past the signed size) (RC-S5).
- Release signing: a dedicated, locked keychain for the "Keyloom Release" identity (`Scripts/release-signing-setup.sh`, `Scripts/release-sign.sh`) and a key ceremony guide (docs/RELEASE_SIGNING.md, docs/KEY_CEREMONY.md). The keys themselves are pending the maintainer ceremony.

### Fixed
- `launchctl` output could race with its reader: output is now collected by a readability handler into a locked buffer, with a 5 s timeout per call (RC-S4).
- `launchctl` calls from the app ran on the main thread (up to 5 s UI stall): they now run on one serial background queue, in the order issued.
- Delete All Local Data could erase the folder while the agent was still being stopped asynchronously: it now sends the stop synchronously before erasing.
- Start at login could break silently after an update: the login starter is now spawn-verified like the agent and recorded only after a verified start; `keyloom agent enable` verifies it (D1).
- Opening an updated app stopped a running agent: the app now treats a published, live agent as running when deciding whether to keep it (D2).
- A spawn whose outcome couldn't be verified was recorded as verified; such spawns are now never recorded, so the next launch retries (RC-S2).
- A failure to delete the login-start record is no longer swallowed; signing material is git-ignored.

### Validated (one Mac: macOS 27.3 (26C5056a), Apple M1, local development certificate; release-signed validation pending)
- Background lifecycle: fresh install, launchd start, XPC authentication, pause/resume, stop/restart, crash recovery, duplicate prevention, app quit, 7/7 upgrades, interrupted and corrupted upgrades (docs/LIFECYCLE_VALIDATION.md).
- Input Monitoring/PostEvent grant held across three upgrades with the same certificate.
- Clipboard and cursor templates, forms with default values, conditionals, calculation, rapid forms, counter uniqueness, reload during typing, app exclusion (docs/RUNTIME_VALIDATION_RC.md).
- Launchd agent idle: 0.000 % CPU, 0 wakeups, 4.9 MB over 60 s (docs/BENCHMARKS.md §14).
- Unit and CLI suites: 368/368 and 210/210 on the working tree (2026-12-07). The fixes above under *Fixed* that postdate the lifecycle run (launchctl race, off-main calls, Delete All Local Data) are unit-tested only.

### Known limitations
- Not notarised; the self-signed release certificate isn't trusted automatically on other Macs, so installation needs explicit approval (Open Anyway). Ad-hoc-signed builds are unsupported.
- Background upgrade reconciliation depends on undocumented macOS behaviour, tested on macOS 27.3 only. Only the tested configuration is validated; other macOS versions and Intel are untested.
- Release-signed validation is pending (no release certificate yet); the development-signed runs don't substitute for it.
- The 30-minute idle stability test is outstanding. A one-time 368-byte leak inside libxpc is under observation (docs/LIFECYCLE_VALIDATION.md).
- Not run yet: form cancellation (Escape), typed form values, UI walkthrough, apps other than TextEdit, real logout/login, the Login Items switch-off, the quarantined-download install and the uninstall flow.

## 1.0.0 release-candidate history (never released; included in 1.0.0-beta.1)

### Phase 0–1: matcher, agent, storage
- Listen-only event tap agent with a hash-map matcher (one lookup per distinct shortcut length); immediate and delimiter triggers. Phase 0 validated in TextEdit (tag `phase0-validated`).
- SQLite storage through the system library, migrations, owner-only files, hot reload by Darwin notification, corruption detection and `doctor --repair`.
- `keyloom` CLI: add, edit, list, show, search, enable/disable, delete, JSON import/export, status, reload.
- Fixed: a reload landing mid-shortcut dropped the typed prefix (found on hardware, fix unit-tested, not re-run with permissions).

### Phase 2: lifecycle
- `Keyloom.app` bundle with the agent embedded as an `SMAppService` LaunchAgent; single instance; clean SIGTERM shutdown; crash-only restart with a crash-loop guard; exit 77 without Input Monitoring; degraded mode without PostEvent.

### Phase 3: app
- SwiftUI app with menu bar, snippet library and editor, folders, search, settings, onboarding; authenticated XPC between app and agent.

### Phase 4: dynamic templates
- Template language: dates and times with offsets and zones, variables, counters, clipboard, cursor, nested snippets, transformations, random, UUID; save-time validation; template editor with highlighting and side-effect-free preview.
- Persistent folders (schema v2), two launchd jobs (agent on demand, optional login start), persisted pause.

### Phase 5: forms and workflows
- Form fields (text, multiline, number, select, radio, checkbox, multi-select, date, time) with labels, defaults, `required`, `if=`, `requiredif=`; conditionals; Decimal calculations; bounded `each`; six example workflows.
- App-hosted form window over IPC v2: one pending request, focus check before inserting, explicit Copy when the context can't be verified.
- Counters are committed before typing: never duplicated, gaps possible.
- CLI: folders, variables, counters, `template check`, exclusions, backup/restore.

### Phase 6: sync
- Optional end-to-end encrypted sync through a user-chosen folder (iCloud Drive, Syncthing, Dropbox, …): AES-GCM, HKDF key epochs, recovery code pairing, key rotation on device removal, replay/gap/rollback detection, `baseRevision` conflict rules. No server, no account.
- Settings → Sync (set up, join, recovery code, conflicts, devices, key replacement, turn off) and `keyloom sync` commands; sync runs while the app is open.
- Fixed before release: a revision-only conflict check that could silently drop a concurrent edit.

### Phase 7: import, export, backup
- Importers: CSV/TSV, Espanso match files (documented subset), macOS Text Replacements (verified with a real XML export). Text Blaze is not supported: the importer refuses it.
- Archive v2 with opt-in variables and counters; selective export; backup and restore that keeps the previous database.

### Phase 8: security and context safety
- Threat model and source security review (23 findings).
- IME guard, buffer reset on sleep/wake and screen lock, per-app exclusions, UTF-16 size caps, owner-only file creation, sensitive variables kept out of sync, exports and backups by default.

### Licensing
- Licensed under Apache-2.0 (`LICENSE`, `NOTICE`; copyright "The Keyloom Authors").

### Phase 9: packaging
- App icon and menu bar icon; ZIP, DMG and checksums; hardened runtime for every build; manual update check with Ed25519-signed manifests; Homebrew cask template.

### Release-candidate fixes (Phase 10)
- Forms: counter values are committed before they can be exposed, including the copy fallback and before the focus wait (I-1, I-2); a replacing form request is shown after the open one closes (I-3); a submit timeout no longer claims "nothing was typed" (I-5).
- Sync: the app re-reads sync settings changed by the CLI and re-watches the folder (I-4); a resolved tombstone no longer causes a spurious conflict (I-6); colliding revisions can no longer overwrite unpushed edits (`baseHash`, D-1) and related convergence and restore fixes (D-2 … D-5).
- Storage: read-only commands open the database read-only, so they never create, migrate or chmod it (a `keyloom backup` had migrated a database).
- Templates and imports: nesting and condition limits after fuzzing (100,000 templates, ~30,000 import cases); agent stderr no longer prints template error text.
- Updates: manifests carry an expiry and a per-channel publish-date floor against replay and freezing (UP-1 … UP-8).
- Background agent after an app update (LC-1): macOS kept the previous build's launch constraint and killed the new agent at spawn. The app and `keyloom agent start` now re-register, verify the start and, if needed, trigger launchd's repair and re-register once (about 15–25 s, once per update); the identity is recorded only after a verified start. Relies on undocumented launchd behaviour, tested on macOS 27.3 with self-signed builds (docs/SIGNING.md §7). Ad-hoc builds can't be repaired.
- Signing: a free local self-signed identity for development (`Scripts/dev-signing-cert.sh`); `package-dist.sh` refuses it for releases. Build scripts unregister their scratch copies from LaunchServices so TCC can't bind a grant to a stale copy.

### Measured on the RC (one Mac, direct execution)
- 1,000/1,000 expansions in TextEdit; p95 7.64 ms; 7.0 MB after 1,000 expansions at 1k snippets; 0.000 % CPU and 0 wakeups over 60 s idle; 0 leaks (docs/BENCHMARKS.md §13).

### Gaps at the time of the RC
- Superseded by the 1.0.0-beta.1 known limitations above.
