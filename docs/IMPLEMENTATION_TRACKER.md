# Implementation tracker (Phases 5–11)

Branch: `feat/complete-keyloom-v1` (from `main` at `2bde1b5`, Phase 4 committed). Lead: orchestrator (Claude). Rules: AGENTS.md. No agent runs any git write operation.

Status values: **todo** · **in progress** · **implemented** (code + unit tests, compiles) · **runtime validated** (Phase 10). Nothing here is runtime validated unless it says so.

## File ownership (one writer per file)

| Owner | Files (write) | Wave |
|---|---|---|
| Lead | `Package.swift`, `AGENTS.md`, `CLAUDE.md`, `docs/IMPLEMENTATION_TRACKER.md`, `Sources/KeyloomIPC/*`, `Configuration/*.plist` | all |
| A Templates | `Sources/KeyloomTemplates/*`, `Tests/KeyloomTemplatesTests/*`, `docs/TEMPLATE_LANGUAGE.md`, `docs/WORKFLOWS.md` | 1 |
| B Storage | `Sources/KeyloomStorage/*` (incl. `SyncTypes.swift`), `Tests/KeyloomStorageTests/*` (sole owner of schema migrations), `Sources/KeyloomCore/Snippet.swift` (archive v2), `Tests/KeyloomCoreTests/SnippetTests.swift` | 1 |
| F Sync | `Sources/KeyloomSync/*`, `Tests/KeyloomSyncTests/*`, `docs/SYNC.md` | 1, 3 |
| G Migration + CLI | `Sources/KeyloomMigration/*`, `Tests/KeyloomMigrationTests/*`, `Tests/Fixtures/Migration/*`, `Sources/KeyloomCLI/*`, `Scripts/test-cli.sh`, `docs/MIGRATION.md` | 1, 3 |
| I Packaging | `Sources/KeyloomUpdate/*`, `Tests/KeyloomUpdateTests/*`, `Scripts/bundle-app.sh`, `Scripts/package-*.sh`, `Scripts/make-icon.swift`, `Scripts/release-*.{sh,swift}`, `Resources/*`, `Packaging/*`, `docs/DISTRIBUTION.md`, `docs/INSTALL.md` | 1, 5 |
| H Security | `docs/THREAT_MODEL.md`, `docs/SECURITY_REVIEW.md`, `SECURITY.md` (review mode: findings go to owners via the lead) | 1, 4 |
| C Agent runtime | `Sources/KeyloomAgent/*`, `Configuration/KeyloomAgent-Info.plist`, `Sources/KeyloomCore/{KeystrokeEngine,ShortcutIndex,AgentStatus}.swift`, `Tests/KeyloomCoreTests/{KeystrokeEngine,ShortcutIndex,AppSupport}Tests.swift` + new Core tests | 1 (safety), 2 (forms), 4 |
| E App | `Sources/KeyloomApp/*`, `Sources/KeyloomAppModel/*`, `Tests/KeyloomAppModelTests/*`, `Configuration/Keyloom-Info.plist` | 2, 3, 5 |
| J Docs + validation | `README.md`, `ARCHITECTURE.md`, `docs/VALIDATION_BACKLOG.md`, `docs/PHASE5.md`…`docs/PHASE11.md`, `docs/USER_GUIDE.md`, `docs/PRIVACY.md`, `docs/TROUBLESHOOTING.md`, `docs/COMPATIBILITY.md`, `CHANGELOG.md`, `CONTRIBUTING.md`, `docs/RELEASE_CHECKLIST.md`, `docs/VALIDATION_PLAN.md` | 5–6 |

Shared files (`Package.swift`, plists, `KeyloomIPC`) change only through the lead. Agents request changes in their report.

## Build isolation for parallel agents

Each agent builds with its own scratch path, so concurrent builds don't fight over `.build`:
`swift build --scratch-path /private/tmp/claude-501/keyloom-build-<letter> …` and `swift test --scratch-path … --filter <TestTarget>`.
Keep your module compiling after every edit: other agents compile against it.

## Dependency graph

```
A Templates ─┬─> B Storage (template validation) ─┬─> C Agent runtime ─┐
             │                                      ├─> F Sync ──────────┼─> E App ─> J Docs ─> Phase 10/11
             └─> G Migration ──────────────────────┴─> G CLI ───────────┘
Lead IPC contract ─> C, E        I Packaging (independent)        H Security (reviews everything)
```

## Cross-module contracts

