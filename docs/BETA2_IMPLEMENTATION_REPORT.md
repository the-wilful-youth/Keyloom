# Keyloom 1.0.0-beta.2: implementation report

Branch `fix/beta2-reliability`, uncommitted. Scope follows [PRIORITISED_BACKLOG.md](PRIORITISED_BACKLOG.md) and [STABLE_RELEASE_ROADMAP.md](STABLE_RELEASE_ROADMAP.md).

The published 1.0.0-beta.1 release (tag, assets, manifest) is untouched. Status: **code complete and automated tests green; runtime compatibility session pending. Not release-ready.**

## Defects addressed

| ID | Defect | Root cause (confirmed) | Fix | Tests |
|---|---|---|---|---|
| K-01 (P1) | ⌥⌫ / ⌘⌫ desynchronised the typing buffer; a later match erased text the user hadn't typed | `main.swift` removed one character for `kVK_Delete` whatever modifiers were held | New pure `KeyEffect.classify(code:flags:text:)` in `KeystrokeEngine.swift`: modified Delete (⌥, fn), any ⌘/⌃ combination (cut, paste, undo, select-all, ⌘⌫, ⌃⌫, ⌃H), Forward Delete, arrows, Home/End/PgUp/PgDn, Return/Tab/Esc, dead keys, control and function-key characters → **reset**. Plain Delete and ⇧⌫ stay a one-character backspace | `KeyEffectTests` (14 simulated-event tests, incl. the exact K-01 reproduction) |
| K-03 (P1) | Permission copy named a non-existent button | Messages written for an older UI | "Ask macOS for Access" → "Allow Access" in `AgentMonitor` | `AgentStateTests` / existing permission tests |
| K-03 (P1) | "Check Again" hidden in Need help | Layout | Visible secondary button on the permission screen; automatic detection unchanged (`PermissionsView.swift`) | manual |
| K-04 (P1) | Plain snippet editor could apply smart quotes/dashes/replacement | `TextEditor` default substitutions | Both editors use the same `NSTextView` with quote, dash, text replacement, autocorrection, link detection, data detectors, completion and smart insert/delete off (`SnippetEditor.swift`) | manual (verify) |
| K-05 (P1) | Counter Reset had no confirmation | Missing dialog | Destructive confirmation: "The next expansion inserts 1. Numbers already used may be repeated." Variable removal confirmed too | manual |
| K-06 (P2, A-01) | Restore swapped in an untrusted SQLite file byte for byte | Restore copied the file | New `SnippetStore+Restore.swift` pipeline (below) | `SafeRestoreTests` (15) |
| K-07 (P2) | Open windows kept stale DB connections after restore, repair or Delete All | `SnippetLibrary` held one connection for its lifetime | `SnippetLibrary` reopens when the file on disk is a different one; a per-folder guard blocks reads and reopens during a data operation | `DataLifecycleTests` |
| K-08 (P2) | Delete All froze the UI for up to ~15 s | Synchronous bounded `Thread.sleep` wait on the main thread (introduced in the beta.1 cycle) | `AppModel.deleteAllLocalData` is `async`. It stops the agent and waits up to 5 s off the main thread; if the agent can't be confirmed stopped, it deletes no data and says so. The blocking variant is removed | `DataLifecycleTests` (freeze regression with a slow fake agent; abort path) |
| K-09 (P2) | Permission drag tile left a cached copy of KeyloomAgent registered with LaunchServices | `NSItemProvider(contentsOf:)` offers file *contents*; SwiftUI's drag bridge copied the whole bundle into `~/Library/Caches/com.apple.SwiftUI.Drag-*` | `NSItemProvider(object: url as NSURL)`: a `public.file-url` reference to the real agent | manual (needs a drop into System Settings) |
| K-19 (P3) | `keyloom agent start` reported success for an agent macOS killed immediately; three different "running" checks | Success derived from `launchctl kickstart` status | One state model, `AgentState` (`Sources/KeyloomService/AgentState.swift`): starting, running(pid), stopped, permissionDenied, startupFailed, terminated, reconciliationRequired. `start()`/`restart()` verify through a bounded watch (~3 s, no ongoing polling). The CLI prints the real state and exits non-zero unless running | `AgentStateTests` (17) |
| K-20 (P3, A-02) | No default exclusions; no Secure Input notice | Not implemented | Defaults seeded once per database, new or migrated; a default the user removes is never re-added: `com.apple.Passwords`, `com.apple.keychainaccess` (Info.plist on this Mac), `com.1password.1password` (1Password MDM docs), `com.bitwarden.desktop` (bitwarden/clients electron-builder.json), `org.keepassxc.keepassxc` (keepassxc CMakeLists). Dashlane, Proton Pass, LastPass and Enpass are left out (only third-party sources). Settings: Restore Default Exclusions. Menu bar: "Not expanding while Secure Input is on" | `SafeRestoreTests` (seeding), storage tests |
| K-29 (P3) | Tap re-enabled instantly, no revocation handling | – | `TapReenableBackoff` (100 ms doubling to 5 s). If Input Monitoring is revoked while running, the agent publishes the denial and **exits 77** (not restarted by launchd), so the app shows the permission as missing | `KeyEffectTests` (backoff) |
| K-32 (P4) | `var set --sensitive` stored the value before the flag (two transactions) | Two calls | One transactional `setVariable(_:to:synced:sensitive:)`; a sensitive value is never journaled for sync | `SafeRestoreTests` (K-32 case) |
| A-13 (P4) | Typing buffer not wiped | `removeAll(keepingCapacity:)` | Characters overwritten before being dropped (reset, overflow and backspace) | covered by engine tests |
| Secure Input transitions | Only checked inside keyDown; not published | – | `noteSecureInput()` on every key, click and context change: a transition resets the buffer and publishes `AgentStatus.secureInputActive` (flag 32; older states decode it as false) | `KeyEffectTests` (status round trip) |

