# Performance audit (2026-12-07)

Scope: the expansion agent (`KeyloomAgent`), the libraries it links (`KeyloomCore`, `KeyloomStorage`, `KeyloomTemplates`) and, statically, the app's library window at large sizes. Audit of the tree at `b4d8c4f` (`main`).

Number kinds, kept apart as in [benchmarks.md](development/benchmarks.md):
- **Existing (cited):** measured earlier by the repository's scripts; source file named.
- **New (offline harness):** measured for this audit, in a separate process that links the libraries. It runs no agent, posts no events, uses no event tap and reads no real database. These numbers describe the agent's code paths, not the running agent.
- **Static:** read from the code, not measured.
- **Target:** the audit brief's targets. AGENTS.md's budgets differ in one place (expansion p95 < 20 ms there, < 10 ms here); both are shown.

## 1. Methodology

### Existing measurements

`KeyloomBench.app` drives the real agent against TextEdit; `footprint`, `vmmap`, `leaks`, and `top -c d` for CPU and idle wakeups. See [benchmarks.md](development/benchmarks.md) §Methodology. They were not re-run: the brief rules out starting the agent, posting keystrokes or using launchctl.

### New measurements (offline harness)

- **Machine:** MacBookAir10,1 (Apple M1, 8 GB), macOS 27.3 (26C5056a), Swift 6.4.2, `-c release`. **On battery.** Other build jobs were running: load average was 11.4 during repetition 2 and 3–5 during repetitions 1 and 3. Repetitions 1 and 3 agree to within a few percent, and the tables use them. Repetition 2 was 2–4× slower and is reported only as a noise warning.
- **Harness:** a scratch SwiftPM package outside the repository (`$TMPDIR/…/scratchpad/keyloom-perf`). Its `KeyloomCore`, `KeyloomStorage` and `KeyloomTemplates` targets are symlinks to the repository's `Sources/` (unchanged), plus one executable, `perf`. It isn't checked in. Its `load` command copies the agent's `loadIndex()` (`Sources/KeyloomAgent/main.swift:266-290`) step by step: open the store with the default `checkIntegrity: true`, `indexEntries()`, compile the templates, resolve snippet references, read variables, build `ShortcutIndex`, read exclusions. Each phase is timed.
- **Datasets:** `Scripts/gen-dataset.py N` (deterministic; 3 template fixtures), plus `1000t` = 1,000 snippets with 100 templates (the RC-1 mix). Each was imported through `SnippetStore.importArchive` into a temporary SQLite file. The CLI was not used, because it posts `com.keyloom.snippets.changed` and would wake the maintainer's running agent.
- **Memory:** `task_info(TASK_VM_INFO).phys_footprint` (the same metric as `footprint`) and its peak ledger; `malloc_zone_statistics` (heap in use). Deltas are taken from the harness's own baseline (≈ 1.55 MB), not from the agent's baseline (≈ 4.9–5.7 MB, measured).
- **Per-keystroke cost:** 250,000 keystrokes (prose with real shortcuts mixed in, 1 in 40) fed one `String` at a time through `KeystrokeEngine.type`, the same call the tap callback makes (`main.swift:78`). Mean = total ÷ count; the percentiles come from per-call timing, which adds about 40 ns of clock overhead.
- **Not covered:** `CGEvent` posting, the main-queue hop and the target app; the `CGEventTap` itself; launchd.

Commands (run from the scratch package):

```sh
swift build -c release
python3 -I <repo>/Scripts/gen-dataset.py N data/ds-N.json [TEMPLATES]
.build/release/perf build data/ds-N.json data/db-N.sqlite3    # import + DB size
.build/release/perf load  data/db-N.sqlite3                   # agent-equivalent load, 5 reloads, memory, matching
.build/release/perf worstmatch L                              # synthetic index with distinct lengths 2…L
.build/release/perf templates                                 # compile + evaluate representative templates
.build/release/perf app   data/db-N.sqlite3                   # app-side library costs at size N
.build/release/perf frontwindow                               # S-04 front-window lookup (SystemEvents.swift:14)
.build/release/perf secureinput                               # IsSecureEventInputEnabled() per call
```

