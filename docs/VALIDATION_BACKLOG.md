# Validation backlog

Development is feature-first (see ARCHITECTURE.md §12): Phases 2–9 build the application, and **Phase 10 is one coordinated validation campaign**. Every test deferred until then is listed here, with what it must show. Nothing in this file has been validated unless its status says so.

Status values:
- **Open:** not run.
- **Unit-tested:** logic covered by automated tests; not run on the real agent with permissions.
- **Measured (old build):** run once on an earlier binary (results in docs/BENCHMARKS.md); must be repeated on the release candidate.
- **Done:** validated on the release candidate.

Permissions: **IM** = Input Monitoring, **PE** = PostEvent (both for the agent; the bench harness needs its own pair). "Bench" means `KeyloomBench.app` driving TextEdit.

Raw results so far: docs/BENCHMARKS.md (Phase 0 §§1–10, Phase 1 §11).

## Phase 0 — matcher and minimal agent (carried forward)

| ID | Test | Expected → acceptance | Permissions | Known risks | Existing regression tests | Source files | Status |
|---|---|---|---|---|---|---|---|
| P0-1 | App compatibility matrix: Safari/Chrome textareas, Notes, Mail, VS Code, Terminal, Slack (single-line, multiline, Unicode, delimiter) | Correct text in every app → 100 % or a documented per-app strategy | IM, PE, manual | Electron/terminals handle synthetic backspace/Unicode differently | none (manual) | `Sources/KeyloomAgent/main.swift` (`expand`) | Open |
| P0-2 | Password field / Secure Input | No keystrokes seen, no expansion → 0 expansions | IM, manual | macOS normally withholds events; the agent also resets on `IsSecureEventInputEnabled()` | none | `Sources/KeyloomAgent/main.swift` (`handleKeyDown`) | Open |
| P0-3 | Non-US layout (e.g. German, `/` = ⇧7), dead keys (⌥e e) | Layout-produced characters match; dead keys reset conservatively → documented behaviour holds | IM, PE, manual | dead-key composition yields length-0 events | `ShortcutIndexTests` (buffer only) | `handleKeyDown` | Open |
| P0-4 | IME active (Japanese Romaji, Chinese Pinyin) | No expansion from raw keys the IME consumes → 0 unintended expansions | IM, PE, manual | **known gap** until Phase 8 adds an input-source guard | none | `handleKeyDown` | Open (known gap) |
| P0-5 | Sleep/wake, fast user switching, screen lock | Tap re-enabled, buffer reset, expansion works after wake → works without restart | IM, PE, manual | tap disabled by the system | none | `callback` (`tapDisabledBy…`) | Open |
| P0-6 | Revoke PostEvent while running (degraded mode) | Matches detected, nothing typed, stderr notice; re-grant works without relaunch | IM, PE toggled, manual | – | none | `expand` | Open |
| P0-7 | Switching apps during an expansion | No text lands in the wrong app → 0 misdirected insertions (Phase 3 focus check) | IM, PE, manual | no focus validation before insertion yet | none | `expand` | Open |
| P0-8 | Energy in watts | Idle and active energy per process → report only; no claim without this | root (`sudo powermetrics`) | top's POWER is relative | none | – | Open |
| P0-9 | Multi-hour / multi-day stability | No crash, no growth over ≥ 8 h of normal use → flat footprint, 0 leaks | IM, PE | – | none | – | Open |
| P0-10 | Disk writes by the agent | No writes except stderr → 0 agent file writes (`fs_usage`) | root | static check only so far | none | – | Open (static check passed) |

## Phase 1 — persistent snippet engine

Phase 1 is **implementation complete; validation deferred.** The integration run on agent `4ee7a9d2…` found one defect, missed expansions when a reload lands mid-shortcut. It was fixed in `KeystrokeEngine` and unit-tested, but the fixed agent (`f28b6437…`) has never run with permissions.

