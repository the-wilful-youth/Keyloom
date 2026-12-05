# Keyloom — Architecture & Feasibility Audit

> Always available. Almost never consuming resources.

Status: **Phase 4** (dynamic templates) implemented; Phase 5 next after review. Phase 0 is tagged `phase0-validated`; Phase 1 is implementation complete, validation deferred (`docs/PHASE1.md`, `docs/VALIDATION_BACKLOG.md`). Development is feature-first: Phases 2–9 build, Phase 10 validates everything at once (§12). Things marked *verify* are assumptions that have not been tested on hardware yet.

---

## 1. Findings that shape everything

| # | Finding | Consequence |
|---|---|---|
| F1 | System-wide expansion needs a `CGEventTap`. Reading keys needs **Input Monitoring**; posting keys/AX needs **Accessibility**. Both are per-binary TCC grants, attributed to the *responsible* process. | The agent must be its own signed binary with a stable bundle ID, or a rebuild/re-sign (or a Terminal launch) changes who holds the grant. Onboarding has to explain both permissions. |
| F2 | When Secure Input is on (password fields, some terminals), macOS doesn't deliver keystrokes to taps. | Expansion can't work there. That's correct behaviour, so we show it in the UI instead of working around it. |
| F3 | A listen-only tap can't swallow or delay events. An active tap can, but macOS disables it if the callback is slow. | Use listen-only (ADR-2). After a match, delete the typed shortcut with synthetic backspaces. |
| F4 | `SMAppService.agent(plistName:)` (macOS 13+) needs the plist inside the app bundle at `Contents/Library/LaunchAgents`, and the app must be signed. | Phase 2 builds the final bundle layout: `Keyloom.app` with the agent embedded and its plist in `Contents/Library/LaunchAgents`, assembled by SwiftPM + scripts. Xcode 27.2 is installed; dev builds will use an Apple Development certificate (none created yet), so TCC grants survive rebuilds. |
| F5 | CloudKit needs the iCloud entitlement, a container and a provisioning profile, which means a **paid Apple Developer Program membership (US$99/yr)**. Developer ID notarisation needs the same membership. | Unsigned or ad-hoc builds run locally with sync off. Sync is a signed-build-only feature. |
| F6 | CloudKit push (`aps-environment`) belongs to an app bundle. A bare launchd executable doesn't get CloudKit pushes in a clean way. | Sync runs in the app process, not the agent (ADR-7). This also keeps the process that sees keystrokes off the network. |
| F7 | CloudKit private DB data is encrypted at rest by Apple. Fields in `encryptedValues` are end-to-end encrypted only when the user has Advanced Data Protection on. | We don't claim app-level E2EE unless the optional Keyloom key layer (§9) is on, and we document what that layer covers. |
| F8 | IMEs (Chinese/Japanese/Korean input) consume keyDowns. The tap sees raw Latin keys that never reach the document. | Pause matching while the input source is an IME (Phase 3, `TISCopyCurrentKeyboardInputSource`). Phase 0 doesn't handle this yet. |
| F9 | XCTest isn't available with Command Line Tools. Swift Testing is. | Tests use Swift Testing (`Scripts/test.sh` adds the framework path). We switch to XCTest only where we need `measure {}` or UI tests, which require Xcode anyway. |

## 2. Recommended architecture

```
┌────────────────────── user GUI session ───────────────────────┐
│                                                               │
│  KeyloomAgent (LaunchAgent, always on)       Keyloom.app       │
│  ├─ CGEventTap (listen-only)                 (on demand, quits)│
│  ├─ TypingBuffer (≤64 chars, RAM only)       ├─ SwiftUI 3-col  │
│  ├─ ShortcutIndex (immutable snapshot)       ├─ search NSPanel │
│  ├─ Template eval (cached ASTs)              ├─ input forms    │
│  ├─ Inserter (keys / AX / clipboard)         ├─ onboarding     │
│  ├─ SQLite read-only connection              ├─ SQLite writer  │
│  └─ XPC listener (code-sign checked) ◄──XPC──┤ CKSyncEngine    │
│        no network, no AppKit                 └─ menu bar*      │
│                                                               │
│  keyloom CLI ──XPC──► agent (status/pause/expand)              │
│              └─ SQLite writer for import/export                │
└───────────────────────────────────────────────────────────────┘
        ~/Library/Application Support/Keyloom/keyloom.sqlite (WAL)
```
\*menu bar placement is decided by measurement, see ADR-6.

