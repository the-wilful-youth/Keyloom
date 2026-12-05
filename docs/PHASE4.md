# Phase 4 — Dynamic templates (plus the Phase 3 follow-ups)

Status: **implementation complete; validation deferred to Phase 10** (docs/VALIDATION_BACKLOG.md, P3-11 … P3-16 and P4-*). Not validated. Debug and release builds, 90 unit tests and 41 CLI checks pass. Nothing was launched, registered or granted.

The language itself is specified in [TEMPLATE_LANGUAGE.md](TEMPLATE_LANGUAGE.md).

## Phase 3 follow-ups done first

| Limitation (Phase 3) | Resolution |
|---|---|
| Folders derived from snippet text | **Schema v2** `folders` table: stable UUIDs, case-insensitive unique live names, tombstones, revisions. Empty folders, one-row rename, delete (snippets kept, unfiled), move. Migration v1 → v2 turns existing names into folders, merging case and whitespace variants (`Work` and ` work ` become one), and changes no snippet content or revision. CLI `--folder NAME` and archives keep working by name; archives now also list folder names, so empty folders round-trip |
| Pause lost on agent restart | Persisted by the agent (`agent-paused`, 0600). The app shows it even while the agent is stopped |
| Pause/IPC required start at login | **Two launchd jobs.** `com.keyloom.agent` (on demand: `RunAtLoad false`, XPC Mach service, crash restart) is registered once. The separate `com.keyloom.agent.login` job (bundled CLI, run once at login) is the "start at login" toggle. Manual start (`kickstart`), stop, restart, pause and XPC work with login start on or off |
| Reliance on `XPC_SERVICE_NAME` (undocumented) | Replaced by `KEYLOOM_LAUNCHD_JOB=1` set through the plist's documented `EnvironmentVariables` key. The login job uses `KEYLOOM_LOGIN_START=1` the same way (no `ProgramArguments` with `BundleProgram`, whose combination is unverified) |
| App logic untestable (executable target) | New `KeyloomAppModel` library: `AppModel`, `AppSettings`, `AgentMonitor`/`AgentClient`, `SnippetLibrary`, `EditorModel`, `TemplatePreview`, `TemplateData`, `ArchiveService`. `KeyloomApp` keeps views and AppKit glue. 8 new tests (`KeyloomAppModelTests`) |
| Exact-build signature checks vs updates | Authentication unchanged: the agent still pins the enclosing app's designated requirement (the CDHash when ad-hoc). After an update replaces Keyloom.app, a still-running old agent rejects the new app. The app now detects this when an XPC call fails: it compares the running agent's CDHash with the embedded agent's (`AgentIPC.runningAgentMatches`) and restarts the agent **once**, so the new agent pins the new app |
| Version mismatch visibility | `status` returns the agent version; shown in Settings → Startup & Agent |
| Stale IPC connections | One connection per request, invalidated in a `defer`; interruption, error handler and timeout all resume the continuation exactly once (`ResumeOnce`). The agent's connection counter decrements on invalidation |
| Crash-loop recovery | Unchanged design (5 launchd starts in 120 s → exit 0, cleared by a user start); now keyed on the documented environment marker and evaluated after the permission gate |
| Phase 3 deferred migration | Users who had the Phase 3 single job keep login start: on first launch (`lifecycleVersion` < 2) the app registers the login job if the agent job was registered |

Also fixed while touching the code: `keyloom edit --folder X` would have been ignored once snippets carry a folder id. The CLI now clears the id so the name is resolved, and `--folder ""` unfiles the snippet.

## Template engine architecture

```
KeyloomTemplates (pure Swift, depends only on KeyloomCore)
  TemplateParser   recursive descent over grapheme clusters: text, escapes, calls, nested arguments, positioned errors
  TemplateCompiler semantic validation against the function registry → CompiledTemplate (AST + needs:
                   snippet references, clipboard, counters, cursor)
  TemplateEngine   evaluation with an injected TemplateContext (clock, locale, time zone, variables, clipboard,
                   snippets, counters, random, uuid, monotonic clock) and limits → TemplateOutput (text, cursor)
  TemplateSyntax   tolerant highlighting spans (UTF-16) for the editor
```

- **Plain text is untouched.** `ShortcutIndex.Match.isTemplate` is false, and the tap callback dispatches exactly as before: no template code, allocation or lookup on that path.
- **Compile once.** Storage compiles templates on every write and rejects invalid ones (CLI exit 4, editor message). The agent compiles them again at each reload, off the main thread. Anything that fails is left out of the index, so its shortcut is never erased for nothing. Referenced snippets are collected transitively (bounded at 1,000) and compiled once.
- **Expansion path for templates (agent):** match (main thread) → record `typingGeneration` → evaluate on a `userInitiated` queue (clipboard, counter transaction) → back on main: type only if no key or click happened since and expansion isn't paused → erase the shortcut, type the result plus any trailing delimiter, press ← for the cursor. A failure logs the reason (privacy `.private`) and erases nothing.
- **Counters:** `BEGIN IMMEDIATE` opened lazily at the first `{counter}`, then `INSERT … ON CONFLICT DO UPDATE … RETURNING`, commit after a successful evaluation, rollback otherwise. A short-lived connection with a 200 ms busy timeout. This is the agent's only database write, and it happens only during a template expansion that uses counters.
- **Clipboard:** the C Pasteboard API (ApplicationServices), so the agent still doesn't link AppKit. It is read only during an evaluation that reaches `{clipboard}`, at most once.
- **Preview:** `TemplatePreview` in `KeyloomAppModel`. Counters are peeked, never incremented. In sample mode the clipboard isn't read, `random` picks the first choice and the UUID is fixed. Live values only through an explicit toggle.

