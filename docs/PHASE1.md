# Phase 1 — Persistent Snippet Engine: plan

Status: **implementation complete; final validation deferred to Phase 10** (docs/VALIDATION_BACKLOG.md, P1-1 … P1-13). Phase 1 is **not validated**: no `phase1-validated` tag exists. The integration run on agent `4ee7a9d2…` found one defect, which is fixed in source and unit-tested; the fixed build has not run with permissions. Baseline: tag `phase0-validated` (agent CDHash `b67b415a…`).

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
2. **The agent holds no open database connection while idle.** It opens, runs `quick_check`, reads enabled snippets and closes, in 9–12 ms at 1k and 34–52 ms at 10k snippets (measured, docs/BENCHMARKS.md §11.4.1). There's no file descriptor and nothing to wake up between reloads.
3. **Bodies live in memory, in the index.** That means no database access when a match fires, either. Ordinary snippets come to roughly 0.3 KB each, measured: 956 bodies = 402 KB of strings at 1k; 4.7 MB heap at 10k. `shortcut:` fetch-by-id-on-match if large libraries break the 10 MiB budget.
4. **Change notification: Darwin `notify_post("com.keyloom.snippets.changed")`** (libnotify, already in libSystem). It's mach-port based and event-driven, with no polling and no persistent connection. **It isn't authenticated.** Any local process can post it, but it carries no data: the agent only re-reads the trusted database file (mode 0600 in a 0700 directory). A spoofed post causes a harmless reload, and reloads are coalesced. The agent publishes `(generation << 32) | snippetCount` with `notify_set_state` and posts `com.keyloom.agent.reloaded` after each swap, so `keyloom status` / `reload --wait` can observe it. That state is informational and spoofable. Authenticated XPC (code-signing requirement on the peer) comes with the SMAppService Mach service in the app-bundle phase.
5. **Atomic swap:** the reload runs on a serial utility queue and produces a new immutable `ShortcutIndex`, which is assigned on the main thread (the same thread as the tap callback) and only the index is replaced: the typed characters are kept (see "Reload during typing"). If the reload fails (corrupt or missing database, newer schema), the last valid index is kept and an error is logged.
6. **Overlap rule (deterministic):** see "Overlap and delimiter behaviour" below.
7. **Delimiter trigger:** see "Overlap and delimiter behaviour" below.
8. **App change:** the buffer resets when a keyDown's target PID (`eventTargetUnixProcessID`) differs from the previous keyDown's. That's one integer read per keystroke, with no AppKit or notifications.
9. **Deletion = tombstone without content:** `deleted = 1`, and name, content and description are cleared. The id, revision and timestamps stay for future sync. The data a user deletes is actually gone from the row.
10. **No encryption at rest.** The database is protected only by file permissions and FileVault. This is documented.
11. **DB location:** `~/Library/Application Support/Keyloom/keyloom.sqlite3`. `KEYLOOM_DB` overrides it, for tests and benchmark datasets.

## Overlap and delimiter behaviour

How the agent decides, on every keystroke (`ShortcutIndex.match`):
1. **Immediate snippets first.** Check the end of the typing buffer against every immediate shortcut, longest length first. The first hit expands at once.
2. **Then delimiter snippets**, only if the key just typed is a delimiter: whitespace except newline (space, non-breaking space) or Unicode punctuation (`.`, `,`, `!`, `?`, `;`, `:`, `'`, `"`, `-`, `(`, `)` …). Check the characters before it, longest first. The shortcut must start at the beginning of the buffer or after a character that is not a letter or digit (word boundary).
3. **Delimiters are preserved.** For a delimiter snippet the agent erases the shortcut plus the delimiter (`length + 1` backspaces), then types the body followed by the same delimiter, so `brb␣` → `be right back␣` and `brb.` → `be right back.`. There is no "consume the delimiter" option in Phase 1; it is a fixed behaviour, verified by the bench (`brb␣`: 4 backspaces, "be right back ").
4. Return and Tab are not delimiters: they reset the buffer (Phase 0 behaviour). So `brb⏎` does not expand.

Overlaps, and what happens:

