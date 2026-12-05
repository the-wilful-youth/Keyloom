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

### 2.1 Grants (once)

| App | Grant | Where |
|---|---|---|
| KeyloomAgent (inside Keyloom.app) | Input Monitoring | System Settings → Privacy & Security → Input Monitoring |
| KeyloomAgent | Post keyboard events | on macOS 27: *System & App Protection Override* (or Accessibility, depending on the version; docs/PERMISSIONS.md) |
| Keyloom (login items) | Approve | System Settings → General → Login Items |
| KeyloomBench, **only if benchmarking** | Input Monitoring + post events | same panes |

**No Accessibility grant** for anything unless a feature under test needs it (none does in this RC). Never grant Terminal. Never `tccutil reset`.

### 2.2 Ordered checklist

Run in this order: the early steps can invalidate later ones.

| # | Area | Rows | What to do |
|---|---|---|---|
| 1 | Install, onboarding | P9-2, P3-1, P2-1 | Install from the DMG (or ZIP) with quarantine: "Open Anyway", onboarding, Login Items approval, the two grants. `keyloom agent status`; `open -n -W --stderr /tmp/k.err …/KeyloomAgent.app --args --diagnose; cat /tmp/k.err` (preflight values, never prompts; run through `open`, not from Terminal, so Terminal doesn't become the responsible process). |
| 2 | Hardened runtime | P8-7 | Confirm the runtime flag; `open -n --env DYLD_INSERT_LIBRARIES=/path/to/test.dylib …/KeyloomAgent.app` must not load it. Note that this RC needed one re-grant. |
| 3 | **Forms target pid** | **P5-1** | Create a form template, expand it in TextEdit, fill the form **by clicking and typing**, press Insert. Inserted → pid present. Always "Copy" → record which input caused it (keystroke vs click; test a keyboard-only fill). Stop and report to the lead if forms can't insert. |
| 4 | Lifecycle | P2-2…P2-10, P3-5, P3-10…P3-14, P8-10 | Logout/login, `kill -9`, `agent stop`, start without Input Monitoring, second instance, login start on/off, pause persists, update-path restart. |
| 5 | Plain expansion across apps | P0-1, P1-12, P4-4 | The app list below: single-line, multiline, Unicode/emoji, delimiter trigger. |
| 6 | Templates | P4-1, P4-2, P4-3, P4-5, P4-6, P4-7, P4-11 | Dates, variables, counters, clipboard (text, image-only, empty, large), cursor per app, failure cases. |
| 7 | Forms | P5-2…P5-9 | App running and not running, focus return per app, submit timing, context lost → Copy, expiry/replacement, workflow examples, keyboard-only and VoiceOver. |
| 8 | Safety guards | P0-2, P0-6, P0-7, P8-1…P8-6, P8-8, P8-9, P8-12 | Password fields, revoke PostEvent, IME (Pinyin, Kotoeri Romaji/Kana, 2-Set Korean, Vietnamese Telex), sleep/wake mid-shortcut, screen lock, exclusions, foreign XPC client, Space switch during a slow template, huge clipboard. |
| 9 | Keyboard layouts | P0-3 | German (`/` = ⇧7), French AZERTY, US International dead keys (⌥e e). |
| 10 | App UI | P3-2…P3-4, P3-6, P3-7, P3-9, P3-15, P3-16, P4-9 | CRUD, folders, conflicts with CLI edits, import/export, accessibility audit, editor. |
| 11 | Import, backup | P7-1…P7-5, P7-7…P7-11 | Real Espanso config, real macOS Text Replacements export, large CSV, backup/restore incl. **restore while the agent runs** and the interactive `restore` prompt, Delete All Local Data (on a test account). |
| 12 | Sync, two Macs | P6-1…P6-10 | iCloud Drive first, then Syncthing and Dropbox: pairing with the recovery code, offline edits on both, conflicts and their resolution, rotation and device removal, 30 min idle with watchers armed, `nettop -p <agent pid>` empty throughout. |
| 13 | Updates, packaging | P9-4…P9-8, P9-1, P9-3 | Update check with the placeholder key (unverifiable), then with the real key; upgrade over the previous build; uninstall; icons; Intel Mac if in scope; notarisation only if Developer ID was chosen. |
| 14 | Benchmarks | RC-1, P1-1…P1-8, P1-13, P3-8, P4-8, P2-8 | `Scripts/bench-dataset.sh 1000` (and 10/100/10000), `Scripts/bench-expansion.sh 10000 40`, `Scripts/bench-reload-storm.sh 500 0.1` then the 5,000-reload variants, `Scripts/measure-idle.sh 1800 30` (app closed, on battery and on AC), template/form latency, app footprint. |
| 15 | Long runs | P0-8, P0-9, P0-10 | `sudo powermetrics` energy, ≥ 8 h normal use, `sudo fs_usage` for agent writes. |
| 16 | Clean-up | – | Remove KeyloomBench grants; restore the real library if the session used the main account. |

### 2.3 Apps to test

Record each in docs/COMPATIBILITY.md (expected behaviour there is a hypothesis until this run).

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
