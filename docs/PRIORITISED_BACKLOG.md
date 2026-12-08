# Prioritised backlog

Consolidated from the six audits of 2026-12-07. Source tags:
- [PM] PRODUCT_MATURITY_AUDIT.md
- [SEC] SECURITY_AUDIT.md
- [UX] UX_AUDIT.md
- [PERF] PERFORMANCE_AUDIT.md
- [COMPAT] MACOS_COMPATIBILITY_MATRIX.md
- [GAP] FEATURE_GAP_MATRIX.md

Duplicates across audits are merged. Each item's evidence (file:line) is in its source document.

Priority:
- **P0:** critical security or data loss.
- **P1:** major functionality or reliability.
- **P2:** significant quality.
- **P3:** minor.
- **P4:** optional.

Effort: S ≤ 1 day, M 2–4 days, L 1–2 weeks.

**No P0 findings in any audit.**

## beta.2 status (2026-12-07, branch fix/beta2-reliability, uncommitted)

| Status | Items |
|---|---|
| Code done and automated tests pass; **runtime check pending** | K-01, K-03, K-04, K-05, K-06, K-07, K-08, K-09, K-19, K-20 (+F-02 notice), K-29, K-32, A-13 |
| Harness ready; **runtime session pending** | K-02 (app compatibility) |
| Deferred (not in beta.2 scope) | K-10 (agent test target: covered partly by extracting `KeyEffect`/`InsertionPlan` into Core), K-11–K-18, K-21–K-28, K-30–K-31, K-33–K-37, F-01, F-03–F-10 |
| New open from the beta.2 review (P3) | app service queue held ~3 s by start; `agent start` non-zero on slow spawn; login items unregistered before the agent stop is confirmed (message now says so) |

Details: [BETA2_IMPLEMENTATION_REPORT.md](BETA2_IMPLEMENTATION_REPORT.md), [BETA2_REGRESSION_RESULTS.md](BETA2_REGRESSION_RESULTS.md), [VALIDATION_BACKLOG.md](VALIDATION_BACKLOG.md).

## P1

| ID | Item | Source | Milestone | Effort |
|---|---|---|---|---|
| K-01 | ⌥⌫ / ⌘⌫ desynchronise the typing buffer. Only one character is removed, so a later match erases text the user didn't type (reproduced in an engine simulation) | [COMPAT] E14 | beta.2 | S |
| K-02 | Insertion is verified in TextEdit only: up to ~8,000 unpaced synthetic events, all with keycode 0. Risk in Electron, JetBrains, chat apps, terminals and remote desktops. Needs an app-compatibility run plus pacing/chunking if required | [PM] P1-1, [COMPAT] | beta.2 (run) / beta.3 (fixes) | M |
| K-03 | Permission messages name a button that doesn't exist ("Ask macOS for Access" vs "Allow Access"), and "Check Again" is hidden inside Need help | [UX] | beta.2 | S |
| K-04 | The plain-text snippet editor probably applies smart quotes and dashes, so expansions differ from what was typed (verify) | [UX] | beta.2 | S |
| K-05 | Counter Reset has no confirmation, so invoice numbers can repeat | [UX] | beta.2 | S |

## P2

| ID | Item | Source | Milestone | Effort |
|---|---|---|---|---|
| K-06 | Restore swaps in an untrusted SQLite file byte for byte: triggers, views and oversized rows survive. Fix: restore through the import path, with `trusted_schema=OFF` and the SQLite defensive setting | [SEC] A-01 | beta.2 | M |
| K-07 | After Restore, `doctor --repair` or Delete All, an open main window keeps its stale database connection and every save fails | [PM] P2-1 | beta.2 | S |
| K-08 | Delete All Local Data blocks the main thread for up to ~15 s (a regression from the bounded agent-exit wait) | [PM] P2-2 | beta.2 | S |
| K-09 | The permission drag tile leaves a cached copy of KeyloomAgent registered with LaunchServices. Likely fix: drag a URL reference, not `NSItemProvider(contentsOf:)` | [PM] P2-3 | beta.2 | S |
| K-10 | No unit-test target for KeyloomAgent; its logic lives on ~20 globals in `main.swift` | [PM] P2-4 | beta.3 | L |
| K-11 | Library search filters all snippets twice per keystroke on the main thread: ~35 ms at 1k, ~0.3 s at 10k, ~3 s at 100k (computed from measured filter costs) | [PERF] | beta.3 | M |
| K-12 | Saving a snippet does a full conflict scan plus a full reload on the main thread: ~1.6 s at 100k | [PERF] | beta.3 | M |
| K-13 | Agent memory grows without bound with library size: all bodies stay in memory. 14 MB at 10k (over the 10 MB target), ~60–110 MB projected at 100k | [PERF] | rc.1 (decide) | L |
| K-14 | Shortcuts built from multi-keystroke characters (Indic vowel signs, Thai, separately typed accents) never match | [COMPAT] E7 | beta.4 | M |
| K-15 | No confirmation for removing a variable or replacing the sync key; Delete All can run with Return twice | [UX] | beta.3 | S |
| K-16 | Search only covers the current sidebar filter, and the prompt doesn't say so; orange caption warnings are probably below contrast minimums; the form panel probably doesn't focus its first field; the template editor's VoiceOver label probably doesn't reach the NSTextView | [UX] | beta.3 | M |
| K-17 | The 30-minute idle run is outstanding (all idle data covers 60 s) | [PM], [PERF] | rc.1 | S |
| K-18 | macOS 27.3 permission flow is fragile (no prompts for unentitled apps); the lifecycle parses `launchctl print` text; sync is untested with a real provider | [PM] | rc.1 (validate) | M |

