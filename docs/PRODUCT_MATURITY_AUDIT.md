# Product maturity audit (architecture and codebase)

Scope: Keyloom 1.0.0-beta.1 (build 15), tree at `b4d8c4f`. Audit date 2026-12-07. Agent A (architecture and codebase maturity).

Method: README, `docs/` and CHANGELOG were read first, then **every claim used here was checked against `Sources/`, `Tests/`, `Scripts/`, `Package.swift`, `Configuration/` and `.github/workflows/build.yml`**. Builds and tests were re-run in a private scratch path (`/private/tmp/claude-501/keyloom-build-auditA`): debug build with tests, release build, `Scripts/test.sh`, `Scripts/test-cli.sh`, and a per-target Swift 6 language-mode probe. Nothing was launched, no agent binary ran, no launchctl or TCC calls were made. "Verified" below means verified in code or by those builds; nothing here was observed at runtime on a GUI session.

## Summary

| Priority | Meaning | Count |
|---|---|---|
| P0 | critical security or data loss | **0** |
| P1 | major functionality or reliability | **1** |
| P2 | significant usability or quality | **8** |
| P3 | minor | **10** |
| P4 | optional | **8** |

**Maturity rating: Beta, 3 of 5 ("feature-complete, well-engineered core, narrow runtime validation").**

Why not higher:
- The core promise ("expands … in any app") is runtime-verified in **one app (TextEdit) on one Mac (macOS 27.3, M1)**. The insertion path posts large unpaced bursts of synthetic events and has no unit tests (P1-1, P2-4).
- The process that matters most, `KeyloomAgent`, has **no test target**. Its decision logic sits in about 20 top-level mutable globals in `main.swift`. Only the pieces factored into KeyloomCore are tested.
- The background lifecycle depends on undocumented launchd/BTM behaviour and on parsing `launchctl print` text (P2-7).
- A few reliability defects in the app layer (P2-1, P2-2) contradict claims in the CHANGELOG or docs.

Why not lower:
- Zero third-party dependencies (`Package.swift`).
- Clean module boundaries: the agent links neither Sync, Migration, Update nor Service, as claimed.
- **391/391 unit tests and 210/210 CLI checks pass** (re-run for this audit). One compiler warning in the release build.
- Disciplined security review, owner-only file handling, signed updates, transactional counters.
- Functions are small: the longest is 115 lines (`SyncCommands.swift:104`).
- Unusually honest documentation of what isn't validated.

---

## 1. Existing functionality (verified in code)

