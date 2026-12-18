# Benchmarks

How Keyloom's agent is measured, and the current results. All numbers are from one Mac: MacBookAir10,1 (Apple M1), macOS 27.3 (26C5056a). Summaries are in `Benchmarks/results/`.

This page keeps three kinds of numbers apart:
- **Measured:** produced by the scripts in this repository, one run each unless noted.
- **Reported:** observed by hand and not re-measured by a script.
- **Budget:** an engineering target from [AGENTS.md](../../AGENTS.md), not a result.

## Budgets

| Metric | Budget |
|---|---|
| Expansion success | 100 % |
| Expansion latency | p95 < 20 ms (hard release ceiling); preferred target p95 < 10 ms |
| Agent idle CPU / wakeups | < 0.1 % / 0 |
| Agent footprint at 1,000 snippets | < 10 MiB |
| Leaks | 0 |
| Network in the agent | none |

**Performance standard (agreed for beta.3, 2026-12-15).** A release may ship only with plain-expansion p95 below
20 ms on the release-signed build (hard ceiling; AGENTS.md). Below 10 ms is the preferred target: missing it is
recorded and investigated, but doesn't block. Earlier documents used "< 10 ms" as V-26's pass mark; that is now the
preferred target, not the gate. Templates are reported separately and are not gated (counters write to the database).

