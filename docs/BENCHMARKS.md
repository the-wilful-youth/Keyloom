# Benchmarks

Phase 0 (§§1–10) is validated and tagged `phase0-validated`. Phase 1 results are in §11 (real agent: §11.4; Phase 0 vs Phase 1: §11.5). Phase 10 automated measurements are in §12, the RC 1.0.0 direct-execution run in §13, the launchd-managed, certificate-signed idle run in §14, the beta candidate's targeted run in §15. No benchmark has been run on a release-signed build yet.

## Phase 0

Status: **leak fix validated; waiting for maintainer review before Phase 1.**

- Machine: MacBookAir10,1 (Apple M1), macOS 27.3 (26C5056a).
- Raw data: `Benchmarks/results/` (each section names its files).

This document keeps three kinds of numbers apart:
- **Measured:** produced by the scripts in this repo; the raw files are committed.
- **Reported:** observed by the maintainer by hand and not re-measured by a script.
- **Target:** an engineering budget, not a result.

| Build | CDHash | Notes |
|---|---|---|
| Baseline (tag `phase0-baseline-leak`) | `8daffbc640e22947718781eb13c1a4a1683d179e` | Created a `CGEventSource` per expansion. Kept at `artifacts/baseline-8daffbc6/` (local, git-ignored). |
| Fixed | `b67b415a1581b690f40f34f88ec553a3d488aea7` | Creates one `CGEventSource` and reuses it. Neither binary was rebuilt during its measurements. |

## 1. Targets and status (fixed build)

| Metric | Target | Measured | Status |
|---|---|---|---|
| Expansion success | 100 % | 10,000 / 10,000 stress + all edge cases | ✅ |
| Recursive expansions | 0 | 0 in 10,000 | ✅ |
| Expansion latency p95 | < 20 ms | 7.34–7.97 ms per batch | ✅ |
| Idle CPU | < 0.1 % | 0.000 % mean and max (30 min, 60 × 30 s) | ✅ |
| Idle wakeups | 0 | 0 in 30 min; CPU time unchanged (7.57 s → 7.57 s) | ✅ |
| Fresh footprint | < 5 MiB | 2064 KB (2.02 MiB) | ✅ |
| Steady-state footprint | < 5 MiB | 4160 KB after 10,020 expansions; 4176 KB after 30 min idle | ✅ |
| Linear memory / VM growth | none | Flat from ≤ 104 expansions to 10,020 (table §3) | ✅ |
| Heap leaks | 0 | `leaks`: 0 leaks; 3556 nodes / 372 KB live | ✅ |
| RSS | < 15 MiB | 4.6–11.0 MiB (varies as macOS compresses pages) | ✅ |
| Network | 0 | No network symbols imported; no sockets open | ✅ (static + `lsof`; `nettop` not run) |

## 2. Methodology

- **Stress:** `Scripts/bench-expansion.sh N 40` runs `KeyloomBench.app`, a separate ad-hoc app (`com.keyloom.bench`) with its own grants. It types into the frontmost TextEdit document with a 40 ms gap between iterations and stops if TextEdit loses focus. Each run first does the 6 edge cases (4 of which expand), then N × `/kl`, with Return every 20 iterations.
- **Latency:** the time between the bench's own tap seeing its last shortcut key and seeing the agent's last inserted text event. That covers agent detection, the main-queue hop and event posting. It does **not** include TextEdit's handling or drawing.
- **Recursion:** each expansion must produce exactly 3 backspaces + 2 text events, otherwise it counts as an `unexpected_event_count`. One edge case also sends `/kl` stamped with the agent's own marker and expects no expansion.
- **Memory snapshots** (before and after each run): `footprint` (phys_footprint, peak, "Untagged" size and region count, total regions), `vmmap --summary` (allocated bytes in the default malloc zone), `ps` (RSS, CPU time).
- **CPU during stress:** `top -c d -s 1`. **Idle:** `Scripts/measure-idle.sh 1800 30`, with `top -c d` deltas and the first sample dropped.
- The checkpoints are cumulative batches of 100, 400, 500, 4,000 and 5,000. The edge cases add 4 expansions per batch, which is why the counts below aren't round.

## 3. Fixed build: memory at each checkpoint (measured)

| Expansions (cumulative) | Footprint | Untagged (size / regions) | Total VM regions | Heap allocated | RSS | File |
|---|---|---|---|---|---|---|
| 0 (fresh) | 2064 KB | 96 KB / 8 | 3136 | 100 K | 4752 KB | `stress-20261204-081924` (before) |
| 104 | 4096 KB | 240 KB / 18 | 3163 | 357 K | 11248 KB | `stress-20261204-081924` |
| 508 | 4128 KB | 240 KB / 18 | 3163 | 357 K | 10368 KB | `stress-20261204-081946` |
| 1,012 | 4128 KB | 240 KB / 18 | 3163 | 357 K | 9712 KB | `stress-20261204-082036` |
| 5,016 | 4160 KB | 240 KB / 18 | 3163 | 357 K | 6400 KB | `stress-20261204-082134` |
| 10,020 | 4160 KB | 240 KB / 18 | 3163 | 357 K | 6304 KB | `stress-20261204-082805` |
| + 30 min idle | 4176 KB | – | – | – | 5504 KB | `idle-20261204-083620` |