`KEYLOOM_DB` was unset for every run, and every command takes an explicit path.

## 2. Baseline: existing measurements (cited)

| Metric | Result | Conditions | Source |
|---|---|---|---|
| Plain expansion latency | p50 6.13, p95 **8.76**, p99 11.07, max 14.33 ms | beta candidate, 1k (956 enabled), TextEdit, AC, direct start, 1 run | `stress-20261207-015947.md` |
| Template latency p95 | 8.64 (`/kdate`), **13.26** (`/kcnt`), 11.51 (`/kmlu`) ms, n = 20 | same run | same |
| Footprint, 1k | 5.7 MB at start → 6.8 MB after reloads → **7.4 MB** after 1,000 expansions | same run | `dataset-1000-20261207-015943.md`, stress |
| Idle CPU / wakeups | 0.000 % / 0 over **60 s** | beta candidate, direct start | `idle-20261207-020146.md` |
| Idle CPU / wakeups, launchd job | 0.000 % / 0 over 60 s; footprint 4.9 MB | build 9, session DB | `idle-20261207-012510.md` |
| Idle, 30 min | 0.000 % / 0 | **earlier builds only** (12-04, 12-05) | `idle-20261204-083620.md`, `idle-20261205-212211.md` |
| Leaks | 0 (direct start); 1 × 368 B `OS_xpc_rich_error` inside libxpc (launchd start, one-time) | | benchmarks.md |
| Index load / reload, 1k | 5.6 ms / `reload --wait` 9.7–12.2 ms | beta candidate | dataset-1000-20261207 |
| 10k dataset | load 40.1 ms; reload 34–52 ms; footprint 8.9 MB at start → **14 MB** after reloads (peak 21 MB) | 2026-12-05 build, battery | `dataset-10000-20261205-210000.md` |
| Matcher microbenchmark | 0.71–0.75 µs/keystroke (10–10k snippets, **one** shortcut length) | `KEYLOOM_PERF=1 swift test` | benchmarks.md |

## 3. New measurements (offline harness; labelled, not end-to-end)

### 3.1 Dataset, load, reload, memory

Snippets column: generated (enabled, in the index). Load = first load in a fresh process. Reload = 5 warm reloads, each built while the previous snapshot is still alive (as the agent does). Index heap = heap that stays allocated after the first load.

| Snippets | DB size | Import | First load | Of which open + `quick_check` | Reload (warm) | Reload without `quick_check` | Index heap | Footprint Δ after load | Peak footprint during reloads |
|---|---|---|---|---|---|---|---|---|---|
| 10 (9) | 108 KB | 11 ms | 3.4 ms | 3.1 ms | 0.7 ms | 0.6 ms | 24 KB | 0.86 MB | 3.1 MB |
| 100 (93) | 188 KB | 8 ms | 3.6 ms | 3.1 ms | 1.0 ms | 0.8 ms | 72 KB | 0.99 MB | 3.4 MB |
| 1,000 (956) | 828 KB | 29 ms | 6.3 ms | 3.9 ms | 3.6–3.8 ms | 2.8 ms | 517 KB | 1.8 MB | 5.2 MB |
| 1,000 + 100 tpl (960) | 796 KB | 30 ms | 6.8 ms | 4.0 ms | 3.9–4.3 ms | 3.1 ms | 550 KB | 1.8 MB | 5.3 MB |
| 10,000 (9,527) | 7.3 MB | 251 ms | 34–59 ms | 13–37 ms | 31–34 ms | 24–26 ms | 4.6 MB | 7.2 MB | 23.0 MB |
| 100,000 (95,155) | 73.7 MB | 2.6 s | 635–652 ms | 345–348 ms | **389–423 ms** | 280–296 ms | **46.3 MB** | **57 MB** | **109 MB** |