## Editor

- A plain / template switch.
- A template editor with syntax colouring from the engine's own lexer, built on a plain `NSTextView`, with no third-party editor.
- An Insert menu for every function, including references to other snippets, inserted at the caret.
- Inline compile errors with line and column.
- A warning for references that don't exist yet.
- A preview with a cursor marker (‸) and visible newlines and trailing spaces.
- In-app syntax help with an example.

Settings has a new **Templates** tab for variables (add, remove) and counters (view, reset).

## Decisions

1. **Syntax:** `{name:arg|arg}`. Only the first `:` separates the name, `|` separates arguments, and a backslash escapes only `{ } | \`. That makes `{time:HH:mm}` and `C:\Users` unambiguous, and Phase 5 functions (`if`, `field`) fit the same shape (rationale in TEMPLATE_LANGUAGE.md).
2. **Plain vs template is an explicit per-snippet flag** (`is_template`), not "contains braces". Existing snippets, which may contain braces (code, JSON), keep working unchanged.
3. **Unknown functions are errors**, so future functions can't change the meaning of existing templates.
4. **Disabled snippets can be referenced:** reusable partials that don't expand on their own.
5. **Missing variables fail the expansion** unless a default is given. A silent empty value would type an incomplete message.
6. **Agent writes counters.** That's a deliberate exception to "the agent only reads", limited to one table inside a transaction. The alternative, the app reserving counters, would make templates depend on the app running.
7. **Cursor placement by ← presses** counted in grapheme clusters. AX-based caret placement comes with the Phase 8 insertion strategies.

## Limits and safety

See TEMPLATE_LANGUAGE.md "Limits":

| Limit | Value |
|---|---|
| Source | 20,000 characters |
| Nesting | 16 |
| Snippet depth | 8 |
| Expressions evaluated | 10,000 |
| Output | 20,000 characters |
| Evaluation time | 250 ms |
| Counter database wait | 200 ms |

No code evaluation, scripting runtime, shell, filesystem or network access.

## Tests

| Target | New tests |
|---|---|
| `KeyloomTemplatesTests` | 18: parsing and nesting, escaping, positioned syntax errors, cursor rules, nesting and source limits, metadata, date formats/offsets/time zones (fixed clock, month-end clamping), variables, transformations and Unicode case mapping, random, UUID, grapheme-cluster cursor offsets, clipboard read-once and fallback, nested snippets/cycles/depth/missing, exponential growth stopped, time limit, counter padding, failure semantics, preview side-effect isolation, highlight UTF-16 offsets |
| `KeyloomStorageTests` | +7: folder entities, v1 → v2 migration, template validation on save, counter commit and rollback, concurrent counter reservations (4 connections × 25, all unique), variables, archive folders |
| `KeyloomAppModelTests` | 8: editor validation/conflicts/templates/missing references, duplicate, revision conflict, folders and filters in the library, preview isolation (clipboard not read in sample mode, counters unchanged), variables and counters, archive round trip with empty folders and 0600, status summaries |
| `KeyloomCoreTests` | +1 (login starter plist), updated agent plist expectations |
| `Scripts/test-cli.sh` | +3: template add, invalid template rejected, move via `edit --folder` |

## Known limitations

- **Never run on hardware:** template expansion timing, cursor placement per app, the clipboard read under macOS pasteboard privacy rules, the two-job lifecycle, and the update-restart path are all unverified (backlog).
- **macOS pasteboard privacy:** recent macOS versions may show a prompt or restrict programmatic pasteboard reads by background processes (*verify*, P4-6). Keyloom then fails the expansion or uses the template's fallback; it never retries in a loop.
- **Cursor placement** assumes ← moves by one grapheme cluster. Some editors (terminals, some Electron apps) differ, and long ← sequences are slow (one key pair each).
- **Typing continued during evaluation:** the expansion is dropped, deliberately. On a slow evaluation (clipboard, counter lock), a fast typist may see a shortcut not expand.
- **No CLI commands for folders, variables or counters** yet (the app and the store support them; `--folder` works by name).
- **Agent size and memory:** the binary grew from 491 KB to 758 KB; the template engine and compiled templates also add resident memory. Not measured (P4-8).
- **Phase 5 features** (forms, conditionals, workflows) aren't implemented. Their names are reserved by rejecting unknown functions.

## Correction notes (added in Phase 11 documentation review)

- **Counter order (Phase 5 change).** "Commit after a successful evaluation" above is now more precise: evaluate → check the insertion context → **commit** → check again → type. Committing before typing makes duplicate numbers impossible, even if the agent is killed; the cost is that a number can be skipped (a gap) when the second check fails, the commit fails, or the app ignores the typed events. See ARCHITECTURE.md ADR-12 and docs/PHASE5.md.
- **Phase 5 features** listed as not implemented in "Known limitations" were implemented in Phase 5 (docs/PHASE5.md, docs/WORKFLOWS.md). CLI commands for folders, variables and counters exist since Phase 5.
- **Cursor placement** still uses ← presses; AX-based caret placement was not added in Phase 8 (docs/PHASE8.md).
