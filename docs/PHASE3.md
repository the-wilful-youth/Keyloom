# Phase 3 — Native macOS application

Status: **implementation complete; validation deferred to Phase 10** (docs/VALIDATION_BACKLOG.md, P3-*). Not validated. Several limitations below were resolved in the Phase 4 round: persistent folders, persisted pause, IPC without login start, testable models and the update path. See docs/PHASE4.md "Phase 3 follow-ups". It builds in debug and release, and the bundle layout and signatures were checked. The app has **not been launched** on this machine, by instruction: no login items registered, no permissions requested, no UI automation.

## Architecture (inspected before building)

What already existed and is reused unchanged:
- Validation and conflicts: `SnippetRules`.
- Storage with optimistic concurrency, tombstones and all-or-nothing import: `SnippetStore`.
- The change notification and file stamp.
- Login-item and launchd control: `AgentService`.
- The agent's event-driven core.

What Phase 3 adds:

```
Keyloom.app (SwiftUI, AppKit for panels/activation)      KeyloomAgent (no AppKit/SwiftUI/ServiceManagement)
 ├─ AppModel (lives with the process)                     ├─ tap → KeystrokeEngine (paused → ignore)
 │   ├─ AppSettings (UserDefaults)                        ├─ NSXPCListener com.keyloom.agent.xpc
 │   └─ AgentMonitor ◄── notify com.keyloom.agent.status ─┤    peer must match Keyloom.app's DR, ≤ 4 conns
 │        └─ AgentClient ──XPC: status/setPaused/requestPostEventAccess──►
 ├─ MainWindow (owns SnippetLibrary + EditorModel; freed on close)
 │   └─ SnippetLibrary ──SnippetStore (open while window open)──► keyloom.sqlite3 ──notify changed──► agent reload
 ├─ MenuBarExtra (menu style, built on open)
 ├─ Settings (7 tabs)          └─ Onboarding window
```

## UI structure

