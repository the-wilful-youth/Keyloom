# Keyloom 1.0.0-beta.2: release readiness (final, 2026-12-08)

**Candidate:** release-signed build **18** (app CDHash `d25ad768…`, agent `e912c44c…`), branch `fix/beta2-reliability` (HEAD 338340d plus uncommitted changes). Build 18 differs from build 17 only in the permission-readiness fix and its build number; the agent code is unchanged.

**Details:**
- [PLATFORM_COMPATIBILITY_MATRIX.md](PLATFORM_COMPATIBILITY_MATRIX.md): per-app results;
- [BETA2_REGRESSION_RESULTS.md](BETA2_REGRESSION_RESULTS.md);
- [VALIDATION_BACKLOG.md](VALIDATION_BACKLOG.md);
- [TEST_ISOLATION_INCIDENT.md](TEST_ISOLATION_INCIDENT.md);
- [compat-harness.md](development/compat-harness.md).

## Recommendation

**GO for the beta.2 pre-release, on two conditions the maintainer must accept:**
1. **The 8th app is Pages, checked visually.** Seven apps are verified automatically. The harness can't read Pages' text, so Pages rests on the maintainer's visual check of one harness run ("all correct").
2. **The readiness fix isn't confirmed at runtime.** It's verified by unit tests and the new labels were seen, but the off/on toggle test was inconclusive.

If either condition isn't acceptable, the verdict is **NO-GO** until that item is verified.

No P0 or P1 defects are open. Every fixed defect that has a runtime check passed on build 17 or 18.

## Gate checklist

| Requirement | Status |
|---|---|
| ≥ 8 apps, different input frameworks | **Met, with condition 1.** Automated on build 18 with real key events, text read back:<br>• TextEdit (AppKit), Xcode (native code editor), Safari (WebKit), Chrome (Chromium), VS Code (Electron) and Word (Office): **10/10** each.<br>• Terminal (zsh): **9/10**. The Unicode case shows zsh's display limit for ZWJ emoji; the character arrived.<br>• Pages (iWork): visual check only. |
| No unintended deletion after modifier Backspace (K-01) | **Met.** ⌥⌫ and ⌘⌫ verified in all 7 automated apps, with real modifier keys, against each app's own deletion result |
| Fresh permission onboarding | **Met** (build 17, from the launchd agent itself) |
| Permission readiness delay | **Root cause fixed; runtime unconfirmed (condition 2).** The app had one restart budget per request, and an Input Monitoring start used it up, so a Text Expansion grant waited about 40 s for a manual restart. Start and restart now have separate budgets. Rows now show **Active**, **Allowed, not active yet**, or not allowed. 2 new unit tests. The "Active" label was seen; the off/on toggle test was inconclusive (V-24) |
| CLI startup timeout defect | **Met** ("Input Monitoring is off…", exit 1, 0.2 s) |
| Safe restore and destructive database operations | **Partly met.** The CLI restore was tested with the agent running: 7 hostile backups refused, valid restore applied. Delete All and restore from inside the app are covered by integration tests only |
| Default exclusions and Secure Input | **Met** (build 17, manual) |
| Performance against beta.1 | **Partly met.** Memory, idle CPU, wakeups and leaks match beta.1. **Latency p50/p95/p99 not measured** (benchmark declined) |
| Upgrade beta.1 → beta.2; 17 → 18 | **Met.** Permissions carried over to build 18 with no re-grant |
| Automated tests | **457 / 457 unit** (beta.1: 391), **210 / 210 CLI**, release build OK |
| Real database untouched | **Met.** SHA-256 `48ed6b42…b30c4` identical across every run in this session (5 harness runs plus manual steps). Isolation marker removed |

## Findings from the harness

- **Terminal (E17, known):** a multiline snippet submits each line at a shell prompt. This is documented in the release notes, not fixed.
- **Intermittent, first run only (P3):**
  - VS Code at 12 ms/key once lost a race between the next typed key and the agent's backspaces;
  - Chrome once ignored the agent's ← presses after `;kcur`.
  - Neither repeated in 3 further runs. Typing at 40 ms/key (rapid case) never failed. The per-chunk pacing and focus-check shortcut in `Insertion.swift` is where to look if they recur.
- **Harness limits:**
  - Pages' text isn't readable, and Antigravity IDE opens a first-run screen in a fresh profile (V-25).
  - Chat and mail apps are never driven, by design.

## Remaining limitations and open issues

- **P3, open from review:**
  - an agent start holds the app's service queue for about 3 s;
  - `keyloom agent start` exits non-zero on a slow spawn;
  - login items are unregistered before the agent stop is confirmed.