### Module responsibilities

| Module | Responsibility | Depends on |
|---|---|---|
| `KeyloomCore` | Pure logic: `ShortcutIndex`, `TypingBuffer`, chunking, models. Foundation only. | — |
| `KeyloomTemplates` | Parser, AST, semantic validation, evaluator with injected context and limits, highlighting (docs/TEMPLATE_LANGUAGE.md). *Built in Phase 4.* | Core |
| `KeyloomAppModel` | Non-UI app state: agent monitor + XPC client, library, editor, template preview, archive service. *Built in Phase 4.* | Core, Storage, Templates, IPC, Service |
| `KeyloomStorage` | SQLite (system `libsqlite3`), migrations, DAOs, change journal. | Core |
| `KeyloomKeyboard` | Event tap lifecycle, key → buffer pipeline, secure-input/IME guards. | Core, CoreGraphics, Carbon.HIToolbox |
| `KeyloomExpansion` | Insertion strategies, clipboard save/restore, focus validation. | Core, ApplicationServices |
| `KeyloomIPC` | `NSXPCConnection` protocol + peer code-signing checks. | Core |
| `KeyloomSync` | `SyncProvider` protocol, CloudKit (`CKSyncEngine`) provider. | Storage |
| `KeyloomSecurity` | Keychain wrapper, CryptoKit AES-GCM envelope, key versioning. | Core |

Modules get split out of `KeyloomCore` only when a second target needs them. Phase 0 has just Core and the agent.

## 3. Architectural decision records

**ADR-1: Separate agent process, user LaunchAgent via SMAppService.**
The agent is a tiny executable registered with `SMAppService.agent(plistName: "com.keyloom.agent.plist")`. It has `KeepAlive` set to `SuccessfulExit=false` (restart on crash, not on a clean quit), `ProcessType=Interactive`, and `LimitLoadToSessionType=Aqua`. launchd's unique `Label` prevents duplicate instances. *Rejected:* a LaunchDaemon (root, wrong session, can't see the user's events), and a login-item GUI app (heavy, dies with the GUI).

**ADR-2: Listen-only session event tap.**
A slow callback can never stall the user's typing, and macOS has less reason to disable the tap. *Cost:* we can't stop the last shortcut key from reaching the app, so we delete it afterwards. Users may see the shortcut flash for a few ms. Delimiter mode ("expand after space") deletes and re-emits the delimiter the same way. *Revisit* only if measurements show flicker or race problems in common apps.

**ADR-3: Matching uses a hash map, probed once per distinct shortcut length.**
For each keystroke and each distinct length L (longest first), look up `suffix(L)` in `[String: Entry]`. The cost depends on the number of distinct lengths (realistically under 20), not the snippet count. Phase 0 test: mean below 100 µs per match against 100,000 snippets in a debug build. That is only an upper bound; the real p95 comes from the Phase 2 benchmark harness. A reverse trie is the fallback if the benchmarks show a problem. Rebuilding the index produces a new immutable value, swapped on the main thread, so it's atomic.

**ADR-4: SQLite through the system `libsqlite3`, with no third-party wrapper.**
It keeps the project at zero third-party dependencies. `KeyloomStorage/SnippetStore.swift` is a small wrapper (cached prepared statements, `BEGIN IMMEDIATE` transactions, `user_version` migrations, `quick_check`, salvage). *As built in Phase 1:*
- Rollback journal, not WAL. The only reader, the agent, reads for milliseconds at startup and on reload. The writer is the short-lived CLI.
- The agent opens a connection per reload and closes it, so it holds no file descriptor while idle. It opens read-write so SQLite can roll back a hot journal left by a crashed writer, but the agent never writes.
- Snippet bodies are held in the in-memory index, so a match does no I/O. This is measured: 4.2 MB footprint at 1k snippets, 14 MB at 10k. Fetching the body by id when a match fires is the documented upgrade if large libraries exceed the budget.
- Templates come later (parsed ASTs, bounded LRU).

