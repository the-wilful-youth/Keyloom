# Benchmarks — Phase 0

Status: **under review. Phase 1 is blocked** by a confirmed memory leak (§4).

- Machine: MacBookAir10,1 (Apple M1), macOS 27.3 (26C5056a), on AC power.
- Agent: `KeyloomAgent.app`, `com.keyloom.agent`, ad-hoc signed, CDHash `8daffbc640e22947718781eb13c1a4a1683d179e`, pid 82377. The binary was never rebuilt during these measurements.
- Raw data: `Benchmarks/results/` (file names are given in each section).

This document keeps three kinds of numbers apart:
- **Measured:** produced by the scripts in this repo; the raw files are committed.
- **Reported:** observed by the maintainer by hand and not re-measured by a script.
- **Target:** an engineering budget, not a result.

## 1. Targets and status

| Metric | Target | Measured | Status |
|---|---|---|---|
| Idle CPU | < 0.1 % | 0.000 % mean, 0.00 % max (7 min, 14 × 30 s) | ✅ on a partial run; the 30-min run is still to do |
| Idle wakeups | 0 | 0 over 7 min | ✅ partial |
| Footprint, fresh agent | < 5 MiB | 3856 KB (3.77 MiB) | ✅ |
| Footprint after 1,000 expansions | < 5 MiB, no unbounded growth | **20 MB, then 24 MB after 304 more** | ❌ **leak, ~16 KB per expansion** |
| RSS | < 15 MiB | 1.4–8.1 MiB (varies as macOS compresses pages) | ✅ |
| Expansion latency p95 | < 20 ms | 7.81 ms (n = 1000) | ✅ |
| Expansion success | 100 % | 1000/1000 and 300/300 | ✅ |
| Network activity | 0 | No network symbols imported; no sockets open | ✅ (static + `lsof`; `nettop` not run) |
| Idle polling | 0 | No timers in the agent; 0 idle wakeups | ✅ |

## 2. Expansion stress test (measured)

`Scripts/bench-expansion.sh 1000 40` → `stress-20261204-080656.{md,log,cpu.raw}`

| | Run 1 | Run 2 |
|---|---|---|
| Iterations (40 ms gap) | 1000 | 300 |
| Expanded / failed | 1000 / 0 | 300 / 0 |
| Unexpected event counts (not 3 backspaces + 2 text events) | 0 | 0 |
| Latency p50 / p95 / p99 / max (ms) | 4.703 / 7.810 / 8.940 / 10.825 | 4.923 / 7.758 / 8.738 / 9.120 |
| Latency min (ms) | 1.870 | 2.018 |
| Agent CPU during run (1 s samples) | mean 0.72 %, max 0.9 % (~11 expansions/s) | mean 0.69 %, max 0.9 % |
| Agent CPU time used | 0.76 s | 0.25 s |
| Footprint before → after | 3856 KB → 20 MB | 20 MB → 24 MB |

**What "latency" means here:** the time between `KeyloomBench`'s tap seeing its own last shortcut key and seeing the agent's last inserted text event. That covers agent detection, the main-queue hop and event posting. It does **not** include TextEdit's handling or drawing, so it isn't the full on-screen time.

## 3. Edge cases (measured, both runs)

| Case | Expectation | Result |
|---|---|---|
| `/kl` | Expands, exactly 3 backspaces | PASS |
| Rapid burst `abc/kl` with no inter-key delay | Expands | PASS |
| Backspace correction `/kx⌫l` | Expands | PASS |
| Caret move `/k←l` | Does **not** expand (buffer reset) | PASS |
| `/kl` stamped with the agent's own marker (recursion guard) | Does **not** expand | PASS |
| Unicode prefix ` é✓日本/kl`, output containing `✓` | Expands; output text exactly matches | PASS |

Recursion is also checked on every stress iteration. Each expansion must produce exactly 3 backspaces and 2 text events. More would mean the agent re-expanded its own output. Result: 0 violations in 1,300 stress expansions.

## 4. Known issue: memory grows ~16 KB per expansion (measured)