| Module (lines) | What exists, with evidence | Notes |
|---|---|---|
| **KeyloomCore** (753) | `ShortcutIndex` hash map probed per distinct length (`ShortcutIndex.swift`), `KeystrokeEngine` + 66-char `TypingBuffer` (`KeystrokeEngine.swift:10`, 64 + 2), `InsertionContext` rejection rules (`KeystrokeEngine.swift:40-80`), `AppExclusions`, `PendingForm`, `CounterExposure`/`FormCompletion` (`CounterExposure.swift`), `StartHistory`, `InstanceLock` (flock), `AgentStatus` codec, snippet limits (`Snippet.swift:82-88`) | Foundation only. Compiles clean in Swift 6 mode. |
| **KeyloomTemplates** (1,429) | Parser, compiler/validation, evaluator with injected context and limits, form fields, Decimal calculations, examples (`TemplateParser/Compiler/Evaluator/Fields/Values/Examples.swift`) | No code evaluation, shell or file access (no such APIs imported). |
| **KeyloomStorage** (1,813) | SQLite through the system lib, schema v3 migrations in one transaction (`SnippetStore.swift:202-330`), cached prepared statements, `BEGIN IMMEDIATE`, quick_check, salvage/repair (`:685-790`), read-only and scratch-copy snapshots, backup/restore/export (`SnippetStore+Data.swift`), sync journal through triggers and `baseRevision` conflicts (`SnippetStore+Sync.swift`), `OwnerOnlyFile` | All SQL is parameterised. The only interpolations are constants and a fixed table/key set (`SnippetStore+Sync.swift:373-376`). |
| **KeyloomSync** (834) | `SyncEngine` pull-then-push with bounded work, `FolderTransport` (vnode watchers, temp file + rename, size caps `FolderTransport.swift:82-93`), AES-GCM + HKDF epochs + recovery code (`SyncCrypto.swift:141,229`), Keychain store behind the `SyncKeyStore` protocol | Not linked by the agent (verified in `Package.swift`). |
| **KeyloomMigration** (900) | Keyloom JSON, CSV/TSV, Espanso YAML subset (own `YAMLSubset` parser), macOS Text Replacements plist. Text Blaze refuses with guidance (`Importer.swift:104-111`). | Parsing only. |
| **KeyloomUpdate** (275) | Ed25519 (`Curve25519.Signing`) manifest verification before decoding, SHA-256/size of the artifact, SemVer (`KeyloomUpdate.swift:104-151`) | No networking in the module. |
| **KeyloomIPC** (187) | `AgentXPC` v1 and `AgentXPCv2` (forms), designated-requirement and peer-requirement helpers (`AgentXPC.swift:30-95`), 256 KB payload cap (`InteractiveXPC.swift:38`) | |
| **KeyloomService** (415) | SMAppService register/unregister, the repair-and-verify reconcile with a cross-process flock (`AgentService.swift:135-241`), spawn check via `launchctl print` (`:249-296`), `launchctl` runner with a 5 s timeout (`:381-414`) | Tested only from `KeyloomAppModelTests/AgentLifecycleTests` (28 tests, fake job). |
| **KeyloomAgent** (875) | Listen-only session tap (`main.swift:243-249`), IME/Secure Input/chord/exclusion guards (`:55-77`), plain and template expansion with double context check (`:78-142`), counter transaction ordering (ADR-12), coalesced hot reload with a file stamp (`:325-349`), XPC listener with a code-signing requirement (`:576-584`), crash-loop guard (`:506-520`), signal shutdown (`:548-563`), forms (`Forms.swift`), sleep/lock/input-source resets (`SystemEvents.swift`), CGEvent insertion (`Insertion.swift`) | No AppKit, no networking, as claimed. |
| **KeyloomAppModel** (2,295) | `AgentMonitor` (status, permission flow, XPC client, identity check), `SnippetLibrary`, `EditorModel`, `FormSession`/`FormCoordinator`, `SyncCoordinator`, `UpdateChecker` (GitHub API, 5×30 pages), data services | |
| **KeyloomApp** (2,408) | SwiftUI main window, editor, settings (9 tabs), onboarding/permissions, form panel, menu bar extra | |
| **keyloom CLI** (1,013) | 34 subcommand cases: snippets, folders, variables, counters, templates, exclusions, import/export, backup/restore, sync, doctor/repair, reload, agent | No pause/resume command. No XPC (see P3-6). |

## 2. Incomplete functionality

All of these are documented as not built:
- AX and clipboard insertion strategies (`Insertion.swift:9-11`).
- The search panel and global hotkey (ADR-8, `architecture.md:44`).
- Text Blaze import (`Importer.swift:105`).
- Tags, versions and usage stats (`architecture.md:164`).
- Sync bundle/epoch pruning (`sync.md:232-234`).
- Merging same-named folders across Macs (`sync.md:223-226`).

Undocumented or contradicted gaps:
- **Memory-pressure AST cache release** is claimed (`architecture.md:255`, and "bounded LRU" at `:84`) but **not implemented**. There is no `makeMemoryPressureSource` anywhere in `Sources/`. All enabled templates are compiled at reload into an unbounded dictionary (`main.swift:270-273`). See P3-6.
- **CLI → agent XPC** (`architecture.md:39`, "status/pause/expand") does not exist. The CLI doesn't link KeyloomIPC and finds the agent with `pgrep` (`KeyloomCLI/main.swift:206-214`).

## 3. Findings

Each row gives a file:line reference and a one-line fix.

### P1: major functionality or reliability