| ID | Test | Expected → acceptance | Permissions | Known risks | Existing regression tests | Source files | Status |
|---|---|---|---|---|---|---|---|
| P1-1 | Reload during typing, real agent: `Scripts/bench-reload-storm.sh 500 0.1`, then 5,000 at intervals 1 s, 0.2 s, 0.1 s, back-to-back | 0 missed, 0 unintended, 0 recursion at every rate | IM, PE (agent + bench) | the old build missed 4/500 at ~10 reloads/s | `KeystrokeEngineTests` (14 tests) | `Sources/KeyloomCore/KeystrokeEngine.swift`, agent `install` | Unit-tested |
| P1-2 | Matching snippet changes mid-typing (edit, delete/disable, rename, trigger change) | Behaviour exactly as in docs/PHASE1.md "Reload during typing" | IM, PE | – | `KeystrokeEngineTests` | same | Unit-tested |
| P1-3 | Notification flood: ≥ 10,000 `com.keyloom.snippets.changed` posts in a tight loop on an unchanged database | 0 database reads (no "index #" log lines), agent CPU bounded and back to 0 % afterwards, expansions still work | IM | unauthenticated notification | `fileStampChangesOnEveryWriteAndNotOtherwise` | agent `requestReload`, `SnippetStore.fileStamp` | Unit-tested |
| P1-4 | All 13 bench edge cases with the corrected recursion grading | 13/13 PASS | IM, PE | – | bench source | `Benchmarks/KeyloomBench/main.swift` | Open (old bench: 12/13 + false positive) |
| P1-5 | Dataset scaling 10/100/1k/10k: startup, index load, reload, DB size, footprint, RSS, p50–max | p95 < 20 ms; < 10 MiB at 1k (10k reported) | IM, PE | – | `matchingScalesTo100kSnippets`, `indexLoadAt10kSnippetsIsFast` | `Scripts/bench-dataset.sh` | Measured (old build) |
| P1-6 | 10,000-expansion stress on the 1k dataset with checkpoints; `leaks`, `heap`, `vmmap` | 100 %, flat after warm-up, 0 leaks | IM, PE | single 22.5 ms sample seen once | – | `Scripts/bench-expansion.sh` | Measured (old build) |
| P1-7 | 30-min uninterrupted idle | 0.000 % CPU, 0 idle wakeups, no DB fd | IM | old build: +0.11 s CPU time, cause undetermined | – | `Scripts/measure-idle.sh` | Measured (old build) |
| P1-8 | Restart persistence and live reload after restart | Snippets persist; CLI change applies without restart | IM, PE | – | `persistsAcrossReopen` | agent startup | Measured (old build) |
| P1-9 | App-switch reset via `eventTargetUnixProcessID` (type `/k`, focus another app by script, type `l`) | No expansion | IM, PE, manual | the field may be 0 at the session tap, in which case the reset never fires (fail-safe) | `appSwitchDuringReloadStillResets` (engine only) | `KeystrokeEngine.target`, `handleKeyDown` | Open |
| P1-10 | Failed reload and repair on the real agent | Last index kept; repair keeps the damaged file; reload after repair | IM, PE | rows on damaged pages are lost | `corruptDatabaseIsDetectedAndSalvageable`, CLI checks | agent `requestReload`, CLI `doctor` | Measured (old build) |
| P1-11 | Security checks: concurrent CLI writers, invalid imports, isolation, no network (`nm`, `lsof`, `nettop`), no persisted keystroke logs | As in BENCHMARKS.md §11.4.5 | IM | same-user processes can write the DB / post notifications (documented limitation) | storage concurrency/import tests, `Scripts/test-cli.sh` | Storage, CLI | Measured (old build) |
| P1-12 | Manual checklist in docs/PHASE1.md (per-app `/kl`, `/ml`, `;café`, `brb␣`, live add) | All ✅ or documented | IM, PE, manual | – | – | – | Open |
| P1-13 | Investigate the 22.5 ms max-latency sample and the +0.11 s idle CPU time | Explained or not reproduced | IM, PE | – | – | – | Open |

## Phase 2 — agent lifecycle

Implementation complete; nothing below has run on hardware. Source: `Configuration/com.keyloom.agent.plist`, `Sources/KeyloomService/AgentService.swift`, `Sources/KeyloomApp/main.swift`, `Sources/KeyloomCore/InstanceLock.swift`, agent `main.swift`, `Scripts/bundle-app.sh`.