The ~2 MB rise between 0 and 104 expansions is a one-time warm-up: the first event posting, CoreGraphics and XPC state (`heap` shows 256 `xpc_dictionary_t` storage nodes), and dyld/ObjC class data. After that, regions and heap stay constant. Footprint rises by 80 KB (five 16 KB pages) from 104 expansions to 10,020 expansions plus 30 min idle, which is allocator page noise, not linear growth.

## 4. Fixed build: latency and CPU per batch (measured)

| Batch | n | p50 | p95 | p99 | max | min (ms) | Agent CPU mean / max |
|---|---|---|---|---|---|---|---|
| 1 | 100 | 4.742 | 7.338 | 8.546 | 9.041 | 2.434 | 0.70 % / 2.4 % |
| 2 | 400 | 4.511 | 7.741 | 8.999 | 10.674 | 2.303 | 0.65 % / 0.8 % |
| 3 | 500 | 4.509 | 7.971 | 9.160 | 10.499 | 2.325 | 0.65 % / 0.8 % |
| 4 | 4000 | 5.293 | 7.795 | 10.577 | 13.637 | 2.272 | 0.74 % / 0.9 % |
| 5 | 5000 | 5.386 | 7.534 | 10.635 | 13.252 | 2.268 | 0.75 % / 0.9 % |

Every batch had 0 failures, 0 unexpected event counts and 0 edge-case failures. The percentiles are per batch; individual samples weren't stored, so there's no pooled p95 over all 10,000. The worst batch p95 is 7.97 ms and the worst max is 13.6 ms. The agent used 7.54 s of CPU for 10,020 expansions, about 0.75 ms each.

## 5. Before and after

| | Baseline `8daffbc6` | Fixed `b67b415a` |
|---|---|---|
| Footprint after ~1,000 expansions | 20 MB | 4128 KB |
| Untagged regions after ~1,000 expansions | 1023 (16 MB) | 18 (240 KB) |
| Growth per expansion | +1 region, +16 KB (linear; +304 over the next 304) | 0 regions, 0 heap (flat to 10,020) |
| Latency p95 (n = 1000) | 7.81 ms | 7.97 ms (n = 500), 7.80 ms (n = 4000) |
| CPU during stress | 0.72 % | 0.65–0.75 % |
| Idle CPU / wakeups | 0.000 % / 0 (7 min partial) | 0.000 % / 0 (30 min) |

Baseline files: `stress-20261204-080656`, `stress-20261204-080947` and `idle-partial-20261204-075910.raw`.

## 6. Root cause

**Confirmed by experiment:** the leak came from creating a `CGEventSource(stateID: .privateState)` on every expansion and posting events from it. Each new source left one 16 KB untagged VM region behind. Creating the source once (`Sources/KeyloomAgent/main.swift`, `eventSource`) removed the growth completely, under the same harness, binary layout and workload.

What's still not known: why CoreGraphics keeps the region after the source is released. That's Apple's code. Creating sources alone, without posting, added only +96 KB per 1,000 in an isolated probe, so the mapping is probably created on first post from a source. That was not verified, because the probe had no PostEvent grant. A minimal reproduction would be worth filing with Apple Feedback.

The source is created at startup and used only on the main thread, where `expand()` runs through `DispatchQueue.main.async`. Its key-state table is private, and every posted key is a balanced down/up pair, so reusing it carries no state over between expansions.

## 7. Reported by the maintainer (manual, not re-measured)

Baseline build, 2026-12-04: idle CPU 0.0 % over five samples, footprint 3808 KiB, RSS 9296 KiB, 2 threads, 60 ms CPU time, and `/kl` expanded in TextEdit. Fixed build: the maintainer's `--diagnose` reported Input Monitoring preflight=true, tap created=true, PostEvent preflight=true.

## 8. Not measured / unverified

- **Energy in watts:** top's POWER score is 0.00 idle and ~0.7 under load, which is a relative measure. Watts need `sudo powermetrics --samplers tasks --show-process-energy`.
- **Stability over several hours or days:** not measured (longest run was 30 min idle plus ~15 min of stress).
- **Disk writes:** `fs_usage` needs root, so only a static check was done: the agent imports no file-write API besides `fputs` to stderr.
- **Network:** checked statically and with `lsof`. `nettop` not run.
- **Power source:** the baseline stress ran on AC and the fixed-build idle on battery. The fixed-build stress source wasn't recorded separately.
- **Apps other than TextEdit:** not tested.

## 9. Remaining manual tests