| ID | Finding | Evidence | Recommended fix |
|---|---|---|---|
| P1-1 | **Expansion is validated in one app only, and insertion posts large unpaced bursts.** This is a risk, not a confirmed defect. A 20,000-character body (up to 80,000 UTF-16 units) becomes about 4,000 chunks, so about 8,000 `CGEvent`s posted back-to-back on the main thread, all with virtual key 0 (`kVK_ANSI_A`) and a Unicode payload. Apps that read keycodes, or that drop or coalesce floods (terminals, Electron, remote desktops), are untested. Runtime evidence covers TextEdit only (`testing.md` "Outstanding"). | `Insertion.swift:23-40`; `ShortcutIndex.swift:125` (20-unit chunks); `Snippet.swift:82,88` | Before 1.0, run the compatibility matrix (browsers, Electron, Terminal/iTerm, Office) with long and multiline bodies. Add per-chunk pacing only if drops show up. |

### P2: significant usability or quality

| ID | Finding | Evidence | Recommended fix |
|---|---|---|---|
| P2-1 | **The main window's long-lived SQLite connection survives Restore, `doctor --repair` and Delete All Local Data.** Restore `rename(2)`s a new file over the live path. `SnippetLibrary` keeps its cached connection to the old inode, and its reload (triggered by the stamp change) re-reads through that same connection. Result: the window keeps showing the **pre-restore library**, and every later save fails with "attempt to write a readonly database" until the window is reopened. Reproduced with SQLite 3.45 (Python) using the same link-then-rename sequence. Writes fail loudly instead of being silently lost, so this is not P0/P1. Same for in-app Restore (`ArchiveTransfer.swift:97`), CLI `restore`/`repair` while the app is open, and Delete All with the window open. | `SnippetLibrary.swift:74-77` (cached `store`), `:95-97` (`reloadIfChanged` reuses it); `SnippetStore+Data.swift:200-208`; `KeyloomCLI/main.swift:617` | In `reloadIfChanged`/`reload`, close and reopen `store` when the stamp's device or inode changed, or open per operation as `ExclusionsModel` does (`DataServices.swift:155-160`). |
| P2-2 | **Delete All Local Data blocks the main thread for up to ~15 s.** It calls synchronous `AgentService.uninstall()` (SMAppService), `isLoaded`/`stop()`/`isRunning` (each a `launchctl` call with up to 5 s timeout), and a `Thread.sleep` loop of up to 5 s, all on `@MainActor`. This contradicts the CHANGELOG fix "launchctl calls … now run on one serial background queue". | `AppModel.swift:44-62`; `AppModel` is `@MainActor` (`:8`) | Run the stop-and-wait part through `AgentMonitor.offMain` and `await` it before `LocalData.erase`. |
| P2-3 | **The drag tile leaves a cached KeyloomAgent copy** in `~/Library/Caches/com.apple.SwiftUI.Drag-*` (documented P2). Likely root cause: `NSItemProvider(contentsOf:)` registers the bundle's *file contents*, which SwiftUI copies for the drag. | `PermissionsView.swift:132` | Drag a file-URL reference (`NSItemProvider(object: url as NSURL)`) instead, then confirm the cache folder stays empty. Hypothesis: not runtime-tested. |
| P2-4 | **KeyloomAgent has no unit-test target.** Keystroke handling, plain and template expansion, reload snapshot building, form submission and context resets live in top-level code over about 20 mutable globals (`engine`, `paused`, `typingGeneration`, `templates`, …). Only the pieces moved into KeyloomCore are tested (KeystrokeEngine, InsertionContext, PendingForm, CounterExposure). | `main.swift:20-46, 55-142, 266-290`; `Forms.swift:80-131`; no `KeyloomAgentTests` in `Package.swift` | Move the decision logic into a library type (for example `AgentRuntime` in KeyloomCore or a new `KeyloomAgentCore`) with injected tap, window and clipboard functions. Keep `main.swift` as glue and add tests. |
| P2-5 | **No long-run stability evidence.** The 30-minute idle run is outstanding. Every committed idle result is 60 s with 2 samples. Leak growth (including the libxpc 368 B allocation) is unmeasured over time. | `Benchmarks/results/idle-*.md` (for example `idle-20261207-020146.md`: "Duration: 60s"); `Scripts/measure-idle.sh:8` already defaults to 1800 s | Run `Scripts/measure-idle.sh` with its default, and `leaks` at start and end, before 1.0. |
| P2-6 | **macOS 27.3 permission UX limits.** No system prompt, no "Recently Requested" entry, a manual drag or "+" step, typing-pane names from third-party reports, and the typing deep link reuses the `Privacy_Accessibility` anchor. Fallbacks exist, but the first-run flow is fragile across macOS releases. | `AgentMonitor.swift:82-99`, `:593`; `background-agent.md` "Permission requests" | Keep the fallbacks, re-verify the pane names and anchor on every macOS release, and record the result in `testing.md`. |
| P2-7 | **The lifecycle depends on undocumented launchd/BTM behaviour and on parsing `launchctl print` text** (`runs =`, `state =`, `last exit reason = OS_REASON_`). Verified on macOS 27.3 only. A format change silently turns starts into `.unverified` errors. | `AgentService.swift:249-296`; ADR-9c | Add fixture tests from captured `launchctl print` output for each macOS version (the 11 existing spawn tests use synthetic text), and run `Scripts/validate-lifecycle.sh` on 14, 15 and 26. |
| P2-8 | **Sync has never run against a real provider.** iCloud "dataless" files, provider conflict copies, late delivery and the conflict UI are untested at runtime. The engine and crypto have unit tests only. | `FolderTransport.swift:82-93`; `testing.md` "Outstanding" | Do a two-Mac run (iCloud Drive and Syncthing) before calling sync stable. Until then, label it "experimental" in Settings → Sync. |