**ADR-5: XPC for commands, Darwin notification for "index changed".**
*Phase 1 (built):* "Snippets changed" is `notify_post("com.keyloom.snippets.changed")`. It carries no data and isn't authenticated, so a spoofed post only causes a coalesced reload from the owner-only database. The agent publishes `(generation << 32) | count` with `notify_set_state` and posts `com.keyloom.agent.reloaded` after each swap. `keyloom status` and `reload --wait` read it; it's informational and spoofable.
*Phase 3 (built, docs/PHASE3.md):* commands (`status`, `setPaused`, `requestPostEventAccess`) go over NSXPC to the Mach service `com.keyloom.agent.xpc`, advertised in the LaunchAgent plist. The agent accepts only peers matching the **enclosing Keyloom.app's designated requirement** (its CDHash when ad-hoc; identifier + certificate when signed), at most 4 at a time. The app checks the embedded agent's requirement in return. Status is broadcast with `com.keyloom.agent.status` (pid + flags, informational). No TCP, no sockets on disk.

**ADR-6: The menu bar lives in the app, not the agent.** *(Decided in Phase 3.)*
Option A (an `NSStatusItem` in the agent) was rejected without measuring: it would pull AppKit into the process that sees keystrokes and break the GUI/agent separation. Chosen: a variant of C. Keyloom.app shows a `MenuBarExtra` and, by default, stays as a menu-bar-only app (no Dock icon) after its window closes. "Open Keyloom at login" (`SMAppService.mainApp`, off by default) puts it in the menu bar at login. With the app closed, there's no menu bar item and expansion keeps working; `keyloom agent status` remains the CLI fallback. The app's footprint is measured in Phase 10, not assumed.

**ADR-7: Sync only in the app process, never in the agent.**
The agent has no network code and, in signed builds, no network entitlement. That's a strong privacy property: the only process that sees keystrokes can't send them anywhere. *Cost:* remote changes arrive when the app next runs. Pushes from CloudKit can relaunch the app headlessly (*verify* in Phase 6). If that doesn't work, a sync helper is a separate small process, still not the agent.

**ADR-8: Interactive forms and the search panel live in the app, launched on demand.**
They need AppKit/SwiftUI. Keeping them in the app keeps the agent lean. Cold start is under 1 s (budget), and after that the app quits or idles out. Risk: the global hotkey (⌘⇧Space) needs to be registered by a resident process. Plan: Carbon `RegisterEventHotKey` in the agent (*verify* it fires without an `NSApplication` run loop). If it doesn't, the hotkey stays a listen-tap chord that the agent detects; the key still reaches the front app, so the default should be a chord that apps ignore.

**ADR-9: Swift Testing instead of XCTest for unit tests** (see F9).

## 4. Data flow (one expansion)

1. HID → WindowServer → session tap → `handleKeyDown` (main run loop, no I/O, no allocation besides `Character` appends).
2. Skip it if it's our own event (`eventSourceUserData` marker), Secure Input is on, a Cmd/Ctrl chord is held, or it's a dead key or control character. Caret-moving keys and mouse clicks reset the buffer.
3. `ShortcutIndex.match(buffer)`. On a hit, reset the buffer and `DispatchQueue.main.async` the expansion.
4. *(Phase 2+)* Load the body by ID, evaluate the cached AST. If the snippet has form fields, ask the app over XPC and wait.
5. *(Phase 3+)* Check the focused app's PID hasn't changed since the match. Pick a strategy: keys for ≤ 200 chars of plain text, clipboard for long or rich text, AX `kAXSelectedTextAttribute` where it's reliable.
6. Post backspaces × `shortcut.count` (counted in grapheme clusters), then the text in ≤ 20-UTF-16-unit chunks. Everything we post carries the marker.

**ADR-9: Two launchd jobs: the agent on demand, login start optional.** *(Phase 4.)* `com.keyloom.agent` has `RunAtLoad false`, the XPC Mach service and crash-only KeepAlive. It is registered once, so manual start, stop, pause and XPC work whether or not the user wants login start. `com.keyloom.agent.login` runs the bundled CLI once at login to `kickstart` the agent, and is registered only while "start at login" is on. Both use documented plist keys only (`EnvironmentVariables` markers instead of the undocumented `XPC_SERVICE_NAME`).

**ADR-10: Templates are an explicit per-snippet mode, compiled once, evaluated off the tap.** *(Phase 4.)* Plain snippets never touch the engine. Storage rejects invalid templates on write, and the agent compiles them at reload. A template match evaluates on a background queue and types only a complete result, only if no input happened meanwhile. The agent's single write path is counter reservation, inside a transaction that commits only on success. Details: docs/PHASE4.md, docs/TEMPLATE_LANGUAGE.md.

## 5. Process lifecycle