**What "expansion latency" measures (checked 2026-12-15 against `Benchmarks/KeyloomBench`):** the harness's own
listen-only tap timestamps its last shortcut key and the agent's last inserted text event, so the number covers
agent detection, the main-queue hop and event posting. It excludes the target app's handling and drawing, which is
what the agent budget is meant to bound. One sample per expansion: 1,000 plain expansions on a 1,000-snippet dataset,
40 ms between iterations, p50/p95/p99/max reported. A run is **invalid** (re-run allowed) if it aborts, if TextEdit loses
focus, or if it measured a build other than the one under test (the output folder is named
`<KeyloomVersion>-<build>-<time>` from the installed app's Info.plist).

**V-26 status (build 23): PASS (2026-12-15).** 1,000/1,000 expanded, plain p95 11.55 ms (p50 6.27, p99 12.59), on battery ([session record](acceptance-session-beta3.md#session-record-2026-12-15-build-23-release-signed)). Before that session: `Scripts/bench-isolated.sh` drives the installed `/Applications/Keyloom.app`,
which is beta.2 build 22; measuring build 23 needs it installed (release-signed, so existing grants still match) and
`KeyloomBench.app` with its own grants: both need the maintainer's approval
([acceptance session](acceptance-session-beta3.md), step D). The last attempt, build 22 on 2026-12-08
(`~/KeyloomTest/bench/1.0.0-beta.2-22-20261208-235753`), is **invalid**: it aborted ("TextEdit is no longer frontmost")
after the template cases (p95 `/kdate` 7.41, `/kcnt` 14.19, `/kmlu` 8.57 ms, 0 failures, counter strictly increasing;
9 edge cases passed; 0 leaks; footprint 7.0 MB) and before plain latency was recorded. The last valid plain figures are
build 21 (p95 11.38 ms) and the beta.1 builds below.

## Methodology

- **Harness:** `KeyloomBench.app` (`Benchmarks/KeyloomBench`, not shipped), a separate app (`com.keyloom.bench`) with its own Input Monitoring and PostEvent grants. It types into the frontmost TextEdit document with a fixed gap between iterations and stops if TextEdit loses focus. Each run first does the edge cases, then N expansions of a test shortcut, with Return every 20 iterations.
- **Latency:** time between the harness's own event tap seeing its last shortcut key and seeing the agent's last inserted text event. It covers agent detection, the main-queue hop and event posting, not the target app's handling or drawing.
- **Recursion:** each expansion must produce exactly the expected backspace and text events; one edge case sends a shortcut stamped with the agent's own marker and expects no expansion.
- **Memory:** `footprint` (phys_footprint, the primary metric, what Activity Monitor shows as "Memory"), `vmmap --summary`, `ps` (RSS, reported alongside; it includes shared pages); `leaks` for leaks.
- **CPU:** `top -c d -s 1` during stress. **Idle:** `Scripts/measure-idle.sh SECONDS INTERVAL` with `top -c d` deltas, first sample dropped, no typing.
- **Datasets:** `Scripts/gen-dataset.py` (deterministic): bench fixtures plus generated snippets; 70 % are 20–200 characters, 25 % 200–1,000, 5 % 1,000–4,000; 20 % multiline, 5 % emoji or non-Latin, 10 % delimiter trigger, 5 % disabled; the current generator also adds templates. Benchmarks run the agent with `KEYLOOM_DB` pointing at the dataset, never the real database.

### Reproduce

```sh
Scripts/bundle-bench.sh                 # once; grant KeyloomBench.app both permissions
Scripts/bench-dataset.sh 1000 1000      # dataset of 1,000 snippets, 1,000 expansions (brings TextEdit to the front; don't touch input)
Scripts/bench-expansion.sh 1000 40      # stress run against the running agent
Scripts/measure-idle.sh 1800 30         # 30 min idle, no typing
leaks $(pgrep -x KeyloomAgent)
```

`Scripts/run-benchmarks.sh` runs the sequence in one go. Afterwards remove the harness's grants (System Settings → Privacy & Security → select **KeyloomBench** → "−") and delete `KeyloomBench.app`. Keyloom never modifies TCC itself.

## Current results

### Beta candidate (2026-12-07, 01:59–02:02)

Measured after the plain-expansion path gained a front-app check (security finding S-04). Agent signed with the development certificate, started directly (not by launchd), 1k dataset (956 enabled snippets), AC power. Summaries: `Benchmarks/results/dataset-1000-20261207-015943.md`, `stress-20261207-015947.md`, `idle-20261207-020146.md`. Latency percentiles and the leaks result (0) are from the session record.

| Metric | Budget | Result | Status |
|---|---|---|---|
| Expanded | 100 % | 1,000 / 1,000; edge cases 17/17; counters strictly increasing | ✅ |
| Plain expansion latency | p95 < 20 ms | p50 6.13, **p95 8.76**, p99 11.07, max 14.33 ms | ✅ |
| Footprint, 1k dataset | < 10 MiB | 5.7 MB after start; 6.8 MB after reloads; **7.4 MB** after 1,000 expansions | ✅ |
| CPU during the run | – | 1.65 % mean, 5.8 % max (1 s samples) | recorded |
| Idle CPU / wakeups | < 0.1 % / 0 | 0.000 % / 0, **60 s only** | ✅ for 60 s |
| Leaks | 0 | 0 | ✅ |

### Launchd-managed agent (2026-12-07, 01:25)

Agent build 9, development certificate, started by launchd (`com.keyloom.agent`), session test database (not the 1k dataset), AC power. Summary: `Benchmarks/results/idle-20261207-012510.md` (footprint 4,896 KB at start and end, CPU time unchanged).

| Metric | Budget | Result | Status |
|---|---|---|---|
| Idle CPU / wakeups | < 0.1 % / 0 | 0.000 % / 0, **60 s only** | ✅ for 60 s |
| Footprint | < 10 MiB at 1k | 4.9 MB (session database) | recorded |
| Leaks | 0 | one root leak: `OS_xpc_rich_error`, 368 bytes, inside Apple's libxpc; one-time, unchanged after ~2 min | P3, not Keyloom code |

### Release candidate, for reference (2026-12-06, 23:40–23:43)

Agent ad-hoc with hardened runtime, started directly, 1k dataset (960 enabled, 103 templates), on battery. Summaries: `dataset-1000-20261206-234056.md`, `stress-20261206-234100.md`, `idle-20261206-234257.md`.

| Metric | Result |
|---|---|
| Expanded | 1,000 / 1,000; edge cases 17/17; templates 0 failures; counter 20/20 strictly increasing |
| Plain expansion latency | p50 4.22, p95 7.64, p99 10.32, max 11.74 ms |
| Template latency (n = 20 each) | p95 11.1 (`/kdate`), 15.4 (`/kcnt`), 10.6 (`/kmlu`) ms |
| Footprint | 5.5 MB after start; 6.8 MB after 5 reloads; 7.0 MB after 1,000 expansions |
| Idle CPU / wakeups | 0.000 % / 0 over 60 s |
| Cold start / index load | 73.7 ms after exec; index of 960 snippets 7.6 ms |
| `reload --wait` | 7.9–9.1 ms (5 runs) |

The beta candidate's +1.1 ms p95 against the RC is one run each on different builds and days; don't read it as a trend.

### Matcher microbenchmark (2026-12-06)

`KEYLOOM_PERF=1 swift test -c release --filter matcherComparison`, ~230,000 simulated keystrokes, no permissions needed. Mean cost per keystroke:

| Snippets | Hash probe per length (shipped) | Reverse trie (test only) |
|---|---|---|
| 10 | 0.74 µs | 0.14 µs |
| 100 | 0.71 µs | 0.16 µs |
| 1,000 | 0.72 µs | 0.17 µs |
| 10,000 | 0.75 µs | 0.18 µs |

The shipped matcher's cost depends on the number of distinct shortcut lengths, not the snippet count ([architecture.md](architecture.md) ADR-3).

## Not measured

- A **30-minute idle run** on the beta candidate (outstanding). Earlier builds passed 30-minute idle runs (0.000 % CPU, 0 wakeups), but those numbers don't carry over.
- Multi-hour or multi-day stability; energy in watts (`sudo powermetrics`); form latency; expansion latency under launchd; apps other than TextEdit.
- Any benchmark on a release-signed build.

## History

The first agent build leaked one 16 KB VM region per expansion: it created a `CGEventSource` for every expansion (footprint 20 MB after ~1,000 expansions). Creating the source once and reusing it removed the growth (4,128 KB after ~1,000 expansions, flat to 10,020). Why CoreGraphics keeps the region after the source is released is not known.