### P3: minor

| ID | Finding | Evidence | Recommended fix |
|---|---|---|---|
| P3-1 | **`keyloom agent start` reports success for an agent killed at spawn** (documented P3). When the identity is unchanged, reconcile returns `.upToDate` and `start()` returns only the `kickstart` status. | `AgentService.swift:338-344`; `KeyloomCLI/main.swift:705` | After kickstart, `await spawnCheck(label)` (already exists) and fail on `.rejected`. |
| P3-2 | **Three definitions of "agent running."** The CLI uses `pgrep -x KeyloomAgent`, which also matches the drag-cache copy, bench agents and `--diagnose` runs. The app uses notify state plus a SecCode check. AgentService uses `launchctl print`. Status and restore warnings can disagree. | `KeyloomCLI/main.swift:206-214`; `AgentMonitor.swift:277-294`; `AgentService.swift:334` | Make the CLI use `AgentService.isRunning` (launchd job state). |
| P3-3 | **Back-to-back counter templates can block each other for 200 ms.** Evaluation leaves a `BEGIN IMMEDIATE` transaction open until a later commit hop on the same serial queue. A second counter-template evaluation queued before that hop waits on the write lock (busy timeout 200 ms) ahead of the commit, then fails. | `main.swift:108-131` (commit re-queued on `templateQueue`), `:165-171` (`busyTimeoutMs: 200`) | Before opening a new counter transaction, discard any earlier one still open (its result is rejected anyway, because `typingGeneration` changed). |
| P3-4 | **Concurrency safety rests on convention.** The package uses tools 5.10 (Swift 5 mode). The probe with `-swift-version 6`: Core, Update, IPC and Service compile clean. Templates has **4 errors** (non-Sendable `static let` registries), which block every downstream target. Agent globals are main-thread by comment only. | `TemplateCompiler.swift:141,154,156`; `TemplateEvaluator.swift:94`; `Package.swift:1` | Make those statics Sendable, then enable `.swiftLanguageMode(.v6)` per target, starting with the already-clean ones. |
| P3-5 | **Blocking `launchctl` calls run on the Swift concurrency pool**, and reconcile bypasses the app's serial service queue (documented open B5-2). `spawnCheck` loops synchronously for up to 3 s with 5 s timeouts per call inside `async` functions. | `AgentService.swift:249-282, 381-414`; `AgentMonitor.swift:347` vs `:505` | Route `reconcile` and `verifyLoginStart` through `AgentMonitor.offMain` (serial queue). |
| P3-6 | **Documentation drift against the code:** (a) memory-pressure AST release and "bounded LRU" aren't implemented (`architecture.md:84,255`); (b) ADR-1 says `KeepAlive SuccessfulExit=false`, but the plist uses `Crashed=true` (`architecture.md:71` vs `Configuration/com.keyloom.agent.plist`), and the plist matches the lifecycle table; (c) the diagram shows CLI→agent XPC (`architecture.md:39`), which doesn't exist; (d) B5-1 says waiting for the agent to exit "isn't implemented", but `AppModel.swift:57-59` waits up to 5 s; (e) ADR-4 says the agent "never writes", but its read-write open can create and migrate the database. | as listed | Correct the docs. These are the docs the audit was told not to trust. |
| P3-7 | **CI gaps.** The runner (`macos-15`, Swift 6.1.2) is older than the local toolchain (6.4.2 here). This already caused one type-check-timeout fix (`48eae57`, 3 files). CI doesn't run `Scripts/test-cli.sh` (210 checks), doesn't assemble or sign a bundle, and doesn't fail on warnings. | `.github/workflows/build.yml:20,42-47`; `testing.md:36` | Add a `Scripts/test-cli.sh` step. Move to a runner whose Xcode matches local, or compile locally with `-Xfrontend -warn-long-expression-type-checking=200`. |
| P3-8 | **Unbounded sync growth.** Bundles, device folders, key epochs and journal rows are never pruned. Each run lists the whole `bundles/` directory. Documented. | `FolderTransport.swift:60-70`; `sync.md:232-234` | Document the expected size per 1,000 edits. Later, prune bundles that every peer has acknowledged. |
| P3-9 | **Accessibility is unverified at runtime.** Code-level labels exist on icon-only controls (`FormWindow.swift:153-154`, `SettingsView.swift:87-88,139-140`, `MainWindow.swift:346-360`, `PermissionsView.swift:72,134`). `OnboardingView`, `MenuBarContent`, `ExamplesGallery` and `ArchiveTransfer` have no accessibility modifiers (text controls, probably fine). The drag tile is mouse-only; the "+" route exists only as help text. No VoiceOver or Full Keyboard Access pass has been run. | as listed; `testing.md` "Outstanding: UI" | Do one VoiceOver and keyboard-only pass. Add a "Copy agent path" or "Reveal in Finder" button next to the drag tile. |
| P3-10 | **Support-folder paths and marker names are duplicated** across 6 sites in 5 modules, so a path change can silently desynchronise the agent, app, CLI and service. | `SnippetStore.swift:38-39`; `main.swift:38,463`; `AgentService.swift:355`; `AgentMonitor.swift:298`; `DataServices.swift:173`; marker names at `AgentService.swift:360-364`, `main.swift:39,508` | Add one `KeyloomPaths` enum in KeyloomCore. This also helps Phase 10. |