| Situation | Example | Behaviour |
|---|---|---|
| Same shortcut twice (any trigger) | `/a` immediate + `/a` delimiter | rejected on write ("duplicate shortcut") |
| Immediate shortcut inside another shortcut, not at its end | `/e` and `/email` | rejected on write: `/e` would fire first, `/email` could never be typed |
| Immediate shortcut is a suffix of an immediate shortcut | `mail` and `/email` | allowed; typing `/email` expands `/email` (longest wins on the same keystroke); typing ` mail` expands `mail` (bench-verified) |
| Immediate shortcut is a suffix of a **delimiter** shortcut | `rb` immediate and `brb` delimiter | **rejected on write** (added during integration validation): `rb` would fire on the last letter, before the delimiter arrives |
| Immediate shortcut inside a delimiter shortcut, not at its end | `/e` immediate, `/em` delimiter | rejected on write |
| Delimiter shortcut inside/suffix of another delimiter shortcut | `rb` and `brb`, both delimiter | allowed; `brb␣` → `brb` (longest first); `rb` needs a word boundary, so it never fires inside `brb` |
| Delimiter shortcut that is a prefix of another delimiter shortcut | `e` and `e.g` (both delimiter) | **known limitation:** typing `e.` fires `e` (`.` is a delimiter) before `e.g` can complete. Not rejected on write; avoid punctuation inside delimiter shortcuts that a shorter delimiter shortcut ends at |
| Immediate shortcut equal to delimiter shortcut + punctuation | `x.` immediate, `x` delimiter | allowed; `x.` expands the immediate one (immediate wins); `x␣` still expands the delimiter one |

## Reload during typing

The agent's per-keystroke state lives in `KeystrokeEngine` (`Sources/KeyloomCore/KeystrokeEngine.swift`): the current index plus a typing buffer bounded at 66 characters (longest possible shortcut + delimiter + boundary). A successful reload calls `install`, which replaces only the index; a failed reload calls nothing. Matching happens only on a keystroke, against the index that is current at that moment. Deterministic rules (each covered by `KeystrokeEngineTests`):

| Case | Behaviour |
|---|---|
| Unrelated snippet added or edited while a shortcut is half-typed (once or many times) | The shortcut still expands when completed |
| Reload just before the delimiter of a delimiter snippet | Expands on the delimiter |
| The body of the snippet being typed is edited | The new body is inserted |
| The snippet being typed is deleted or disabled | No expansion |
| The snippet being typed is renamed (`/kl` → `/kx`) | Only the new name matches; the already-typed `/k` counts toward it |
| Its trigger changes (delimiter → immediate) | The new trigger applies at the next keystroke |
| Reload fails | Index and typed characters unchanged |
| Focus moves to another process, caret key, click, ⌘/⌃ chord, Secure Input | Buffer reset (unchanged from Phase 0) |
| A reload by itself | Never expands. A shortcut typed before its snippet existed expands only if the *next* keystroke completes a match (immediate: no, because the shortcut is no longer at the end; delimiter: yes, if the next key is a delimiter) |
| Longest shortcut length changes | Nothing to resize: the buffer is always sized for the maximum |

**Notification flood mitigation.** The change notification is unauthenticated, so any same-user process can post it in a loop. Before reading, the reload worker `lstat`s the database. If device, inode, size, mtime and ctime are unchanged since the last attempt, it skips the read and only publishes the handled request. A flood therefore costs one `lstat` per coalesced batch (at most one running, one pending): no timers, no queue growth, no database reads. Every committed write changes mtime and `doctor --repair` replaces the inode, so real changes are never skipped. The stamp is taken before the read, so a write racing the read triggers one more reload. A flood on an unchanged *corrupt* file doesn't re-read it either. A same-user process that keeps rewriting the database can still force reloads; that is inside the same-user limitation below.

## Security considerations