*As built in Phase 2 (`docs/PHASE2.md`).* Keyloom.app registers the embedded LaunchAgent with `SMAppService`; the agent bundle (`com.keyloom.agent`) is nested unchanged under `Contents/Library/LoginItems`.

| Event | Agent behaviour |
|---|---|
| Login | launchd starts it (registered + enabled). Startup: single-instance `flock`, permission gate, synchronous index load, tap. |
| Second instance | `flock` on `~/Library/Application Support/Keyloom/agent.lock` fails → exit 0 (not restarted). |
| Permission missing | No Input Monitoring: exit 77, **not restarted** (KeepAlive restarts crashes only), so no restart loop. Opening Keyloom.app or `keyloom agent start` starts it after the grant. No PostEvent: **degraded mode**: keep matching, skip insertion, re-check PostEvent on each match. `--diagnose` reports both without prompting. |
| Tap disabled by system | Re-enable inside the callback, reset the buffer. |
| Sleep / wake, fast user switch | The tap survives; the buffer resets on the next mouse/focus event (*verify*, backlog P0-5). |
| Snippets edited | Darwin notification → `lstat` (skip if unchanged) → rebuild the index and compile templates off the main thread → swap index + templates (typed characters kept). |
| Login | Only if the user turned on login start: the login job runs `keyloom` once, which kickstarts the agent job. Otherwise the agent starts on demand (Start in the app or CLI). |
| Paused | Persisted (`agent-paused`); a restarted agent stays paused. |
| Crash | launchd restarts it after a crash signal, throttled to one start per 10 s. No state to recover. After 5 launchd starts within 120 s the agent exits 0 and stays stopped (crash-loop guard) until the user starts it. |
| Stop (`keyloom agent stop`, logout, launchd) | SIGTERM → dispatch signal source → tap off, exit 0. Not restarted until login / start. |
| Disable at login | `SMAppService.unregister()` from Keyloom.app or the bundled CLI. |
| Uninstall | *(Phase 9)* App: "Remove Keyloom completely" → unregister + delete Application Support + Keychain items. Documented manual steps for drag-to-trash. |

## 6. Permissions & entitlements

| Item | Needed by | Notes |
|---|---|---|
| Input Monitoring (TCC ListenEvent) | agent | `CGRequestListenEventAccess()` |
| Accessibility (TCC PostEvent / AX) | agent | `CGRequestPostEventAccess()`, `AXIsProcessTrustedWithOptions` |
| Hardened Runtime | all | required for notarisation |
| App Sandbox | app: yes (*verify* SMAppService + sandbox). Agent: **attempt** sandbox with no network (*verify* that event taps and posting work sandboxed; Apple allows listen taps in sandbox since 10.15). |
| `com.apple.developer.icloud-container-identifiers`, `icloud-services=CloudKit`, `aps-environment` | app | needs the paid program + provisioning profile |
| `keychain-access-groups` | app, agent, CLI | shared group so all three read the sync key |
| Developer ID signing + notarisation | distribution | Paid program, **not used for now**: free identities (Apple Development, project self-signed, ad-hoc) per docs/DISTRIBUTION.md. Developer ID later needs no architectural change. |

## 7. Database schema

**As built (v1):** see `docs/PHASE1.md`. It has a single `snippets` table with a text `folder` column, UUID ids, revision, device id and tombstones, plus a `meta` table. The fuller schema below is the target for later phases (nested folders, tags, versions, sync tables), and migrations will move v1 toward it.