| Test | Why it isn't automated |
|---|---|
| Multiline snippet | Done in Phase 1 (TextEdit only, §11.4.1) |
| Switching apps during an expansion | Needs a human, or a second app driver |
| Other apps (Safari, Chrome, Notes, Mail, VS Code, Terminal, Slack…) | Phase 3 compatibility matrix |
| Password field / Secure Input | Should see no keystrokes; needs a manual check |
| Non-US keyboard layout, dead keys, IME | Needs changing the input source by hand |
| Sleep / wake, fast user switching | Manual |
| Revoking PostEvent while running (degraded mode) | Manual: revoke, type `/kl`, check stderr |
| Multi-hour stability; `sudo powermetrics` energy | Time / root |

## 10. Reproduce

```sh
open -n .build/arm64-apple-macosx/release/KeyloomAgent.app      # agent running, granted
Scripts/bundle-bench.sh                                          # once; grant KeyloomBench.app both permissions
Scripts/bench-expansion.sh 1000 40                               # brings TextEdit to the front; don't touch input
Scripts/measure-idle.sh 1800 30                                  # 30 min, no typing
```

**After validation, remove the harness's grants:** System Settings → Privacy & Security → Input Monitoring and the PostEvent/override pane → select **KeyloomBench** → "−". Then `rm -rf .build/arm64-apple-macosx/release/KeyloomBench.app`. Keyloom doesn't modify TCC itself.

## 11. Phase 1 — persistent snippet engine

Status: **integration run done 2026-12-05 on agent `4ee7a9d2…`; NOT validated.** It found one defect (§11.4.6), since fixed in source and unit-tested; the fixed build hasn't been measured. All re-runs are deferred to Phase 10 (docs/VALIDATION_BACKLOG.md). Everything below is labelled with how it was produced.

### 11.1 Datasets (`Scripts/gen-dataset.py`, deterministic)

Every dataset contains the 7 bench fixtures (`/kl`, `/ml`, `;café`, `brb`, `/email`, `mail`, `/off`). Generated snippets use `;gNNNNN` (immediate) or `dNNNNN` (delimiter) shortcuts. Content length: 70 % are 20–200 characters, 25 % are 200–1,000 and 5 % are 1,000–4,000. 20 % are multiline, 5 % contain emoji or non-Latin text, 10 % use the delimiter trigger and 5 % are disabled.

| Snippets | Content chars mean / median / max | Total chars | Multiline | Delimiter | Disabled | DB size | Import (debug CLI) |
|---|---|---|---|---|---|---|---|
| 10 | 36 / 16 / 113 | 358 | 2 | 1 | 1 | 28,672 B | 0.017 s |
| 100 | 382 / 150 / 3,889 | 38,238 | 12 | 10 | 7 | 98,304 B | 0.019 s |
| 1,000 | 335 / 144 / 3,992 | 335,073 | 160 | 100 | 44 | 651,264 B | 0.057 s |
| 10,000 | 343 / 148 / 3,999 | 3,428,065 | 1,524 | 1,011 | 473 | 6,438,912 B | 0.409 s |

### 11.2 Matcher comparison (measured, `KEYLOOM_PERF=1 swift test -c release --filter matcherComparison`)

The test types ~230,000 simulated keystrokes (prose with real shortcuts mixed in) through both matchers, which find identical hits.

| Snippets | Hash probe per distinct length (shipped) | Reverse trie (test only) |
|---|---|---|
| 10 | 0.71 µs per keystroke | 0.14 µs |
| 100 | 0.69 µs | 0.14 µs |
| 1,000 | 0.71 µs | 0.14 µs |
| 10,000 | 0.73 µs | 0.15 µs |

**Decision:** keep the hash matcher. Both are more than 1,000× under the 1 ms budget, and per-keystroke cost doesn't grow with snippet count for either. The trie is about 5× faster but allocates a heap node per character of every shortcut, and it would replace a matcher that was validated end to end in Phase 0.
**Caveat:** these datasets have few distinct shortcut lengths. The hash matcher costs one probe per distinct length (≤ 64).

### 11.3 Agent without the event tap (measured; `-DKEYLOOM_NO_TAP` test build, not the shipped binary)

These numbers isolate the storage, index and reload path. The real agent adds the tap and event posting; see §11.4.

| Snippets (enabled) | Initial index load | Warm reload (agent side) | `reload --wait` end to end | Cold start (exec → ready) | Footprint / RSS |
|---|---|---|---|---|---|
| 10 (9) | 2.8 ms | 0.9 ms | 1.2–1.9 ms | 16.0 ms | 2,816 KB / 5,648 KB |
| 100 (93) | 3.4 ms | 1.2 ms | 1.4–1.8 ms | 13.9 ms | 2,992 KB / 5,840 KB |
| 1,000 (956) | 7.8 ms | 3.6 ms | 4.0–18.0 ms | 18.5 ms | 4,192 KB / 7,056 KB |
| 10,000 (9,527) | 46.9 ms | 30–33 ms | 31–41 ms | 57.2 ms | 14 MB / 16,656 KB |

- **Cold start:** the first exec of a freshly built binary took **592 ms** (one-time code-signature evaluation). Later execs took 11–18 ms, and an external timer agreed (11.1–14.6 ms).
- **Idle:** 30 s idle gave 0.0 % CPU and 0 idle wakeups. `lsof` showed no open database file between reloads.
- **Coalescing:** 50 back-to-back `keyloom reload` processes produced 50 reloads, because each finished before the next notification arrived. Coalescing only applies to overlapping notifications.
- **Corruption:** with the database replaced by random bytes, the reload failed and the agent kept its last index (2 snippets). After `doctor --repair` and `reload`, it loaded the new database.