## P3

| ID | Item | Source | Milestone | Effort |
|---|---|---|---|---|
| K-19 | `keyloom agent start` reports success for an agent killed right after; three different "agent running" checks across CLI, app and service | [PM], R2 | beta.2 | S |
| K-20 | No default exclusions for password managers or non-secure-input password prompts; no notice when Secure Input blocks expansion | [SEC] A-02, [GAP] | beta.2 | S |
| K-21 | Sync folder files aren't treated as hostile: reads follow symlinks and accept FIFOs and devices, so sync can hang or exhaust memory | [SEC] A-03 | beta.2 | S |
| K-22 | Synthetic key events (from other apps) can trigger expansions (S-13) | [SEC] A-04 | beta.3 | S |
| K-23 | Signing-key access settings (release key ACL, keychain unlocked during the whole build; dev key in the login keychain) | [SEC] A-05 | beta.2 | S |
| K-24 | CI: Swift 6.1.2 on the runner vs 6.4 locally (type-check timeouts); the CLI suite isn't run; flaky timing test `expensiveConditionsShareOneBudget` | [PM], [SEC] | beta.2 | S |
| K-25 | Docs describe things the code doesn't do: memory-pressure template cache, CLI→agent XPC, KeepAlive key, B5-1 status, "multiline uses Return" | [PM], [COMPAT] | beta.2 | S |
| K-26 | Keys already queued in the app aren't covered by the "kept typing" check (listen-only tap); dictation, autocorrect and press-and-hold accents desync the buffer | [COMPAT] | rc.1 (document / mitigate) | M |
| K-27 | Matcher cost grows with the square of the longest shortcut; integrity check on every reload (~27 % of reload time); two front-window reads per plain expansion; thin p95 headroom (8.76 ms vs 10 ms target) | [PERF] | beta.3 | M |
| K-28 | Two counter templates in quick succession can block each other for 200 ms | [PM] | beta.3 | S |
| K-29 | Permission revocation while running has no handler; tap re-enable has no backoff | [COMPAT] | beta.3 | S |
| K-30 | Swift 6 language mode: Templates has 4 errors that block downstream modules | [PM] | rc.1 | M |
| K-31 | `TemplateFields.swift:185` warning; mixed terminology (agent, template, Unfiled/None); "snippet(s)" plurals; duplicate ⌘S; no Show/Hide Sidebar; untitled sheets; Quit not last in the menu bar | [PM], [UX] | beta.3 | S |

## P4

| ID | Item | Source | Milestone |
|---|---|---|---|
| K-32 | `var set --sensitive` stores the value before the flag (two transactions) | [SEC] A-06 | beta.2 |
| K-33 | A paired device can overwrite a local sensitive variable by name | [SEC] A-07 | beta.3 |
| K-34 | `{clipboard}` reads items marked concealed by password managers | [SEC] A-08 | beta.2 |
| K-35 | Manifest `expiresAt` optional, and the signing script doesn't add it; `manifest.url` host not restricted; redirects not re-checked | [SEC] A-10 | beta.2 |
| K-36 | CSV export formula injection; unbounded preview clipboard read; typing buffer not zeroed on reset; Delete All leaves some data; keychain "this device only" comment overstated | [SEC] A-09/11–14 | beta.3 |
| K-37 | Delimiter word-boundary check skipped right after a reset; expansion pauses in an IME's Latin mode | [COMPAT] | beta.4 |

## Feature candidates (from [GAP], philosophy-aligned)

| ID | Feature | Recommendation | Milestone | Effort |
|---|---|---|---|---|
| F-01 | Search-and-insert panel on a global hotkey | before 1.0.0 | beta.4 | L |
| F-02 | Secure Input notice in the menu bar | before 1.0.0 | beta.2 (with K-20) | S |
| F-03 | Undo the last expansion with Backspace | before 1.0.0 | beta.4 | M |
| F-04 | Case propagation + optional case-insensitive match (also fixes dropped Espanso `propagate_case`) | before 1.0.0 | beta.4 | M |
| F-05 | App-specific snippets (at least freeze archive/sync formats to allow them) | format before 1.0.0 | beta.4 | L |
| F-06 | Delimiter options (discard delimiter, expand within words) | before 1.0.0 | beta.4 | S |
| F-07 | Raycast JSON import | before 1.0.0 | beta.4 | S |
| F-08 | Warn when another text expander is running | before 1.0.0 | beta.3 | S |
| F-09 | A few pure text transforms; date formatting for form date fields | before 1.0.0 | beta.4 | S |
| F-10 | Rich text / images | later (needs paste-based insertion + threat-model update) | post-1.0 | L |

**Never:** running scripts or shell commands from snippets, clipboard history or monitoring, cloud accounts or a Keyloom server, AI with network by default, suggestions based on typing, browser automation, telemetry.

## Deferred validation (also tracked in docs/development/testing.md, "Validation status")

Each item is verified on hardware before 1.0.0:
- app-compatibility run (K-02);
- smart quotes in the editor (K-04);
- form-panel focus and VoiceOver in the template editor (K-16);
- Indic backspace behaviour (K-14);
- remote desktop/VM with keycode-0 events;
- browser address-bar autocomplete;
- permission revocation while running;
- sleep/wake, logout/login and fast user switching;
- hardened-runtime injection, Secure Input and pasteboard prompts;
- macOS 14/15/26 and Intel;
- non-US layouts and IMEs;
- the 30-minute idle run;
- an end-to-end 100k run with the real agent.
