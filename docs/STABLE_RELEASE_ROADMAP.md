# Stable release roadmap (macOS)

Based on the 2026-12-07 audits (see [PRIORITISED_BACKLOG.md](PRIORITISED_BACKLOG.md) for every item and its evidence).

**Scope:**
- **macOS only.** Windows and Linux are postponed until macOS 1.0.0.
- **The product philosophy constrains every milestone:** native, local-first, private, lightweight, offline, keyboard-first, no mandatory paid services.

**Current maturity:** beta, 3/5.
- **Strengths:** a sound architecture with 391 unit tests and 210 CLI checks; no P0 findings; strong privacy properties, verified in code; small and fast at typical library sizes.
- **Weaknesses:** runtime-verified on one Mac and one app; a few real engine and UI defects; the library window doesn't scale past ~10k snippets.

**Sequence:** the suggested order holds, with one change. **The app-compatibility run moves forward into beta.2**, because it can surface engine defects that change beta.3's scope.

## v1.0.0-beta.2: reliability, security, known defects (≈ 2 weeks)

| Task | Priority | User benefit | Effort | Depends on | Risks | Modules | Acceptance | Tests | Perf impact |
|---|---|---|---|---|---|---|---|---|---|
| K-01 ⌥⌫/⌘⌫ buffer reset | P1 | No wrongly erased text | S | – | Over-resetting misses legitimate matches | Core, Agent | Modified Delete resets the buffer; simulation case passes | Unit: engine sequences with ⌥⌫/⌘⌫ | none |
| K-02 App-compatibility run | P1 | Confidence beyond TextEdit | M | – | Finds pacing or keycode issues | Agent (diagnosis only) | Matrix for Safari, Chrome, Notes, Mail, VS Code, Terminal, Slack, a JetBrains IDE: works / known issue | Manual runbook | none |
| K-03/K-04/K-05 Permission copy, Check Again, editor smart quotes, counter-reset confirm | P1 | Onboarding and data correctness | S | – | – | App | Copy names the real button; Check Again visible; plain editor substitutions off; Reset asks first | UI-logic unit tests + manual | none |
| K-06 Safe restore | P2 | Malicious backups can't plant SQL objects | M | – | Restore slower | Storage | Restore via import path, defensive SQLite; triggers and views dropped | Malicious-backup fixture tests | none at runtime |
| K-07/K-08 Stale connection; Delete All off main | P2 | No failed saves, no frozen UI | S | – | – | AppModel | Library reopens the store after restore/repair/delete; Delete All runs off main | Unit + manual | none |
| K-09 Drag tile without a cached copy | P2 | No stray agent copies | S | – | System Settings may reject a URL reference | App | No `com.apple.SwiftUI.Drag-*` copy after a drag; drag still works on 27.3 | Manual on 27.3 + 27.2 | none |
| K-19 Truthful `agent start`; one "running" check | P3 | Accurate status | S | – | – | Service, CLI, AppModel | `agent start` verifies a spawn; one shared check | Unit (fake launchctl) | none |
| K-20/F-02 Default password-manager exclusions + Secure Input notice | P3 | Safer by default; explains "it stopped working" | S | – | Wrong bundle IDs | Core, App | Seeded exclusions (1Password, Bitwarden, Keychain Access, …) are user-removable; menu bar shows Secure Input | Unit | none |
| K-21 Hostile sync files | P3 | Sync can't be hung | S | – | – | Sync | Regular files only, no symlinks, size caps | Unit with FIFOs and symlinks | none |
| K-23, K-24, K-25, K-32, K-34, K-35 | P3/P4 | Hygiene | S each | – | – | Scripts, CI, docs, CLI, Update | Signing script sets expiry; CI runs the CLI suite + flaky test fixed; docs match code | CI green | none |

**Exit criteria:**
- every P1 closed;
- K-06 to K-09 closed;
- CI green on Swift 6.1 and current;
- compatibility matrix filled for 8 apps;
- release-signed upgrade from beta.1 verified.

## v1.0.0-beta.3: UI, UX, editor, usability (≈ 2–3 weeks)

