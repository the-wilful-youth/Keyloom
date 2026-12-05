# Phase 1 — Persistent Snippet Engine: plan

Status: in progress on branch `phase-1`. Baseline: tag `phase0-validated` (agent CDHash `b67b415a…`).

## Audit of Phase 0 (what's reused as-is)

| Piece | Keep / change |
|---|---|
| Event tap, listen-only, marker-based recursion guard, single `CGEventSource` | **Keep unchanged** |
| `TypingBuffer` (bounded, Unicode `Character`s) | Keep |
| `ShortcutIndex` (hash lookup per distinct length, longest first) | Extend: snippet metadata, delimiter trigger |
| `unicodeChunks` | Keep. Multiline bodies go through it unchanged |
| Hard-coded `/kl` | Replaced by the SQLite-backed index |
| Bench harness | Extended with multiline / Unicode / delimiter / disabled cases. **This needs a bench rebuild and re-grant** at final integration |

## Module structure (SwiftPM, one package)

| Target | Responsibility | New deps |
|---|---|---|
| `KeyloomCore` | `Snippet`, validation (lengths, duplicates, unreachable-shortcut conflicts), `ShortcutIndex`, `TypingBuffer`, JSON interchange format | none |
| `KeyloomStorage` | SQLite through the system `SQLite3` module: schema, migrations, CRUD, search, import, integrity check, change notification | `libsqlite3` (system) |
| `KeyloomAgent` | Existing tap. Loads the index at startup and on change notification; resets the buffer on target-process change | Storage |
| `keyloom` (CLI) | Short-lived command tool | Storage |
| `KeyloomBench` | Black-box harness (unchanged design) | none |

No third-party dependencies. Argument parsing is hand-written because the command surface is small. `swift-argument-parser` would be the upgrade if the CLI grows.

## Key decisions

1. **Journal mode: rollback journal (`DELETE`), not WAL.** The writers are the short-lived CLI, run rarely. The only reader is the agent, at startup and on a change notification, for milliseconds. WAL's benefit, readers running alongside a writer, has no practical value here. Its costs are two extra files (`-wal`, `-shm`), shared memory and checkpointing. Concurrency is handled by `BEGIN IMMEDIATE` plus `busy_timeout = 5 s`. *Revisit* if a GUI keeps a long-lived connection (Phase 5).
2. **The agent holds no open database connection while idle.** It opens, runs `quick_check`, reads enabled snippets and closes, in about 10 ms at 10k snippets (to be measured). There's no file descriptor and nothing to wake up between reloads.
3. **Bodies live in memory, in the index.** That means no database access when a match fires, either. Ordinary snippets come to roughly 0.3 KB each, so ~3 MB at 10k (to be measured). `shortcut:` fetch-by-id-on-match if large libraries break the 10 MiB budget.
4. **Change notification: Darwin `notify_post("com.keyloom.snippets.changed")`** (libnotify, already in libSystem). It's mach-port based and event-driven, with no polling and no persistent connection. **It isn't authenticated.** Any local process can post it, but it carries no data: the agent only re-reads the trusted database file (mode 0600 in a 0700 directory). A spoofed post causes a harmless reload, and reloads are coalesced. The agent publishes `(generation << 32) | snippetCount` with `notify_set_state` and posts `com.keyloom.agent.reloaded` after each swap, so `keyloom status` / `reload --wait` can observe it. That state is informational and spoofable. Authenticated XPC (code-signing requirement on the peer) comes with the SMAppService Mach service in the app-bundle phase.
5. **Atomic swap:** the reload runs on a serial utility queue and produces a new immutable `ShortcutIndex`, which is assigned on the main thread (the same thread as the tap callback) together with a buffer reset. If the reload fails (corrupt or missing database, newer schema), the last valid index is kept and an error is logged.
6. **Overlap rule (deterministic):** longest match wins. Immediate shortcuts that would make another shortcut untypable are **rejected when written**. For example, `/e` fires while typing `/email`, so it's rejected because it occurs inside `/email` somewhere other than the end. Delimiter-mode shortcuts fire only at a word boundary followed by a delimiter, so they don't block anything. Duplicates (exact, case-sensitive) are rejected; there's also a partial unique index on live rows.
7. **Delimiter trigger:** a snippet with `trigger = delimiter` expands when it's followed by a delimiter character (space or punctuation) and preceded by start-of-buffer or a non-alphanumeric character. The agent deletes the shortcut plus the delimiter, then types the body plus the delimiter. Return and Tab still reset the buffer (Phase 0 behaviour), so they aren't delimiters.
8. **App change:** the buffer resets when a keyDown's target PID (`eventTargetUnixProcessID`) differs from the previous keyDown's. That's one integer read per keystroke, with no AppKit or notifications.
9. **Deletion = tombstone without content:** `deleted = 1`, and name, content and description are cleared. The id, revision and timestamps stay for future sync. The data a user deletes is actually gone from the row.
10. **No encryption at rest.** The database is protected only by file permissions and FileVault. This is documented.
11. **DB location:** `~/Library/Application Support/Keyloom/keyloom.sqlite3`. `KEYLOOM_DB` overrides it, for tests and benchmark datasets.

## Schema v1