```sql
PRAGMA journal_mode = WAL; PRAGMA foreign_keys = ON; PRAGMA user_version = 1;

CREATE TABLE folders (
  id TEXT PRIMARY KEY,                 -- UUID
  parent_id TEXT REFERENCES folders(id) ON DELETE CASCADE,
  name TEXT NOT NULL, enabled INTEGER NOT NULL DEFAULT 1, sort_order INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,
  revision INTEGER NOT NULL DEFAULT 1, origin_device TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE snippets (
  id TEXT PRIMARY KEY,
  folder_id TEXT REFERENCES folders(id) ON DELETE SET NULL,
  title TEXT NOT NULL, shortcut TEXT NOT NULL, body TEXT NOT NULL,
  body_format TEXT NOT NULL DEFAULT 'plain',          -- plain | rtf | html
  expand_mode TEXT NOT NULL DEFAULT 'immediate',      -- immediate | delimiter
  case_sensitive INTEGER NOT NULL DEFAULT 1, priority INTEGER NOT NULL DEFAULT 0,
  enabled INTEGER NOT NULL DEFAULT 1, favourite INTEGER NOT NULL DEFAULT 0,
  template_ast BLOB,                                   -- validated, serialised at save time
  created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,
  revision INTEGER NOT NULL DEFAULT 1, origin_device TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX snippets_shortcut ON snippets(shortcut) WHERE deleted = 0;  -- agent index load
CREATE INDEX snippets_folder   ON snippets(folder_id);
CREATE VIRTUAL TABLE snippets_fts USING fts5(title, shortcut, body, content='snippets', content_rowid='rowid');

CREATE TABLE tags (id TEXT PRIMARY KEY, name TEXT NOT NULL UNIQUE COLLATE NOCASE,
  modified_at INTEGER NOT NULL, revision INTEGER NOT NULL DEFAULT 1, deleted INTEGER NOT NULL DEFAULT 0);
CREATE TABLE snippet_tags (snippet_id TEXT NOT NULL REFERENCES snippets(id) ON DELETE CASCADE,
  tag_id TEXT NOT NULL REFERENCES tags(id) ON DELETE CASCADE, PRIMARY KEY (snippet_id, tag_id));
CREATE TABLE snippet_versions (id TEXT PRIMARY KEY, snippet_id TEXT NOT NULL REFERENCES snippets(id) ON DELETE CASCADE,
  revision INTEGER NOT NULL, title TEXT NOT NULL, shortcut TEXT NOT NULL, body TEXT NOT NULL,
  created_at INTEGER NOT NULL, origin_device TEXT NOT NULL);
CREATE TABLE app_rules (id TEXT PRIMARY KEY, snippet_id TEXT REFERENCES snippets(id) ON DELETE CASCADE,
  folder_id TEXT REFERENCES folders(id) ON DELETE CASCADE, bundle_id TEXT NOT NULL,
  mode TEXT NOT NULL CHECK (mode IN ('allow','deny')),
  CHECK ((snippet_id IS NULL) <> (folder_id IS NULL)));
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL, synced INTEGER NOT NULL DEFAULT 0);
CREATE TABLE devices (id TEXT PRIMARY KEY, name TEXT NOT NULL, last_seen_at INTEGER, is_local INTEGER NOT NULL DEFAULT 0);
CREATE TABLE sync_outbox (seq INTEGER PRIMARY KEY AUTOINCREMENT, entity TEXT NOT NULL, entity_id TEXT NOT NULL,
  op TEXT NOT NULL CHECK (op IN ('upsert','delete')), enqueued_at INTEGER NOT NULL, attempts INTEGER NOT NULL DEFAULT 0);
CREATE TABLE sync_state (provider TEXT PRIMARY KEY, state BLOB, last_success_at INTEGER, last_error TEXT);
CREATE TABLE tombstones (entity TEXT NOT NULL, entity_id TEXT NOT NULL, deleted_at INTEGER NOT NULL,
  revision INTEGER NOT NULL, PRIMARY KEY (entity, entity_id));
CREATE TABLE usage_stats (snippet_id TEXT NOT NULL REFERENCES snippets(id) ON DELETE CASCADE,
  day INTEGER NOT NULL, count INTEGER NOT NULL, PRIMARY KEY (snippet_id, day));  -- counts only, never text
```
Triggers keep `snippets_fts` up to date and append to `sync_outbox` when sync is enabled. Usage counts accumulate in agent RAM and get sent to the app over XPC (the agent is read-only), at most once every 10 minutes and only while the app is running. Otherwise they're dropped. Usage stats are off by default.

## 8. CloudKit sync strategy

- `CKSyncEngine` (macOS 14+) on a custom zone `Keyloom` in the private database, with one record type per synced entity. `CKSyncEngine` handles push subscriptions, batching, retries, account changes and change tokens. Its serialised state goes in `sync_state`.
- **Outbox:** local writes enqueue `(entity, id, op)` in the same transaction as the write. The engine's `nextRecordZoneChangeBatch` reads the outbox.
- **Conflicts:** last-writer-wins on `(revision, modified_at, origin_device)` *for metadata*. For `body`: if both sides changed since the common revision, keep the server copy and save the local copy as a `snippet_versions` row flagged `conflict`, and show it in the UI. Nothing gets lost silently.
- **Deletes:** tombstones are kept for 90 days, then compacted.
- **Energy:** no polling. We rely on pushes plus a fetch at app launch, and "Sync Now". Low Power Mode or constrained networks defer sends that aren't user-initiated.
- **`SyncProvider` protocol:** `start()`, `stop()`, `syncNow()`, `status`, `onRemoteChanges`. v1 ships CloudKit only.
- **No CloudKit** (unsigned build, no account, restricted): the provider reports `unavailable`, and everything works locally.

