# Phase 10 — Comprehensive validation campaign

Status: **in progress (planning).** No campaign run has happened yet. Nothing from Phases 1–9 is runtime validated.

Development was feature-first (ARCHITECTURE.md §12): Phases 2–9 built features with unit tests and recorded every permission-dependent, manual or performance test in [VALIDATION_BACKLOG.md](VALIDATION_BACKLOG.md). Phase 10 runs all of them **once, on one release-candidate build**, signed with one stable identity so that a single grant covers the whole campaign.

The campaign plan is [VALIDATION_PLAN.md](VALIDATION_PLAN.md); the maintainer's ordered manual session (grants, commands, confirm-before-typing checkpoints, results table, cleanup) is [MANUAL_SESSION.md](MANUAL_SESSION.md), with read-only lifecycle helpers and guided steps in `Scripts/validate-lifecycle.sh`. This page summarises them.

## Status vocabulary

| Term | Meaning |
|---|---|
| implemented | code exists |
| compiles | `swift build` passes for debug and release |
| automated tests passed | `Scripts/test.sh` and `Scripts/test-cli.sh` pass on that tree |
| runtime validated | the backlog row passed on the release candidate with real permissions |
| manual validation pending | needs the maintainer at the keyboard |
| release-ready | every gate in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md) passed |

As of this writing everything since Phase 2 is **implemented, not runtime validated**. Nothing is release-ready.

## Shape of the campaign

1. **Freeze a release candidate.** App UI finished, all routed security findings closed or accepted, version bumped, built once with `Scripts/package-app.sh` and the chosen identity. Record the commit and CDHashes.
2. **Automated pass (no permissions).** Debug and release builds, all unit tests, CLI checks, perf unit tests, extended fuzzing (RC-2), packaging checks, static checks (no network symbols in the agent, hardened runtime flags). Isolated temp data only.
3. **One manual session with the maintainer** (MANUAL_SESSION.md). One grant of Input Monitoring + PostEvent to KeyloomAgent and KeyloomBench, Login Items approval, then: target-pid probe (P5-1) → diagnose and core correctness → forms → lifecycle → security runtime → app UI walkthrough → compatibility spot checks → benchmarks → cleanup. Import with real files, two-Mac sync, updates and long runs are separate runs.
4. **Record results** in VALIDATION_BACKLOG.md (status per row), raw measurements in `Benchmarks/results/` and docs/BENCHMARKS.md, per-app results in [COMPATIBILITY.md](COMPATIBILITY.md).
5. **Fix and re-run.** Defects found are fixed; only the affected rows are re-run if the fix doesn't change the agent's signature, otherwise the grant-dependent rows touched by the change.

## Highest-risk questions (run first)

| ID | Question | Why it matters |
|---|---|---|
| P5-1 | Do keystrokes and clicks carry a target pid at the session tap? (KeyloomBench `--probe-targets`, session step 2) | If not, every form ends in "copy"; the forms design must change |
| P8-7 | Hardened runtime on all bundles; injection blocked; one re-grant | Release blocker S-01 |
| P1-1 | Reload during typing on the fixed agent | The only Phase 1 defect found on hardware; fix never run with permissions |
| RC-1 | Budgets on the RC (idle, footprint with templates, latency) | Non-negotiable budgets; last measured on Phase 0/1 builds |
| P6-2 | Two-Mac sync through a real provider | Data loss risk if conflict rules misbehave outside tests |

## Exit criteria

Every backlog row is **Done**, or explicitly accepted by the maintainer with a documented limitation; the budgets are met; no open release-blocking finding. Then Phase 11 (docs/PHASE11.md).