### P4: optional

| ID | Finding | Evidence | Recommended fix |
|---|---|---|---|
| P4-1 | Compiler warnings: an unused `texts` variable (the only release-build warning), an unnecessary `try`, and main-actor isolation warnings that become errors in Swift 6. | `TemplateFields.swift:184-190`; `MaliciousPayloadTests.swift:90`; `UpdateChannelTests.swift:32-33` | Delete `texts`. Mark the test `@MainActor`. |
| P4-2 | Stale debt comment: "add an AXIsProcessTrusted() check in Phase 3". Phase 3 has shipped, and AX is deliberately not built. | `main.swift:242` | Reword to "when AX insertion is added". |
| P4-3 | `formTargetPID` isn't cleared when a pending form expires, so every later event pays one comparison and can bump `formGeneration`. Harmless. | `Forms.swift:36,61,69-73` | Clear it in `pendingFormRequest()` when `pending` is nil. |
| P4-4 | One-time 368 B `OS_xpc_rich_error` leak in libxpc (documented). No Keyloom frames. | `testing.md` "Known defects" | Accept. Re-check growth in the 30-minute run (P2-5). |
| P4-5 | Update checks use `URLSession.shared` (shared cache and cookies, default 60 s timeouts). | `UpdateChecker.swift:230,239` | Use an ephemeral session with explicit request and resource timeouts. |
| P4-6 | Multi-type files. `AgentMonitor.swift` (727 lines) also holds `AgentClient`, `AgentIdentity`, `SystemSettingsLink` and `ResumeOnce`. `SnippetStore.swift` (927) inlines a 120-line schema. `KeyloomCLI/main.swift` (795) has every command. | line counts above | Split by type when next touched. No behaviour change. |
| P4-7 | In degraded mode the agent writes a stderr line on every match. launchd discards it. | `main.swift:213-214` | Keep only the `log.notice`. |
| P4-8 | Operational: the CLI has no `pause`/`resume`. The beta manifest expires 2027-03-07. | CLI help `main.swift:21-80`; `docs/releases/1.0.0-beta.1.md:77` | Add `keyloom agent pause|resume` via launchd plus a marker or XPC. Put the manifest renewal on the release calendar. |