## 9. Security threat model

| Asset | Threat | Mitigation |
|---|---|---|
| Keystrokes | Persisted or exfiltrated by Keyloom | Ring buffer ≤ 64 chars in RAM. Never logged or persisted. The agent has no network code (ADR-7). Logs use OSLog `.private`; we log events, never content. |
| Keystrokes | Another local process asks the agent for its buffer | No IPC method exposes the buffer. XPC peers must match our code-signing requirement. |
| Snippets | Read by malware running as the user | Same-user malware can read any user file. Out of scope, documented. Optional AES-GCM for bodies marked sensitive, with the key in Keychain. |
| Snippet database (Phase 1) | Read by other users or apps; deleted content lingering | File 0600 in a 0700 directory, `SQLITE_OPEN_NOFOLLOW`, `secure_delete`; deletes erase name and content from the tombstone. **Not encrypted at rest**: only FileVault and permissions protect it. |
| Exports (Phase 1) | Clear-text copy left readable | `keyloom export FILE` writes 0600. stdout is the user's responsibility. |
| Change notification (Phase 1) | Spoofed or stormed by a local process | Carries no data; it only triggers a reload from the trusted file. Reloads are coalesced (one running, one pending). |
| Imports (Phase 1) | Oversized or malicious archive | ≤ 50 MB, ≤ 100k snippets, every field validated, all-or-nothing transaction. Content is stored as text and never evaluated. |
| Synced data | Read by the cloud provider | Apple encryption by default. Optional Keyloom key layer: AES-GCM-256, random 96-bit nonce per field, key ID versioned; the key lives in iCloud Keychain (synchronisable). This is **E2EE only to the extent iCloud Keychain is E2EE**. We state that, and rotation re-encrypts. |
| Agent | Tricked into expanding into the wrong window | Focus PID is checked before insertion (Phase 3). If it changed, abort. |
| Imports | Embedded commands / malicious templates | The template language has no exec, no file or network access. Depth ≤ 8, output ≤ 1 MB, `calc` is a bounded arithmetic parser. Imports are validated before commit. |
| Clipboard | Leaks or clobbering | Restore only if `changeCount` is unchanged since our write. Never written to disk. |
| Binary | Swapped to inherit TCC grants | Hardened runtime, signed. TCC binds grants to the code signature. |

## 10. Energy strategy

- The agent wakes **only** on keyDown or a mouse click (tap mask), on XPC, or on Darwin notifications. No timers, polling or file watching.
- Logging defaults to `.debug`, which the system doesn't persist, so it costs nothing unless enabled.
- Index rebuilds and DB reads use `.utility` QoS. The tap stays on the main run loop at the default priority, and we don't raise it.
- The app quits when its last window closes (unless the menu bar setting says otherwise). The search panel is created on demand and released on dismiss.
- Memory pressure (`DispatchSource.makeMemoryPressureSource`) drops the AST cache.

## 11. Performance methodology

| Metric | Tool | Notes |
|---|---|---|
| Physical footprint | `footprint -p` | **Primary memory metric** (what Activity Monitor shows as "Memory") |
| RSS | `ps -o rss=` | Reported alongside. It includes shared dyld cache pages, so it's higher. |
| CPU %, idle wakeups | `top -c d -stats cpu,idlew` | Per-interval deltas |
| Energy | `sudo powermetrics --samplers tasks --show-process-energy` | Run by a human (needs root) |
| Match latency | Benchmarks target with 100 / 1k / 10k / 100k snippets, p50/p95/p99 over 10⁶ probes | Phase 2 |
| Expansion latency | Timestamp at tap → AX observes the value change | Phase 3, per app |
| Disk writes | `fs_usage -w -f filesys <pid>` | Should be zero while idle |
| Network | `nettop -p <pid>` | Should be zero for the agent, always |

Idle runs take ≥ 30 min, with no typing, on battery and on AC, with the app closed. Raw files go to `Benchmarks/results/`. Numbers in PERFORMANCE.md come only from those files.

## 12. Roadmap and acceptance criteria

