# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions will follow [Semantic Versioning](https://semver.org/).

No version has been released. Everything below is **implemented but not runtime validated** unless it says otherwise; the release gates are in docs/RELEASE_CHECKLIST.md.

## [Unreleased] — planned 1.0.0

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
- Importers: CSV/TSV, Espanso match files (documented subset), macOS Text Replacements (format assumed). Text Blaze refused until its export format is known.
- Archive v2 with opt-in variables and counters; selective export; backup and restore that keeps the previous database.

### Phase 8: security and context safety
- Threat model and source security review (23 findings).
- IME guard, buffer reset on sleep/wake and screen lock, per-app exclusions, UTF-16 size caps, owner-only file creation, sensitive variables kept out of sync, exports and backups by default.

### Licensing
- Licensed under Apache-2.0 (`LICENSE`, `NOTICE`; copyright "The Keyloom Authors").

### Phase 9: packaging
- App icon and menu bar icon; ZIP, DMG and checksums; hardened runtime for every build; manual update check with Ed25519-signed manifests; Homebrew cask template.

### Known gaps for 1.0.0
- Update signing key not generated; nothing runtime validated; Intel not validated; not notarised.