- **Same-user limitation (file permissions).** The database is mode 0600 in a 0700 directory. That stops other macOS users (and non-admin processes running as other users). It does **not** stop any process running as you: such a process can read, modify or replace the database, and the agent will type whatever the database says on the next reload. 0600 is access control, **not encryption**; contents are clear text on disk, protected at rest only by FileVault.
- **Same-user limitation (IPC).** `com.keyloom.snippets.changed` is an unauthenticated Darwin notification; any local process can post it. It carries no data, so the worst a spoofer can do is trigger a reload of the trusted file (measured: one harmless reload). `com.keyloom.agent.reloaded` state is informational and spoofable, so `keyloom status` / `reload --wait` can be fooled by a same-user process; nothing security-relevant depends on it. Authenticated XPC (code-signing requirement on the peer) is planned for the app-bundle/SMAppService phase.
- **What a same-user attacker gains** that it doesn't already have: nothing beyond what it could do by typing synthetic events itself, which needs its own PostEvent grant. The database is a text-injection source for the agent, so treat write access to it like access to your keyboard.
- **No keystroke persistence:** the typing buffer is ≤ 66 characters in memory, never written or logged. Logs contain counts and error messages only.
- Exports are clear text (written 0600). `doctor --repair` keeps the damaged file (clear text) next to the database until you delete it.
- No network code, sockets or entitlements in the agent (`nm`, `lsof`, `nettop`).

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

| Part | Verified by |
|---|---|
| Core: model, validation, conflicts, delimiter trigger | 16 unit tests (incl. the immediate-suffix-of-delimiter conflict added in validation) |
| Storage: SQLite, migrations, salvage | 15 unit tests (CRUD, Unicode/multiline, duplicates, concurrency, invalid imports, corruption, newer schema, permissions, 10k load) |
| CLI | `Scripts/test-cli.sh`: 36 end-to-end checks incl. exit codes and `doctor --repair` |
| Agent: SQLite load, hot reload, delimiter, target-change reset | Real agent `4ee7a9d2…`, docs/BENCHMARKS.md §11.4 |
| Bench fixtures, datasets, matcher comparison | 13 edge cases on the real agent (1 harness false positive, fixed in source) |

## Integration validation (2026-12-05, agent `4ee7a9d2…`) — result: not validated; re-run deferred to Phase 10

Full numbers and raw files: docs/BENCHMARKS.md §11.4–§11.6. Summary:

| # | Criterion | Result |
|---|---|---|
| A1 | Unit tests | ✅ 31 unit + 36 CLI checks |
| A2 | `keyloom add` works without a restart | ✅ create/modify/delete live, reload 6–12 ms at 1k; ❌ a reload during a half-typed shortcut drops it (4/500 missed under ~10 reloads/s) |
| A3 | Corrupt DB: keep index, doctor, repair keeps original | ✅ (984/1,000 recovered after 4 random pages; 16 rows on damaged pages lost) |
| A4 | 100 % success, 0 recursion, p95 < 20 ms at 1k | ✅ without reload storms (14,000+ expansions, p95 ≤ 7.9 ms, one 22.5 ms max sample); ❌ under the reload storm |
| A5 | Idle CPU < 0.1 %, 0 wakeups, no DB fd | ✅ 0.000 %, 0 wakeups, no fd (30 min) |
| A6 | < 10 MiB at 1k; no linear growth | ✅ 5,457 KB; flat over 10,000; 0 leaks |
| A7 | Scaling 10/100/1k/10k | ✅ measured; 10k = 12–15 MB (over 10 MiB, exempt) |
| A8 | 0600/0700; no keystrokes in logs | ✅ |

**Since then:** the buffer-reset defect is fixed (`KeystrokeEngine`, 14 regression tests), notification floods no longer cause database reads, and the bench grading is corrected. Agent `f28b6437…` and bench `f6b0d03e…` are built from that source but have not run with permissions. Everything above must be re-run on the release candidate: docs/VALIDATION_BACKLOG.md.

## Known limitations

- A same-user process can modify the database or spoof notifications (see Security considerations).
- `reload --wait` can't distinguish a failed reload from a slow one (it times out; the reason is in the agent's stderr/log).
- `keyloom status` / `doctor` compare the database they opened with whatever database the running agent loaded; with `KEYLOOM_DB` pointing elsewhere they report a spurious count mismatch.
- `doctor --repair` loses rows stored on damaged pages.
- Delimiter shortcuts containing punctuation can be pre-empted by a shorter delimiter shortcut (overlap table above).
- Agent idle CPU time rose 0.11 s in 30 min (0.006 %, 0 wakeups); cause not determined.
- One expansion sample took 22.5 ms (of 10,000); not investigated.
- `eventTargetUnixProcessID` app-change reset still unverified (manual check below).
- Tested only in TextEdit; energy in watts and multi-hour stability not measured.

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
