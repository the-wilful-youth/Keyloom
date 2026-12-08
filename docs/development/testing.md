# Testing

## Automated tests

```sh
Scripts/test.sh          # unit tests (Swift Testing); adds the Testing framework path for Command Line Tools-only setups
Scripts/test-cli.sh      # CLI end to end against a throwaway database (never your real one)
```

Current count on the 1.0.0-beta.1 tree: **391 unit tests** and **210 CLI checks**, all passing.

- Unit tests use Swift Testing (`import Testing`), not XCTest, because XCTest isn't available with the Command Line Tools alone. They cover pure logic plus temporary SQLite files and need no permissions.
- Use a separate scratch path when you only compile or test, so the build never replaces a permission-holding bundle:

  ```sh
  swift build --scratch-path /private/tmp/keyloom-build-<you>
  Scripts/test.sh --scratch-path /private/tmp/keyloom-build-<you>
  KEYLOOM_SCRATCH=/private/tmp/keyloom-build-<you> Scripts/test-cli.sh
  ```

- Never point tests at your real snippet database: set `KEYLOOM_DB=/tmp/…`.
- Write unit and regression tests with every change. Tests that need macOS permissions, a GUI session or real apps are recorded under [Validation status](#validation-status) instead of being skipped silently.

Other self-tests: `Scripts/release-selftest.sh` and `Scripts/update-signing-selftest.sh` (update signing with disposable keys, [updates.md](updates.md#self-test-disposable-key)). Benchmarks: [benchmarks.md](benchmarks.md).

## Continuous integration

`.github/workflows/build.yml` runs on every pull request and every push to `main`, on GitHub's `macos-15` runner:

1. `swift build --build-tests` (every target, including tests and the bench harness)
2. `swift build -c release`
3. `swift test --skip-build`

CI needs no keyboard permissions, signing certificates, Apple Developer membership or GUI session. The workflow token is read-only. Checkout is a plain `git fetch`, because the repository uses SHA-256 object IDs, which `actions/checkout` doesn't support.

**Toolchain gap.** The runner's Swift (6.1.2 at the time of writing) is older than the toolchain most contributors use locally. Code that compiles locally can fail there; in particular, avoid long chained `+` expressions (string or array concatenation across many operands), which the older type checker may reject as too complex. Split them into separate statements or use interpolation.

## Validation status

Runtime checks that can't run in CI are tracked one per row in [VALIDATION_BACKLOG.md](../VALIDATION_BACKLOG.md).

**Beta.3 UI foundation:** design-system unit tests (`KeyloomAppTests`) cover the appearance preference, the expansion and permission status mapping, and shortcut notation. Phase 2 adds tests for the sidebar counts and the list heading. Phase 3 adds tests that every Insert-menu expression compiles, for the save-state text and for the editor's compile cache. The editor layout (header, inspector, preview, action bar) at the minimum window size, in light and dark, is also not yet checked at runtime. **Not yet checked at runtime:** the main-window layout (column widths, about 60 pt rows, the toolbar split button, empty states) in light and dark, live appearance switching (including the menu-bar menu and the form panel), the Liquid Glass and fallback surfaces, VoiceOver, and the rendering of the previews. Phases 3.5–6 and 8A/8B add `WorkspaceEditorTests` (5), `SettingsNavigationTests` (4), `OnboardingMenuTests` (2), `FormsExamplesTests` (4), `SupportingDialogsTests` (4), `LibraryPerformanceTests` (5), `FocusedConflictTests` (2, including a 4,000-case randomised comparison with the full conflict check) and `DataIsolationTests` (1). After integration, `swift build`, `swift build -c release` and `swift test --filter "KeyloomAppTests|KeyloomAppModelTests|KeyloomCoreTests"` passed (270 tests: 93 + 28 + 149, 0 failures); the full suite wasn't rerun. **Pending visual review (nothing visually verified):** the Settings sidebar inside the Settings scene, including a possible duplicate title; onboarding fit at 520 × 460 pt with help open; initial form focus for wrapped controls; the name field's focus ring; the "Expands" label in a narrow layout; the 120 pt preview in short windows; the menu-bar order; the recovery-code reveal; VoiceOver on the new labels. **Known limitation (pre-existing):** under test isolation, Delete All Local Data's default-on checkboxes still remove the real login items and the keychain sync key; never run it during a review session. Not yet addressed: the trial form nests a `Form` in the inspector's `Form`, the Settings Stop button doesn't confirm (the menu does), and only Sync uses `SectionHeading`.

**Beta.3 launch hang (fixed; runtime-checked once).** *Observed:* the isolated review build (`com.keyloom.app.review`, test database) ran at 100 % CPU; the menu-bar icon didn't respond and the main window wasn't usable. The first process exited without a crash report. *Measured:* a main-thread sample (`~/KeyloomTest/beta3-review/hang-sample.txt`) shows `graphDidChange` → `makeMainMenu` → `KeyloomCommands.body`, and the MenuBarExtra status-item update → KVO (`MenuBarExtraController.observeValue`) → the `isInserted` binding setter → `AppSettings.showMenuBarIcon` setter → defaults write → `@AppStorage` `UserDefaultObserver`, recurring throughout the sampled call tree. *Suspected, not confirmed at runtime:* MenuBarExtra writes the unchanged value back; the setter notified Observation and wrote defaults on every equal write, re-invalidating the scene graph and main menu, amplified by beta.3's `@AppStorage("editor.inspectorShown")` in `KeyloomCommands`. *Fix in code:* the setter ignores equal assignments (no notification, no defaults write); persistence, the registered default (`true`) and the Settings toggle are unchanged. `MenuBarVisibilityTests` (1) covers silent equal writes, notification and persistence of real changes. *Teardown failure:* a relaunch started with a relative executable path wasn't matched by the teardown script, so the isolation marker was removed about 1 minute before that process was killed; afterwards the real database checksum, real defaults, `/Applications/Keyloom.app` (CDHash, mtime) and the keychain sync item were verified unchanged. *Isolation hardening:* `TestIsolation` now latches: a process that resolved a test database refuses (never falls back to the real one) when the marker later disappears or points elsewhere; processes that never saw a marker are unaffected; 3 latch tests, the existing 5 use a fresh latch. The review scripts (`~/KeyloomTest/beta3-review/{procs,launch,teardown}.sh`, outside the repo) verify each process by its resolved executable path before every signal and keep the marker unless every review process is confirmed gone. *Residual risk:* a long-running real agent that loaded the test database under a marker keeps serving the test library from memory after the marker is removed, until restarted (`launch.sh` refuses to start while the agent runs). **Relaunch (2026-12-09, one isolated run):** the window opened, the menu-bar menu responded, CPU settled (0–18 % in the first 30 s, about 5 % after 4 min by `ps`; not an idle measurement), and a 1 s main-thread sample had no `makeMainMenu` or `showMenuBarIcon` frames. The cause is consistent with the suspected loop but was not isolated by an A/B run. Teardown stopped the verified review process before removing the marker; the protected resources were unchanged. **Partial visual review:** 9 of 24 planned shots (`~/KeyloomDesign/Beta3VisualReview/INDEX.md`). Found: in the template editor the preview pushes the action bar (status, Revert, Save) out of the window; Settings sidebar labels truncate at 190 pt ("Background…", "Data & Back…"); a filled-looking Save button on a saved snippet in light mode (to check). Not yet visually verified: Expansion, Templates, Permissions, Background Agent, Sync, Privacy, Data & Backups, onboarding, inspector, Insert menu, Template Help, trial form, Examples, minimum window size. **Design-fidelity batch (2026-12-09; implemented, not visually verified):** a second pass against the two approved mockups (main workspace and editor; Settings → Appearance), with a shared spec in `~/KeyloomDesign/DesignSpec/`. Compiled; targeted tests pass (app UI 40, app model and isolation 156, latch 8). It fixes the clipped action bar, truncated Settings labels, prominent-looking disabled Save, empty new-snippet preview, the static Appearance caption, the stopped-agent menu footnote, disabled-snippet preview wording, Try Form nesting, Stop confirmation (one shared alert), the "Discard new snippet" dialog text, and adds `TestIsolation.isActive` gating: an isolated process refuses agent start/stop/restart, login-item changes and keychain writes (sync uses an in-memory key). **Known limitation:** under isolation, app preferences still use the process's standard defaults domain; the review copy's distinct bundle ID (`com.keyloom.app.review`) keeps the real domain untouched, and teardown verifies its hash. **Not yet visually verified:** everything in this batch; the preview height cap uses a fixed 321 pt estimate of the surrounding editor chrome (the action bar can't be pushed out; at the minimum size the text area may shrink below 80 pt with extra warnings). **Final mockup-fidelity batch (2026-12-09; implemented, not visually verified):** toolbar (filled New Snippet, right-aligned actions, bundle-artwork icon), sort menu (`SnippetSort`, persisted), Sync sidebar section (truthful in-memory state only), Interface Density (Compact/Balanced/Spacious, idempotent setter, applied through shared tokens), Appearance page per M2, editor accent segmented control, optional line-number gutter (TextKit 2 `NSRulerView`, off by default, `usesRuler = false`), measured preview cap, version 1.0.0-beta.3 (23). Targeted tests pass (app UI 54, sort, density, line numbers, isolation). Visual plan: `~/KeyloomDesign/Beta3VisualReview/CAPTURE_PLAN_3.md`; predicted fidelity and accepted deviations: `~/KeyloomDesign/DesignSpec/FIDELITY_REVIEW.md`.

**Interface density + Settings M2 pass (2026-12-09; implemented, not visually verified):** `InterfaceDensity` (compact / balanced / spacious, default balanced, key `interfaceDensity`, silent equal writes) drives shared tokens in `SettingsPage`, `SettingsRow`, `AppearanceTile`, `PreviewCard` and `ActionBar`; balanced keeps the previous values. Settings window is 960 × 640 pt with a 220 pt sidebar; Appearance adds the Interface Density segmented control and moves the card titles inside the cards. Tests: `InterfaceDensityTests` (1), one density-token test in `DesignFoundationTests`. **To check visually:** sidebar labels untruncated at 220 pt, the three Appearance cards against M2 in light and dark, and each density on the main window and every Settings page (compact must not clip rows).

Application compatibility is automated by the [compatibility harness](compat-harness.md) (`Scripts/compat-run.sh`). Under the incremental testing policy (AGENTS.md), run it only for changes that affect insertion, matching or app interaction, or for an approved release candidate.

What has been checked at runtime, beyond the automated tests. Nothing is described as verified unless it was. Status as of 1.0.0-beta.1 (build 15).

### Verified

On macOS 27.3 (26C5056a), Apple M1 (MacBookAir10,1), with test databases:

- **Fresh-install permission onboarding** with build 14 after targeted permission resets, from a quarantined install: both permissions granted through System Settings only, launchd-started agent running, expansion works.
- **Restart and upgrade, release-signed build 14 → 15:** app restart, agent restart, in-place upgrade; launchd agent running, permissions kept without re-grant, snippets, counters and settings intact, onboarding not shown again.
- **Release-signed lifecycle, builds 9 → 10:** launchd start, permissions kept across the upgrade, XPC authentication with an unauthorised probe rejected, upgrade via CLI and app, cross-process lock, corrupted build rejected, interrupted reconcile recovered. One defect found (in-between launchd states accepted as a verified start), fixed and re-verified.
- **Background lifecycle with the development certificate:** fresh install, launchd start, pause/resume, stop/restart, crash recovery, duplicate prevention, app quit, 7/7 upgrades recovered by the reconcile, interrupted and corrupted upgrades.
- **Expansion in TextEdit:** 1,000/1,000 plain expansions on a 1k-snippet dataset, 17/17 edge cases; clipboard and cursor templates, forms with default values and Return, conditionals, calculation, rapid forms, counter uniqueness, reload during typing, app exclusion.
- **Performance** within budget ([benchmarks.md](benchmarks.md)): p95 8.76 ms, 0.000 % idle CPU and 0 wakeups over 60 s, 4.9–7.4 MB footprint, 0 Keyloom leaks.
- **Import:** a real macOS Text Replacements export.

### Reported (not independently verified)

- **macOS 27.2.1 (26B131), Apple Silicon (external Mac):** install from the downloaded release, permission onboarding with build 14 and upgrade to build 15 reported working by the tester. No diagnostic data was shared.

### Known defects

| Severity | Defect |
|---|---|
| P2 | The permission screen's drag tile makes macOS leave a cached copy of Keyloom Agent in `~/Library/Caches/com.apple.SwiftUI.Drag-*`. It has the same signed identity (harmless for permissions) but is a stray copy registered with LaunchServices. |
| P3 | `keyloom agent start` can report success for an agent macOS kills immediately, when the installed build didn't change. |
| P3 | `leaks` reports a one-time 368-byte allocation inside Apple's libxpc (`OS_xpc_rich_error`) in the agent; no Keyloom frames, no growth seen in short runs. |

### Outstanding

- **30-minute idle run** of the agent (idle CPU, wakeups and leak growth were measured over 60 s / ~2 min only). No long-term stability claim is made.
- **Other systems:** macOS versions other than 27.3 (14, 15, 26, other 27.x), Intel hardware, a clean second account.
- **Apps other than TextEdit** ([compatibility.md](../user-guide/compatibility.md)), non-US keyboard layouts, dead keys, input methods, Secure Input fields.
- **Forms:** cancelling with Escape, typing non-default values, the Copy fallback text, focus return in other apps.
- **Lifecycle:** a real logout/login with start at login, switching Keyloom off under Login Items, sleep/wake and screen lock during a shortcut, fast user switching.
- **Install and uninstall:** the quarantined ZIP and DMG → Open Anyway flow on a clean account, the full uninstall flow, Homebrew install and `zap`.
- **Updates:** Check for Updates against the live GitHub API (pre-release discovery, redirects, rate-limit message).
- **Sync** with real providers (iCloud Drive, Syncthing, Dropbox) across two or more Macs; the conflict UI.
- **Import** of real Espanso configurations and large real-world CSV files.
- **UI:** the full walkthrough, VoiceOver and keyboard navigation, icons in light and dark menu bars.
- **Security checks on the running agent:** an unsigned XPC client, `DYLD_INSERT_LIBRARIES` against the hardened runtime, no network activity with sync on.
- **Fixed in code, not re-checked at runtime:** the `launchctl` output race, `launchctl` calls moved off the main thread, Delete All Local Data stopping the agent before erasing.
- **beta.2 typing-buffer fixes, simulated-event tests only:** ⌥⌫/⌘⌫/⌃⌫/⇧⌫ reset (bench edge "word delete", matrix B1); Secure Input status bit set by a click into a password field and cleared on the next key; tap re-enable backoff and the revoked-Input-Monitoring path (tap left disabled, `inputMonitoringDenied` published).

When you run one of these, record the result here (what, build, macOS version, Mac model, outcome) and move it to *Verified* or *Reported*.

### Deferred validation

Not yet verified on hardware (tracked in [VALIDATION_BACKLOG.md](../VALIDATION_BACKLOG.md)):
- app-compatibility run beyond TextEdit;
- editor smart-quote behaviour;
- form-panel focus and template-editor VoiceOver;
- Indic/Thai multi-keystroke characters;
- remote desktop/VM handling of keycode-0 events;
- browser address-bar autocomplete;
- permission revocation while running;
- sleep/wake, logout/login, fast user switching;
- hardened-runtime injection, Secure Input and pasteboard prompts;
- macOS 14/15/26 and Intel;
- non-US layouts and IMEs;
- 30-minute idle;
- end-to-end 100k snippets with the real agent.