Feature-first since 2026-12-05: each phase ships working code with unit and regression tests, while permission-dependent tests, benchmarks and manual compatibility runs go to `docs/VALIDATION_BACKLOG.md`. Phase 10 runs them all on one release-candidate build. Known correctness or security defects are still fixed when found.

| Phase | Scope | Done when (implementation) | Deferred to Phase 10 |
|---|---|---|---|
| **0** ✅ | Core matcher, minimal agent, idle baseline | Tag `phase0-validated` (TextEdit only) | Backlog P0-* |
| **1** ✅ impl. | SQLite storage + migrations, index from DB, hot reload, delimiter trigger, `keyloom` CLI, JSON import/export | Done; reload-during-typing defect fixed (unit-tested) | Backlog P1-* (not validated, no tag) |
| **2** ✅ impl. | Agent lifecycle: `Keyloom.app` bundle with the agent embedded as an `SMAppService` LaunchAgent, enable/disable at login, single instance, graceful shutdown (SIGTERM → clean exit), crash recovery (launchd `KeepAlive` with throttling, no state to lose), `keyloom agent` status/start/stop | Builds and unit tests pass; register/unregister code paths in place | Login-start, kill -9 restart, throttle, grants survive rebuild |
| **3** ✅ impl. | Native SwiftUI app: menu bar (ADR-6), snippet management (list/detail/editor, folders), search panel, settings, permission onboarding; authenticated XPC app ↔ agent | Feature-complete UI over the existing store | GUI cold start, footprint, accessibility audit |
| **4** ✅ impl. | Dynamic templates (parser, AST, validation, evaluation, counters, variables, clipboard, cursor, nested snippets), template editor; plus Phase 3 follow-ups: persistent folders (schema v2), two-job lifecycle, persisted pause, testable app models | Done; docs/PHASE4.md | Backlog P3-11…16, P4-* |
| 5 | Advanced forms (app-hosted), conditional logic, reusable snippet workflows | Forms round-trip through XPC; logic tested | Form latency, multi-app behaviour |
| 6 | Optional, secure cross-device sync (CloudKit `CKSyncEngine` provider, outbox, conflicts, optional AES-GCM key layer); everything works offline | Provider behind `SyncProvider`; offline unaffected; needs the paid program to run for real | Two-Mac offline/merge test, `nettop` with sync off |
| 7 | Import/export/migration (CSV, Espanso YAML, TextExpander-style formats, backups), integrations | Round-trip tests; malformed input rolls back | Large real-world imports |
| 8 | Security, privacy and compatibility: insertion strategies (keys/AX/clipboard), focus validation, clipboard safety, IME guard, Secure Input UX, per-app rules | Strategies and guards implemented with tests | Compatibility matrix, IME/Secure Input, security audit |
| 9 | Packaging: Universal binary, stable Developer ID signing, hardened runtime, notarisation prep, DMG, uninstall | Reproducible signed build script | Clean-machine install/uninstall |
| 10 | Comprehensive validation, benchmarking, bug fixing, optimisation | Every backlog row Done; budgets met; release blockers fixed | – |
| 11 | Public v1.0.0 release | Phase 10 signed off by the maintainer | – |

Budgets that hold throughout (checked in Phase 10, never relaxed to ship): agent idle CPU < 0.1 % with 0 idle wakeups, agent footprint < 10 MiB at 1k snippets, expansion p95 < 20 ms, no polling, no network in the agent, no persisted keystrokes.

## 13. Known risks

| Risk | Likelihood | Mitigation |
|---|---|---|
| Electron/Chromium apps and terminals handle synthetic backspace or Unicode differently | High | Per-app strategy table (Phase 3). The clipboard fallback is driven by the matrix, not guesses. |
| TCC grants reset on every dev rebuild (ad-hoc signature changes) | High (dev) | Sign dev builds with a stable development certificate. Document `tccutil reset`. |
| IME users get false expansions | Medium | Input-source guard (F8). |
| Multiline bodies: `\n` via key events submits forms in chat apps | High | Bodies with newlines use the clipboard or AX strategy by default. |
| Carbon hotkey in a non-AppKit agent | Medium | ADR-8 fallback. |
| CloudKit push can't reach a closed app | Medium | ADR-7 accepts the delay. A sync helper is the fallback. |
| Shortcut flash before deletion (listen-only) | Low/cosmetic | Measure. ADR-2 revisit criterion. |