| ID | Test | Expected → acceptance | Permissions | Known risks | Existing regression tests | Source files | Status |
|---|---|---|---|---|---|---|---|
| P2-1 | Open Keyloom.app on a clean account: registration, Login Items approval prompt, agent starts | Agent running within 2 s of approval; appears as "Keyloom" in Login Items | Login Items approval, IM, PE | ad-hoc builds may behave differently from signed ones in Login Items | `appBundleConfigurationIsConsistent` | KeyloomApp, AgentService | Open |
| P2-2 | Log out and in / reboot | Agent running after login without opening the app | IM, PE | – | `launchAgentRestartsOnlyAfterCrashes` | plist | Open |
| P2-3 | `kill -9` / `kill -SEGV` the agent | Restarted by launchd within ~10 s; expands again | IM, PE | throttle may delay restart | same | plist | Open |
| P2-4 | `keyloom agent stop`, logout, `kill -TERM` | Clean exit 0 (unified log "shutting down"), not restarted; `agent start` brings it back | IM | an expansion mid-post when SIGTERM arrives | none (signal path untested) | agent signal sources | Open |
| P2-5 | Start without Input Monitoring | Exit 77, **no** restarts (no repeated launches in `log show`); after the grant, opening Keyloom.app starts it | IM revoked | – | plist test | agent gate, KeyloomApp | Open |
| P2-6 | Second instance (`open -n` the agent while the login agent runs; bench-dataset while enabled) | Second exits 0; never two expansions per shortcut | IM, PE | the lock is in the real Application Support even with `KEYLOOM_DB` | `secondInstanceLockIsRefusedUntilTheFirstIsReleased` | InstanceLock | Unit-tested |
| P2-7 | Grants survive a rebuild with the Apple Development certificate | After `bundle-app.sh`, the agent still listens/posts without re-granting | IM, PE | needs the certificate (not yet created) | – | `Scripts/sign-id.sh` | Open |
| P2-8 | Idle cost of the login-item agent (launchd-started, `ProcessType Interactive`) | Same as the Phase 1 budgets: 0.000 % CPU, 0 wakeups, < 10 MiB at 1k | IM | – | – | plist | Open |
| P2-9 | Disable at login | `unregister` stops the agent; not started at next login | – | – | – | AgentService | Open |
| P2-10 | Crash-loop guard: make the agent crash after the permission gate (debug build with a forced trap) while installed | 5th launchd start within 120 s exits 0, `agent-crash-loop` exists, no further launches in `log show`; `keyloom agent start` clears it and retries | IM | relies on `KEYLOOM_LAUNCHD_JOB` from the plist's `EnvironmentVariables` (documented key; *verify* it reaches SMAppService jobs) | `StartHistoryTests` | `StartHistory.swift`, agent, `AgentService` | Unit-tested |

## Phase 3 — native app and app ↔ agent IPC

Implementation complete; the app has never been launched. Source: `Sources/KeyloomApp/*`, `Sources/KeyloomIPC/AgentXPC.swift`, agent `main.swift` (XPC, pause, status), `Configuration/com.keyloom.agent.plist` (`MachServices`).

