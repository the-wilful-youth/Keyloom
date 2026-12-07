# Keyloom 1.0.0-beta.1 release notes (draft, unreleased)

First public beta of Keyloom, a free, open-source (Apache-2.0), local-first text expander for macOS. This is a **beta**: it has been validated on one Mac only, and some features have not been exercised at runtime yet. Please back up your snippets and report what you find.

Full change list: [CHANGELOG.md](../CHANGELOG.md). Install, upgrade and uninstall: [INSTALL.md](INSTALL.md).

## Before you install: read this

- **Not notarised.** Keyloom has no paid Apple Developer ID. macOS blocks the first launch of a downloaded copy; you approve it yourself with System Settings → Privacy & Security → **Open Anyway** ([INSTALL.md](INSTALL.md)). Never disable Gatekeeper to run Keyloom.
- **Self-signed release certificate.** Releases are signed with one persistent, self-signed Keyloom release certificate ([RELEASE_SIGNING.md](RELEASE_SIGNING.md)). Release certificate SHA-1: `BE887DBF11D6AF665CC040DA89B184375A27048A` (`codesign -dvvv` shows `Authority=Keyloom Release`). Your Mac does **not** trust that certificate automatically. It identifies builds made with the same key; it does not verify a developer. Compare the download with `SHA256SUMS.txt`.
- **Ad-hoc-signed builds are unsupported** for installation and upgrades: macOS can't re-register their background agent after an update, and permissions must be granted again every time ([SIGNING.md](SIGNING.md)).
- **Background upgrade repair depends on undocumented macOS behaviour.** After an upgrade, the first launch re-registers the background agent and, if macOS refuses it, triggers launchd's repair (about 15–25 s, once). Tested only on macOS 27.3; a future macOS may change it ([BACKGROUND_ITEMS.md](BACKGROUND_ITEMS.md), [SIGNING.md](SIGNING.md) §7).

## Supported systems

| System | Status |
|---|---|
| macOS 27.3 (build 26C5056a), Apple M1 (MacBookAir10,1) | **verified** (evidence below) |
| macOS 27.2.1 (build 26B131), Apple Silicon (Mac16,12) | **reported working** by an external tester (install, permissions, upgrade); no diagnostic data shared, so not independently verified |
| macOS 14.0 or later, other versions and Apple Silicon Macs | expected, **untested** (macOS 14.0 is the deployment minimum in `Info.plist`) |
| Intel Macs | **untested**. A universal build compiles; app and agent never ran on Intel hardware ([DISTRIBUTION.md](DISTRIBUTION.md)) |

## Install

1. Download `Keyloom-1.0.0-beta.1.dmg` (or `.zip`) and check it: `shasum -a 256 -c SHA256SUMS.txt`.
2. Drag **Keyloom** into **Applications** and open it. macOS blocks the first launch (not notarised): System Settings → Privacy & Security → **Open Anyway**.
3. Follow the setup screen (below). Full guide: [INSTALL.md](INSTALL.md).

## Permissions and their scope

Keyloom's background helper, **Keyloom Agent**, needs two permissions. Keyloom.app itself needs none.

| Permission | Why | Scope |
|---|---|---|
| **Input Monitoring** | to recognise your abbreviations as you type | keystrokes are matched in memory against your snippets only; typed text is never stored, logged or sent anywhere |
| **Typing / keyboard events** (System & App Protection Override on macOS 27.3; Device Control and Data Access on 27.0–27.2; Accessibility before 27) | to type the expansion for you | only posts the expansion keystrokes; no other control of your Mac |

On macOS 27.3 no app can show a permission dialog for these (verified), so the setup screen opens the right page; you drag the **Keyloom Agent** tile into the list (or use **+**) and switch it on, and Keyloom detects it by itself. Keyloom never contacts the network except when you click **Check for Updates**.

## Uninstall

Quit Keyloom, run `/Applications/Keyloom.app/Contents/MacOS/keyloom agent uninstall`, move Keyloom to the Trash, remove **Keyloom Agent** from the two permission lists, and optionally delete `~/Library/Application Support/Keyloom` (this deletes your snippets). Details: [INSTALL.md](INSTALL.md) "Uninstall".