```sql
CREATE TABLE snippets (
  id TEXT PRIMARY KEY NOT NULL,                  -- UUID
  name TEXT NOT NULL, shortcut TEXT NOT NULL, content TEXT NOT NULL,
  description TEXT, folder TEXT,
  trigger TEXT NOT NULL DEFAULT 'immediate' CHECK (trigger IN ('immediate','delimiter')),
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,   -- ms since epoch
  revision INTEGER NOT NULL DEFAULT 1,
  device_id TEXT NOT NULL,                       -- device of last change (sync-ready)
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))
) STRICT;
CREATE UNIQUE INDEX snippets_live_shortcut ON snippets(shortcut) WHERE deleted = 0;
CREATE INDEX snippets_live_folder ON snippets(folder) WHERE deleted = 0;
CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;  -- device_id
```
Versioned by `PRAGMA user_version`. Migrations run in one `BEGIN IMMEDIATE` transaction. If the database is newer than the binary, it's refused and never downgraded. Folders are a text group for now; the `folders` table from ARCHITECTURE.md §7 comes when nesting is needed.

## Limits (validated in Core and enforced on every write and import)

| Field | Limit |
|---|---|
| shortcut | 1–64 characters, no whitespace/control characters |
| content | 1–20,000 characters (synthetic typing of more is impractical) |
| name / folder | ≤ 200 characters |
| description | ≤ 1,000 characters |
| import file | ≤ 50 MB, ≤ 100,000 snippets, all-or-nothing |

## CLI

`keyloom add | list | show | edit | delete | enable | disable | search | import | export | status | doctor | reload | help`. Exit codes: 0 ok, 1 error, 2 usage, 3 not found, 4 validation/conflict, 5 storage/corruption. Each command opens the database, runs, posts a change notification on success and exits.

## Acceptance criteria

| # | Criterion |
|---|---|
| A1 | All unit tests pass (Core, Storage, CLI parsing) |
| A2 | `keyloom add` → the running agent expands it **without a restart** (reload latency measured) |
| A3 | Corrupt or newer database: the agent keeps its last valid index; `doctor` reports it; `doctor --repair` keeps the original file and recovers readable rows |
| A4 | Bench on the final agent: 100 % success, 0 recursion, p95 < 20 ms, with 1,000 snippets |
| A5 | Idle CPU < 0.1 %, 0 idle wakeups (30 min), no open database file descriptor while idle |
| A6 | Footprint < 10 MiB at 1,000 snippets; no linear growth over 10,000 expansions |
| A7 | Measured at 10 / 100 / 1k / 10k snippets: cold start, index build, reload latency, database size, footprint, RSS |
| A8 | Database file 0600, directory 0700; no keystrokes or content in logs |

## Risks

| Risk | Mitigation |
|---|---|
| Hot journal left by a crashed CLI blocks reads | The agent opens read-write (no create-only), so SQLite can roll back the hot journal |
| Multiline `\n` via key events behaves differently per app | Verified in TextEdit. Other apps go in the manual matrix; clipboard strategy in Phase 3 |
| Notification storms | Coalesced: at most one reload in flight plus one pending |
| The agent rebuild resets TCC (ad-hoc) | One coordinated integration build; re-grant once |
| Larger agent footprint from linking libsqlite3 | Measured; it lives in the shared cache |

## Implementation status

| Part | Commit | Verified by |
|---|---|---|
| Core: model, validation, conflicts, delimiter trigger | `feat(core)` | 15 unit tests |
| Storage: SQLite, migrations, salvage | `feat(storage)` | 16 unit tests (CRUD, Unicode/multiline, duplicates, concurrency, invalid imports, corruption, newer schema, permissions, 10k load) |
| CLI | `feat(cli)` | `Scripts/test-cli.sh`: 36 end-to-end checks incl. exit codes and `doctor --repair` |
| Agent: SQLite load, hot reload, delimiter, target-change reset | `feat(agent)` | No-tap build: reload, coalescing, corruption fallback, idle (docs/BENCHMARKS.md §11.3); real agent pending |
| Bench fixtures, datasets, matcher comparison | `chore(bench)` | Matcher comparison test; edge cases pending re-grant |

**Not verified yet:** whether `eventTargetUnixProcessID` is filled in for keyDowns seen at the session tap. If it's always 0, the app-change reset does nothing; it never causes false resets. The manual app-switching check below settles it.

## Manual compatibility checklist (to run after the integration build)

Use the 1k dataset or your own snippets. Record ✅ / ❌ / notes for each.

| Check | TextEdit | Notes | Safari (textarea) | Chrome (textarea) | VS Code | Terminal |
|---|---|---|---|---|---|---|
| `/kl` single line | | | | | | |
| `/ml` multiline (newline handling differs by app) | | | | | | |
| `;café` Unicode shortcut + emoji body | | | | | | |
| `brb␣` delimiter (space re-typed after the expansion) | | | | | | |
| New snippet via `keyloom add` works without restarting the agent | | | | | | |

| Condition | Expected | Result |
|---|---|---|
| Password field (Safari login form) | no expansion; Secure Input blocks keystrokes | |
| Type `/k`, switch app with the mouse, type `l` | no expansion (mouse click reset) | |
| Type `/k`, switch app with ⌘-Tab, type `l` | no expansion (⌘ chord reset) | |
| Type `/k` in app A, focus app B by other means (notification, Mission Control), type `l` | no expansion if the target-PID reset works | |
| Non-US layout (e.g. German: `/` is ⇧7) | `/kl` expands | |
| Dead key (é via ⌥e e) in a shortcut | conservative reset: may not expand (documented) | |
| IME active (Japanese Romaji) typing `/kl` | **known gap:** may expand from raw keys (Phase 3 guard) | |
| Sleep → wake, then `/kl` | expands; tap re-enabled if macOS disabled it | |
| `keyloom disable /kl` → type `/kl` → `keyloom enable /kl` | not expanded, then expanded again, no restart | |
| Restart the agent (`pkill -x KeyloomAgent; open -n …app`) | snippets persist | |
