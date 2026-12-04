# Benchmarks — Phase 0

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
| Multiline snippet | The only snippet is single-line; changing it means a rebuild and re-grant (comes in Phase 2 with the database) |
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