## What's in it

Text snippets with immediate or delimiter triggers, folders, search, pause and per-app exclusions; dynamic templates (dates, variables, counters, clipboard, cursor, nested snippets); interactive forms with conditionals and calculations; import from Keyloom JSON, CSV/TSV, Espanso and macOS Text Replacements; export, backup and restore; optional end-to-end encrypted folder sync; the bundled `keyloom` CLI; a manual, signature-checked update check with stable and beta channels ([UPDATES.md](UPDATES.md) "Channels and release discovery"). Details: [USER_GUIDE.md](USER_GUIDE.md).

## What was validated, and the evidence

All on the configuration above, with test databases (the maintainer's real database untouched). Most lifecycle and runtime runs used builds signed with the local development certificate; the lifecycle and upgrade checks were then repeated on **release-signed** builds 9 → 10 ([RELEASE_VALIDATION_BETA.md](RELEASE_VALIDATION_BETA.md)).

| Area | Result | Evidence |
|---|---|---|
| Unit and CLI tests | 391/391 unit, 210/210 CLI (working tree, 2026-12-07) | [IMPLEMENTATION_TRACKER.md](IMPLEMENTATION_TRACKER.md) |
| Fresh-install permission onboarding (build 14) | Developer Mac (macOS 27.3) after targeted permission resets, quarantined install: both permissions granted through System Settings only, launchd agent running, expansion works: **PASS**. External Mac (macOS 27.2.1): **reported working** by the tester (no diagnostic shared) | [PERMISSION_FAILURE_REPORT.md](PERMISSION_FAILURE_REPORT.md) §9 |
| Restart and upgrade, release-signed build 14 → 15 | Developer Mac: app restart, agent restart, in-place upgrade; permissions kept without re-grant, snippets/counters/settings intact, onboarding not shown again, `;ktest` expands after upgrade: **PASS** | [VALIDATION_BACKLOG.md](VALIDATION_BACKLOG.md) |
| Release-signed lifecycle (builds 9 → 10) | launchd start, permissions kept across the upgrade without re-grant, XPC + unauthorised probe rejected, enable keeps agent state, upgrade via CLI and app, cross-process lock, corrupted build rejected, interrupted reconcile recovered: PASS; launchctl timeout unit-tested only; defect R1 found, fixed, re-verified | [RELEASE_VALIDATION_BETA.md](RELEASE_VALIDATION_BETA.md) |
| Plain expansion, 1k-snippet dataset (TextEdit) | 1,000/1,000; p50 6.13 / p95 8.76 / p99 11.07 ms on the beta candidate (after the S-04 front-app check; RC before it: p95 7.64 ms); 7.4 MB after 1,000 expansions; 0 leaks | [IMPLEMENTATION_TRACKER.md](IMPLEMENTATION_TRACKER.md) 2026-12-07 01:30, `Benchmarks/results/dataset-1000-20261207-015943.md` (agent started directly, not by launchd) |
| Idle, launchd-managed agent | 0.000 % CPU, 0 wakeups, 4.9 MB over **60 s** | [BENCHMARKS.md](BENCHMARKS.md) §14 |
| Background lifecycle (fresh install, launchd start, XPC authentication, pause/resume, stop/restart, crash recovery, duplicate prevention, app quit, interrupted and corrupted upgrades) | PASS; 7/7 upgrades recovered; defects D1 and D2 found, fixed and re-verified | [LIFECYCLE_VALIDATION.md](LIFECYCLE_VALIDATION.md) |
| Permissions across upgrades (stable certificate) | Input Monitoring/PostEvent grant held across 3 upgrades (b6 → b9) | [IMPLEMENTATION_TRACKER.md](IMPLEMENTATION_TRACKER.md) 2026-12-07 |
| Clipboard and cursor templates, forms (default values, Return), conditionals, calculation, rapid forms, counter uniqueness, reload during typing, app exclusion | PASS (Copy fallback: partial) | [RUNTIME_VALIDATION_RC.md](RUNTIME_VALIDATION_RC.md) |

## Known defects

- **P2:** the permission screen's drag tile makes macOS leave a cached copy of Keyloom Agent in `~/Library/Caches/com.apple.SwiftUI.Drag-…`; it carries the same signed identity (harmless for permissions) but is a stray copy registered with macOS.
- **P3:** `keyloom agent start` can print "agent started" for an agent that macOS kills immediately when the installed build didn't change.
- **P3:** a one-time 368-byte allocation inside Apple's libxpc is reported by `leaks` on the background agent (no Keyloom code, no growth seen in short runs).
- **P3:** the 30-minute idle stability run is outstanding; idle CPU/wakeups were measured over 60 s only.

## Known limitations

- Validated on one Mac and one macOS version only (see *Supported systems*).
- **The 30-minute idle stability test is outstanding.** Idle CPU and wakeups were measured over 60 s only; no long-term stability claim is made.
- One-time 368-byte leak inside Apple's libxpc (`OS_xpc_rich_error`) reported by `leaks` on the launchd agent; unchanged over ~2 minutes, no Keyloom frames ([LIFECYCLE_VALIDATION.md](LIFECYCLE_VALIDATION.md) "Leak check note", [BENCHMARKS.md](BENCHMARKS.md) §14).
- `keyloom agent start` can print "agent started" for an agent that macOS kills immediately when the installed build didn't change (R2, P3).
- Fixed in code and unit-tested, not re-validated at runtime: the `launchctl` output race (readability handler and lock), `launchctl` calls moved off the app's main thread, and **Delete All Local Data** stopping the agent before erasing.
- **Granting permissions on macOS 27.3 needs a few manual clicks:** no app can show a permission dialog for these permissions on 27.3 (verified experimentally). Keyloom opens the right page; you drag the Keyloom Agent tile into the list (or use +) and switch it on; Keyloom detects it and restarts its helper by itself. Typing on 27.3 may require the broad "Override System Protections" choice (third-party reports, not verified).
- Manual acceptance session 1 (2026-12-07) was **inconclusive**: logs show forms opened, inserted, cancelled (no counter consumed) and one Copy fallback (`typingContinued`), counters unique; on-screen results weren't checked, and one stray `/` before an expansion is unexplained. Not exercised or not confirmed at runtime yet: cancelling a form with Escape, typing non-default form values, the Copy button text in the form fallback, the full UI walkthrough, apps other than TextEdit ([COMPATIBILITY.md](COMPATIBILITY.md): everything else is untested), a real logout/login with start at login, switching Keyloom off under Login Items, the quarantined download → Open Anyway flow, and the uninstall flow.
- Expansions are typed as synthetic keystrokes: chat apps and terminals act on line breaks, and the shortcut may flash before it is erased ([COMPATIBILITY.md](COMPATIBILITY.md)).
- The snippet database is not encrypted by Keyloom ([PRIVACY.md](PRIVACY.md)).
- Text Blaze import is not supported.
- Check for Updates runs only when you click it. It reads GitHub Releases through the GitHub API: a beta build sees later betas and the final release, a stable build only stable releases; drafts are ignored, nothing older or equal is offered, and the signed manifest's version must equal the release tag ([UPDATES.md](UPDATES.md)). The unauthenticated API allows about 60 requests per hour.
- Full deferred-test list: [VALIDATION_BACKLOG.md](VALIDATION_BACKLOG.md).

## Reporting bugs

- **Bugs and compatibility reports:** open an issue at <https://github.com/the-wilful-youth/Keyloom/issues>. Include the Keyloom version (`keyloom version`), macOS version and build, Mac model (Apple Silicon or Intel), the app you typed into, and the output of `keyloom agent status`. For background-agent problems also add `/usr/bin/log show --last 15m --predicate 'eventMessage CONTAINS "Launch Constraint"'` ([TROUBLESHOOTING.md](TROUBLESHOOTING.md)).
- Don't paste real snippet content, passwords or other secrets into issues.
- **Security vulnerabilities:** never in a public issue. Use GitHub private vulnerability reporting ([SECURITY.md](../SECURITY.md)).
