# Validation backlog

Tests that need real macOS runtime, hardware, other apps or long durations, and so can't run in CI. Each item says what proves it. Nothing here counts as passed until it has been run and recorded.

| ID | Check | Needs | Source | Status |
|---|---|---|---|---|
| V-01 | App compatibility, 9 installed apps × 10 behaviours ([PLATFORM_COMPATIBILITY_MATRIX.md](PLATFORM_COMPATIBILITY_MATRIX.md)) | signed beta.2 test build + manual session | K-02 | done: 7 apps automated on build 18 (harness), Pages visual only; chat/mail apps never driven |
| V-02 | ⌥⌫ / ⌘⌫ fix in real apps (no erase, no expansion) | manual session | K-01 | done: ⌥⌫ and ⌘⌫ verified in 7 apps (harness, real modifier keys) |
| V-03 | Long-body integrity (`--verify-long`, 2k and 20k chars) and typing during insertion | manual session | P1-1, E2 | partial: typing during insertion failed once at 12 ms/key in VS Code, not reproduced; long bodies not run |
| V-04 | Newline behaviour in Discord, Teams and Terminal (`\n` as Unicode vs Return) | manual session | E17 | done for Terminal: each inserted newline submits the line (documented); Discord/Teams never driven |
| V-05 | Address-bar autocomplete, Safari and Chrome | manual session | E24 | open |
| V-06 | Secure Input notice appears and clears; buffer reset on transition | manual session | WS7 | done: the notice appears and clears (Safari) |
| V-07 | Drag tile: System Settings accepts the file reference; no `SwiftUI.Drag-*` copy left | manual session | K-09 | done: no drag-cache copy |
| V-08 | Plain editor keeps `"`, `--`, URLs and JSON literal | manual session | K-04 | open |
| V-09 | Restore and Delete All with the app and agent running: no freeze, agent stopped first, windows reopen | manual session | K-06..K-08 | partial: CLI restore passed with the agent running; from the app not run |
| V-10 | `keyloom agent start` reports truthfully under real launchd (running, killed, exit 77) | real launchd | K-19 | done: running and exit-77 reported truthfully |
| V-11 | Input Monitoring revoked while running → agent exits 77, app shows permission missing | real TCC | K-29 | open: toggle test inconclusive (the switch didn't reach the agent's entry) |
| V-12 | Tap disabled by timeout → re-enabled with backoff | real system | K-29 | open |
| V-13 | Performance on the beta.2 build: 1k p95, memory, 60 s idle, leaks vs beta.1 | signed build + bench | perf | partial: memory, idle and leaks as beta.1; latency not measured (benchmark declined) |
| V-14 | 30-minute idle run | separate approval (long-duration) | K-17 | open |
| V-15 | End-to-end 100k snippets with the real agent | separate approval | PERF | open (beta.3/rc.1) |
| V-16 | macOS 14/15/26/other 27.x; Intel | other Macs | compat | open |
| V-17 | Non-US layouts and IMEs; Indic/Thai multi-keystroke characters | other layouts | E7, K-14 | open (beta.4) |
| V-18 | Remote desktop/VM with keycode-0 events | RDP/VM client | E28 | open |
| V-19 | Sleep/wake, logout/login, fast user switching | manual | compat | open |
| V-20 | Real sync provider (iCloud Drive or similar) | manual | K-18 | open |
| V-21 | Hardened-runtime injection, pasteboard prompts | manual | SEC | open |
| V-22 | Flaky timing test `expensiveConditionsShareOneBudget` under load: make the threshold robust | CI | review | open |
| V-23 | CI on Swift 6.1.2 green with the beta.2 code | GitHub Actions after push | K-24 | open |
| V-24 | Permission readiness: Text Expansion granted after an Input Monitoring start becomes Active without Check Again | real TCC toggles | readiness fix | open (unit-tested; runtime toggle inconclusive) |
| V-25 | Pages and Antigravity IDE in the harness (Pages text unreadable; Antigravity first-run screen) | harness | compat | open |