### Previously documented unresolved defects (cross-reference)

| Documented as | Status in code | Mapped to |
|---|---|---|
| P2: drag-tile cache copy | Still present (`PermissionsView.swift:132`); likely root cause identified | P2-3 |
| P3: `agent start` success for an immediately killed agent | Still present; root cause at `AgentService.swift:338-344` | P3-1 |
| P3: 368 B libxpc leak | Apple frames, no action possible in code | P4-4 |
| 30-minute idle run outstanding | Still outstanding | P2-5 |
| macOS 27.3 permission UX limits | Inherent to the platform; mitigated | P2-6 |

## 4. Technical debt ledger (`shortcut:` comments)

8 `shortcut:` comments and one `TODO` were found. No `FIXME`, `XXX` or `HACK`.

| Location | Limit | Assessment |
|---|---|---|
| `KeyloomCore/ShortcutIndex.swift:5` | Bodies held in memory | Measured 14 MB at 10k snippets. Fine. |
| `KeyloomCore/KeystrokeEngine.swift:85` | One-entry pid cache for exclusions | Fine. |
| `KeyloomAgent/main.swift:206` | CGEvent insertion only | Tied to P1-1. |
| `KeyloomAgent/main.swift:242` | AX check "in Phase 3" | Stale (P4-2). |
| `KeyloomService/AgentService.swift:102` | A still-running starter can start the agent after the check | Acceptable. |
| `KeyloomApp/MainWindow.swift:256` | Rebase assumes one revision step | Acceptable. |
| `KeyloomAppModel/UpdateChecker.swift:151` | Reads at most 150 releases | Fine for years. |
| `Scripts/bundle-app.sh:26` | `KEYLOOM_SCRATCH` must not contain spaces | Fine. |
| `KeyloomMigration/Importer.swift:105` (TODO) | Text Blaze needs a real sample | Correct: don't guess. |

## 5. Architecture, complexity, reliability, memory, consistency

**Architectural weaknesses**
- The agent is a script-style `main.swift` with global state (P2-4).
- Lifecycle correctness rests on undocumented OS behaviour (P2-7).
- "Is the agent running" has three sources of truth (P3-2).
- Path constants are duplicated (P3-10).
- Strengths worth keeping:
  - The agent never links networking, Sync, Migration, Update or Service (verified in `Package.swift:25`).
  - The agent holds no database handle while idle (`main.swift:266-268`).
  - Reloads are coalesced and stamp-gated (`main.swift:325-349`).

