# Keyloom 1.0.0-beta.2: regression results

Machine: Apple M1 (MacBookAir10,1), macOS 27.3 (26C5056a), Swift 6.4.2 locally. CI runs Swift 6.1.2 on `macos-15`. Branch `fix/beta2-reliability`, uncommitted.

## Automated (final run 2026-12-08)

| Suite | Kind | beta.1 baseline | beta.2 |
|---|---|---|---|
| `swift test` | unit + simulated-event + temp-SQLite integration | 391 | **457 / 457 pass** |
| `Scripts/test-cli.sh` | CLI end-to-end, throwaway databases | 210 | **210 / 210 pass** |
| `swift build -c release` | build | ok | **ok** |
| Independent review | code review of the full diff | – | no P0/P1; P2 + 3 P3 fixed, 3 P3 open |

**New tests by kind.** All of these are simulated or automated; none proves real-app compatibility.
- **Simulated event tests:** `KeyEffectTests`, 14. Covers the K-01 reproduction, every invalidation class, ⇧⌫ as a plain backspace, existing expansions unchanged, tap backoff, the status bit, and a cost bound of 100k classifications in under 500 ms.
- **Pure logic:** `InsertionPlanTests`, 6. Covers chunking, surrogate and grapheme safety, an oversize cluster, newlines, and the 20,000-character body.
- **Unit with fakes:** `AgentStateTests`, 17. Every agent-state transition, using a fake `launchctl` and a fake published status.
- **Integration (temp SQLite only):**
  - `SafeRestoreTests`, 15: malformed and FIFO/symlink files, an oversized file, corrupted pages, wrong schema versions, triggers/views/altered tables, oversized and rule-breaking rows, too many rows, an interrupted restore and recovery, v1/v2 backups, default seeding, K-32.
  - `DataLifecycleTests`, 7: the Delete All freeze regression with a slow fake agent, the abort when the agent won't stop, the reopen after a data operation, and the operation guard.

One timing test (`MaliciousPayloadTests.expensiveConditionsShareOneBudget`, < 3 s) failed only while machine load was around 40 from parallel builds. It passes when run normally, so it's a known flaky threshold, tracked in VALIDATION_BACKLOG.

## Performance against beta.1

| Metric | beta.1 (measured) | beta.2 | Status |
|---|---|---|---|
| Plain expansion p50 / p95 / p99, 1k snippets | 6.13 / 8.76 / 11.07 ms | **not measured**: the maintainer declined the benchmark for this round | not measured |
| Added per-keystroke work | – | classification < 5 µs/key (bounded by test); `IsSecureEventInputEnabled` 0.24–0.31 µs/call (measured), but it was already called on every key in beta.1 | negligible by measurement |
| Agent memory, 1k | 5.7 → 7.4 MB | 5.76 → 6.96 MB after repeated reloads; index load 7.3 ms, reloads 7.9–10.5 ms (build 16) | measured, no regression |
| Idle CPU / wakeups | 0.000 % / 0 (60 s) | 0.000 % / 0 over 60 s, 5.0 MB (build 16) | measured, no regression |
| Leaks | 0 Keyloom | 0 Keyloom (one 368 B libxpc allocation, same as beta.1) | measured |
| Network | none in the agent | unchanged: no network code added | by inspection |

**Not addressed in beta.2:** large-library performance at 10k and 100k snippets (beta.3 work, [PERFORMANCE_AUDIT.md](PERFORMANCE_AUDIT.md)). No claim is made about it.

## Runtime (real macOS, 2026-12-07/08)

Release-signed test builds 16, 17 and 18 (1.0.0-beta.2), run on an isolated test database. Build 17 adds fail-closed isolation, see [TEST_ISOLATION_INCIDENT.md](TEST_ISOLATION_INCIDENT.md). These are observed results only.

| Area | Result |
|---|---|
| **Upgrade** beta.1 → beta.2 under launchd | **pass.** Re-registered in about 3 s; permissions, data, exclusions and start-at-login kept; no onboarding shown; expansions work |
| **Fresh onboarding** (TCC entries removed, re-added with the drag tile) | **pass.** The launchd agent reports Input Monitoring and PostEvent granted. The app's checkmarks can turn green up to about 1 min before the agent picks up the grant (minor) |
| **Drag tile** (K-09) | **pass.** No `SwiftUI.Drag-*` copy of the agent left |
| **Isolation** (build 17, no environment variables) | **pass.** Launchd agent, app (lsof), CLI and diagnose child all use the test database. Missing, real-folder and conflicting `KEYLOOM_DB` paths are refused with exit 78 |
| **K-01 ⌥⌫** in TextEdit | **pass** (build 16; engine unchanged since). `see you ` kept, no expansion, no deletion |
| **CLI start without permission** (K-19) | **pass.** "agent not running: Input Monitoring is off…", exit 1, in 0.2 s (was a generic launchctl timeout) |
| **Safe restore** via the CLI with the agent running | **pass.** Trigger, view, extra-table, corrupt, text, symlink and FIFO backups were all refused, with the live database byte-identical. A valid restore applied, kept `.before-restore`, the agent reloaded, and the integrity check and doctor were clean |
| **Secure Input** (Safari password field) | **pass.** The menu-bar notice appears on focus and clears on leaving the field; it is driven by the agent's own status flag |
| **Exclusions** | **pass.** No expansion in Stickies (test exclusion) or in the Passwords search field (default exclusion); TextEdit expands. No Secure Input was involved |
| **App compatibility** (build 18, automated harness) | **7 apps verified:** TextEdit, Xcode, Safari, Chrome, VS Code and Word 10/10; Terminal 9/10 (zsh can't draw ZWJ emoji; the character arrived). Pages visual only. Details: [PLATFORM_COMPATIBILITY_MATRIX.md](PLATFORM_COMPATIBILITY_MATRIX.md) |
| **Intermittent** (first harness run only) | VS Code stress (12 ms/key) once lost a backspace race; Chrome cursor once ignored ←. Neither repeated in 3 further runs |
| **Permission readiness** (build 18) | root cause found (a single restart budget per request); fixed and unit-tested; the new "Active" label seen. Runtime toggle test **inconclusive** |
| **Not run** | long-body `--verify-long`, address bars, plain-editor literals, Delete All and restore from the running app, revoking permission while running, tap-timeout backoff, 30-minute idle |

**Real database:** SHA-256 `48ed6b42…b30c4`, 110592 bytes, mtime Dec 7 20:32:32. Identical before and after the session (`~/KeyloomTest/beta2/results/real-db-checksum.txt`). The isolation marker has been removed.
