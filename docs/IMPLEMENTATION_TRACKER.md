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

## Phase 10 validation — ownership (wave V1, permission-free)

| Owner | Writes | Scope |
|---|---|---|
| Lead | Package.swift, plists, LICENSE, NOTICE, README.md, Sources/KeyloomIPC/*, Sources/KeyloomAgent/* (fixes after the manual session), tracker | license, coordination, manual session |
| P Packaging & updates | Sources/KeyloomUpdate/*, Tests/KeyloomUpdateTests/*, Sources/KeyloomAppModel/UpdateChecker.swift, Scripts/{bundle,package,release}-*, Scripts/make-icon.swift, Packaging/*, Resources/*, docs/DISTRIBUTION.md, docs/INSTALL.md, docs/UPDATES.md | signing-script review, replay/downgrade protection, key docs, Homebrew tap, RC packaging validation |
| D Data integrity | Sources/KeyloomStorage/*, Sources/KeyloomSync/*, Tests/KeyloomStorageTests/*, Tests/KeyloomSyncTests/*, docs/SYNC.md | simulated multi-device sync, migrations, backup/restore, corruption, counters |
| S Security | Sources/KeyloomTemplates/*, Sources/KeyloomMigration/*, Sources/KeyloomCLI/*, their tests, Tests/KeyloomIPCTests/*, Scripts/test-cli.sh, Scripts/xpc-probe.swift, docs/SECURITY_AUDIT.md | malicious payloads, limits, 100k fuzz, log redaction, imports |
| G Performance tooling | Benchmarks/*, Scripts/bench-*.sh, Scripts/measure-*.sh, Scripts/gen-dataset.py, Scripts/run-benchmarks.sh | bench probe for click/key target pid, template cases, sequential benchmark runner (no runs yet) |
| B App review | Sources/KeyloomApp/*, Sources/KeyloomAppModel/* (except UpdateChecker.swift), Tests/KeyloomAppModelTests/*, docs/UI_WALKTHROUGH.md | accessibility, keyboard, unsaved changes, appearance, error texts; walkthrough checklist |
| M Manual session & docs | docs/MANUAL_SESSION.md, Scripts/validate-*.sh, docs/VALIDATION_PLAN.md, docs/VALIDATION_BACKLOG.md, docs/COMPATIBILITY.md, docs/USER_GUIDE.md, docs/RELEASE_CHECKLIST.md, docs/PHASE9–11.md, CHANGELOG.md, CONTRIBUTING.md | consolidated session, lifecycle scripts, license mentions |

Defect classes: P0 critical security/data loss · P1 release-blocking correctness/stability · P2 significant · P3 polish. Every agent reports defects with class, root cause, fix, regression test.

### Wave V1 results so far
- M: docs/MANUAL_SESSION.md (consolidated session, ⏸ CONFIRM checkpoints), Scripts/validate-lifecycle.sh, license mentions updated. Lead must fill §0.1 placeholders (RC version, CDHashes, artifact paths, bench/probe options).
- B: P1 fixed (quit after window close silently dropped a stashed draft); P2 fixed (own writes reported as "changed elsewhere" → EditorModel.rebase; unopenable DB alert loop; raw store errors → UserMessage); P3 keyboard/accessibility fixes; 44 AppModel tests; docs/UI_WALKTHROUGH.md. Decision: ⌘⌫ removed from the menu, list-only delete (follow-up running).
- G: probe mode (`--probe-targets`), template latency cases, flood/dbstress/memory/network/start scripts, `Scripts/run-benchmarks.sh` (sequential, YES before typing), docs/BENCHMARK_PLAN.md. Lead decisions: R2 done (content-free "form expansion inserted" log); R3 → maintainer runs `sudo leaks <pid>` once in the session instead of a get-task-allow build; KeyloomBench must be rebuilt + re-granted before the session.
- P: UP-1 (P1) replay/freeze protection fixed (UpdatePolicy: expiresAt, publishedAt floor per channel); UP-2..UP-8 fixed; signing script hardened (17/17 selftest); LICENSE+NOTICE in bundle/ZIP/DMG; Homebrew tap in Packaging/homebrew-tap (brew style clean). Incidents: `brew style` auto-installed Homebrew dev gems into /opt/homebrew/Library/Homebrew/vendor/bundle (left in place; maintainer decides); old Packaging/homebrew/keyloom.rb.template couldn't be deleted by the agent (maintainer to delete). Open: first check has no floor; agent CFBundleShortVersionString 0.1.0 vs app 0.2.0 (lead aligns at RC bump). Lead fixed the UpdateChecker test to use an isolated defaults suite.
- S: S10-01 (P2) FieldResolver stack overflow on 10k-deep `if=` chains → fieldConditionDepth 32; S10-02/03 (P3) shared condition budget, oversized values empty in conditions; S10-06 (P3) `var set NAME -` reads stdin; 100k template fuzz (no crash/hang, 31 s debug), ~30k import fuzz cases; macOS Text Replacements verified with real export + fixture; Scripts/xpc-probe.swift for the session; docs/SECURITY_AUDIT.md. Lead fixed S10-04 (agent stderr no longer prints template error text) and S10-09 (size guard in submitPendingForm). S10-05 residual: clipboard copied before the 1 MiB check (no public size API found).
- D: D-1 (P0) colliding revisions could overwrite unpushed edits → `baseHash`; D-2/D-3/D-4 (P1) non-converging resolutions, lost-bundle gap, restore identity; D-5 (P2) salvage lost folders/variables/counters (lead wired into `doctor --repair`). Simulated only (same Mac). docs/DATA_INTEGRITY_REPORT.md.

### RC 1.0.0 (pre-validation) — 2026-12-06
| Check | Result |
|---|---|
| Release build | ✅ |
| Unit tests | 296 passed (Update 14, Templates 40, Sync 43, Storage 58, Migration 28, IPC 14, Core 55, AppModel 44) |
| CLI checks | 178/178 |
| Fuzz | 100,000 templates (no crash/hang), ~30,000 import cases |
| Artifacts | /private/tmp/claude-501/keyloom-dist/rc-1.0.0 (ZIP 4f0ea46a…, DMG 6f68ab3c…), app 1.0.0 (3) ad-hoc + runtime |
| CDHashes | app 62d0dfd3…, agent 75baabb3…, CLI 68d5a314…, bench 9f9bbc30… |
| Defects open (P0/P1) | none known before the session |
| Runtime validation | pending: docs/MANUAL_SESSION.md |

### 30-minute validation sprint — 2026-12-06 02:04–02:34 (RC 1.0.0, agent 75baabb3…, bench 9f9bbc30…)
| Check | Result |
|---|---|
| Test-DB isolation via `launchctl setenv KEYLOOM_DB` reaches the launchd job | **passed** (job environment shows the test path; `--diagnose` reads 7 seeded snippets) |
| Packaging/installed bundle (signatures, identities, no entitlements, versions, resources, LICENSE/NOTICE, checksums, DMG/ZIP, update selftest 15/15) | **passed** (Agent H, automated) |
| Integration review | **1 suspected P1 (I-1)**: form copy fallback after pre-commit rollback can let a copied counter value be reused; P2 I-2..I-4, P3 I-5..I-7 (docs/INTEGRATION_REVIEW.md) |
| P5-1 click/key target pid at the session tap | **passed (manual)**: keyDown 11/11 and leftMouseDown 3/3 carry a non-zero target pid, 100 % equal to the front-window owner at the event |
| KeyloomBench Input Monitoring | granted (probe ran) |
| **KeyloomAgent Input Monitoring / PostEvent** | **FAILED: P1 blocker (open)** — preflight stays false after toggles, "+" add and a fresh self-request; same CDHash standalone copy also false. Hypothesis (unproven): 5 bundles share `com.keyloom.agent` on this Mac (4 rollback copies in artifacts/ + RC) and TCC binds the grant to another copy. Not reproduced on a clean account. |
| Core expansion, templates, forms, lifecycle, security runtime, UI walkthrough, compatibility, benchmarks | **not run** (blocked by the agent grant / out of time) |
| Real DB | untouched by the sprint; earlier `keyloom backup` had migrated it v1→v3 (0 snippets, integrity ok) — P3 defect to fix |
- Post-sprint fixes: I-1 (P1) and I-2 (P2) fixed by B (commit form counters before exposure and before the focus wait; CounterExposure + 10 tests, Core 65). E: docs/PERMISSION_ARCHITECTURE.md — keep architecture, fix environment first.
- D: I-3 (P2) form replacement while open, I-4 (P2) sync settings re-read + rewatch, I-5 (P3) honest no-reply outcome without Copy — fixed, AppModel 46 tests. Open: no app/CLI sync run lock (P3); runtime form-replacement test pending.
- **Permission root cause (A, evidence from tccd logs):** TCC records the code requirement of the oldest LaunchServices registration of `com.keyloom.agent` (9 registrations: .build, artifacts/*, temp copies); ad-hoc DR = cdhash, so the running RC agent (75baabb3…) fails "Failed to match existing code requirement". Rejected: launchd-vs-open, nesting, hardened runtime, quarantine/provenance, AssociatedBundleIdentifiers. Fix now: unregister extra copies (lsregister -u), re-register /Applications/Keyloom.app, re-add rows. Lasting: stable signing identity (self-signed or Apple certificate) so all builds share one requirement; keep archived builds zipped. User-facing risk: old Keyloom copies on a user Mac can cause the same failure with ad-hoc releases (document in INSTALL/TROUBLESHOOTING). docs/PERMISSION_INVESTIGATION.md.
- Final diagnostic build: RC 1.0.0 (4) app 26375b50…, agent c21faa32… installed in /Applications; all temporary Keyloom app copies deleted; LaunchServices now has exactly one registration each of com.keyloom.agent/app/bench (artifacts/ copies unregistered, still on disk). Tests after integration: 315 unit, 210 CLI, release build ok.
