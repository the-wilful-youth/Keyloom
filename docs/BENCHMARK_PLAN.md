# Benchmark plan (Phase 10)

What the controlled benchmark session measures, how, and against which budgets. **Nothing in this document has been
run on the RC yet.** Results go to `Benchmarks/results/` (raw) and docs/BENCHMARKS.md (summary, new "Phase 10 (RC)"
section), keeping measured, reported and target numbers apart. Backlog rows: docs/VALIDATION_BACKLOG.md (P1-*, P4-4,
P5-1, RC-1).

## 1. Budgets (targets, not results)

| Metric | Budget | How it is measured |
|---|---|---|
| Idle CPU | < 0.1 % | `measure-idle.sh 1800 30`: `top -c d` deltas, first sample dropped |
| Idle wakeups | 0 | same, `idlew` column; CPU time (`ps`) start vs end |
| Footprint at 1,000 snippets (incl. 100 templates) | < 10 MiB **physical footprint** | `footprint -p` `phys_footprint` (and peak). RSS is recorded next to it but is **not** the budget metric: it moves with page compression and shared pages |
| Plain expansion latency | p95 < 20 ms | KeyloomBench: own tap sees last shortcut key → last agent text event (excludes the target app's drawing) |
| Template latency (date, counter, multiline Unicode) | recorded (no budget yet) | same, `TEMPLATE_LATENCY_MS` lines |
| Leaks | 0 | `leaks` at every stress checkpoint |
| Memory growth | none linear | footprint, VM regions, heap nodes at 0/100/500/1,000/5,000/10,000 expansions |
| Network | none | `lsof -i`, `nettop -p <pid> -L 1` (agent and app) |
| Polling | none | 0 idle wakeups; CPU time unchanged at idle; flood settles to 0 |
| Database on the plain hot path | none | no `sqlite3` fd in `lsof` between reloads; 0 "index #" lines during a notification flood |
| Expansion success | 100 %, 0 recursion | `RESULT … failed=0 unexpected_event_counts=0`, all edge cases PASS |

10k-snippet numbers are reported, not gated.

## 2. Baselines to compare (from docs/BENCHMARKS.md)

| | Phase 0 (`b67b415a`) | Phase 1 (`4ee7a9d2`, 1k) |
|---|---|---|
| Fresh footprint | 2,064 KB | 3,616 KB |
| After 10,000 expansions | 4,160 KB | 5,457 KB |
| p95 per batch | 7.34–7.97 ms | 5.95–7.92 ms (5.2–5.8 ms across datasets) |
| Worst max | 13.6 ms | 22.5 ms (1 sample, P1-13) |
| CPU during stress | 0.65–0.75 % | 0.68–0.84 % |
| Idle (30 min) | 0.000 % / 0 wakeups | 0.000 % / 0 wakeups, +0.11 s CPU time unexplained |
| Cold start | – | 53–92 ms (exec → tap) |
| `reload --wait` 1k / 10k | – | 9–12 ms / 34–52 ms |
| Leaks | 0 | 0 |

Differences to expect and not misread: the agent binary is 1.5 MB (was 371 KB); datasets now contain 3 template
fixtures (`/kdate`, `/kcnt`, `/kmlu`), so the 10-snippet dataset is all fixtures and the 1k dataset has 990 generated
snippets instead of 993; RC-1 uses `1000:100` (100 of the generated snippets are templates). `1000` without templates
is kept for comparison with Phase 1.

## 3. Session setup

1. RC built once, signing identity fixed (docs/VALIDATION_PLAN.md §0). No builds running (`swift-build`,
   `swift-frontend`, `xcodebuild`), Spotlight idle, Low Power Mode off, power source noted (run idle on AC **and** battery).
2. KeyloomBench rebuilt from this branch (`Scripts/bundle-bench.sh`) and granted Input Monitoring + PostEvent.
   The granted bench from Phase 1 predates the recursion-grading fix, the probe and the template cases.
3. Keyloom.app **quit** for agent steps (it can start the login agent over XPC on the real database). The agent is
   launched with `open -n --env KEYLOOM_DB=…`; it is not the launchd job, so it has no XPC listener and cannot show forms.
4. An empty TextEdit document. Hands off the keyboard and mouse while the bench types.

## 4. One sequential run

```sh
KEYLOOM_AGENT_APP=/private/tmp/keyloom-rc/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app \
  Scripts/run-benchmarks.sh                       # preflight probe datasets stress storm flood dbstress idle
Scripts/run-benchmarks.sh extended                # optional, EXTENDED_HOURS=8
Scripts/run-benchmarks.sh appmem                  # optional, Keyloom.app memory (window vs menu bar)
Scripts/run-benchmarks.sh restore                 # only if you want the agent back on your own database
```

Outputs: `Benchmarks/results/run-STAMP.md` (summary table: step, status, key lines, raw file), `run-STAMP.log`
(everything), `run-STAMP-agent.stderr` (agent stderr: "index #" and start lines), plus each script's own files.
It asks for `YES` before every typing section, checks TextEdit is frontmost before every typing call and stops at the
first `ABORT`. All overrides are environment variables listed at the top of the script.

| Step | What | Scripts | Rough duration |
|---|---|---|---|
| preflight | builds/Spotlight/CPU hogs, power, Low Power Mode, thermal, bundles, TextEdit frontmost | – | 1 min |
| probe | P5-1 / P1-9 target pids (§5) | `KeyloomBench --probe-targets` | 2 min |
| datasets | 10, 100, 1000, 1000:100, 10000: DB size, startup, index load, 5 × `reload --wait`, footprint vs RSS, edge cases, 50 × each template, 1,000 expansions, memory after | `bench-dataset.sh`, `measure-memory.sh` | ~5 min each |
| stress | 6 agent starts (first + warm), then 100/400/500/4,000/5,000 expansions with `footprint`/`vmmap`/`heap`/`leaks` after each | `measure-start.sh`, `bench-expansion.sh`, `measure-memory.sh --full`, `measure-network.sh` | ~15 min |
| storm | P1-1: 500 expansions with an edit every 0.1 s, then 5,000 at 1 s, 0.2 s, 0.1 s and back-to-back | `bench-reload-storm.sh` | ~20 min |
| flood | P1-3: 10,000 `snippets.changed` posts on an unchanged DB, then 100 expansions | `bench-notify-flood.sh` | 1 min |
| dbstress | P1-11: 40 adds, 20 edits, 10 deletes in parallel on a throwaway DB + `integrity_check` | `bench-db-concurrency.sh` | seconds |
| idle | P1-7: 30 min, then network and `leaks` | `measure-idle.sh`, `measure-network.sh`, `measure-memory.sh` | 30 min |
| extended | hours of normal use; footprint every 15 min, CPU/wakeups throughout | `measure-idle.sh`, `measure-memory.sh` | configurable |
| appmem | Keyloom.app footprint/RSS: menu bar only → window open → closed again | `measure-memory.sh`, `measure-network.sh` | 3 min |

Each script also runs alone (usage in its header), e.g. `Scripts/measure-memory.sh $(pgrep -x KeyloomApp) app-window`.

## 5. Target-pid probe (P5-1, top priority)

Question: at the session tap, do keyDowns **and clicks** carry a non-zero `eventTargetUnixProcessID`? Forms depend on
it (docs/VALIDATION_BACKLOG.md P5-1): keystrokes with pid 0 → every form ends in "copy"; clicks with pid 0 → every
click bumps `formGeneration` and every Submit ends in `contextLost`.

```sh
open -W -n --stdout /tmp/probe.log --stderr /tmp/probe.log .build/arm64-apple-macosx/release/KeyloomBench.app \
  --args --probe-targets 120; cat /tmp/probe.log      # or: Scripts/run-benchmarks.sh preflight probe
```

Needs only KeyloomBench's Input Monitoring grant; it types nothing. Per event it logs the type (`keyDown`,
`leftMouseDown`, `rightMouseDown`, never key codes or characters), the target pid, the owner pid of the frontmost
layer-0 window at the event and 150 ms later, and each pid's bundle id. While it runs:

