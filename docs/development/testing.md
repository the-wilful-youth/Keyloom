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