- **K-11/K-12, search and save at scale (P2):** debounced, off-main search over a precomputed lowercase index; incremental save. Acceptance: typing in search stays < 16 ms per keystroke at 10k, and saving at 10k < 100 ms. Tests: perf unit tests in the harness style.
- **K-15/K-16, confirmations, search scope, contrast, form focus, VoiceOver (P2):** apply HIG destructive-action patterns; caption warnings use system semantic colors. Acceptance: VoiceOver walkthrough passes; contrast ≥ 4.5:1.
- **K-10, agent test target (P2, L):** move the logic from `main.swift` globals into testable types without behaviour change.
- **K-27/K-28/K-29, matcher length term, reload integrity cost, one front-window read, counter contention, revocation handling (P3).** Acceptance: plain p95 ≤ 8 ms; no regression in memory or idle.
- **K-22 synthetic-event guard, F-08 other-expander warning, K-31 polish (P3):** shortcuts, menus, terminology, Import/Export in the File menu, update progress.

**Exit criteria:**
- a UX re-audit finds no P1/P2;
- keyboard-only operation of every main flow;
- light/dark and VoiceOver checked.

## v1.0.0-beta.4: meaningful feature completeness (≈ 3–4 weeks)

All features stay local-only, run no code, and pass the template engine's limits.

| Feature | Effort | Why |
|---|---|---|
| F-01 Search-and-insert panel (global hotkey) | L | Every competitor has one; key for discoverability |
| F-03 Undo last expansion with Backspace | M | Recovers from accidental expansions |
| F-04 Case propagation + case-insensitive option | M | Common need; fixes Espanso import gap |
| F-05 App-specific snippets (or at least format freeze) | L | Frequent request; must not change formats after 1.0 |
| F-06 Delimiter options; F-07 Raycast import; F-09 transforms + date formatting | S each | Cheap, high value |
| K-14 Multi-keystroke character matching (Indic, Thai, accents) | M | Correctness for non-Latin users |

**Exit criteria:**
- each feature ships with unit tests;
- archive and sync formats frozen for 1.0;
- no regression in p95, RAM or idle.

## v1.0.0-rc.1: compatibility, security, stability, performance validation (≈ 2 weeks)

- **K-17:** 30-minute idle run (target < 0.1 % CPU, near-zero wakeups, flat memory).
- **Scale:** end-to-end 100k run with the real agent. Then decide on K-13: lazy body loading if 10k > 10 MB still matters.
- **Compatibility:**
  - macOS 14/15/26/27.x;
  - Intel (if supported, otherwise documented as unsupported);
  - non-US layouts and an IME;
  - sleep/wake, logout/login, fast user switching;
  - remote desktop/VM behaviour (keycode 0) documented or excluded.
- **Security re-audit:** no P0–P2 open, including a release-signing review.
- **K-18:** validate the 27.3 permission flow on a clean account; real sync provider test.
- **K-30:** Swift 6 language mode clean (optional if risky).

## v1.0.0: stable macOS release

**Acceptance criteria:**
1. **No open P0 or P1.** P2s are fixed or explicitly accepted, with the reason documented.
2. **Performance, measured on the RC build:**
   - agent RAM < 10 MB at 1k snippets;
   - idle CPU < 0.1 % and near-zero wakeups over 30 minutes;
   - plain expansion p95 < 10 ms;
   - zero Keyloom leaks;
   - no polling;
   - no mandatory network.
3. **Compatibility:**
   - verified on at least two macOS major versions and two Macs;
   - the app matrix (≥ 8 apps) published with known issues;
   - Intel status stated.
4. **Lifecycle:**
   - fresh install, upgrade from the previous release, logout/login and uninstall verified on a clean account;
   - permissions persist across upgrades.
5. **Security:**
   - restore hardened (K-06);
   - default exclusions in place;
   - update manifest with expiry and renewal procedure;
   - release keys backed up twice offline.
6. **Usability:**
   - onboarding completes without documentation on macOS 27.x;
   - a UX re-audit finds no P1/P2;
   - VoiceOver usable.
7. **Beta feedback:** no new P1 reported for 2 weeks after the last beta.

**Estimated effort to stable:** about **9–13 weeks** for one developer. Validation depends on access to extra Macs and macOS versions.

## Phase 10: future cross-platform readiness (low-cost only)

- **Already platform-neutral:** Core, Templates and Migration.
- **Storage:** 5 small macOS ties.
- **Sync:** v1 format uses Apple LZFSE.
- **Recommended:**
  - a Linux CI job building the neutral modules;
  - keep platform calls behind the existing module boundaries;
  - choose a portable compression for sync format v2 when the format next changes.
- **Not recommended now:** rewrites, Rust, cross-platform UI.