**Unnecessary complexity**
- Little. Longest functions: `SyncCommands.swift:104` (115 lines), `SyncSettingsView.body` (89), `SnippetEditor.body` (87), `Espanso.candidates` (79), `MainWindow.body` (79). Everything else is under 66 lines.
- Largest files: `SnippetStore.swift` 927, `KeyloomCLI/main.swift` 795, `AgentMonitor.swift` 727, `main.swift` (agent) 593.

**Reliability**
- Covered in P1-1, P2-1, P2-2, P2-7, P3-1 and P3-3.
- Good patterns seen:
  - Bounded waits everywhere (`AgentService.swift:173-187, 226-241`).
  - Resume-once continuations (`AgentMonitor.swift:716-727`).
  - The last valid index is kept on a failed reload (`main.swift:341-345`).

**Memory management**
- No retain cycles found. Escaping closures and dispatch handlers capture `[weak self]`: `SnippetLibrary.swift:56`, `AgentMonitor.swift:48,307,486`, `FormSession.swift:200,220`, `SyncCoordinator.swift:163,173,195`, `FolderTransport.swift:146`, `FormWindow.swift:183-184`.
- Strong captures that remain are in app-lifetime singletons (`AgentMonitor.setStartAtLogin`, `AppModel.shared`).
- Notify tokens in `AgentMonitor`/`FormCoordinator` are never cancelled. They are app-lifetime, so this is not a leak.
- No unbounded caches:
  - `SnippetStore.statements` is keyed by constant SQL.
  - The agent's template dictionary scales with the library (P3-6a).
  - The `CGEventSource` reuse fixes an earlier per-expansion leak (`Insertion.swift:19-21`).

**Inconsistent behaviour**
- Agent status (P3-2).
- Pause is available in the app but not the CLI (P4-8).
- SHA-256 via CommonCrypto in Storage (`SnippetStore+Sync.swift:266-267`) but CryptoKit everywhere else.

**Missing edge cases**
- Restore or repair with the app open (P2-1).
- Concurrent counter templates (P3-3).
- Expired form target (P4-3).
- Large and multiline insertion in non-TextEdit apps (P1-1).
- iCloud dataless files (P2-8).

**Maintainability**
- Good: consistent comments explain the *why*, invariants are tied to security IDs, there are no dependencies, and the scripts are documented.
- Risks: the agent globals (P2-4), Swift 5 mode (P3-4) and docs drift (P3-6).

## 6. Test coverage

Re-run results: `Scripts/test.sh` gave **391 passed in 8 runs**, and `Scripts/test-cli.sh` gave **210 ok, 0 FAIL**. Both match `testing.md`.

| Test target | @Test count | Test lines | Covers | Source lines |
|---|---|---|---|---|
| KeyloomCoreTests | 67 | 838 | Core | 753 |
| KeyloomTemplatesTests | 40 (incl. 100k-case fuzz) | 815 | Templates | 1,429 |
| KeyloomStorageTests | 65 | 1,464 | Storage | 1,813 |
| KeyloomSyncTests | 43 | 1,266 | Sync + Storage sync | 834 |
| KeyloomMigrationTests | 28 | 530 | Migration | 900 |
| KeyloomUpdateTests | 23 | 385 | Update | 275 |
| KeyloomIPCTests | 14 | 215 | IPC payload hardening | 187 |
| KeyloomAppModelTests | 111 | 1,706 | AppModel; **Service** via `AgentLifecycleTests` (28) | 2,295 (+415) |
| *(none)* | 0 | – | **KeyloomAgent** | 875 |
| *(none)* | 0 | – | **KeyloomApp** (SwiftUI) | 2,408 |
| `Scripts/test-cli.sh` | 210 checks | 325 | **keyloom CLI** end to end | 1,013 |

Untested paths that matter:
- The agent's `handleKeyDown`, `expandTemplate`, `loadIndex`, `submitPendingForm`, `SystemEvents` and `CGEventInsertion`.
- `SnippetLibrary` with a replaced file (P2-1).
- `AppModel.deleteAllLocalData` beyond its fakes.
- Real `launchctl print` formats (P2-7).
- `KeychainKeyStore` (documented in `sync.md:235-240`).
- `UpdateChecker` against the live GitHub API.