## Safe restore pipeline (`SnippetStore+Restore.swift`)

1. **The file:** a regular file (no symlink or FIFO), at most 200 MB, with a SQLite header.
2. **The connection:** opened read-only with `trusted_schema=OFF`, `query_only`, `cell_size_check`, a 1 MB per-value limit, and SQLite **defensive mode**. Defensive mode is set through a new C shim target, `CKeyloomSQLite`, a fixed-argument wrapper for the variadic `sqlite3_db_config`; it uses system SQLite only, with no third-party code. The setting is read back, and the restore refuses if it isn't on. Extension loading isn't available in the system SQLite.
3. **The schema:** it must exactly match what Keyloom's own migrations create for that version. Triggers, views and unknown or altered objects are rejected before any row is read.
4. **Integrity:** `PRAGMA integrity_check` plus row caps.
5. **The copy:** rows are copied value by value into a **new** database built by the normal migrations, in one transaction. They are then checked with the import rules, including template compilation. Deleted content is wiped, and the copy gets a fresh sync identity.
6. **The swap:** the current database is kept as `….before-restore-<time>`, and the swap happens last (link + rename). Any failure leaves the live file byte-identical and removes the partial copy.

## Insertion reliability (Workstream 2)

The audit found insertion already chunks text into ≤ 20 UTF-16 units and never splits a grapheme cluster. A single cluster over 20 units goes out as one event; it isn't truncated at the CoreGraphics layer, measured with 200 units on macOS 27.3.

The 20-unit figure isn't documented by Apple; it's a conservative choice. A focus check between chunks would have no effect, because the loop runs on the main thread and focus changes happen in WindowServer's queue.

Kept as is, pending runtime evidence:
- keycode 0;
- `\n` sent as Unicode text;
- no pacing.

Ruled out:
- **pasteboard fallback:** clipboard contents can't be restored exactly;
- **AX insertion:** needs a separate permission.

Pure plan extracted to `Sources/KeyloomCore/InsertionPlan.swift` (6 tests). Compatibility harness: `Scripts/compat-check.sh`.

## Synthetic events (A-04)

Synthetic key events from other processes are still matched like typing. Ignoring them would leave the buffer stale, and resetting on them would break remote desktop, assistive keyboards and the benchmark. The rationale is documented at the decision in `main.swift`.

## Files

**Modified:**
- `Package.swift`, `Benchmarks/KeyloomBench/main.swift` (⌥⌫ edge case)
- `Sources/KeyloomAgent/{main,Insertion}.swift`
- `Sources/KeyloomApp/{ArchiveTransfer,MenuBarContent,PermissionsView,SettingsView,SnippetEditor}.swift`
- `Sources/KeyloomAppModel/{AgentMonitor,AppModel,DataServices,SnippetLibrary}.swift`
- `Sources/KeyloomCLI/main.swift`
- `Sources/KeyloomCore/{AgentStatus,KeystrokeEngine,ShortcutIndex}.swift`
- `Sources/KeyloomService/AgentService.swift`
- `Sources/KeyloomStorage/{SnippetStore,SnippetStore+Data}.swift`
- `Tests/KeyloomAppModelTests/WorkflowAndDataTests.swift`, `Tests/KeyloomStorageTests/StorageV3Tests.swift`
- `docs/development/testing.md`

**New:**
- `Sources/CKeyloomSQLite/{ckeyloom_sqlite.c,include/ckeyloom_sqlite.h}`
- `Sources/KeyloomCore/InsertionPlan.swift`, `Sources/KeyloomService/AgentState.swift`, `Sources/KeyloomStorage/SnippetStore+Restore.swift`
- `Scripts/compat-check.sh`
- tests: `KeyEffectTests`, `InsertionPlanTests`, `AgentStateTests`, `DataLifecycleTests`, `SafeRestoreTests`

## Independent review

No P0 or P1. Resolved in this round:
- **P2:** a revoked Input Monitoring grant was overwritten by later status updates. The agent now exits 77.
- **P3:** ⇧⌫ is a backspace again; the buffer wipe is complete; the Delete All abort message is accurate.

**Open P3s:**
- a start holds the app's serial service queue for up to ~3 s;
- `agent start` exits non-zero if no spawn settles within 3 s on a slow machine;
- Delete All unregisters login items before confirming the agent stopped (the message now says so).

**Confirmed safe:**
- delimiter snippets: Return and Tab were reset keys before beta.2, and they aren't delimiter characters;
- layout independence of reset keys (keycode-based, on non-text keys only);
- restore atomicity, and v1/v2 backups still accepted;
- idempotent seeding;
- no typed-text logging and no new network access.
