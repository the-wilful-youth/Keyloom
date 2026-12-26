# Architecture

> Always available. Almost never consuming resources.

Status (1.3.0, build 30): the features below are implemented and covered by 727 unit tests and 220 CLI checks; runtime checks on real hardware are summarised in [testing.md](testing.md#validation-status) and measurements in [benchmarks.md](benchmarks.md). Things marked *verify* are assumptions that haven't been tested on hardware yet. Phase numbers refer to the development history.

---

## 1. Findings that shape everything

| # | Finding | Consequence |
|---|---|---|
| F1 | System-wide expansion needs a `CGEventTap`. Reading keys needs **Input Monitoring**; posting keys/AX needs **Accessibility**. Both are per-binary TCC grants, attributed to the *responsible* process. | The agent must be its own signed binary with a stable bundle ID, or a rebuild/re-sign (or a Terminal launch) changes who holds the grant. Onboarding has to explain both permissions. |
| F2 | When Secure Input is on (password fields, some terminals), macOS doesn't deliver keystrokes to taps. | Expansion can't work there. That's correct behaviour, so we show it in the UI instead of working around it. |
| F3 | A listen-only tap can't swallow or delay events. An active tap can, but macOS disables it if the callback is slow. | Use listen-only (ADR-2). After a match, delete the typed shortcut with synthetic backspaces. |
| F4 | `SMAppService.agent(plistName:)` (macOS 13+) needs the plist inside the app bundle at `Contents/Library/LaunchAgents`, and the app must be signed. | Phase 2 builds the final bundle layout: `Keyloom.app` with the agent embedded and its plist in `Contents/Library/LaunchAgents`, assembled by SwiftPM + scripts. Xcode 27.2 is installed; dev builds use a stable certificate (an Apple Development certificate, or the self-signed `Keyloom Local Development` identity from `Scripts/dev-signing-cert.sh`, [code-signing.md](code-signing.md)), so the designated requirement survives rebuilds. |
| F5 | *(Superseded in Phase 6: sync uses a user-chosen folder, §8.)* CloudKit needs the iCloud entitlement, a container and a provisioning profile, which means a **paid Apple Developer Program membership (US$99/yr)**. Developer ID notarisation needs the same membership. | Originally: sync only in signed builds. Now: folder sync works in every build, and Keyloom needs no paid service ([release-process.md](release-process.md)). Developer ID notarisation remains optional. |
| F6 | *(Historical, CloudKit not used.)* CloudKit push (`aps-environment`) belongs to an app bundle. A bare launchd executable doesn't get CloudKit pushes in a clean way. | Sync runs in the app process, not the agent (ADR-7). This also keeps the process that sees keystrokes off the network. |
| F7 | *(Historical, CloudKit not used.)* CloudKit private DB data is encrypted at rest by Apple. Fields in `encryptedValues` are end-to-end encrypted only when the user has Advanced Data Protection on. | We don't claim app-level E2EE unless the optional Keyloom key layer (§9) is on, and we document what that layer covers. |
| F8 | IMEs (Chinese/Japanese/Korean input) consume keyDowns. The tap sees raw Latin keys that never reach the document. | Matching is paused while the input source is an input method (`TISCopyCurrentKeyboardInputSource`, refreshed on `kTISNotifySelectedKeyboardInputSourceChanged`). Implemented in Phase 8; not validated (backlog P8-1). |
| F9 | XCTest isn't available with Command Line Tools. Swift Testing is. | Tests use Swift Testing (`Scripts/test.sh` adds the framework path). We switch to XCTest only where we need `measure {}` or UI tests, which require Xcode anyway. |

## 2. Recommended architecture

```
┌────────────────────── user GUI session ───────────────────────┐
│                                                               │
│  KeyloomAgent (LaunchAgent, always on)       Keyloom.app       │
│  ├─ CGEventTap (listen-only)                 (on demand, quits)│
│  ├─ TypingBuffer (≤66 chars, RAM only)       ├─ SwiftUI 3-col  │
│  ├─ ShortcutIndex (immutable snapshot)       ├─ search NSPanel │
│  ├─ Template eval (cached ASTs)              ├─ input forms    │
│  ├─ Inserter (CGEvent keys only)             ├─ onboarding     │
│  ├─ SQLite (reads; counters only write)      ├─ SQLite writer  │
│  └─ XPC listener (code-sign checked) ◄──XPC──┤ folder sync,    │
│        no network, no AppKit                 │ update check    │
│                                              └─ menu bar*      │
│                                                               │
│  keyloom CLI ──XPC──► agent (status/pause/expand)              │
│              └─ SQLite writer for import/export                │
└───────────────────────────────────────────────────────────────┘
        ~/Library/Application Support/Keyloom/keyloom.sqlite3
```
\*menu bar: ADR-6. The diagram shows the target; the search panel and AX/clipboard insertion are not built (§4).

### Module responsibilities

As built (`Package.swift`). Zero third-party dependencies.

| Module | Responsibility | Depends on | Linked by the agent |
|---|---|---|---|
| `KeyloomCore` | Pure logic: `ShortcutIndex`, `TypingBuffer`, `KeystrokeEngine`, `InsertionContext`, `AppExclusions`, `PendingForm`, snippet model and rules, instance lock, start history. Foundation only. | — | yes |
| `KeyloomTemplates` | Template language: parser, compiler/validation, evaluator with injected context and limits, form fields, conditionals, Decimal calculations, `each`, bundled workflow examples ([templates.md](../user-guide/templates.md), [workflows.md](../user-guide/workflows.md)). | Core | yes |
| `KeyloomStorage` | SQLite (system `libsqlite3`), schema migrations (v3), snippets, folders, variables, counters, exclusions, backup/restore, selective export, sync journal and conflict rules, `OwnerOnlyFile`. | Core, Templates | yes |
| `KeyloomIPC` | `NSXPCConnection` protocols (v1 commands, v2 interactive forms) and code-signing helpers. Foundation + Security. | — | yes |
| `KeyloomSync` | Encrypted folder sync: `SyncEngine`, `FolderTransport` (vnode watchers), AES-GCM bundles, HKDF key epochs, sync password key file, `SyncKeyStore` (Keychain) ([sync.md](../user-guide/sync.md)). | Core, Storage | **no** |
| `KeyloomMigration` | Import adapters: Keyloom JSON, CSV/TSV, Espanso YAML subset, macOS Text Replacements plist, Text Blaze JSON (version 7, plain text) ([migration.md](../user-guide/migration.md)). Parsing only, nothing executed. | Core, Templates | **no** |
| `KeyloomUpdate` | Signed update manifests: Ed25519 verification, artifact hash/size checks, SemVer comparison. No networking. | — | **no** |
| `KeyloomService` | `SMAppService` and launchd control for the app and CLI. | ServiceManagement | **no** |
| `KeyloomAppModel` | Non-UI app state: agent monitor + XPC client, library, editor, template preview, form sessions, import/export/backup services, exclusions, update checker. Unit-tested. | Core, Storage, Templates, IPC, Service, Sync, Migration, Update | **no** |
| `KeyloomApp` | SwiftUI views and AppKit glue only (main window, menu bar, settings, onboarding, form window). | AppModel and the above | **no** |
| `KeyloomAgent` | The background agent: event tap, matching, insertion, template and form expansion, context guards. No AppKit, SwiftUI, ServiceManagement or networking. | Core, Templates, Storage, IPC | — |
| `keyloom` (CLI) | Snippet, folder, variable, counter, exclusion, import/export, backup/restore and agent commands. | Core, Storage, Service, Templates, Migration, Sync | **no** |
| `KeyloomBench` | Black-box benchmark harness (not shipped). | — | — |

The planned `KeyloomKeyboard`, `KeyloomExpansion` and `KeyloomSecurity` modules were never split out: the code lives in the agent and Core, and the sync crypto lives in `KeyloomSync`.

### Beta.3 management UI foundation

`KeyloomApp/DesignSystem` owns presentation tokens, adaptive surfaces and reusable SwiftUI views. `KeyloomAppModel.AppSettings` persists the System, Light or Dark choice in UserDefaults. The management app applies it through AppKit, including to the management-hosted form panel. Status views consume existing monitor state. The UI target owns these dependencies and the background agent retains its existing module graph. [Design system and migration plan](design-system.md)

The workspace reserves room for the editor before sizing its navigation columns. Short or narrow windows can present the preview or inspector in native sheets backed by the same editor state. A single AppKit text view keeps the caret and undo history across layout and template-mode changes. List rows use semantic foregrounds for native active and inactive selection.

Archive reads and writes run on a user-initiated worker separate from the agent-service queue. The app serializes archive actions with restore and Delete All, waits for local sync writes to finish before replacing or removing the database. A confirmed backup replacement is installed atomically after the new file is ready. Backups are refused when their folder is the database's own folder or the real data folder (`SnippetStore.backupTargetProblem`), so a replacement can never land on the live database or a held lock file; the pre-migration copy, which belongs next to the database, bypasses that check.

SwiftUI text fields edit through the window's field editor, which follows the user's global substitution settings. The app turns off quote, dash, text-replacement, spelling, capitalisation and period substitution in its own defaults domain at launch (`KeyloomApp.disableTextSubstitution`), which outranks `NSGlobalDomain`; the snippet body's text view turns them off itself. Unit-tested; not yet checked in the running app (V-08).

**Test isolation in the CLI.** Under a test-isolation marker, `IsolationPolicy` (KeyloomCore) gives `keyloom sync` an in-memory keyring instead of the Keychain and allows only `agent status` and `agent stop`, matching the app's refusals; the login starter (`KEYLOOM_LOGIN_START`) exits without starting the production agent.

**Database maintenance protocol.** Restore, Delete All, `keyloom restore` and `keyloom doctor --repair` take `data-maintenance.lock` in the data folder exclusively (`DatabaseMaintenanceLock`). Cooperating writers take it shared without waiting: library, template, exclusion and sync writes in the app, and every CLI write. A conflict refuses the operation; nothing blocks or polls. After `flock`, every acquisition compares `fstat(fd)` with `lstat(path)` (device, inode) and treats a mismatch as busy, so a lock on a file Delete All already renamed away is never trusted. The CLI releases its exclusive lock before posting the change notification.

The agent's own read-write connections take the lock shared like any writer. A reload refused by it (or by `SQLITE_BUSY`) doesn't record the file stamp, so the next notification or `keyloom reload` re-reads the file. `KeyloomAgent --diagnose` takes no lock and opens the database read-only. For maintenance the app relies on stopping the agent: it asks launchd to stop the agent and then takes the agent's own single-instance lock (`agent.lock`). That lock is proof that no agent process is alive, whoever started it, independent of launchd's "not found" and of PID reuse. While maintenance holds it, any restarted agent exits at once (exit 0, which KeepAlive doesn't restart).

Delete All changes login items, the sync key and the folder only after both locks are held, so no temporary registration change or rollback is needed. Sync records its configuration (`sync.json`, and a digest of the Keychain key taken after in-flight sync work drains) when maintenance begins. At the end it reloads from disk and resumes only if that configuration is unchanged. A restored database gets a new device ID by design. The agent's counter writes aren't coordinated by the lock; they are excluded by stopping the agent.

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
- The agent opens a connection per reload and closes it, so it holds no file descriptor while idle. It opens read-write so SQLite can roll back a hot journal left by a crashed writer. The agent writes only counter transactions (ADR-12), each on its own short-lived connection. Every read-write connection holds the shared maintenance lock for its lifetime (DatabaseMaintenanceLock), so a restore or repair elsewhere can't replace the file under it. `quick_check` runs on the first open only; later reloads skip it (PERF-5).
- Snippet bodies are held in the in-memory index, so a match does no I/O. This is measured: 4.2 MB footprint at 1k snippets, 14 MB at 10k. Fetching the body by id when a match fires is the documented upgrade if large libraries exceed the budget.
- Templates come later (parsed ASTs, bounded LRU).

**ADR-5: XPC for commands, Darwin notification for "index changed".**
*Phase 1 (built):* "Snippets changed" is `notify_post("com.keyloom.snippets.changed")`. It carries no data and isn't authenticated, so a spoofed post only causes a coalesced reload from the owner-only database. The agent publishes `(generation << 32) | count` with `notify_set_state` and posts `com.keyloom.agent.reloaded` after each swap. `keyloom status` and `reload --wait` read it; it's informational and spoofable.
*Phase 3 (built):* commands (`status`, `setPaused`, `requestPostEventAccess`) go over NSXPC to the Mach service `com.keyloom.agent.xpc`, advertised in the LaunchAgent plist. The agent accepts only peers matching the **enclosing Keyloom.app's designated requirement** (its CDHash when ad-hoc; identifier + certificate when signed), at most 4 at a time. The app checks the embedded agent's requirement in return. Status is broadcast with `com.keyloom.agent.status` (pid + flags, informational). No TCP, no sockets on disk.

**ADR-6: The menu bar lives in the app, not the agent.** *(Decided in Phase 3.)*
Option A (an `NSStatusItem` in the agent) was rejected without measuring: it would pull AppKit into the process that sees keystrokes and break the GUI/agent separation. Chosen: a variant of C. Keyloom.app shows a `MenuBarExtra` and, by default, stays as a menu-bar-only app (no Dock icon) after its window closes. "Open Keyloom at login" (`SMAppService.mainApp`, off by default) puts it in the menu bar at login. With the app closed, there's no menu bar item and expansion keeps working; `keyloom agent status` remains the CLI fallback. The app's footprint is measured in Phase 10, not assumed.

**ADR-7: Sync only in the app process, never in the agent.**
The agent has no network code and doesn't link `KeyloomSync`. That's a strong privacy property: the only process that sees keystrokes can't send them anywhere. *Cost:* remote changes arrive only while the app runs (folder watchers, sync at launch, Sync Now). *Phase 6 update:* the CloudKit plan was replaced by encrypted folder sync (§8, ADR-13), so there are no pushes and no paid entitlement.

**ADR-8: Interactive forms and the search panel live in the app, launched on demand.**
They need AppKit/SwiftUI. Keeping them in the app keeps the agent lean. Cold start is under 1 s (budget), and after that the app quits or idles out. Risk: the global hotkey (⌘⇧Space) needs to be registered by a resident process. Plan: Carbon `RegisterEventHotKey` in the agent (*verify* it fires without an `NSApplication` run loop). If it doesn't, the hotkey stays a listen-tap chord that the agent detects; the key still reaches the front app, so the default should be a chord that apps ignore.

**ADR-9: Swift Testing instead of XCTest for unit tests** (see F9).

**ADR-9b: Two launchd jobs: the agent on demand, login start optional.** *(Phase 4.)* `com.keyloom.agent` has `RunAtLoad false`, the XPC Mach service and crash-only KeepAlive. It is registered once, so manual start, stop, pause and XPC work whether or not the user wants login start. `com.keyloom.agent.login` runs the bundled CLI once at login to `kickstart` the agent, and is registered only while "start at login" is on. Both use documented plist keys only (`EnvironmentVariables` markers instead of the undocumented `XPC_SERVICE_NAME`).

**ADR-9c: Repair-and-verify re-registration after an app update.** *(Lifecycle fix LC-1.)* launchd/BTM pins a registered job to the code it was registered with: without a Team ID the LWCR is a CDHash list, so after Keyloom.app is replaced AMFI kills the new agent at spawn (`Launch Constraint Violation c[5]p[1]m[1]e[0]`). SMAppService.h says to re-register (unregister first if the executable changed). That alone is not enough: BTM re-enables its stored record with the old LWCR. launchd refreshes it only through its repair spawn (the first spawn after the 10 s throttle → BTM `invalidateLaunchItem` → new record). `AgentService.reconcile` therefore runs on app launch, before `keyloom agent start|restart|enable` (agent job only from the login starter itself), and only from an installed copy (`/Applications`, `~/Applications`, not translocated). If a job's identity (executable CDHash + plist SHA-256) differs from `~/Library/Application Support/Keyloom/registered-<plist>`: unregister → bounded wait (10 s) → register → kickstart → verify the spawn (3 s); if the system killed it, wait 11 s, kickstart once (the repair spawn), re-register and verify again. At most one repair cycle (~15–25 s). The identity is recorded only after a verified start; a failure throws a clear error and the next run retries. The login starter is re-registered and spawn-verified too; `requiresApproval` is reported, never re-enabled. The app keeps the verification-started agent only if it was running or login start is on. *Limits:* relies on undocumented launchd/BTM behaviour (tested on macOS 27.3, self-signed, 5/5 upgrades of a test identity plus Keyloom itself); ad-hoc builds are not recovered, so releases need one persistent certificate ([code-signing.md](code-signing.md), [background-agent.md](background-agent.md)). *Rejected:* `SMAppService.loginItem` (same pinning), asking users to reset BTM. Tests: `AgentLifecycleTests` (fake service).

**ADR-10: Templates are an explicit per-snippet mode, compiled once, evaluated off the tap.** *(Phase 4.)* Plain snippets never touch the engine. Storage rejects invalid templates on write, and the agent compiles them at reload. A template match evaluates on a background queue and types only a complete result, only if no input happened meanwhile. The agent's single write path is counter reservation, inside a transaction that commits only on success. Details: [templates.md](../user-guide/templates.md).

**ADR-11: Interactive forms over IPC v2, hosted by the app.** *(Phase 5.)* The agent never shows UI. On a match of a template with fields it keeps the shortcut typed, stores **one** pending `FormRequest` (a newer match replaces it; expiry 120 s; payload ≤ 256 KB), posts `com.keyloom.agent.form` and always calls `LSOpenCFURLRef` on the enclosing Keyloom.app (LaunchServices launches or activates it; no AppKit in the agent). The app fetches the request with `pendingForm`, shows a native form and calls `submitForm` or `cancelForm` over the same code-signature-checked XPC connection. On submit the agent claims the request (duplicates and late replies get `unknownRequest`), validates the values (invalid → the request reopens), evaluates with any counter transaction open, then waits for focus to return to the original app with one-shot checks at 0, 0.05, 0.15, 0.3, 0.6, 1.0 and 1.5 s (no repeating timer). It verifies the context with `formGeneration`, a counter bumped only by input aimed at the original app (or at an unknown target) and by context resets, so typing into the form doesn't count. If verification fails it replies `contextLost` with the expanded text and the app offers an explicit **Copy** button; the agent never writes the clipboard. The app's submit timeout is 5 s (`AgentIPC.formSubmitTimeout`). *Rejected:* forms in the agent (AppKit in the keystroke process), queues of several pending forms (focus ambiguity). *Checked on hardware (P5-1):* keyDown and mouse-down events carry a non-zero target pid at the session tap, equal to the front window's owner (manual probe: 11/11 keyDown, 3/3 clicks). Requests live in memory only, so an agent restart answers `unknownRequest`.

**ADR-12: Counters commit before the text is posted.** *(Phase 5, accepted by the lead.)* Order: evaluate (counter reserved inside an open `BEGIN IMMEDIATE` transaction) → check context → commit → check again → post. Every number that can reach the screen is durable first, so **duplicates are impossible**, even if the agent is killed mid-expansion. The cost is **gaps**: a failed second check, a failed commit or an app that ignores the posted events consumes a number. A failed first check rolls back. Templates without counters skip the commit hop. *(Updated after the validation sprint, I-1/I-2:)* on the form path the counter is committed right after evaluation, before the focus wait, because the text reaches the user either way (typed or returned for Copy); no database lock is held during the wait. Failed evaluation or commit → rolled back, no text. Policy and tests: `KeyloomCore/CounterExposure.swift`.

**ADR-13: Sync conflicts decided by `baseRevision`, in storage.** *(Phase 6.)* Each synced record carries the sender's last-synced revision (`baseRevision`). The receiver applies a remote edit only when its author had seen the receiver's current revision; anything else on a record changed on both sides becomes a stored conflict, and the local copy stays. A higher revision count never wins silently. This replaced a revision-only comparison that could drop a concurrent edit (data-loss defect, fixed before release; unit and two-store integration tests). Pull runs before push. Rules: [sync.md](../user-guide/sync.md#conflict-rules-baserevision).

**ADR-14: Hardened runtime for every build, ad-hoc included.** *(Phase 9, security finding S-01.)* Without it, dyld would honour `DYLD_INSERT_LIBRARIES` in the agent that holds Input Monitoring and PostEvent. All bundle scripts sign with `--options runtime` (plus `--timestamp` for Developer ID) and `bundle-app.sh` refuses to finish if the flag is missing. No DYLD or library-validation exceptions. Cost: turning it on changed the CDHash once, so earlier grants had to be given again.

**ADR-15: Manual, signed updates.** *(Phase 9; release discovery reworked for the beta.)* No background checks, no auto-install, no network in the agent. Only on **Check for Updates** does the app list releases through the GitHub Releases API (stable and beta channels derived from the running version), fetch the newest eligible release's `manifest.json` and detached Ed25519 signature, verify the signature over the exact bytes before decoding (`KeyloomUpdate`), require the signed version to equal the release tag, apply expiry and replay rules, compare SemVer and the minimum macOS, download on confirmation, verify size and SHA-256, and reveal the ZIP in Finder. The user replaces the app. The public key is read from the app bundle only (`Packaging/update-public-key.txt`); with an invalid or placeholder key the app makes no request and only offers the releases page. Details: [updates.md](updates.md).

**ADR-16: Context resets are event-driven.** *(Phase 8.)* The typing buffer resets on system sleep and wake (IOKit `IORegisterForSystemPower`, never delaying sleep), on screen lock and unlock (distributed notifications `com.apple.screenIsLocked` / `com.apple.screenIsUnlocked`, **undocumented** names; if they stop being posted the next key or click resets), and on input-source changes. All arrive on the main run loop; there is no polling and no timer. Any process can post the distributed notifications, which costs at most a buffer reset.

## 4. Data flow (one expansion)

1. HID → WindowServer → session tap → `handleKeyDown` (main run loop, no I/O, no allocation besides `Character` appends).
2. Skip it if it's our own event (`eventSourceUserData` marker), an input method is active, the target app is excluded, Secure Input is on, a Cmd/Ctrl chord is held, or it's a dead key or control character. Caret-moving keys and mouse clicks reset the buffer.
3. `ShortcutIndex.match(buffer)`. On a hit, reset the buffer and `DispatchQueue.main.async` the expansion.
4. Plain snippet: on the next main-loop turn, insert only if no key, click or context reset arrived and Secure Input and pause are off. Template: evaluate on a background queue, then check the insertion context (typing generation, front window owner) before and after any counter commit (ADR-10, ADR-12). Template with form fields: hand off to the app (ADR-11).
5. Insertion uses one strategy as built: synthetic CGEvent keystrokes (`InsertionStrategy` / `CGEventInsertion`). AX and clipboard strategies are deliberately not implemented.
6. Post backspaces × `shortcut.count` (counted in grapheme clusters), then the text in ≤ 20-UTF-16-unit chunks, then ← presses for `{cursor}`. Everything we post carries the marker.

## 5. Process lifecycle

Keyloom.app registers the embedded LaunchAgent with `SMAppService`; the agent bundle (`com.keyloom.agent`) is nested unchanged under `Contents/Library/LoginItems`.

| Event | Agent behaviour |
|---|---|
| Login | launchd starts it (registered + enabled). Startup: single-instance `flock`, permission gate, synchronous index load, tap. |
| Second instance | `flock` on `~/Library/Application Support/Keyloom/agent.lock` fails → exit 0 (not restarted). |
| Permission missing | No Input Monitoring: exit 77, **not restarted** (KeepAlive restarts crashes only), so no restart loop. Opening Keyloom.app or `keyloom agent start` starts it after the grant. No PostEvent: **degraded mode**: keep matching, skip insertion, re-check PostEvent on each match. `--diagnose` reports both without prompting. |
| Tap disabled by system | Re-enable inside the callback, reset the buffer. |
| Sleep / wake, screen lock | Event-driven buffer reset (ADR-16): IOKit system-power messages (will sleep, has powered on) and the screen-lock distributed notifications (undocumented names). Sleep is never delayed. Fast user switching relies on the tap and the next key/click (*verify*, backlog P0-5, P8-2, P8-3). |
| Input source changes | `kTISNotifySelectedKeyboardInputSourceChanged` re-checks whether an input method is active; matching pauses while it is (P8-1). |
| Form pending | One request in memory, expires after 120 s; lost on agent restart (ADR-11). |
| Snippets edited | Darwin notification → `lstat` (skip if unchanged) → rebuild the index and compile templates off the main thread → swap index + templates (typed characters kept). |
| Login | Only if the user turned on login start: the login job runs `keyloom` once, which kickstarts the agent job. Otherwise the agent starts on demand (Start in the app or CLI). |
| Paused | Persisted (`agent-paused`); a restarted agent stays paused. |
| Crash | launchd restarts it after a crash signal, throttled to one start per 10 s. No state to recover. After 5 launchd starts within 120 s the agent exits 0 and stays stopped (crash-loop guard) until the user starts it. |
| Stop (`keyloom agent stop`, logout, launchd) | SIGTERM → dispatch signal source → tap off, exit 0. Not restarted until login / start. |
| Disable at login | `SMAppService.unregister()` from Keyloom.app or the bundled CLI. |
| App updated (new CDHash) | First app launch or `keyloom agent start` re-registers and verifies the jobs (ADR-9c). |
| Uninstall | `keyloom agent uninstall` removes the jobs; Settings → Privacy → Delete All Local Data removes the support folder after stopping the agent; the sync Keychain item is removed by hand. Steps: [installation.md](../user-guide/installation.md#uninstall). |

## 6. Permissions & entitlements

| Item | Needed by | Notes |
|---|---|---|
| Input Monitoring (TCC ListenEvent) | agent | `CGRequestListenEventAccess()` |
| Post events (TCC PostEvent) | agent | `CGRequestPostEventAccess()`; System Settings pane: Accessibility before macOS 27, Device Control and Data Access on 27.0–27.2, System & App Protection Override on 27.3+ ([permissions.md](../user-guide/permissions.md)). No AX API is used |
| Hardened Runtime | all | Every build, ad-hoc included (ADR-14, S-01) |
| Window list (owner pid, layer) | agent | `CGWindowListCopyWindowInfo` reads owner and layer only; no Screen Recording expected (*verify*, P8-6) |
| App Sandbox | not used | Builds carry no entitlements. Sandboxing app and agent is a possible future change (*verify* SMAppService, event taps and posting under the sandbox) |
| Keychain (sync keyring) | app (sync), CLI if sync commands land | default login keychain, no access group (needs a signed build); the agent never reads it |
| Developer ID signing + notarisation | distribution | Paid program, **not used**: releases use the self-signed "Keyloom Release" certificate ([release-process.md](release-process.md)). Developer ID later needs no architectural change. |

## 7. Database schema

**As built (v3, Phases 4–7):** v2 added the `folders` table, counters and variables; v3 added `excluded_apps`, `variables.synced`/`sensitive`, `sync_log`, `sync_peers`, `sync_conflicts` and the device name. The rollback journal is still used, not WAL. Released schemas v1–v3 are frozen: `ReleasedSchemaTests` pins their DDL, so schema changes are new migrations, never edits to old ones (restore compares a backup's schema with these strings). Before migrating an older file, the store keeps `keyloom.sqlite3.before-v<N>-<time>`; if another process opening the same file takes that name first, it uses the next free `-<n>` suffix. The schema below is the original target and is kept for reference only; tags, versions and usage stats are not built.

**v1** has a single `snippets` table with a text `folder` column, UUID ids, revision, device id and tombstones, plus a `meta` table. The fuller schema below is the target for later phases (nested folders, tags, versions, sync tables), and migrations will move v1 toward it.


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

## 8. Sync strategy (as built: encrypted folder sync)

Implemented in Phase 6; not runtime validated. Full specification: [sync.md](../user-guide/sync.md).

- **Transport:** a folder the user chooses, moved between Macs by any file-sync tool (iCloud Drive, Syncthing, Dropbox, a network share). Each device writes only its own subfolder (`keyloom-sync/v1/devices/<id>/`), with temp file + `rename(2)`. No server, no account, no network code in Keyloom, no paid Apple service.
- **Change detection:** vnode `DispatchSource` watchers in the app, plus sync at launch and Sync Now. No polling.
- **Encryption:** AES-GCM-256 bundles and manifests with an authenticated header; keys from HKDF over a random 256-bit secret, per purpose and epoch; the secret travels in a `sync-key` file next to the synced files, locked with the user's sync password (PBKDF2-SHA256); the keyring lives in the Keychain (not synchronised). Rotation on device removal.
- **Ordering and integrity:** per-device sequence numbers, replay, gap, rollback and misplaced-file detection; bounded work per run.
- **Conflicts:** `baseRevision` rules in storage (ADR-13); conflicts are kept for the user (keep mine / keep theirs / keep both).
- **What is synced:** snippets, folders, variables marked synced (never sensitive ones). Counters are device-local and never synced.
- **Sync encryption is not database encryption.** The local SQLite database is not encrypted at rest.
- **Status:** engine, crypto and transport implemented and unit-tested; sync UI (Settings → Sync) and `keyloom sync` CLI implemented, sharing `sync.json`; sync runs only while the app is open. Not runtime validated.

*CloudKit:* the original `CKSyncEngine` plan (needs the paid program, §1 F5) is not implemented. It remains only a possible future **optional** transport adapter; nothing depends on it.

## 9. Security threat model

The maintained threat model is [threat-model.md](../security/threat-model.md) (assets, trust boundaries, threats, invariants, what Keyloom can't protect against). Source-level findings and their status: [security-review.md](../security/security-review.md). Reporting: [SECURITY.md](../../SECURITY.md).

The invariants that shape the architecture:
- The agent links no networking code, never opens a socket, and doesn't link Sync, Update or Migration.
- Keystrokes and the typing buffer (at most 66 characters) stay in agent RAM: never logged, written or sent over IPC.
- Every XPC method is authenticated by code signature; Darwin notifications carry no trusted data.
- Templates have no code evaluation, shell, filesystem or network access.
- Imported, restored, migrated and synced content is validated before it is stored, all or nothing.
- Nothing is typed unless the insertion context still matches.
- All bundles run with hardened runtime (ADR-14).

The database is **not encrypted at rest**; FileVault and owner-only permissions protect it. Same-user malware is out of scope.

## 10. Energy strategy

- The agent wakes **only** on keyDown or a mouse click (tap mask), on XPC, on Darwin notifications, and on the context events of ADR-16 (sleep/wake, screen lock, input-source change). No timers, polling or file watching. The only scheduled work is the bounded series of one-shot focus checks after a form submit (ADR-11).
- Sync watchers and update checks run in the app, never in the agent.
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
| Match latency | `matcherComparison` performance test with 10 / 100 / 1k / 10k snippets | permission-free |
| Expansion latency | `KeyloomBench` tap: last shortcut key → last inserted event | TextEdit only so far |
| Disk writes | `fs_usage -w -f filesys <pid>` | Should be zero while idle |
| Network | `nettop -p <pid>` | Should be zero for the agent, always |

Idle runs take ≥ 30 min, with no typing, on battery and on AC, with the app closed. Raw files go to `Benchmarks/results/`. Published numbers ([benchmarks.md](benchmarks.md)) come only from those runs.

## 12. Roadmap

Development was feature-first: each phase shipped working code with unit and regression tests, while permission-dependent tests, benchmarks and manual compatibility runs were deferred to one validation campaign (Phase 10). Known correctness or security defects are fixed when found.

| Phase | Scope | State |
|---|---|---|
| 0 | Core matcher, minimal agent, idle baseline | done (tag `phase0-validated`) |
| 1 | SQLite storage and migrations, hot reload, delimiter trigger, `keyloom` CLI, JSON import/export | done |
| 2 | Agent lifecycle: `Keyloom.app` with the agent as an `SMAppService` LaunchAgent, single instance, clean shutdown, crash recovery | done |
| 3 | SwiftUI app: menu bar, snippet library and editor, folders, settings, onboarding; authenticated XPC | done |
| 4 | Dynamic templates and template editor; persistent folders, two-job lifecycle, persisted pause | done |
| 5 | Interactive forms (app-hosted, IPC v2), conditionals, Decimal calculations, `each`, workflow examples | done |
| 6 | Optional encrypted folder sync | done (not tested with real providers) |
| 7 | Import, export, backup and restore | done |
| 8 | Security, privacy and context safety | done |
| 9 | Packaging, hardened runtime, signed update manifests, free signing identities | done |
| 10 | Validation, benchmarking, fixes | done for the beta; outstanding items in [testing.md](testing.md#outstanding) |
| 11 | Public release | 1.0.0-beta.1 published as a GitHub pre-release; 1.0.0 pending ([release-process.md](release-process.md#release-checklist)) |

Budgets that hold throughout, never relaxed to ship: agent idle CPU < 0.1 % with 0 idle wakeups, agent footprint < 10 MiB at 1k snippets, expansion p95 < 20 ms, no polling, no network in the agent, no persisted keystrokes.

## 13. Known risks

| Risk | Likelihood | Mitigation |
|---|---|---|
| Electron/Chromium apps and terminals handle synthetic backspace or Unicode differently | High | Compatibility matrix ([compatibility.md](../user-guide/compatibility.md)); a clipboard strategy is added only where the matrix shows a need. |
| TCC grants reset on every dev rebuild (ad-hoc signature changes) | High (dev) | Sign dev builds with a stable certificate ([code-signing.md](code-signing.md)). Keep one installed copy registered with LaunchServices. Don't use `tccutil reset`. |
| launchd's LWCR repair path (ADR-9c) is undocumented and may change in a macOS update | Medium | Verified start before recording; clear error and retry; documented recovery ([troubleshooting.md](../user-guide/troubleshooting.md)). Re-test on each new macOS. |
| Release signing key lost or rotated | Low | Backed up by the maintainer; a change is an ad-hoc-style update for every user ([release-process.md](release-process.md#restore-loss-rotation)). |
| IME users get false expansions | Medium | Input-source guard (F8). |
| Multiline bodies: `\n` via key events submits forms in chat apps | High | Documented; exclude the app or use single-line snippets (a clipboard strategy is not implemented). |
| Carbon hotkey in a non-AppKit agent | Medium | ADR-8 fallback. |
| Sync changes arrive only while the app runs | Medium | ADR-7 accepts the delay; sync at launch and Sync Now. |
| File-sync providers deliver late, out of order or as conflict copies | Medium | Strict file names, gap detection and retry ([sync.md](../user-guide/sync.md)); not tested with real providers. |
| Shortcut flash before deletion (listen-only) | Low/cosmetic | Measure. ADR-2 revisit criterion. |