### 11.4 Real agent (measured, 2026-12-05)

| Build | Bundle ID | CDHash | Source |
|---|---|---|---|
| KeyloomAgent.app | `com.keyloom.agent` | `4ee7a9d2020bd23cf7052c9a73b989b62aed4922` | commit `47f3caa` (same tree as `ba91166`), branch `phase-1-validation` |
| KeyloomBench.app | `com.keyloom.bench` | `86136591e96c99c903b9191304910100919e5bfb` | same commit |

- Machine: MacBookAir10,1 (Apple M1), macOS 27.3 (26C5056a). Dataset runs on battery, idle run on AC.
- Neither bundle was rebuilt during the measurements. The maintainer's `--diagnose`: Input Monitoring preflight=true, tap created=true, PostEvent preflight=true, store initialised.
- Every run used an isolated database under `Benchmarks/datasets/` via `KEYLOOM_DB`. The real database (`~/Library/Application Support/Keyloom/keyloom.sqlite3`) was last modified at 20:43:37, before the first benchmark (20:54).
- Raw data: `Benchmarks/results/*-20261205-*` (each table names its files).

**Known harness false positive.** The edge case "events stamped with agent marker must be ignored (recursion guard)" reports `FAIL` in every run below, always with `expanded=false agentBackspaces=0`. The bench types `/kl` itself with the agent's marker, and its own tap then counts those 3 keyDowns as agent events. The Phase 1 negative-case check (`events == 0`) therefore fails on the bench's own keys. The agent emitted nothing: a recursive expansion would show 3 backspaces. The stress loop's per-expansion check (exactly 3 backspaces + 2 text events) found `unexpected_event_counts=0` everywhere. The grading is fixed in source (`Benchmarks/KeyloomBench/main.swift`). The granted bench binary predates the fix and wasn't rebuilt, to avoid another re-grant. All "edge_failures=1" below are this case only.

#### 11.4.1 Dataset scaling (`Scripts/bench-dataset.sh N 1000`)

| Snippets (enabled) | DB size | Initial index load | Cold start (exec → tap) | `reload --wait` end to end (5 runs, ms) | Footprint after start → after reloads (peak) | RSS after start | File |
|---|---|---|---|---|---|---|---|
| 10 (9) | 28,672 B | 3.7 ms | 53.3 ms | 2.6 2.0 2.0 1.8 3.4 | 2,688 KB → 3,312 KB (3,360 KB) | 5,600 KB | `dataset-10-20261205-205406` |
| 100 (93) | 98,304 B | 3.9 ms | 62.1 ms | 3.1 2.7 3.2 3.2 2.4 | 2,832 KB → 3,536 KB (3,648 KB) | 4,160 KB | `dataset-100-20261205-205623` |
| 1,000 (956) | 651,264 B | 8.8 ms | 71.9 ms | 9.4 10.6 12.3 9.7 9.2 | 3,680 KB → 4,800 KB (5,488 KB) | 6,576 KB | `dataset-1000-20261205-205812` |
| 10,000 (9,527) | 6,438,912 B | 40.1 ms | 92.1 ms | 50.9 51.5 34.4 49.9 49.8 | 8,864 KB → 14 MB (21 MB) | 11,744 KB | `dataset-10000-20261205-210000` |

Content sizes per dataset: §11.1. Cold start is measured from the kernel's process start time to tap creation and includes the initial load.

| Snippets | n | Expanded | p50 | p95 | p99 | max | min (ms) | Agent CPU mean / max | Footprint before → after 1,000 expansions | Edge cases |
|---|---|---|---|---|---|---|---|---|---|---|
| 10 | 1000 | 1000 | 3.939 | 5.196 | 8.869 | 11.862 | 1.927 | 0.77 % / 2.2 % | 3,312 KB → 4,769 KB | 12/13 (+ false positive) |
| 100 | 1000 | 1000 | 3.970 | 5.534 | 9.777 | 12.689 | 1.938 | 0.77 % / 2.2 % | 3,536 KB → 4,929 KB | 12/13 (+ false positive) |
| 1,000 | 1000 | 1000 | 3.889 | 5.758 | 9.715 | 12.318 | 1.930 | 0.78 % / 2.3 % | 4,800 KB → 6,177 KB | 12/13 (+ false positive) |
| 10,000 | 1000 | 1000 | 3.936 | 5.625 | 9.136 | 12.759 | 1.946 | 0.77 % / 2.2 % | 14 MB → 12 MB | 12/13 (+ false positive) |

Files: `stress-20261205-205413`, `-205629`, `-205818`, `-210007`. Edge cases that passed in every run: plain, rapid-burst prefix, backspace correction, caret move (no expansion), Unicode prefix, multiline `/ml`, Unicode shortcut `;café` with emoji body (5 backspaces), delimiter `brb␣` (4 backspaces, "be right back "), word boundary `xbrb␣` (no expansion), overlap `/email` beats `mail` (6 backspaces), `mail` alone, disabled `/off` (no expansion).

