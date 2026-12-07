# Changelog

All notable changes to Keyloom are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). Runtime verification is noted where it was done; everything else is covered by unit tests only.

## [Unreleased]

### Changed
- Documentation reorganised into `docs/user-guide`, `docs/development`, `docs/security` and `docs/releases`; internal development records removed from the tree (they remain in git history). Added a code of conduct and issue and pull request templates.

## [1.0.0-beta.1] — 2026-12-07

First public beta, published as a GitHub pre-release (build 15). It contains everything in the 1.0.0 release-candidate history below, plus the changes in this section. Release notes, verification and known limitations: [docs/releases/1.0.0-beta.1.md](docs/releases/1.0.0-beta.1.md).

### Added
- One permission screen, shared by onboarding and Settings → Permissions: **Allow Access** per permission, a **Keyloom Agent** drag tile for the System Settings list, automatic detection of the grant and a one-time agent restart when macOS needs it. The typing permission's pane name is shown per macOS version (Accessibility; Device Control and Data Access on 27.0–27.2; System & App Protection Override on 27.3+).
- Release signing with the self-signed "Keyloom Release" identity in its own locked keychain (`Scripts/release-signing-setup.sh`, `Scripts/release-sign.sh`); `package-dist.sh` accepts only that certificate. Certificate SHA-1 `BE887DBF11D6AF665CC040DA89B184375A27048A`; update public key `ISyX3cFZ7SkGMeh4fJbLNwNRNOMb5LMGOlRcuWH3KaI=` ([release process](docs/development/release-process.md)).

### Changed
- Check for Updates discovers releases through the GitHub Releases API (user-initiated only, at most 5 pages of 30): beta builds see later betas and the final release, stable builds only stable releases; drafts are ignored; nothing equal or older is offered; the signed manifest's version must equal the release tag; asset URLs must be https on GitHub's hosts ([updates](docs/development/updates.md#channels-and-release-discovery)). The 1.0.0-beta.1 manifest expires on 2027-03-07.
- Update downloads are streamed with hard caps (release list pages, manifest 1 MiB, signature 4 KiB, artifact stops past the signed size) (RC-S5).

### Fixed
- PostEvent access on a fresh Mac: the app requests access through the agent and the permission screen no longer depends on a macOS dialog that 27.3 doesn't show.
- `launchctl` output could race with its reader: output is now collected by a readability handler into a locked buffer, with a 5 s timeout per call (RC-S4).
- `launchctl` calls from the app ran on the main thread (up to 5 s UI stall): they now run on one serial background queue, in the order issued.
- Delete All Local Data could erase the folder while the agent was still being stopped asynchronously: it now sends the stop synchronously before erasing.
- Start at login could break silently after an update: the login starter is now spawn-verified like the agent and recorded only after a verified start; `keyloom agent enable` verifies it (D1).
- Opening an updated app stopped a running agent: the app now treats a published, live agent as running when deciding whether to keep it (D2).
- A spawn whose outcome couldn't be verified, or a launchd in-between state, was recorded as a verified start; such spawns are now never recorded, so the next launch retries (RC-S2, R1).
- A failure to delete the login-start record is no longer swallowed; signing material is git-ignored.

### Verified (macOS 27.3 (26C5056a), Apple M1)
- Fresh-install permission onboarding with build 14 after targeted permission resets: launchd agent, both permissions, expansion.
- Release-signed build 14 → 15: app restart, agent restart, in-place upgrade with permissions, data and settings kept. Release-signed lifecycle 9 → 10.
- Background lifecycle with the development certificate: 7/7 upgrades recovered, crash recovery, duplicate prevention, interrupted and corrupted upgrades.
- Plain expansion on a 1k-snippet dataset: 1,000/1,000, p95 8.76 ms, 7.4 MB; launchd agent idle 0.000 % CPU, 0 wakeups, 4.9 MB over 60 s ([benchmarks](docs/development/benchmarks.md)).
- Unit and CLI suites: 391/391 and 210/210.
- Reported, not independently verified: macOS 27.2.1 (26B131) on an external Mac (install, permissions, upgrade).

### Known issues
- Not notarised; the self-signed release certificate isn't trusted automatically, so installation needs Open Anyway. Ad-hoc-signed builds are unsupported.
- Background upgrade repair depends on undocumented macOS behaviour, verified on macOS 27.3 only. Other macOS versions and Intel are untested.
- P2: the drag tile leaves a cached copy of Keyloom Agent in `~/Library/Caches/com.apple.SwiftUI.Drag-*` (same identity).
- P3: `keyloom agent start` may report success for an agent killed immediately when the installed build didn't change.
- P3: one-time 368-byte allocation inside Apple's libxpc reported by `leaks`.
- The 30-minute idle stability run is outstanding. Not run yet: form cancellation with Escape, typed form values, the UI walkthrough, apps other than TextEdit, real logout/login, the Login Items switch-off, the quarantined-download install on a clean account and the uninstall flow ([testing](docs/development/testing.md#outstanding)).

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
- Background agent after an app update (LC-1): macOS kept the previous build's launch constraint and killed the new agent at spawn. The app and `keyloom agent start` now re-register, verify the start and, if needed, trigger launchd's repair and re-register once (about 15–25 s, once per update); the identity is recorded only after a verified start. Relies on undocumented launchd behaviour, tested on macOS 27.3 with self-signed builds ([code signing](docs/development/code-signing.md)). Ad-hoc builds can't be repaired.
- Signing: a free local self-signed identity for development (`Scripts/dev-signing-cert.sh`); `package-dist.sh` refuses it for releases. Build scripts unregister their scratch copies from LaunchServices so TCC can't bind a grant to a stale copy.

### Measured on the RC (one Mac, direct execution)
- 1,000/1,000 expansions in TextEdit; p95 7.64 ms; 7.0 MB after 1,000 expansions at 1k snippets; 0.000 % CPU and 0 wakeups over 60 s idle; 0 leaks ([benchmarks](docs/development/benchmarks.md)).

[Unreleased]: https://github.com/the-wilful-youth/Keyloom/compare/v1.0.0-beta.1...HEAD
[1.0.0-beta.1]: https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0-beta.1
