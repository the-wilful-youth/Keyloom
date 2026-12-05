# Validation plan (Phase 10)

One coordinated campaign on **one release-candidate (RC) build**. It has an automated part that anyone (or an agent) can run without permissions, and a **single manual session** for the maintainer. Every test comes from [VALIDATION_BACKLOG.md](VALIDATION_BACKLOG.md); row IDs below refer to it. Summary and exit criteria: [PHASE10.md](PHASE10.md).

Nothing in this plan has been run yet.

## 0. Before the campaign

- [ ] App UI finished (forms window, workflow editor, sync UI, settings, update check) and frozen.
- [ ] Routed security findings fixed or accepted (docs/SECURITY_REVIEW.md); S-01 fix present.
- [ ] Signing identity chosen and stable for the whole campaign: an Apple Development certificate or the project's self-signed certificate. Ad-hoc works but **any** rebuild then needs new grants.
- [ ] Version bumped in `Configuration/Keyloom-Info.plist`.
- [ ] RC built once: `Scripts/package-app.sh --out /private/tmp/keyloom-rc` (add `--universal` if Intel is in scope). Record the commit, `codesign -dvvv` CDHash and identifier of Keyloom.app, KeyloomAgent.app and `keyloom` in docs/BENCHMARKS.md (new "Phase 10" section).
- [ ] A second Mac (for sync) and, if Intel is claimed, an Intel Mac.
- [ ] Decide where the manual session runs. **Recommended: a fresh macOS user account**, so the real library and grants aren't touched. Otherwise back up first: `keyloom backup ~/keyloom-before-rc.sqlite3`.

**Don't rebuild or re-sign the RC during the manual session.** A new signature invalidates the grants (docs/PERMISSIONS.md). If a fix is needed, finish the session, fix, rebuild once, re-grant once, and re-run only the affected rows.

## 1. Automated part (no permissions, isolated data)

Run from the repo root. Use scratch paths outside `.build` so the granted bundles are never touched. Every command uses temporary databases (the test suites and `test-cli.sh` create their own; benchmarks use `KEYLOOM_DB`).

```sh
S=/private/tmp/keyloom-rc-scratch
swift build --scratch-path "$S"                       # debug, all targets incl. tests and bench
swift build -c release --scratch-path "$S"
Scripts/test.sh --scratch-path "$S"                   # unit tests (Swift Testing), all 7 test targets
KEYLOOM_SCRATCH="$S" Scripts/test-cli.sh              # CLI end-to-end against a throwaway database
KEYLOOM_PERF=1 swift test -c release --scratch-path "$S" --filter matcherComparison   # matcher numbers (docs/BENCHMARKS.md §11.2)
```

Static checks on the RC bundle (`APP=/private/tmp/keyloom-rc/Keyloom.app`, agent at `$APP/Contents/Library/LoginItems/KeyloomAgent.app`):

```sh
for b in "$APP" "$APP/Contents/Library/LoginItems/KeyloomAgent.app" "$APP/Contents/MacOS/keyloom"; do
  codesign -dv --verbose=4 "$b" 2>&1 | grep -E 'Identifier|flags|CDHash'      # flags must include runtime (P8-7)
done
codesign --verify --strict --deep "$APP"
A="$APP/Contents/Library/LoginItems/KeyloomAgent.app/Contents/MacOS/KeyloomAgent"
otool -L "$A"                     # no AppKit, SwiftUI, ServiceManagement, Network, CFNetwork
nm -u "$A" | grep -Ei 'socket|connect|URLSession|CFNetwork|nw_' || echo "no network symbols"   # P6-9 (static half)
lipo -archs "$A"                  # record architectures (P9-1)
Scripts/package-dist.sh --app "$APP" --out /private/tmp/keyloom-rc   # ZIP, DMG, SHA256SUMS.txt (P9-8)
```

Still to provide before the campaign (not available as a script today):
- **Fuzzing at 10⁵ inputs (RC-2):** the unit test runs 2,000 template cases. A long-running variant for templates (Phase 5 grammar), CSV/YAML/plist importers and the sync decoder is needed.
- **Update check with a real key (P9-4):** requires the maintainer's key and a test manifest on an HTTPS location (can be a draft release).

Record: pass/fail and test counts in the RC section of docs/BENCHMARKS.md; failures as defects (fix, then re-run).

## 2. Manual session (maintainer)

The step-by-step session, with commands, expected results, "confirm before synthetic typing" checkpoints, grants and a results table, is **[MANUAL_SESSION.md](MANUAL_SESSION.md)**. Lifecycle status and guided steps: `Scripts/validate-lifecycle.sh` (read-only by default). This section only summarises it.

### 2.1 Grants (once)

| App | Grant | Where |
|---|---|---|
| KeyloomAgent (inside Keyloom.app) | Input Monitoring | System Settings → Privacy & Security → Input Monitoring |
| KeyloomAgent | Post keyboard events | Accessibility on macOS 14–26; on 27.x reported under *System & App Protection Override*. Whichever list shows KeyloomAgent (MANUAL_SESSION.md §1) |
| Keyloom (two background items) | Approve | System Settings → General → Login Items (& Extensions) |
| KeyloomBench, **only for the probe and benchmarks** | Input Monitoring + post events | same panes; removed at the end |