1. click into the TextEdit document, type a few letters;
2. click into Safari's address bar (another app), type;
3. if forms can be opened (Keyloom.app installed, agent running as the login job, not a benchmark agent): expand a
   form template in TextEdit, click into the form window, type, click Insert;
4. click the Dock and the menu bar once.

Read `PROBE_RESULT type=… nonzero_target=… match_front=… match_front_later=…` and `PROBE_TARGET type → bundle`.
Interpretation: keyDown non-zero ≈ 100 % and matching the front owner → key targets usable. Clicks non-zero and
`match_front_later` (the window clicked into becomes front) → click targets usable; clicks at 0 % → the forms design
must change before release (report to the lead). Dock/menu-bar clicks show what "other process" targets look like.

## 6. Manual timing: interactive forms (P5-*, RC-1)

The bench can't drive forms (they need Keyloom.app and the launchd agent). Procedure:

1. Agent as the login job on a test library with one form template; Keyloom.app running (warm) and, separately, quit (cold).
2. `log stream --style compact --info --predicate 'subsystem == "com.keyloom.agent"' > /tmp/forms.log`
   ("form request opened" is logged at the match).
3. Record the screen at 60 fps (QuickTime, ⌘⇧5). Type the form shortcut in TextEdit, fill one field, press Insert.
   Repeat 10× warm and 5× cold.
4. From the video: frames from the last shortcut key to the form window being visible (open latency), and from the
   Insert click to the text appearing (insert latency). Report median and max per condition, as "reported" numbers.

There is no agent log line on successful form insertion today (request R2), so the insert time comes from video only.

## 7. Not measurable here (and why)

| Item | Why | Optional maintainer step |
|---|---|---|
| Energy in watts | needs root; `top`'s POWER is a relative score | `sudo powermetrics --samplers tasks --show-process-energy -i 5000 -n 360` during idle (printed by the idle step) |
| Disk writes | `fs_usage` needs root | `sudo fs_usage -w -f filesys <agent pid>` during idle/stress |
| `leaks`/`heap`/`vmmap` on a hardened-runtime binary | without `get-task-allow` the tools may refuse a non-root user; the failure is recorded, never retried with sudo | none from the scripts; if refused, note it and compare footprint/regions only |
| True post-boot cold start | needs a reboot or `sudo purge`; `measure-start.sh` reports "first launch in session" and warm | reboot, then run `measure-start.sh` first |
| Form latency by script | §6 | §6 |
| Apps other than TextEdit | the bench only targets TextEdit | VALIDATION_PLAN §2.3 |
| Keystrokes typed elsewhere during idle | the session tap sees every keyDown on the machine | leave the machine alone; note it if not |

## 8. Known risks

- Re-bundling KeyloomBench changes its signature → re-grant (docs/PERMISSIONS.md).
- The agent's single-instance lock lives in the real Application Support even with `KEYLOOM_DB` (P2-6): a login agent
  started in between makes the benchmark agent exit; `start_agent` then fails loudly.
- Template cases require the gen-dataset fixtures; against another database they fail by design.
- The counter fixture writes to the dataset database only.