### Templates (A provides; C, E, B, G consume)
- `CompiledTemplate.fields: [TemplateField]`: ordered by first appearance, deduplicated by name. `isInteractive: Bool` is `!fields.isEmpty`.
- `public struct TemplateField: Codable, Equatable, Sendable` holds `name`, `kind`, `label`, `placeholder`, `help`, `options`, `defaultValue`, `required`, plus optional condition source for `visibleIf` / `requiredIf`. `Kind`: `text, multiline, number, select, radio, checkbox, multiselect, date, time`.
- `public enum TemplateFieldValue: Codable, Equatable, Sendable { case text(String), list([String]), bool(Bool) }`.
- `TemplateContext.fieldValues: [String: TemplateFieldValue]`, default `[:]`.
- `TemplateEngine.validateFields(_ values:, for:) -> [String: String]`: field name → error message. Covers required, numeric, option membership and date/time format. Visibility and conditional requirements are applied.
- `TemplateEngine.visibleFields(_ template:, values:) -> [TemplateField]`.
- An evaluation option so previews render missing field values as placeholders instead of failing.
- Side-effect functions (`clipboard`, `counter`) are evaluated lazily. Inactive branches never call them.

### Storage v3 (B provides; F, C, E, G consume)
- **Migration v3 adds:**
  - `excluded_apps(bundle_id PK, name, added_at)`;
  - `variables.synced` (0/1) and `variables.sensitive` (0/1);
  - sync tables: `sync_log` (local change journal written by triggers unless `meta.sync_applying` is set), `sync_peers`, `sync_conflicts`;
  - `meta.sync_device_name`.
- **New APIs:**
  - `excludedApps() / setExcluded(bundleID:name:excluded:)`;
  - `backup(to:)` via `sqlite3_backup` (0600);
  - `static validateBackup(at:) -> (snippets, folders)`;
  - `restore(from:)`, which keeps the current file as `.before-restore-<stamp>`;
  - selective export helpers;
  - sync record APIs (see F): `localChanges(after seq:)`, `applyRemote(_:)` with conflict detection, `conflicts()`, `resolveConflict`, `peers()`, `upsertPeer`, `removePeer`.
- Counters stay local (device-scoped) and are never synced.

### Sync (F provides; E, G consume)
- `KeyloomSync`: `SyncEngine(store:, transport:, keys:)`, `FolderTransport(url:)` watched with a `DispatchSource` file-system event source (no polling), and `SyncKeyStore` (Keychain).
- Bundles: AES-GCM (CryptoKit) with a versioned header, per-device append-only sequence numbers and replay protection. The key comes from HKDF over a random 256-bit sync secret; pairing shares that secret as a recovery code.
- The app runs sync. The agent never does.

### IPC v2 (lead: written in `Sources/KeyloomIPC/InteractiveXPC.swift` as `AgentXPCv2: AgentXPC`; C implements the agent side, E the app side)
- `protocolVersion`, `pendingForm(reply: Data?)` (JSON `FormRequest`), `submitForm(id, values: Data, reply: outcome, Data?)`, `cancelForm(id)`.
- Darwin notification `com.keyloom.agent.form` when a form is waiting. If the app isn't running, the agent launches it with LaunchServices (no AppKit).
- Payloads ≤ 256 KB; requests expire after 120 s; one active request; duplicate or late responses are rejected.

## Phase status

| Phase | Feature | Owner | Status |
|---|---|---|---|
| 5 | Phase 4 safety follow-ups (stale results, focus, Secure Input, pause/shutdown/reload during evaluation). Counter order: evaluate → check → commit → re-check → post (gaps possible, duplicates impossible; accepted by lead) | C | implemented (52 Core tests) |
| 5 | Field grammar, conditionals, calculations (Decimal), bounded `each`, examples, UTF-16 caps (S-02) | A | implemented (34 template tests) |
| 5 | Interactive lifecycle: agent side done (PendingForm state machine, LaunchServices open, focus wait ≤ 1.5 s one-shot checks, formGeneration ignores typing in the form, rollback/contextLost/copy text); app side in progress | Lead, C, E | agent + app implemented (FormSession/FormCoordinator, NSPanel, copy-on-click with concealed type); not runtime validated |
| 5 | Workflow editor (field/logic/calculation inserts, fields panel, Try Form), examples gallery (added disabled) | E | implemented (22 app-model tests) |
| 5 | CLI: folders, variables, counters, template check, import formats; backup/restore/exclusions/archive v2 options | G | implemented (131 CLI checks; 20 migration tests in an isolated package — rerun in main package pending) |
| 6 | Sync engine, crypto (AES-GCM, HKDF, key epochs, recovery code), folder transport (vnode watchers), replay/gap/rollback detection | F, B | implemented (28 sync tests incl. two real SnippetStores); baseRevision rules done (B 49 storage tests) |
| 6 | Sync CLI (`keyloom sync status/setup/join/now/conflicts/resolve/devices/remove-device/rotate-key/disable`; config in 0600 sync.json; test key store DEBUG-only) | G | implemented (160 CLI checks) |
| 6 | Sync UI + app-side SyncCoordinator; SyncSettings shared by app and CLI (KeyloomSync) | E, lead | implemented |
| 7 | Archive v2 (selective, variables opt-in, counters opt-in) | B, G | storage implemented; CLI/app in progress |
| 7 | Adapters: CSV/TSV (confirmed), Espanso (confirmed from docs), macOS text replacements (format partly assumed), Text Blaze (blocked: no public schema; adapter refuses) | G | implemented (19 migration tests) |
| 7 | Backup/restore (sqlite3_backup, validate, restore keeps original) | B, E, G | storage + CLI + app implemented |
| 8 | Threat model, source review (23 findings) | H | done; findings routed |
| 8 | IME guard, sleep/wake/screen lock, exclusions loaded from storage, AX insertion deferred (documented), InsertionStrategy abstraction | C, E | agent + UI implemented (excluded apps, pause, delete-all-data, update check) |
| 9 | Icon, packaging, DMG/ZIP, checksums, signed update manifest, Homebrew template, hardened runtime (S-01) | I, lead | implemented (7 update tests; packaging ran on a snapshot) |
| 10 | Automated validation, benchmarks (permission-free subset): builds, 221 unit tests, 160 CLI checks, matcher benchmark, packaging run | Lead | permission-free part done; runtime/manual campaign pending (docs/VALIDATION_PLAN.md) |
| 11 | Release docs and checklist (no publication) | J | done; release NOT ready (gates in docs/RELEASE_CHECKLIST.md) |