- `footprint` shows the growth is **"Untagged" VM regions**: 1023 regions / 16 MB after run 1, then 1327 / 21 MB after run 2. That's +304 regions for about 304 expansions, so one 16 KB region per expansion. It's linear, not a plateau.
- Not the heap: `vmmap` shows the malloc zone at 2 MB dirty with 397 KB allocated.
- Isolated with `leakprobe` (scratch tool, not in the repo):
  - creating 1,000–50,000 `CGEvent`s levels off at +2.6 MB, so it isn't a leak;
  - creating 1,000 private `CGEventSource`s without posting adds +96 KB.
- **Hypothesis (unverified):** `expand()` creates a new `CGEventSource(stateID: .privateState)` per expansion, and posting from each new source maps a region that's never released. It's the only object created once per expansion. The probe couldn't post events (no PostEvent grant), so this is still unconfirmed.
- **Proposed fix:** create the source once and reuse it. It's a one-line change, but it changes the CDHash, so the agent needs to be granted again and then re-run with `bench-expansion.sh` and `measure-idle.sh`.
- **Impact if not fixed:** at 1,000 expansions a day, that's about 16 MB a day until the agent restarts.

## 5. Reported by the maintainer (manual, not re-measured)

From a manual session on 2026-12-04, before this benchmark run: idle CPU 0.0 % over five samples, footprint 3808 KiB, RSS 9296 KiB, 2 threads, 60 ms CPU time, 0 KiB variation, and `/kl` expanded in TextEdit. The script-measured fresh footprint (3856 KB) agrees with these within 1.3 %.

## 6. Idle stability (partial)

`idle-partial-20261204-075910.raw`: 14 samples × 30 s (7 min) gave 0.000 % CPU, 0 idle wakeups and a POWER score of 0.0. The run was stopped early so the stress test wouldn't overlap it. **The required 30-minute and multi-hour runs have not been done.** They should run on the leak-fixed binary.

## 7. Not measured / unverified claims

- **Energy in watts:** not measured. top's POWER score (0.0 idle, ~0.7 under load) is a relative score. Watts need `sudo powermetrics --samplers tasks --show-process-energy`.
- **Long-term stability (hours or days):** not measured.
- **Disk writes:** not measured (`fs_usage` needs root). Static check: the agent imports no file-write API besides `fputs` to stderr.
- **Network:** checked statically and with `lsof` only. `nettop` was not run.
- **Apps other than TextEdit:** not tested.
- **Battery power:** all runs were on AC.

## 8. Remaining manual tests

| Test | Why it isn't automated |
|---|---|
| Multiline snippet | The only snippet is single-line; changing it means a rebuild and re-grant (comes in Phase 2 with the database) |
| Switching apps during an expansion | Needs a human, or a second app driver |
| Other apps (Safari, Chrome, Notes, Mail, VS Code, Terminal, Slack…) | Phase 3 compatibility matrix |
| Password field / Secure Input | Should see no keystrokes; needs a manual check |
| Non-US keyboard layout, dead keys, IME | Needs changing the input source by hand |
| Sleep / wake, fast user switching | Manual |
| Revoking PostEvent while running (degraded mode) | Manual: revoke, type `/kl`, check stderr |
| 30-min idle on the fixed binary; multi-hour stability | Time |
| `sudo powermetrics` energy | Needs root |

## 9. Reproduce

```sh
open -n .build/arm64-apple-macosx/release/KeyloomAgent.app      # agent running, granted
Scripts/bundle-bench.sh                                          # once; grant KeyloomBench.app both permissions
Scripts/bench-expansion.sh 1000 40                               # brings TextEdit to the front; don't touch input
Scripts/measure-idle.sh 1800 30                                  # 30 min, no typing
```

When benchmarking is finished, remove the harness's grants: System Settings → Privacy & Security → Input Monitoring and the PostEvent/override pane → select **KeyloomBench** → "−". Then `rm -rf .build/arm64-apple-macosx/release/KeyloomBench.app`. Keyloom doesn't modify TCC itself.