| Surface | Contents |
|---|---|
| Main window (`MainWindow.swift`) | `NavigationSplitView`: **sidebar** (All, Enabled, Disabled, Unfiled, folders with counts; folder context menu: new snippet in folder, rename, remove folder keeping snippets) · **list** (shortcut, trigger icon, name, first line; context menu: enable/disable, duplicate; empty states for no snippets, no results and an empty filter) · **editor** (`SnippetEditor.swift`). Toolbar: New, search (`.searchable`), agent status pill. |
| Editor | Shortcut, trigger, enabled; name, folder, description; multiline content with a character counter; **preview** (what you type, characters erased, text typed, from the agent's own matcher); inline conflict, validation and save errors; Save (⌘S), Revert, Delete. Duplicate opens an unsaved copy without a shortcut. |
| Menu bar (`MenuBarContent.swift`) | Status line, Pause/Resume, Start Expansion (when stopped), New Snippet, Search, Open Keyloom, Settings (⌘,), **Quit Keyloom** with "Expansion keeps running after quitting", and a separate, confirmed **Stop Expansion Agent…** |
| Settings (`SettingsView.swift`) | General (menu bar icon, open app at login), Expansion (pause, default trigger, how triggers and delimiters work), Startup & Agent (start at login, status, start/restart/stop, crash-loop note), Permissions (state, System Settings links, revoke instructions, welcome guide), Privacy (what is observed and stored, database location, not encrypted), Import & Export, About. `SettingsTab` reserves sync and templates; neither is shown. |
| Onboarding (`OnboardingView.swift`) | 1. What Keyloom observes and stores. 2. Background agent: start at login (the user's choice). 3. Input Monitoring: why, where, status, start the agent after granting, how to revoke. 4. Typing expansions (PostEvent): why, an explicit "Ask macOS" button, a Privacy & Security link. |

Keyboard shortcuts:

| Shortcut | Action |
|---|---|
| ⌘N | New snippet |
| ⌘S | Save |
| ⌘D | Duplicate |
| ⇧⌘E | Enable/disable |
| ⌘⌫ | Delete |
| ⌘F | Find |
| ⌘, | Settings |
| ⌘W | Close window |
| ⌘Q | Quit |

Light and dark appearance come from system colours and materials; there are no custom colours. Accessibility: rows and permission rows combine into single elements, and the menu bar icon has a label describing the status.

## State management

The app uses the Observation framework (`@Observable`, macOS 14). Every model is `@MainActor`.

- **`AppModel`** (one per process): settings, `AgentMonitor`, `pendingAction` (the menu bar or a command asks the main window to start a new snippet or a search, even when the window isn't open yet), `hasUnsavedChanges` (checked on quit), and `stashedDraft`.
- **`AgentMonitor`:** status comes from the agent's Darwin notification (`com.keyloom.agent.status`: pid + flags), plus a `DispatchSourceProcess` exit watch on that pid, so crashes show up without polling. It makes an XPC call only on demand (window or settings appearing, user actions), and **only when the agent is known to be running**. Connecting to the Mach service would otherwise launch a stopped agent on demand.
- **`SnippetLibrary`** (one per main window): loads all live snippets when the window appears. Filtering is in memory via `SnippetFilter`, so there is no database query per keystroke in the search field. It follows outside changes through the same `snippets.changed` notification the agent uses, with the file stamp to skip no-op reloads. Every write posts the notification so the agent reloads. **When the window closes it drops the SQLite connection, the notification registration and the loaded data.**
- **`EditorModel`:** draft vs original. Validation, conflicts and the preview are computed by Core against the library's snippets, so the editor shows the same verdict the store will give. After any reload, an unedited editor refreshes to the stored version (current revision). A dirty draft is never overwritten: saving reports "changed elsewhere" (optimistic concurrency) and offers Revert.
- **Unsaved changes:** changing selection, creating a new snippet or duplicating asks Save / Discard / Cancel. Quitting with a dirty draft asks. Closing the window keeps the draft **in memory** and restores it, with a notice, when the window reopens.

## App ↔ agent IPC

| Option | Verdict |
|---|---|
| **NSXPC over a launchd Mach service** | **Chosen for commands.** Native, typed protocol, launchd-managed endpoint (no socket file), per-connection code-signing requirement, no persistent connection needed |
| Darwin notifications (`notify`) | **Chosen for status broadcast.** Kernel-backed, payload-free, a 64-bit state per name, zero idle cost. Unauthenticated, so used only for information |
| Unix domain socket | Rejected: custom framing, peer auth limited to the uid, a file on disk |
| Distributed notifications | Rejected: unauthenticated and carry payloads |
| Notifications for pause/resume | Rejected: any same-user process could pause expansion |

**Protocol** (`KeyloomIPC/AgentXPC.swift`): `status`, `setPaused`, `requestPostEventAccess`. Typed, primitive replies. No keystrokes, buffer, snippet data, file paths or shell commands cross it, and snippet changes keep going through the database.

**Security model:**
- **Caller validation (agent side):** only the launchd job advertises the Mach service, and only when it is embedded in a Keyloom.app. It sets `setConnectionCodeSigningRequirement` to the **enclosing app's designated requirement**. For ad-hoc builds that is the app's CDHash, so only that exact build can connect; for certificate-signed builds, identifier + certificate.
- **Agent validation (app side):** the app sets the embedded agent's designated requirement on its connection, so a process impersonating the service is rejected.
- **Bounded:** at most 4 concurrent connections; each call is O(1) and hops to the main thread; the app opens one connection per request and invalidates it after the reply or a 2 s timeout.
- **Same-user limits remain:** a same-user attacker can still edit the database or spoof the informational status notification, but can't pause expansion or trigger the PostEvent prompt over XPC without matching the app's signature.
- **Trade-off:** XPC exists only for the launchd-managed agent. An agent started without the login item (user opted out at onboarding) runs without XPC: status still works through the notification, but Pause is disabled with an explanation.

## Permission onboarding rules

- The agent requests Input Monitoring **at most once per user** (marker file `input-monitoring-requested`). That prompt also lists KeyloomAgent in System Settings. After that, the app only guides the user and never re-prompts.
- PostEvent is **never requested automatically**: only by the onboarding button, through XPC. That replaces the Phase 2 behaviour of requesting it at every degraded start.
- No broad overrides are requested. The System Settings deep links (`Privacy_ListenEvent`, `Privacy_Accessibility`) aren't formally documented (*verify* per macOS release); the Privacy & Security root always works.
- Permission state comes from the agent, the TCC holder. "Unknown" is shown while it isn't running.

## Resource notes

- Independent lifecycles: quitting the app never stops the agent, and stopping the agent is a separate confirmed action.
- With the menu bar icon on, closing the window keeps a menu-bar-only app (`.accessory` activation policy, no Dock icon). With it off, closing the last window quits the app. "Open Keyloom at login" uses `SMAppService.mainApp` and starts menu-bar-only (`keyAELaunchedAsLogInItem`).
- No timers anywhere in the app except a one-shot 2 s timeout per XPC request. No animations beyond system defaults. No database access unless the main window is open or an import/export is running.
- The agent gained the XPC listener, pause, status publishing and the Security framework (for designated requirements). Binary 378 KB → 491 KB. Memory and idle impact are **not measured** (P3-8).

## Tests

- New Core tests:
  - `filterMatchesAllTermsAcrossFieldsIgnoringCaseAndDiacritics`
  - `foldersAreCountedAndSorted`
  - `previewUsesTheAgentsMatcherAndChunking`
  - `agentStatusRoundTripsThroughNotifyState`
- New storage test: `renamingAndRemovingAFolderMovesOnlyItsSnippets`.
- Updated: `launchAgentRestartsOnlyAfterCrashes` checks `MachServices`.
- App-target code (views, `SnippetLibrary`, `EditorModel`) has no unit tests. The executable target isn't importable by the test targets. Moving those models into a testable library is a Phase 10 option.

## Known limitations

- Never launched: layout, focus behaviour, the menu bar and onboarding flow are unverified (P3-1 … P3-7).
- Folders exist only through snippets (schema v1): "new folder" means creating a snippet in it, and empty folders can't exist.
- Pause is runtime-only and requires the login-item agent.
- No undo for delete (the content is erased by design); a confirmation is shown.
- No app icon yet (Phase 9); the About tab uses an SF Symbol.
- `status.pid` liveness relies on `kill(pid, 0)` at read time plus the exit source. A recycled pid after a crash during sleep could briefly read as running until the next status notification.
- The app process links SwiftUI/AppKit, so its footprint is that of a normal SwiftUI app. Budget and measurement in Phase 10.