## Known defects / blockers

| ID | Severity | Owner | Status |
|---|---|---|---|
| S-01 no hardened runtime (DYLD injection into the permission-holding agent) | high, release blocker | lead (scripts) | fixed in bundle scripts (runtime for all identities + check); needs one re-grant at validation |
| S-02 grapheme-cluster limits allow huge UTF-16 payloads | medium | A, B | routed |
| S-04 plain snippets typed without context re-check; template check uses front window not event target | medium | C | routed |
| S-12 agent trusts any enclosing bundle | low→medium | lead | fixed for certificate builds; ad-hoc residual documented |
| S-18 sensitive variables can be journaled for sync | medium | B (+F, E) | routed |
| S-03 clipboard read unbounded; S-05 connection-slot DoS (verify) | low | C | routed |
| S-06 app trusts spoofable status pid; S-14 import preview should flag clipboard templates | low | E | for wave 2 |
| S-07 export permission race; S-16 `reload --wait nan` | low | G | routed |
| S-08/S-09 file creation perms, unbounded/symlinked marker files; S-19 conflict rows keep content after delete; S-20 stale sync_applying | low | B (helper), C | routed |
| S-10 release builds honour KEYLOOM_DB | low (same-user can edit the DB anyway) | — | accepted, documented |
| Sync conflict blind spot (revision-only comparison can silently drop a concurrent edit) | high (data loss) | B, F | fixed (`baseRevision`, stricter rule 3); unit + integration tested |
| Text Blaze export format undocumented | blocker for that adapter | user (sample export) | open |
| macOS Text Replacements plist structure from forum report | low | user (one real export) | open |
| License missing | maintainer decision | user | open |
| Update signing key placeholder | maintainer action | user | open |

## Deferred validation

See `docs/VALIDATION_BACKLOG.md`. New rows are added per phase.

## Doc follow-ups for J (from agents)

- ARCHITECTURE §5: sleep/wake now event-driven (IOKit power + screen-lock distributed notifications; the latter are undocumented names).
- PHASE4 / TEMPLATE_LANGUAGE: counter order is commit-before-post (gaps possible, duplicates impossible).
- PERMISSIONS: front-window owner via CGWindowList reads owner/layer only (no Screen Recording needed; *verify*).
- VALIDATION_BACKLOG: IME switching, sleep/wake, screen lock, focus change during template evaluation, unsigned XPC client rejected before delegate (S-05), timing of the window-list read per template match, hardened-runtime re-grant (S-01).
- VALIDATION_BACKLOG: login starter must be launched directly by launchd (CLI checks getppid()==1, S-11); interactive `restore` prompt; restore while agent runs; real Espanso config and real macOS Text Replacements export.
- VALIDATION_BACKLOG (forms, top priority): do clicks/keystrokes carry a target pid at the session tap? (if clicks report pid 0, Submit always ends in contextLost); focus returns after the form closes; submitForm timing (app uses AgentIPC.formSubmitTimeout = 5 s); LaunchServices open when the app isn't running.
- Request: indexEntries() could include the snippet name so forms are titled by name (B, optional).
- VALIDATION_BACKLOG: real KeychainKeyStore round trip from release build; CLI conflict create→resolve end to end; SYNC.md should link the CLI section in MIGRATION.md (F/J).

## Integration checkpoints

| When | Debug build | Unit tests | CLI checks |
|---|---|---|---|
| After Wave 2 (E task 1, before sync UI) | ✅ all targets | 215 passed (Update 7, Templates 34, Sync 28, Storage 49, Migration 20, Core 55, AppModel 22) | 160/160 |
| Final (all waves) | ✅ debug + release | 221 passed (Update 7, Templates 34, Sync 28, Storage 49, Migration 20, Core 55, AppModel 28) | 160/160 |