Latency doesn't depend on snippet count (p95 5.2–5.8 ms from 10 to 10,000), as the matcher comparison predicted (§11.2). The 10k footprint (14 MB) is over the 10 MiB budget, which applies to 1,000 snippets; it is reported, not gated.

#### 11.4.2 Live create / modify / delete (1k dataset, one agent pid 71145, no restart)

| Step | `reload --wait` | Bench (20 iterations) |
|---|---|---|
| baseline | – | 20/20 expanded |
| `keyloom delete /kl` | 955 snippets, 6.6 ms | 0/20 (correct: shortcut gone) |
| `keyloom add --shortcut /kl …` | 956 snippets, 11.2 ms | 20/20 |
| `keyloom edit /kl --content 'changed body'` | 6.5 ms | 0/20 match the old text; agent still sent 3 backspaces + the new body (correct) |
| `keyloom edit /kl` back | 11.0 ms | 20/20 |

Files: `stress-20261205-210207` … `-210336`. Each CLI change posts a notification and `reload --wait` posts another, so the agent log shows two reloads per step (generations 1→9).

#### 11.4.3 Failed reload, repair and restart

- **Failed reload** (copy of the 1k database, 4 pages overwritten with random bytes while the agent ran on it): `keyloom status` exit 5 (corrupt); the agent logged `reload failed, keeping last index (956 snippet(s))`; bench 20/20 expanded afterwards (`stress-20261205-210416`).
- **Repair:** `doctor --repair` kept the damaged file as `keyloom.sqlite3.corrupt-2026-12-05T15-34-37Z` (0600) and recovered **984 of 1,000** snippets: the 16 rows on the overwritten pages were lost, as expected for page-level damage. The agent reloaded the repaired file on its own (940 enabled) and expanded 20/20 (`stress-20261205-210446`).
- `reload --wait` reports "agent did not reload within 3.0 s" after a failed reload; it can't tell a failed reload from a slow one. The agent's stderr/log has the reason.
- **Restart persistence:** `pkill -x KeyloomAgent`, relaunch on the same database: 956 snippets reloaded, the edits from §11.4.2 still present (revision 3), every expansion in §11.4.4 used them.

#### 11.4.4 Regression on the 1k dataset: 10,000 expansions, leaks, idle

Staged batches of 100/400/500/4,000/5,000 on one agent (pid 72249), right after the restart above. File: `stress10k-1k-20261205-210516.txt` plus `stress-20261205-210518` … `-211346`.

| Expansions (cumulative) | Footprint | Peak | VM regions | Heap nodes | RSS | CPU time |
|---|---|---|---|---|---|---|
| 0 (after restart) | 3,616 KB | 3,856 KB | 3140 | 2,313 | 6,496 KB | 0.04 s |
| 100 | 5,377 KB | 5,425 KB | 3165 | 4,572 | 12,176 KB | 0.14 s |
| 500 | 5,409 KB | 5,425 KB | 3165 | 4,572 | 11,712 KB | 0.46 s |
| 1,000 | 5,425 KB | 5,425 KB | 3165 | 4,574 | 11,712 KB | 0.89 s |
| 5,000 | 5,441 KB | 5,457 KB | 3165 | 4,574 | 7,824 KB | 4.28 s |
| 10,000 | 5,457 KB | 5,473 KB | 3165 | 4,574 | 7,504 KB | 8.49 s |
| + 30 min idle | 5,457 KB | – | – | – | 4,800 KB | 8.60 s |

| Batch | n | p50 | p95 | p99 | max | min (ms) | Agent CPU mean / max |
|---|---|---|---|---|---|---|---|
| 1 | 100 | 3.974 | 7.918 | 9.992 | 10.793 | 2.099 | 0.68 % / 2.0 % |
| 2 | 400 | 4.003 | 6.290 | 10.687 | 13.054 | 1.972 | 0.70 % / 0.9 % |
| 3 | 500 | 4.457 | 5.945 | 6.859 | 12.476 | 2.011 | 0.77 % / 1.0 % |
| 4 | 4000 | 4.479 | 5.947 | 6.415 | 12.387 | 1.893 | 0.84 % / 1.0 % |
| 5 | 5000 | 4.481 | 5.949 | 6.894 | **22.456** | 1.953 | 0.84 % / 1.0 % |