- **Minor:** `keyloom agent stop` says "it starts again at login" even when start-at-login is off.
- **Not validated:**
  - revoking permission while running (V-11);
  - tap-timeout backoff;
  - long bodies (`;klong`/`;kmax`);
  - address bars;
  - plain-editor literals in the GUI;
  - Focus switching with a form open;
  - 30-minute idle;
  - typing latency;
  - other macOS versions, Intel, layouts and IMEs.
- **Other:**
  - flaky timing test under heavy load (V-22);
  - CI on Swift 6.1.2 unverified until pushed (V-23);
  - not notarised; self-signed.

## Environment after the session

- **Installed:** `/Applications/Keyloom.app` is build 18 (release-signed).
- **Build copies:** build 17 kept in `~/KeyloomTest/beta2/builds/b2-rel-17`, build 18 in `b2-rel-18`.
- **Agent:** stopped. Keyloom.app quit. Start-at-login job not loaded.
- **Isolation:** marker removed. Real database unchanged and not open.
- **Keys:** release keychain locked; key volume detached.
- **Harness:** `~/KeyloomTest/tools/KeyloomCompat.app`, dev-signed. It holds an **Accessibility** grant; keep it for beta.3, or remove it in System Settings.
- **Run folders:** `~/KeyloomTest/compat/` (disposable documents and results).
- **Clean-up check:** Safari history may contain the harness's local test page, and possibly a search for `KLC01` from the first run, before the guard fix.

## Suggested manual commits (in order)

1. `fix(engine): reset typing buffer on edits Keyloom can't follow (K-01), Secure Input status, tap backoff`
   - `Sources/KeyloomCore/{KeystrokeEngine,ShortcutIndex,AgentStatus}.swift`
   - `Tests/KeyloomCoreTests/KeyEffectTests.swift`
   - `Benchmarks/KeyloomBench/main.swift`
2. `fix(agent): grapheme-safe chunked insertion; exit 77 on revoked permission`
   - `Sources/KeyloomCore/InsertionPlan.swift`
   - `Sources/KeyloomAgent/{Insertion,main}.swift`
   - `Tests/KeyloomCoreTests/InsertionPlanTests.swift`
3. `fix(storage): safe restore with defensive SQLite, default exclusions`
   - `Sources/CKeyloomSQLite/`
   - `Package.swift` (the CKeyloomSQLite target only)
   - `Sources/KeyloomStorage/{SnippetStore,SnippetStore+Data,SnippetStore+Restore}.swift`
   - `Tests/KeyloomStorageTests/{SafeRestoreTests,StorageV3Tests}.swift`
4. `feat(test): fail-closed test-database isolation`
   - `Sources/KeyloomStorage/TestIsolation.swift`
   - `Tests/KeyloomStorageTests/TestIsolationTests.swift`
   - the `TestIsolation.enforce` lines in `Sources/KeyloomCLI/main.swift` and `Sources/KeyloomApp/KeyloomApp.swift`
5. `fix(service): truthful agent state and start reporting`
   - `Sources/KeyloomService/{AgentService,AgentState}.swift`
   - `Tests/KeyloomAppModelTests/AgentStateTests.swift`
6. `fix(app): async Delete All/restore, plain editor, confirmations, Secure Input notice`
   - `Sources/KeyloomApp/*` except `PermissionsView.swift`
   - `Sources/KeyloomAppModel/{AppModel,DataServices,SnippetLibrary}.swift`
   - `Sources/KeyloomCLI/main.swift`
   - `Tests/KeyloomAppModelTests/{DataLifecycleTests,WorkflowAndDataTests}.swift`
7. `fix(permissions): separate start/restart budgets; show Allowed vs Active`
   - `Sources/KeyloomAppModel/AgentMonitor.swift`
   - `Sources/KeyloomApp/PermissionsView.swift`
   - `Tests/KeyloomAppModelTests/PermissionScreenTests.swift`
8. `test: application compatibility harness (not shipped)`
   - `Tools/KeyloomCompat/main.swift`
   - `Package.swift` (the KeyloomCompat target)
   - `Scripts/{bundle-compat,compat-run}.sh`
   - `docs/development/compat-harness.md`
9. `chore(release): 1.0.0-beta.2 (build 18); path-mapped C build; compat fixtures`
   - `Configuration/*.plist`
   - `Scripts/bundle-app.sh`
   - `Scripts/compat-check.sh`
10. `docs: beta.2 reports, validation results, test-isolation incident`
    - `docs/*` (remaining)
    - `Benchmarks/results/idle-20261207-090650.*`

**Staging notes:**
- `Package.swift` (commits 3 and 8), `AgentMonitor.swift` (commits 5 and 7) and the CLI/app entry points (commits 4 and 6) are shared between commits, so stage those files hunk by hunk with `git add -p`.
- Each intermediate commit compiles only if its dependencies come first. If you'd rather not check that, one squashed commit is safe.