- Where the first load of 100k goes: open + `quick_check` 345 ms, the `indexEntries` query and String decoding 173–186 ms, `ShortcutIndex` build 114–121 ms. Template compilation is negligible (0.5 ms for 100 templates).
- The index costs about 500 B of heap per snippet at a mean body of 351 characters. Bodies dominate, because they are held in memory (`ShortcutIndex.swift:5`).
- The agent's own baseline is ≈ 5 MB (measured). Added to the deltas above, the projected agent footprint is ≈ 7 MB at 1k (consistent with the 7.4 MB measured), ≈ 12–14 MB at 10k (consistent with the 14 MB measured) and **≈ 60–65 MB steady at 100k, ≈ 110 MB peak during a reload**. The 100k values are projections, not agent measurements.
- At 100k the generated JSON archive is 48.9 MB, under the 50 MB import cap (`SnippetArchive.maxBytes`, `Snippet.swift:179`) by only 2 %.

### 3.2 Per-keystroke matching (`KeystrokeEngine.type`)

| Index | Mean | p50 | p99 |
|---|---|---|---|
| 9 / 93 / 956 / 9,527 / 95,155 snippets (gen-dataset; 5 immediate lengths + delimiter) | 2.3 / 3.1 / 2.9–3.0 / 3.0–3.1 / 3.1–3.2 µs | 2.3–3.3 µs | 3.7–6.1 µs |
| Synthetic, distinct lengths 2…8 | 6.0 µs | | |
| Synthetic, 2…16 | 16.5 µs | | |
| Synthetic, 2…32 | 53 µs | | |
| Synthetic, 2…64 (cap) | **189 µs** (450 µs under load) | | |

The cost doesn't depend on the number of snippets (confirmed up to 95k). It grows with the number of distinct shortcut lengths times their length: roughly quadratic in the longest shortcut. That is because every probe builds a `String` from a `[Character]` slice (`ShortcutIndex.swift:80, 89, 120`), and plain prose never resets the 66-character buffer. Realistic datasets cost 3 µs, about 4× the microbenchmark's 0.72 µs, which used a single length.

### 3.3 Template evaluation (`TemplateEngine.evaluate`, steady state, n = 5,000)

| Template | Compile | First evaluation | p50 | p99 |
|---|---|---|---|---|
| `Year {date:yyyy} ✓` | 352 µs* | **15.2 ms** (cold ICU / DateFormatter) | 317 µs | 1.64 ms |
| `CNT-{counter:bench\|6}.` (in-memory counter) | 1.1 ms* | 6 µs | 0.8 µs | 0.8 µs |
| multiline unicode + `{date:yyyy-MM-dd}` | 16 µs | 389 µs | 211 µs | 404 µs |
| `{var:name\|…}` + `{cursor}` | 19 µs | 2 µs | 0.7 µs | 0.8 µs |
| `{date:EEEE d MMMM\|+7d}` | 48 µs | 367 µs | 287 µs | 318 µs |
| `{upper:…} {date:iso}` | 8 µs | 985 µs | 575 µs | 1.04 ms |
| `{date:…} at {time:HH:mm}` | 9 µs | 481 µs | 413 µs | 876 µs |
| `{snippet:/sig}` | 55 µs | 3 µs | 0.7 µs | 0.8 µs |
| 4 KB plain + `{date:yyyy}` | 302 µs | 292 µs | 214 µs | 248 µs |

\* first compile in the process, which includes one-time warm-up.

Date and time tokens cost 0.2–0.6 ms per evaluation because a new `DateFormatter` or `ISO8601DateFormatter` is created every time (`TemplateEvaluator.swift:382, 387`). The first date evaluation after the agent starts costs ≈ 15 ms. Evaluation runs on `templateQueue`, not in the tap callback. The `/kcnt` template's 13 ms end-to-end p95 is therefore mostly the SQLite counter transaction plus three queue hops, not evaluation. That is inferred from the code, not profiled.