- 10,000/10,000 expanded, 0 unexpected event counts (0 recursion or duplication).
- **No linear growth:** after the warm-up to 100 expansions (+1.7 MB, the same one-time CoreGraphics/XPC warm-up as Phase 0 §3), footprint rose 80 KB over 9,900 expansions and 30 min idle (five 16 KB pages); VM regions and heap nodes are constant.
- One sample in batch 5 took 22.5 ms, above the 20 ms p95 budget; p95 and p99 are unaffected. Not investigated (single sample; the machine was in normal use).
- **`leaks`:** 0 leaks; 4,574 nodes / 860 KB live (`leaks-1k-20261205-212200.txt`). `heap`: the largest class is 956 × `Swift.StringStorage` (402 KB), one per enabled snippet body, as designed (`heap-1k-20261205-212200.txt`). `vmmap --summary`: `vmmap-1k-20261205-212200.txt`.
- **Idle** (`idle-20261205-212211`, 1,800 s, 60 × 30 s, AC): mean and max CPU 0.000 %, **0 idle wakeups**, POWER 0.00, footprint 5,457 KB unchanged. CPU time rose 0.11 s over 30 min (0.006 %, below `top`'s 0.1 % resolution); Phase 0 showed no change. The cause wasn't determined: candidates are keyDowns typed anywhere on the machine reaching the session tap (the run can't stop the user from typing in other apps) and kernel page compression (RSS fell 7.3 → 4.8 MB).
- `lsof` during stress and while idle: no database file descriptor, no sockets. `nettop -p <pid>`: no flows.

#### 11.4.5 Security and robustness checks

| Check | Method | Result |
|---|---|---|
| No keystroke persistence or logging | `log show --last 40m` for KeyloomAgent: no persisted entries; source: the only per-expansion log is `log.debug("expansion performed")` with no content; no file-write symbols imported; `lsof` shows no files | ✅ |
| IPC can't inject text or run commands | Notifications carry no payload; the agent registers only `com.keyloom.snippets.changed` (→ reload from the 0600 file). `notifyutil -p` of `snippets.changed`, `agent.reloaded` and an unrelated name from another process: exactly one reload, nothing else | ✅ (spoofing causes a harmless reload) |
| IPC requests validated | There is no request payload to validate; the reloaded data goes through `ShortcutIndex` validation and storage constraints | ✅ by design |
| Reloads don't block the hot path | 487 reloads of the 10k index (~10/s) during 500 expansions: p95 7.0 ms, max 10.2 ms, 0 unexpected events; agent CPU 33 % (reload cost) | ✅ latency; ❌ **4 missed expansions**, see §11.4.6 |
| Concurrent CLI updates | 40 adds + 20 edits of one snippet + 10 deletes in parallel on a copy: 40/40 adds; 1 edit won, 19 got exit 4 (revision conflict, no lost update); 8 deletes + 2 not found; `integrity_check` ok; counts consistent (1,032 live + 9 tombstones) | ✅ |
| Invalid imports can't replace data | duplicate, bad shortcut, conflict, immediate-suffix conflict, wrong format, newer version, truncated JSON, random bytes, over-long content: all exit 4; database content hash unchanged | ✅ |
| Recovery keeps the damaged database | §11.4.3 | ✅ |
| Benchmark databases isolated | `KEYLOOM_DB` per dataset, 0700 dirs / 0600 files; real database untouched | ✅ |
| No network | No network/XPC symbols (`nm -u`), no sockets (`lsof`), no flows (`nettop`), no entitlements | ✅ |
| Unauthorized processes can't modify storage | Other users: 0600/0700. **Same user: not protected**, see docs/PHASE1.md "Security considerations" | partial (documented) |

#### 11.4.6 Defect: a reload during a shortcut drops the typed prefix

**Observed:** with ~10 index swaps per second (`keyloom reload` in a loop on the 10k dataset), 496/500 expanded and the `mail` edge case missed (`stress-20261205-215423`). No incorrect text and no extra events; the shortcut simply didn't fire.
**Root cause (code inspection):** `install()` in `Sources/KeyloomAgent/main.swift` replaces the typing buffer with an empty one on every swap. Keys typed before the swap are forgotten, so a shortcut straddling a reload can't match. With normal use (a reload only after a CLI change) the window is a single reload, but it's real.
**Fix (applied after this run, unit-tested only):** the per-keystroke state moved to `KeystrokeEngine`; a reload replaces only the index and keeps the typed characters (docs/PHASE1.md "Reload during typing", 14 regression tests). Built into agent `f28b6437…`, not yet measured: VALIDATION_BACKLOG P1-1.
An earlier attempt (`stress-20261205-215354`) aborted after one case because TextEdit lost focus; the harness stops by design.

### 11.5 Phase 0 vs Phase 1

| | Phase 0 (`b67b415a`, 1 hard-coded snippet) | Phase 1 (`4ee7a9d2`, 1k dataset) | Note |
|---|---|---|---|
| Binary size | 98,864 B | 370,576 B | storage layer, Foundation, newer toolchain output |
| Fresh footprint | 2,064 KB | 3,616 KB (956 snippets) | snippet bodies in memory (~400 KB of strings), SQLite |
| Footprint after 10,000 expansions | 4,160 KB | 5,457 KB | same ~1.7 MB warm-up, then flat in both |
| Growth over 10,000 expansions | 0 regions, 0 heap | 0 regions, +2 heap nodes | flat |
| Leaks | 0 | 0 | |
| Latency p95 per batch | 7.34–7.97 ms | 5.95–7.92 ms | different days/power; don't read as a speed-up |
| Worst max | 13.6 ms | 22.5 ms (1 sample) | |
| CPU during stress | 0.65–0.75 % | 0.68–0.84 % | |
| CPU time per expansion | ~0.75 ms | ~0.85 ms | 8.45 s / 10,000 |
| Idle CPU / wakeups (30 min) | 0.000 % / 0 | 0.000 % / 0 | Phase 1: +0.11 s CPU time, unexplained (§11.4.4) |
| Cold start | not measured | 69–92 ms (warm), 53 ms at 10 snippets | |
| Snippet changes | rebuild + re-grant | `keyloom` CLI, live reload 2–12 ms (≤1k), 34–52 ms (10k) | |

### 11.6 Phase 1 acceptance (measured against the budgets)

| Criterion | Target | Measured | Status |
|---|---|---|---|
| Expansion success | 100 % | 100 % in the ~14,000 expansions run without a reload storm; **99.2 % (496/500) during ~10 reloads/s** | ❌ until §11.4.6 is fixed |
| Recursion | 0 | 0 unexpected events in every run | ✅ |
| Tests | all pass | 31 unit tests, 36 CLI checks | ✅ |
| Idle CPU / wakeups | < 0.1 % / 0 | 0.000 % / 0 (30 min) | ✅ |
| Footprint at 1k snippets | < 10 MiB | 5,457 KB steady state, peak 6,193 KB | ✅ |
| 10k snippets (reported, exempt) | – | 12–15 MB, peak 25 MB under reload storm | reported |
| Latency p95 | < 20 ms | 5.2–7.9 ms in every run | ✅ |
| Linear growth / leaks | none / 0 | flat; 0 leaks | ✅ |
| DB access per keystroke / polling / network | none | bodies in memory; no DB fd between reloads; 0 wakeups; no sockets | ✅ |
| Reliable live reload | yes | create/modify/delete/failed reload/repair all correct; drops in-progress shortcut on swap | ❌ (§11.4.6) |

### 11.7 Reproduce

```sh
Scripts/bench-dataset.sh 1000 1000                         # per dataset: 10, 100, 1000, 10000
K=$(swift build --show-bin-path)/keyloom; export KEYLOOM_DB=$PWD/Benchmarks/datasets/db-1000/keyloom.sqlite3
for b in 100 400 500 4000 5000; do Scripts/bench-expansion.sh $b 40; done
leaks $(pgrep -x KeyloomAgent); Scripts/measure-idle.sh 1800 30
pkill -x KeyloomAgent; open -n .build/arm64-apple-macosx/release/KeyloomAgent.app   # back to the real database
```

## 12. Phase 10 — automated, permission-free measurements (2026-12-06, branch `feat/complete-keyloom-v1`)

Measured without any macOS permission. Agent footprint, idle CPU, wakeups, expansion latency, template/form latency and
energy were **not** measured in this pass; they need the coordinated manual session (docs/VALIDATION_PLAN.md).

### 12.1 Matcher (`KEYLOOM_PERF=1 swift test -c release --filter matcherComparison`, ~230,000 simulated keystrokes)

| Snippets | Hash probe per length (shipped) | Reverse trie (test only) | Phase 1 (§11.2) hash |
|---|---|---|---|
| 10 | 0.74 µs | 0.14 µs | 0.71 µs |
| 100 | 0.71 µs | 0.16 µs | 0.69 µs |
| 1,000 | 0.72 µs | 0.17 µs | 0.71 µs |
| 10,000 | 0.75 µs | 0.18 µs | 0.73 µs |

Within run-to-run noise of Phase 1: the template flag in the index didn't measurably slow the plain-text matcher.

### 12.2 Binaries and packages (release, arm64, ad-hoc + hardened runtime)

| Artifact | Size | Phase 0 / 4 reference |
|---|---|---|
| KeyloomAgent | 1,514,960 B | 98,864 B (Phase 0), ~758 KB (Phase 4) |
| KeyloomApp | 5,332,232 B | – |
| keyloom (CLI) | 2,076,728 B | – |
| Keyloom-0.2.0.zip | 2,870,927 B | – |
| Keyloom-0.2.0.dmg | 3,185,396 B | – |

The agent links ApplicationServices, IOKit, Security and libsqlite3 (no AppKit, SwiftUI, ServiceManagement, CryptoKit
or networking symbols). Its larger binary (templates, forms, IPC v2, input-source and power observers) has an
**unmeasured** effect on resident memory; the < 10 MiB at 1k snippets budget must be re-measured (backlog RC-1).

## 13. RC 1.0.0 (4): direct-execution run (2026-12-06 23:40–23:43)

Measured, one run. The agent (`KeyloomAgent`, CDHash `c21faa32…`, ad-hoc + hardened runtime) was started directly
(`open`), not by launchd, against a 1k test database. MacBookAir10,1 (M1), macOS 27.3 (26C5056a), on battery.
Raw files: `Benchmarks/results/dataset-1000-20261206-234056.md`, `stress-20261206-234100.{md,log,cpu.raw}`,
`idle-20261206-234257.{md,raw}`. The leaks result (0) is from the session record (docs/IMPLEMENTATION_TRACKER.md);
no raw file is committed for it.

| Metric | Budget | RC 1.0.0 (4) | Status |
|---|---|---|---|
| Expanded | 100 % | 1,000 / 1,000; edge cases 17/17; templates 0 failures; counter 20/20 strictly increasing | ✅ |
| Plain expansion latency | p95 < 20 ms | p50 4.22, **p95 7.64**, p99 10.32, max 11.74 ms | ✅ |
| Template latency (n = 20 each) | – | p95 11.1 (`/kdate`), 15.4 (`/kcnt`), 10.6 (`/kmlu`) ms | recorded |
| Footprint, 1k dataset (960 enabled, 103 templates) | < 10 MiB | 5.5 MB after start; 6.8 MB after 5 reloads; **7.0 MB** after 1,000 expansions | ✅ |
| Idle CPU / wakeups | < 0.1 % / 0 | 0.000 % / 0, **60 s only** (2 × 30 s) | ✅ for 60 s; 30 min not run |
| Leaks | 0 | 0 (reported, see above) | ✅ |
| Cold start / index load | – | 73.7 ms after exec; index of 960 snippets 7.6 ms | recorded |
| `reload --wait` | – | 7.9–9.1 ms (5 runs) | recorded |

Compared with Phase 1 (§11.4.1, 1k dataset from the same generator, which now adds templates): p95 5.76 → 7.64 ms and footprint after 1,000
expansions 6,177 KB → 7,025 KB. Different days, power sources and a larger agent (templates, forms, IPC v2); don't
read it as a regression or a trend.

Not measured on the RC: a 30-minute idle run, multi-hour or multi-day stability (no long-term claim is made), form
latency, launchd-started expansion latency (idle under launchd: §14), energy in watts, apps other than TextEdit (backlog RC-1).


## 14. Launchd-managed agent, certificate-signed (2026-12-07)

Measured, one run (2026-12-07 01:25, AC power). Raw files: `Benchmarks/results/idle-20261207-012510.{md,raw}`
(footprint 4,896 KB at start and end, CPU time unchanged). The leaks result is from the session record
(docs/IMPLEMENTATION_TRACKER.md, 2026-12-07 01:00–01:27); no raw file is committed for it. The agent was build b9, signed with the local development certificate (`Keyloom Local
Development`, hardened runtime) and started by launchd (`com.keyloom.agent`), against a session test database (not the 1k dataset; its size was not recorded for this run).
MacBookAir10,1 (M1), macOS 27.3 (26C5056a). The agent sources were unchanged since the §13 build, so the §13
expansion latency numbers still describe this agent; they were not re-measured under launchd.

| Metric | Budget | Launchd agent b9 | Status |
|---|---|---|---|
| Idle CPU / wakeups | < 0.1 % / 0 | 0.000 % / 0, **60 s only** | ✅ for 60 s; 30 min **outstanding** |
| Footprint (session test database) | < 10 MiB at 1k snippets | 4.9 MB | recorded (not the 1k dataset; see §13 for 1k) |
| Leaks | 0 | 1 root leak: `OS_xpc_rich_error`, 368 bytes, inside Apple's libxpc; one-time, unchanged after ~2 min | P3, not Keyloom code; investigate only if it grows |

The **30-minute idle run is outstanding** (backlog RC-1), so idle CPU, wakeups and leak growth are claimed for
the measured 60 s / ~2 min only.

## 15. Beta candidate after S-04 (2026-12-07 01:59–02:02)

Measured, one run, because S-04 added a front-app check to the plain expansion path. Agent CDHash `d0c08eb2…`
(development certificate), pid 51561, started directly (not by launchd), 1k dataset (956 enabled snippets).
MacBookAir10,1 (M1), macOS 27.3 (26C5056a), AC power. Raw files: `Benchmarks/results/dataset-1000-20261207-015943.md`,
`stress-20261207-015947.{md,log,cpu.raw}`, `idle-20261207-020146.{md,raw}`. Latency percentiles and the leaks result
(0) are from the session record (docs/IMPLEMENTATION_TRACKER.md, 2026-12-07 01:30).

| Metric | Budget | Beta candidate | Status |
|---|---|---|---|
| Expanded | 100 % | 1,000 / 1,000; edge cases 17/17; counters strictly increasing | ✅ |
| Plain expansion latency | p95 < 20 ms | p50 6.13, **p95 8.76**, p99 11.07, max 14.33 ms (§13 RC: p95 7.64) | ✅ |
| Footprint, 1k dataset | < 10 MiB | 5.7 MB after start; 6.8 MB after reloads; **7.4 MB** after 1,000 expansions | ✅ |
| CPU during the run | – | 1.65 % mean, 5.8 % max (1 s samples) | recorded |
| Idle CPU / wakeups | < 0.1 % / 0 | 0.000 % / 0, **60 s only** | ✅ for 60 s; 30 min outstanding |

+1.1 ms p95 against §13 is one run each on different builds; don't read it as a trend.