| ID | Test | Expected → acceptance | Permissions | Known risks | Existing regression tests | Source files | Status |
|---|---|---|---|---|---|---|---|
| P3-1 | First launch: onboarding opens over the main window; each step's status reflects reality; the start-at-login choice is respected (on → login item; off → one-off start, Pause disabled with an explanation) | Flow completes, no unexpected prompts, Input Monitoring prompt at most once | IM, PE, Login Items | deep-link pane IDs may differ on macOS 27 | – | `OnboardingView.swift`, `AgentMonitor.swift` | Open |
| P3-2 | Snippet CRUD in the UI: create, edit, duplicate (asks for a new shortcut), delete, enable/disable, folders (new in folder, rename, remove), multiline, Unicode/emoji; the agent picks up every change without a restart | Correct data in the DB (`keyloom list`); expansion follows | IM, PE | – | storage + core tests | `MainWindow.swift`, `SnippetEditor.swift`, `SnippetLibrary.swift`, `EditorModel.swift` | Open |
| P3-3 | Validation and conflict messages match what the store enforces (save never fails with a message the editor didn't show), including the immediate-suffix rule | 0 mismatches | – | – | `conflictDetection`, `validationLimits` | `EditorModel.swift` | Open |
| P3-4 | Unsaved-change protection: selection change, new, duplicate, quit, window close (draft restored on reopen); concurrent CLI edit gives a "changed elsewhere" message, not an overwrite | No silent data loss | – | – | `optimisticConcurrencyDetectsLostUpdates` | `MainWindow.swift`, `EditorModel.swift`, `AppDelegate` | Open |
| P3-5 | Menu bar: status updates on start/stop/pause/crash (kill -9) without polling; Pause/Resume; Quit leaves the agent running; Stop asks first | Status correct within one event; agent unaffected by Quit | IM | pid reuse edge case | `agentStatusRoundTripsThroughNotifyState` | `MenuBarContent.swift`, `AgentMonitor.swift` | Open |
| P3-6 | XPC caller validation: a different binary (ad-hoc, any identifier) connecting to `com.keyloom.agent.xpc` is rejected; >4 concurrent connections refused; a stopped agent is never launched by the app's status checks | Rejected / refused / not launched | – | designated requirement of ad-hoc code = CDHash (*verify*) | – | agent `AppCommandService`, `AgentClient` | Open |
| P3-7 | Import/export from Settings: dry-run validation, confirmation, all-or-nothing, export 0600 | As the CLI | – | – | `importIsAllOrNothing`, CLI checks | `ArchiveTransfer.swift` | Open |
| P3-8 | Resource use: agent idle CPU/wakeups/footprint with the XPC listener + Security linked (vs Phase 1); app footprint with the window open and menu-bar-only; window close releases the library (heap drops) | Agent budgets unchanged (< 0.1 %, 0 wakeups, < 10 MiB at 1k); app numbers recorded | IM | Security.framework load cost | – | – | Open |
| P3-9 | Accessibility: VoiceOver labels, full keyboard navigation, contrast in light and dark mode, Dynamic Type where applicable | WCAG-style audit passes or issues filed | – | – | – | all views | Open |
| P3-10 | Open Keyloom at login (`SMAppService.mainApp`) starts menu-bar-only, without the main window | No window at login | – | `keyAELaunchedAsLogInItem` detection | – | `AppDelegate` | Open |

### Phase 3 follow-ups (done in the Phase 4 round)

| ID | Test | Expected → acceptance | Permissions | Known risks | Existing regression tests | Source files | Status |
|---|---|---|---|---|---|---|---|
| P3-11 | Two-job lifecycle: login start off → no agent after login; Start/Stop/Restart and Pause work; login start on → agent at login via `com.keyloom.agent.login`; turning it off leaves the agent job (XPC, crash restart) installed | Exactly as described; Login Items shows Keyloom entries | IM, PE, Login Items | `EnvironmentVariables` + `BundleProgram` for the login job (*verify*); approval prompts for two jobs | `loginStarterRunsOnceAndOnlyStartsTheAgent`, `launchAgentRestartsOnlyAfterCrashes` | `com.keyloom.agent*.plist`, `AgentService`, CLI login-start path | Open |
| P3-12 | Pause persists: pause, restart the agent (and reboot) → still paused; resume clears it | Persisted | IM | – | – | agent `setPaused`, `AgentMonitor` | Open |
| P3-13 | Update path: replace Keyloom.app with a different build while the agent runs → the app detects the mismatch on the first XPC failure, restarts the agent once, then XPC works | One restart, no auth weakening | IM | `SecCodeCopyGuestWithAttributes` by pid (race-tolerant, used only to decide a restart) | – | `AgentIPC.runningAgentMatches`, `AgentMonitor.recoverFromVersionMismatch` | Open |
| P3-14 | Phase 3 → 4 migration: a Mac with the Phase 3 single-job registration keeps starting at login after updating | Login start preserved once (`lifecycleVersion` 2) | Login Items | – | – | `AgentMonitor.migratePhase3Registration` | Open |
| P3-15 | Folder UI: create (incl. duplicate-name error), rename, delete (snippets to Unfiled), move via context menu and editor picker, empty folders listed; schema v1 database migrates on first open | Matches the store; no data loss | – | – | `foldersAreEntitiesThatCanBeEmptyRenamedAndDeleted`, `migrationFromV1KeepsSnippetsAndTurnsFolderNamesIntoFolders`, `libraryManagesPersistentFoldersAndFilters` | `MainWindow.swift`, `SnippetLibrary`, storage v2 | Unit-tested |
| P3-16 | Stale-connection handling: kill the agent mid-request, quit the app mid-request | App shows not running / times out after 2 s; no hang, no leaked connection | IM | – | – | `AgentClient`, agent `AppCommandService` | Open |

## Phase 4 — dynamic templates

Implementation complete; never run on hardware. Source: `Sources/KeyloomTemplates/*`, agent `expandTemplate`/`evaluateTemplate`/`readClipboardText`/`loadIndex`, `SnippetStore` (v2 counters/variables), `KeyloomAppModel/EditorModel.swift` (`TemplatePreview`), `KeyloomApp/SnippetEditor.swift`.

| ID | Test | Expected → acceptance | Permissions | Known risks | Existing regression tests | Source files | Status |
|---|---|---|---|---|---|---|---|
| P4-1 | Template expansion end to end in TextEdit: date, time, offset, zone, variables (set and default), transformations, random, UUID, nested snippets, counters, clipboard, cursor | Exact expected text; caret at the marker | IM, PE | – | `KeyloomTemplatesTests` (18) | agent, engine | Unit-tested |
| P4-2 | Failure safety: missing variable, empty clipboard without fallback, missing/circular snippet, output limit, locked database (hold `BEGIN IMMEDIATE` elsewhere > 200 ms) | Shortcut stays as typed, nothing erased, counter not consumed, reason in the unified log only | IM, PE | – | `failedEvaluationProducesNoOutputAndReportsTheCause`, `counterReservationsCommitOrRollBack` | `evaluateTemplate` | Unit-tested |
| P4-3 | Context safety: keep typing or click right after the shortcut while evaluation is slow (large nested template, contended counter) | Dropped, never typed into the wrong place; counter may show a gap, never a duplicate | IM, PE | fast typists may see drops on slow templates | – | `expandTemplate` | Open |
| P4-4 | Plain-text path unchanged: plain-snippet latency and allocations equal to Phase 1 (bench, 1k dataset), with 100 templates loaded | p95 unchanged within noise; no template code on the plain path | IM, PE | – | `ShortcutIndexTests` | `handleKeyDown` | Open |
| P4-5 | Cursor placement across apps (TextEdit, Notes, Safari/Chrome textarea, VS Code, Terminal) with multiline, emoji and combining characters | Caret at the marker, or a documented per-app limitation | IM, PE, manual | ← semantics differ per app | `unicodeAndCursorCountGraphemeClusters` | `expand(cursorLeft:)` | Open |
| P4-6 | Clipboard: text, image-only, empty, very large text; macOS pasteboard privacy prompts for background reads | Text used / fallback or clean failure; no prompts loop; nothing stored | IM, PE | pasteboard privacy rules on recent macOS (*verify*) | `clipboardIsReadOnlyWhenUsedAndAtMostOnce` | `readClipboardText` | Open |
| P4-7 | Counters: concurrent expansions from two quick shortcuts, agent restart in between, reset from Settings, corrupt database | Unique increasing values; reset → next is 1; corrupt DB → expansion fails, shortcut kept | IM, PE | – | `concurrentCounterReservationsNeverRepeat` | storage counters, agent | Unit-tested |
| P4-8 | Resource use with templates: agent footprint at 1k snippets incl. 100 templates, idle CPU/wakeups, binary 758 KB | Phase 1 budgets hold (< 10 MiB, 0.000 %, 0 wakeups) | IM | engine + compiled ASTs in memory | – | – | Open |
| P4-9 | Editor: highlighting, Insert at caret, errors with line/column, missing-reference warning, preview sample vs live (live reads the clipboard only when toggled), counters unchanged by preview | As described | – | `NSTextView` wrapper focus/undo behaviour | `templatePreviewHasNoSideEffectsAndSamplesTheClipboard`, `editorValidatesLikeTheStoreAndReportsConflicts` | `SnippetEditor.swift` | Unit-tested (models) |
| P4-10 | Fuzzing: 10⁵ random/mutated templates through compile + evaluate | No crash, hang or limit violation | – | – | – | engine | Open |
| P4-11 | Time zones and locales: non-Gregorian locale display, DST transitions with hour offsets | Documented behaviour (arithmetic in Gregorian calendar in the target zone) | – | – | `dateFormatsOffsetsAndTimeZones` | `formatDate` | Unit-tested (partial) |

## Phase 5 onward

Each phase adds its rows here when it lands. Phase 10 runs everything in this file on the release-candidate build, with a stable signing identity so that one grant covers the whole campaign.