### 3.4 System calls on the expansion path

| Call | Where | p50 | p95 | Max / first call |
|---|---|---|---|---|
| `frontWindowOwnerPID()` (`CGWindowListCopyWindowInfo` + bridging to Swift dictionaries), 6 on-screen windows | `SystemEvents.swift:14`, called **twice per plain expansion** (`main.swift:82` in the tap callback, `:152` before posting) | 0.26–0.37 ms | 0.30–0.56 ms | 2.4–3.9 ms |
| `IsSecureEventInputEnabled()` | per keystroke, `main.swift:63` | 41 ns | 42 ns (p99) | **48 ms on the first call in a process** |

The two window-list reads therefore cost about 0.5–0.7 ms of the 6.1 ms p50 latency at 6 windows. That is an estimate; the cost grows with the number of on-screen windows, which was not varied.

### 3.5 App side (library window), same datasets

| Operation (main actor) | 1k | 10k | 100k | Code |
|---|---|---|---|---|
| `store.all()` load | 2.7 ms, +1.7 MB | 25 ms, +8.4 MB | **318 ms, +84 MB** | `SnippetLibrary.swift:83` |
| Search filter over all snippets, one evaluation (`invoice` / no match / two terms) | 16–20 ms | 140–190 ms | **1.5–1.9 s** | `SnippetLibrary.swift:48`, `SnippetFilter.swift:7-12` |
| Folder badges (3 folders) | 0.4 ms | 3.5 ms | 42 ms | `SnippetLibrary.swift:49`, `MainWindow.swift:132` |
| Insert one snippet (validation + conflict check against every shortcut) | 11 ms | 100 ms | **1.3 s** | `SnippetStore.swift:799-805`, `Snippet.swift:147` |

`visible` is a computed property, and the view reads it twice per render: `MainWindow.swift:156` (the `List`) and `:175` (`isEmpty`). Each character typed in the search field therefore costs about 2 × the filter row on the main thread: ≈ 35 ms at 1k, ≈ 0.3 s at 10k, ≈ 3 s at 100k. That is computed from the table above; UI responsiveness was not measured (static assessment). After a save, `didWrite` (`:159-161`) reloads the whole library (`store.all()` again).

## 4. Target-by-target verdict