## 7. CI health

- `build.yml` runs a debug build with tests, a release build and `swift test` on `macos-15`. The workflow token is read-only. Checkout is manual because the repository uses SHA-256 object IDs.
- **History:** one CI-only break, Swift 6.1 type-checker timeouts on long chained expressions, fixed in `48eae57` (Bench `main.swift`, `DataIntegrityStorageTests.swift`, `DataIntegrityTests.swift`). It is documented as a toolchain gap (`testing.md:36`).
- **Today:** the toolchain mismatch persists (CI 6.1.2 vs local 6.4.2). The CLI e2e suite and bundle assembly are not in CI, and warnings don't fail the build (P3-7).

---

## Phase 10: Cross-platform readiness

The aim is low-cost hygiene that keeps portable code portable. No rewrites, no Rust, no cross-platform UI.

| Module | Platform-neutral? | macOS-specific dependencies (evidence) |
|---|---|---|
| KeyloomCore | **Almost** | `Darwin.read`/`Darwin.write` qualifiers in `AgentStatus.swift:54,68`; `flock` is POSIX. Swift 6 clean. |
| KeyloomTemplates | **Yes** | Foundation only. The clipboard, counters and snippets are injected closures. |
| KeyloomMigration | **Yes** | Foundation only (`PropertyListSerialization` exists in swift-corelibs-foundation). |
| KeyloomUpdate | **Logic yes, crypto no** | CryptoKit (`KeyloomUpdate.swift:104,151`). swift-crypto is API-compatible but would add a dependency. |
| KeyloomStorage | **Mostly** | `import SQLite3` (Apple module); Darwin `notify` (`ChangeNotification.swift`); CommonCrypto `CC_SHA256` (`SnippetStore+Sync.swift:266-267`); `st_mtimespec` (`SnippetStore.swift:183`); `~/Library/Application Support` (`:38-39`). The schema and SQL are portable. |
| KeyloomSync | **Partly** | CryptoKit; Apple Compression **LZFSE inside the v1 wire format** (`SyncCrypto.swift:270,283`; flag bit in `sync.md:64-73`); Keychain, already behind the `SyncKeyStore` protocol; DispatchSource vnode watchers, behind the `SyncTransport` protocol. |
| KeyloomIPC, KeyloomService, KeyloomAgent, KeyloomAppModel, KeyloomApp | **No (by design)** | NSXPC/Security, SMAppService/launchctl, CGEventTap/TIS/IOKit, AppKit/SwiftUI. |
| keyloom CLI | Partly | Depends on Service and notify. Snippet commands are portable through Storage. |

Low-cost recommendations, in order:
1. **Keep the neutral modules neutral.** Add a Linux CI job that builds only `KeyloomCore`, `KeyloomTemplates` and `KeyloomMigration` in a `swift:6.1` container. It's cheap and catches drift.
2. Drop the `Darwin.` qualifiers in Core (or use `#if canImport(Darwin)`).
3. **Centralise paths** in a `KeyloomPaths` type in Core (same as P3-10), with one platform switch.
4. Replace `CC_SHA256` with CryptoKit's `SHA256`. It's already used everywhere else, so one crypto API remains, which maps 1:1 to swift-crypto.
5. Move `ChangeNotification` (Darwin notify) out of Storage into the agent, app and CLI layer, or put it behind a tiny protocol, so Storage depends only on SQLite.
6. Wrap the `stat` field access (`st_mtimespec`) in a small helper that is easy to swap per platform.
7. **Freeze the portable contracts:** the SQLite schema v3, the template language (`templates.md`) and the sync wire format (`sync.md`). In the sync spec, note that readers must support LZFSE (an open-source reference implementation exists). Writers may send uncompressed bundles (flag bit 0 = 0). Consider a zlib flag for a future v2.

These touch at most a few dozen lines. They don't change macOS behaviour, and they would let a future non-macOS client reuse Core, Templates, Migration, most of Storage and the Sync engine.