**No Accessibility API grant and no Screen Recording** (verify that no Screen Recording prompt appears, P8-6). The hardened-runtime RC needs one re-grant (P8-7). Never grant Terminal. Never `tccutil reset`.

### 2.2 Order

The session runs in this order (MANUAL_SESSION.md §2); the early steps can invalidate later ones.

| # | Session step | Rows |
|---|---|---|
| 1 | Install from the DMG, onboarding, all grants at once (incl. KeyloomBench) | P9-2, P9-8, P2-1, P3-1, P8-7 (static) |
| 2 | **Click/key target-pid probe** (KeyloomBench `--probe-targets`); decides forms behaviour, stop and report if forms can't insert | **P5-1**, P1-9 |
| 3 | Agent `--diagnose`, core correctness in the test document, bench edge cases and templates | P1-4, P1-12, P4-1, P4-2, P4-5 |
| 4 | Interactive forms (keyboard fill, click fill, click-back, context lost, cancel, expiry, app running/not running) | P5-2, P5-3, P5-5, P5-6, P5-7 |
| 5 | Lifecycle: manual start, login start on/off, pause persistence, stop/restart/`kill -9`, second instance, crash-loop (`kill -SEGV`), sleep/wake, lock, layouts, dead keys, IME, PostEvent and Input Monitoring revocation | P2-2…P2-6, P2-9, P2-10, P3-5, P3-11, P3-12, P0-3…P0-6, P8-1…P8-3 |
| 6 | Security runtime: Secure Input (local test page, optional Terminal Secure Keyboard Entry), exclusions, unauthorized XPC caller (`Scripts/xpc-probe.swift`), injection | P0-2, P8-12, P8-4, P8-5, P3-6, P8-7 |
| 7 | App UI walkthrough (docs/UI_WALKTHROUGH.md) | P3-2…P3-4, P3-9, P3-15, P3-16, P4-9, P5-9, P5-10 |
| 8 | Compatibility spot checks in installed apps (§2.3) | P0-1, P4-5, P5-3 |
| 9 | Benchmarks, sequential (`Scripts/run-benchmarks.sh`) | RC-1, P1-1…P1-8, P1-13, P2-8, P3-8, P4-8 |
| 10 | Cleanup with approval (KeyloomBench grants, `KEYLOOM_DB`, temp data, optional `agent uninstall`) | – |

Separate runs, not in that session: import and backup with real files (P7-*, including the dummy Text Replacements export described in MANUAL_SESSION.md), two-Mac sync (P6-*), updates and packaging upgrades (P9-4…P9-7, P9-9, P3-13, P3-14), Intel (P9-1), long runs and energy (P0-8…P0-10), remaining P4/P5/P8 rows (P4-3, P4-6, P4-7, P4-11, P5-4, P5-8, P8-8…P8-11).

### 2.3 Apps to test

Full list for the campaign; the session's step 8 covers the installed subset. Record each in docs/COMPATIBILITY.md (expected behaviour there is a hypothesis until this run).

| Category | Apps |
|---|---|
| Apple text | TextEdit (rich and plain), Notes, Mail (compose body and subject) |
| Browsers | Safari, Chrome, Firefox: a `<textarea>`, an `<input>`, a rich editor (e.g. a web mail composer), the address bar |
| Office | Microsoft Word, Excel cell edit, Outlook, or Pages/Numbers if Office isn't available |
| Developer | VS Code (Electron), Terminal (with and without Secure Keyboard Entry), one more terminal if used |
| Electron/Chromium | Slack or Discord, plus VS Code above |
| SwiftUI | a SwiftUI text field (Keyloom's own editor, System Settings search) |
| Secure | a password field in Safari, a password manager field |
| Input methods | Japanese (Kotoeri), Chinese (Pinyin), Korean (2-Set), Vietnamese |

For each app: plain shortcut, delimiter shortcut, multiline body, emoji/combining characters, template with `{cursor}`, a form insertion, and whether the shortcut visibly flashes before deletion (ADR-2).

### 2.4 Where to record results

| Result | Where |
|---|---|
| Pass/fail per row | VALIDATION_BACKLOG.md: set **Done**, or keep Open with a one-line reason and a defect ID |
| Raw measurements | `Benchmarks/results/<name>-<date>` files (generated by the scripts) |
| Summarised numbers | docs/BENCHMARKS.md, new "Phase 10 (RC)" section with build, CDHash, machine, macOS version, date |
| Per-app behaviour | docs/COMPATIBILITY.md: change "not yet validated" to the observed result, with macOS and app versions |
| Permission observations | docs/PERMISSIONS.md "observations" table |
| Defects | the tracker's "Known defects" table (lead) |
| Accepted limitations | RELEASE_CHECKLIST.md and the user-facing docs (TROUBLESHOOTING.md, USER_GUIDE.md) |

Rules: never record a result that wasn't observed; label maintainer-reported observations "reported"; keep measured, reported and target numbers apart.