| Target | Verdict | Evidence |
|---|---|---|
| Agent RAM < 10 MB | **Met at 1k** (7.4 MB after 1,000 expansions; one run, direct start). **Not met at 10k** (14 MB measured, earlier build). **Projected not met at 100k** (≈ 60–65 MB steady, ≈ 110 MB reload peak; harness). AGENTS.md scopes the budget to 1k. | §2, §3.1 |
| Idle CPU < 0.1 % | **Met for 60 s** (beta candidate, direct start, and launchd job). **30 min unmeasured on the beta**; earlier builds passed 30 min. | §2 |
| Near-zero idle wakeups | Same as idle CPU: 0 over 60 s; 30 min unmeasured on the beta. Static: no timers, no polling in the agent (§5). | §2, §5 |
| Expansion p95 < 10 ms (controlled) | **Met for plain expansions**: 8.76 ms (one run, 1k, TextEdit, AC). The margin is 1.24 ms, inside run-to-run spread (the RC's p95 was 7.64 ms). **Not met for the counter template**: `/kcnt` p95 13.26 ms (n = 20); it meets AGENTS.md's 20 ms. Unmeasured under launchd, on battery, in other apps, at 10k/100k end-to-end. | §2, §3.4 |
| Zero leaks | **Met for Keyloom code**: 0 (direct start). Strictly not met under launchd: one 368 B one-time leak inside libxpc (not Keyloom code, P3). Multi-hour runs unmeasured. | §2 |
| Zero permanent polling | **Met (static).** Agent: no `Timer`, `DispatchSourceTimer` or repeating loop; the one `asyncAfter` is a bounded 7-step focus wait after a form submission (`Forms.swift:147-153`). App: a 5 s re-check loop runs only while a requested permission is unverified, capped at 60 s (`AgentMonitor.swift:169, 242-246`). | §5 |
| Zero mandatory network | **Met (static).** No networking imports or calls in Agent, Core, Storage, Templates or IPC. The app uses `URLSession` only from the user-initiated "Check for Updates…" (`ArchiveTransfer.swift:156`, `UpdateChecker.swift:230, 239`). **Unmeasured dynamically:** `Scripts/measure-network.sh` exists, but no `net-*` result is in `Benchmarks/results/`. | §5 |
| No browser runtime in the agent | **Met (static).** No `WebKit`, `WKWebView` or `JavaScriptCore` anywhere in `Sources/`. The agent imports ApplicationServices, Carbon.HIToolbox, CoreGraphics, Foundation (NSXPC), IOKit and notify. | §5 |

## 5. Static review

- **Timers and polling:** listed in §4. Agent idle = `CFRunLoopRun` with a Mach-port tap source, Darwin notify, distributed notifications, an IOKit power port and signal sources. Nothing is time-driven.
- **Tap callback hot path** (`main.swift:55-92`): per keystroke, 3 `getIntegerValueField` calls, `IsSecureEventInputEnabled` (41 ns), a set lookup, `keyboardGetUnicodeString` into a reused buffer, one small `String`, `KeystrokeEngine.type` (3 µs typical). With no exclusions there is no system call per keystroke. Small strings (≤ 15 UTF-8 bytes) don't allocate on the heap, so allocation per keystroke is near zero for typical shortcuts. Longer probes allocate (§3.2). No logging per keystroke.
- **Main-thread work on a match:** `CGWindowListCopyWindowInfo` runs synchronously inside the tap callback for every plain match (`main.swift:82`, via `currentContext`), and again before posting (`:85`, `:152`). The tap is listen-only, so it never delays the user's events, but it delays processing of the next ones.
- **Disk I/O on keystrokes:** none. Disk I/O happens only on reload (`reloadQueue`, utility QoS), on counter templates (`templateQueue`), on pause/resume (one small file) and at launchd start (crash-loop history).
- **Reload path:** every reload opens the store read-write with `checkIntegrity: true` (`main.swift:267` → `SnippetStore.swift:99`): a full `PRAGMA quick_check`, 26–28 % of reload time at 1k–100k. It reads every enabled body. Old and new snapshots coexist until the swap, so the peak is about 2× (§3.1). Coalescing and the stat-before-read on the file stamp (`main.swift:325-349`) bound notification floods.
- **Energy:** the agent plist sets `ProcessType Interactive` (`Configuration/com.keyloom.agent.plist:40-41`). That avoids background throttling of the tap; idle cost is nil because nothing runs. App Nap applies to apps, not to this launchd job. The benchmarks started the agent directly, so `ProcessType` was not in effect for the beta numbers. Energy in watts was never measured.
- **Scalability cliffs:** agent memory grows linearly with body bytes (§3.1). App search, saving and loading grow linearly on the main actor (§3.5). The matcher is quadratic in the longest shortcut length (§3.2). The import cap is close at 100k (§3.1).

## 6. Findings

No P0 (data loss, security, or a target broken at the documented 1k scale) or P1 was found.

| ID | Sev | Finding | Location | Evidence |
|---|---|---|---|---|
| PERF-1 | **P2** | Library search filters every snippet on the main actor, twice per render, on each character typed. ≈ 35 ms per character at 1k, ≈ 0.3 s at 10k, ≈ 3 s at 100k (computed from the measured filter cost; not measured in the UI). | `SnippetLibrary.swift:48`; `MainWindow.swift:156, 175`; `SnippetFilter.swift:7-12` | §3.5 |
| PERF-2 | **P2** | Saving a snippet in the app runs a conflict check against every shortcut and then reloads the whole library, synchronously on the main actor: 11 ms + 2.7 ms at 1k, 100 ms + 25 ms at 10k, 1.3 s + 0.3 s at 100k. | `SnippetStore.swift:799-805`; `SnippetLibrary.swift:159-161` | §3.5 |
| PERF-3 | **P2** | Agent memory is unbounded in library size: bodies are held in memory, ≈ 500 B per snippet. Projected ≈ 60–65 MB steady and ≈ 110 MB reload peak at 100k. The `shortcut:` note at `ShortcutIndex.swift:5` names this trigger. Budget met at 1k; already over 10 MB at 10k (measured). | `ShortcutIndex.swift:5, 37-38`; `main.swift:333` | §3.1, §2 |
| PERF-4 | P3 | Matcher cost is quadratic in the longest shortcut: 3 µs at realistic lengths, 189–450 µs per keystroke with 63 distinct lengths up to 64. The docs say "a keystroke costs at most a handful of lookups regardless of snippet count", which is true for the count but hides the length term. Each probe builds a fresh `String`, and prose never resets the 66-character buffer. | `ShortcutIndex.swift:3-4, 79-93, 120` | §3.2 |
| PERF-5 | P3 | Every reload runs `PRAGMA quick_check` (≈ 110 ms of a 400 ms reload at 100k; 0.8 ms of 3.6 ms at 1k), and the agent's reload is triggered by every app save. | `main.swift:267`; `SnippetStore.swift:99` | §3.1 |
| PERF-6 | P3 | Two `CGWindowListCopyWindowInfo` reads per plain expansion (S-04). The first runs inside the tap callback. ≈ 0.26–0.37 ms each at 6 windows (max 3.9 ms), so ≈ 10 % of p50 latency, rising with window count. | `main.swift:82-85, 146, 152`; `SystemEvents.swift:14-19` | §3.4 |
| PERF-7 | P3 | The plain-expansion p95 target of 10 ms has 1.24 ms of headroom on one run. The `/kcnt` template is at 13.26 ms p95 (over 10, under 20). | — | §2 |
| PERF-8 | P3 | One-time 368 B libxpc leak under launchd (already recorded; not Keyloom code). | — | benchmarks.md |
| PERF-9 | P4 | Date and time tokens create a formatter on every evaluation (0.2–0.6 ms each); the first one after the agent starts costs ≈ 15 ms. Off the tap thread. | `TemplateEvaluator.swift:382, 387` | §3.3 |
| PERF-10 | P4 | The first `IsSecureEventInputEnabled()` call in a process took ≈ 48 ms (harness), and in the agent the first call happens inside the first keystroke's callback. Whether the start-up TIS call (`main.swift:534`) already warms HIToolbox is unverified. | `main.swift:63, 534` | §3.4 |
| PERF-11 | P4 | A 100k-snippet export (48.9 MB) is within 2 % of the 50 MB import cap; libraries with longer bodies can't be re-imported. | `Snippet.swift:179` | §3.1 |
| PERF-12 | P4 | Folder badges filter every snippet per folder on each sidebar render: O(snippets × folders), 42 ms at 100k with 3 folders. | `SnippetLibrary.swift:49`; `MainWindow.swift:132` | §3.5 |
| PERF-13 | P4 | "Erase data" sleeps the main actor in 0.1 s steps for up to 5 s while waiting for the agent to exit. It is a rare, user-initiated, bounded path. | `AppModel.swift:58-59` | static |

## 7. Recommendations (smallest change first)

1. **PERF-1:** compute `visible` once per change: cache it, invalidated on `snippets`, `sidebar` or `query`, and debounce the query by about 150 ms. Pre-fold one lowercased, diacritic-stripped search string per snippet at load. Beyond about 10k, use SQLite (FTS5 is in the system library) instead of filtering in memory. Fix the double read at `MainWindow.swift:175` either way.
2. **PERF-2:** check conflicts with targeted queries (`shortcut IN (prefixes and substrings of the new shortcut)` plus "existing immediate shortcuts that are substrings of it"). That is O(len²) indexed lookups instead of loading every shortcut. After a save, patch the one row in `snippets` instead of calling `store.all()`.
3. **PERF-3:** keep the decision explicit. The budget is defined at 1k and met. If 10k+ libraries are supported, store `rowid` plus a template flag in the index and fetch the body by primary key on a match (one indexed read off the tap thread, on the main-queue hop that already exists). Expected memory at 100k would be the key strings only, a few MB. This is a projection and needs measuring. It reintroduces I/O per match, never per keystroke.
4. **PERF-4:** probe the hash map with a `Substring` or a fixed-capacity buffer of `UnicodeScalar`/UTF-8 instead of building a `String` per length. Alternatively, skip lengths whose last character can't end any shortcut (a `Set<Character>` of final characters). Add the 2…64 case to `matcherComparison` so the documented bound is tested.
5. **PERF-5:** run `quick_check` only on the first load (and after a failed load), not on every reload. A corrupt file still fails the query and keeps the last index.
6. **PERF-6:** keep the S-04 semantics but drop the read inside the callback. Store the key-target pid at match time, and compare the front window only once, right before posting. Measure the 2-read and 1-read variants with KeyloomBench before deciding; the security owner must agree.
7. **PERF-9/10:** cache one `DateFormatter` per (format, locale, time zone) on `templateQueue`. Call `IsSecureEventInputEnabled()` once at start-up.

## 8. Measurement plan for outstanding items (needs the maintainer; agent and grants involved)

Use the bench grants already documented, with `KEYLOOM_DB` pointing at a dataset, never at the real database. Record power source and load average, and run each at least 3 times.

1. **30-minute idle, beta candidate:**
   - Direct start: start the agent on the 1k dataset (`Scripts/bench-dataset.sh 1000`, or the same `open -n --env KEYLOOM_DB=…` step it uses), then `Scripts/measure-idle.sh 1800 30`. No input. Lid open, AC power, display allowed to sleep.
   - Repeat under launchd: `keyloom agent start`, then `measure-idle.sh 1800 30` against the launchd pid.
   - Pass: 0.000 % mean CPU, 0 wakeups, footprint drift < 0.5 MB, `leaks` unchanged afterwards.
2. **100k end-to-end with the real agent:**
   - `Scripts/bench-dataset.sh 100000 1000` (the import is 48.9 MB, under the cap).
   - Record: cold start, index #1 load, 5 × `reload --wait`, `footprint` at start, after reloads and after the run (with peak), plain and template latency percentiles, and `leaks`.
   - Expected from the harness: load ≈ 0.65 s, reload ≈ 0.4 s, ≈ 60–65 MB steady, ≈ 110 MB peak.
   - Also run `Scripts/measure-idle.sh 300 30` at 100k to confirm a large index has no idle cost.
3. **Expansion p95 under realistic conditions:** 3 runs of `bench-expansion.sh 1000 40` on battery and on AC, under launchd, with 6 and with about 40 on-screen windows (to size PERF-6). Report the spread across runs, not a single p95.
4. **Network:** `Scripts/measure-network.sh <agent pid> beta` after the stress run, and on the app after a session that includes "Check for Updates…".
5. **App at scale (no agent needed):** open the library window on a copy of the 10k and 100k datasets (`KEYLOOM_DB`), then record a time profile in Instruments while typing a 6-character search and while saving one snippet. Confirms or refutes PERF-1 and PERF-2 in the UI.
6. **Energy:** `sudo powermetrics --samplers tasks -i 1000 -n 60` filtered to KeyloomAgent, idle and during a stress run.

New harness data in this audit: scratch package, not checked in. To keep it reproducible, the `load`, `worstmatch` and `templates` commands could become `KEYLOOM_PERF`-gated tests next to `matcherComparison`.
