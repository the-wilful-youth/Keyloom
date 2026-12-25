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

**Beta.3 UI robustness (build 23).** `swift build` and 44 focused tests passed (16 app UI, 15 app model, 13 storage). A subsequent build and five focused sync and Delete All tests passed after the final change to sync cleanup. The tests cover editor width and preview sizing, Revert baselines, selection colour resolution, onboarding and menu states, first form focus and stale form cancellation, update progress labels, archive replacement, agent shutdown, sync writer coordination and isolation aliases. The app stayed closed during these checks. Native layout and interaction verification is pending:

- At 760 × 480 and 1120 × 740 pt, resize with the inspector open. In all three densities, verify the editor, template tools, form fields, feedback and Save bar. Use a long preview and verify both the sheet fallback and the restored inline preference.
- From a saved snippet, a new snippet and a duplicate, verify Revert's Return/Escape behavior, Cancel's draft and selection preservation, and confirmed restoration. Exercise a template with multiline input, conditional fields and a long validation message using the keyboard.
- In Light and Dark with Yellow, Orange and Graphite, move focus between the list, search and editor. Check row text, glyphs, Off status and folder badges. Enable Increase Contrast, Reduce Transparency and Full Keyboard Access and check VoiceOver and all ten Settings labels.
- Check onboarding with guidance expanded and compare stopped, paused and working agent labels in the menu. Verify Sync Set Up dismisses before the masked code sheet appears. Check export options followed by the save panel, and verify Agent Stop and data confirmation defaults using disposable fixtures.

Live launchd shutdown and database reopening need a disposable setup with a test agent.

**1.1.1 retarget (unreleased, 2026-12-25).** `v1.1.0` was published on 2026-12-23 from `35198f6`, so the UI rework (#32) and audit fixes (#33) move to `1.1.1`, build 27, in both Info.plists (`plutil -lint` OK). CHANGELOG's 1.1.0 section and the 1.1.0 notes restored to what the tag shipped; new [1.1.1 notes](../releases/1.1.1.md); README, SECURITY.md and the user guides name 1.1.0 as current. No schema change since 1.1.0. Pending, the whole [release checklist](release-process.md#release-checklist) on a release-signed build 27, including an in-place upgrade from 1.1.0 with data and permissions kept.

**Whole-app audit fixes (unreleased, 2026-12-25).** 19 audit findings fixed with one focused test each (agent self-exclusion, 64-unit key buffer, fn chords, `FormInputTargets`, folder-delete and deleted-elsewhere editor cases, in-memory preview counters, auto-backup pruning, Stop vs waiting restart, post-sync edits, per-peer key epochs, folder-first apply, private-folder sensitive-stripped backups, unsyncable rows in `localChanges`, condition arity, scalar-level template parsing, UTF-16 cursor, Espanso `+24h`, CLI escapes) and dead code removed (`BrandBlock` view, `listSummary`, `isNewer`, `runningAgentMatches`). `swift build` (0 warnings), `Scripts/test.sh` (667 passed) and `Scripts/test-cli.sh` (212 ok, run with HOME pointed at an empty folder because a test-isolation marker exists in the real home) passed; the app and agent stayed closed. Pending, needing hardware or the running app: snippets don't expand in Keyloom's own fields; a tool that posts long strings per key event (e.g. Keyboard Maestro insert-by-typing) next to a shortcut; Globe+E/Globe chords reach the tap and reset; deleting the open snippet's folder and deleting a snippet from the CLI while editing it; a template with `{counter}` previews the current value. Known limits: until each remaining Mac has entered the new sync code and synced once, a removed Mac can still write bundles that look like that Mac's (sync.md); a folder and its snippet split across bundles (past the batch limit) can still arrive out of order; the cross-volume backup copy path has no test; form open still reads the database on the main thread (deliberate: it already holds the cross-process lock, and a background read could race a restore).

**Minimal toolbar and editor caret (unreleased, 2026-12-25).** Toolbar reduced to status pill, Settings and Inspector; both sidebars are native `List(selection:)` again (system selection pill, `sidebarRowSize` from Density; the custom hover/pill rows are gone), the sidebar Sync row shows a mini spinner while syncing, and the remaining hard-coded font sizes use `DesignType` tokens (new `DesignType.icon`, 14 pt). Editor: the empty-text hint now starts at the caret (its leading padding still assumed the default line-fragment padding after that was set to 0), and syntax colouring waits while dead-key/IME text is being composed. `swift build` and `KeyloomAppTests` (71) passed; the app stayed closed. Pending, in the running app: the hint and caret line up (with and without line numbers); ⌥E then E and a Japanese IME show the composition underline in a template; arrow keys, VoiceOver and each Density setting in both sidebars; folder colours and Enabled's green on an inactive selection; the New Snippet button above the list; ⌘F, ⇧⌘N and File → Add from Examples… still work.

**Modern UI rework (unreleased, 2026-12-23).** New `TintedChip` and `GroupLabel` (Components.swift), `DesignRadius.chip` and container/panel radii 12/14, `ChipBackground` removed. Snippet list: large heading for the current filter, status dot, shortcut/Off/Template tags; sidebar all-caps group labels; sync rows with status tags; editor title header with folder/kind/state tags, SHORTCUT card, CONTENT label, grey-filled tool buttons; `StatusIndicator(style: .chip)` used in Permissions, Background Agent and Sync (new Status row, conflicts tag; the Last sync spinner is gone). `swift build` and `Scripts/test.sh` passed; the app stayed closed. Pending, in the running app, Light and Dark, Increase Contrast and Reduce Transparency, macOS 26 and 14/15: tag text readable on its tint and on a selected row (active and inactive window); the list header matches the column background on 26; a long shortcut truncates in a 220 pt list column; the taller editor header doesn't push short windows into the preview-sheet layout too often; grey tool buttons respond only on their label (padding isn't clickable).

**Icon consistency pass (unreleased, 2026-12-23).** Settings badges recoloured (General system grey, Appearance pink, Expansion indigo, About `white: 0.45`), stroke-only glyphs drawn bold, Permissions uses `checkmark.shield.fill`; `StatusIndicator` and `InlineFeedback` use `.fill` symbols with hierarchical rendering; sidebar library icons sit in an 18 × 18 frame. `swift build` and `Scripts/test.sh` passed; the app stayed closed. Pending, in the running app, in Light and Dark: badges look evenly weighted and General and About stay distinguishable; hierarchical status icons (paused, stopped, clock) keep enough contrast; sidebar labels stay aligned.

**Minimal list and editor polish (unreleased, 2026-12-23).** `SnippetRow` shortcut chip and Off pill, editor folder pill and the shortcut field narrowed to 200–220 pt; chips share `ChipBackground` (`Materials.swift`), which adds an outline under Increase Contrast; Delete is borderless and red. `swift build` and `KeyloomAppTests` (71) passed; the app stayed closed. Pending, in the running app: chips readable in Light and Dark, on a selected row (active and inactive window) and with Increase Contrast; Full Keyboard Access reaches the folder pill (now `.plain`; switch back to `.borderless` if Tab skips it); a long shortcut in the narrower field.

**1.1.0 retarget (unreleased, 2026-12-23).** Version set to `1.1.0`, build 26, in both Info.plists (`plutil -lint` OK); CHANGELOG, [1.1.0 release notes](../releases/1.1.0.md), README, SECURITY.md and the user guides updated to name 1.0.0 as the current release. `swift build` (debug) and `Scripts/test.sh` and `Scripts/test-cli.sh` passed; the app stayed closed. Pending, the whole [release checklist](release-process.md#release-checklist) on a release-signed build 26: install, upgrade from 1.0.0 with data and permissions kept, the new template functions expanding through the 1.1.0 agent, and the in-app checks listed in the three entries below.

**Template functions and shortcut list (unreleased, 2026-12-22).** `swift build` (0 warnings); new `TemplateParityTests` (5) and `shortcutSheetGroupsEnabledSnippetsByFolder`, plus `KeyloomTemplatesTests` (incl. fuzz), `KeyloomAppTests` (71, two pinned counts updated: Insert menu 36→43, Template Help 17→22), form and IPC suites passed. **The agent links KeyloomTemplates**, so `{note}`, `{error}`, `{repeat}`, `{format}` and the date shifts expand only after the agent is rebuilt and re-granted; until then the old agent rejects such snippets as an unknown function, while the app's editor and preview already accept them. Pending in the running app and agent: a form with `{note}` shows it above the fields; `{error}` inside `{if}` keeps the form open with the message; File → Print Shortcut List… (⌘P) and Save as PDF.

**Automatic backups, File menu, sync folder buttons (unreleased, 2026-12-22).** `swift build` (0 warnings); new `AutoBackupTests` (6), plus `KeyloomAppTests` (71), `SyncTests` and `WorkflowAndDataTests` passed; the app stayed closed. Pending, in the running app: turning Daily on asks for a folder and runs a first backup straight away; a missing folder shows the warning; the File menu commands open the same dialogs as Settings and are disabled during a restore; Set Up Sync lists iCloud Drive and each signed-in Google Drive, creates `Keyloom Sync`, and a second Mac joins the same folder (real providers, including Google Drive streaming mode).

**Liquid Glass pass (unreleased, 2026-12-20).** **2026-12-23:** the snippet editor's Save bar is now a floating glass panel (`FloatingControlSurface`); `swift build` and `KeyloomAppTests` (71) passed; check it floats with even margins, stays readable in Light and Dark, and turns opaque under Reduce Transparency. `swift build` (no new warnings) and `KeyloomAppTests` (71) passed; the app stayed closed. Visual checks pending, on macOS 26 and 14/15, in Light and Dark and with Reduce Transparency and Increase Contrast on: the toolbar's New Snippet button (`.glassProminent` on 26, the accent-fill fallback on 14–15; check its height matches the other toolbar items), the Expansion status pill, the Settings sidebar badges (About is now grey), the vibrant background on every Settings page including About, and that inset wells (editor, preview, code boxes, recovery code) look flat while raised cards keep the bevel.

**Stable-audit fixes (unreleased, 2026-12-18).** Clean build (fresh scratch folder): 0 warnings. Unit tests: 626 passed, 0 failed (one earlier run failed only `expensiveConditionsShareOneBudget` under heavy build load, V-22). `Scripts/test-cli.sh`: 210 ok, 0 FAIL. That clean build and full run came before the login-start check (`loginStartIsSkippedOnlyWhenIsolated`) and the `1.0.0-rc.1` / build 24 label; after them an incremental build had 0 warnings, the Core (104) and Update (23) suites and `Scripts/test-cli.sh` (210 ok) passed, and the full suite was not re-run. New or changed tests:
- Text fields (V-08 source half): `TextSubstitutionTests` (`disablingWritesFalseForEverySubstitutionKey`, `templateEditorKeepsTypedTextVerbatim`, `externalReplaceClearsUndoHistory`; the last fails without the fix).
- CLI isolation (TE-02): `IsolationPolicyTests`, 5 tests (agent commands, sync keyring, login start); the first four fail without the guard. The CLI wiring was not run in an isolated session (that needs the real marker).
- Backup target rule (SA-3): `backupIntoTheSourceDatabaseFolderIsRefused`, `backupTargetInTheRealDataFolderIsRefused`, `backupToAnUnrelatedFolderStillWorksWithAndWithoutReplacement`. Fixtures in `DataLifecycleTests`, `MaintenanceLifecycleTests`, `MaintenanceCrossProcessTests` and three storage test files now save backups in a separate folder.
- Migrations: `ReleasedSchemaTests` pins the released v1–v3 DDL (byte-identical at `v1.0.0-beta.1`, `v1.0.0-beta.2` and HEAD), and covers frozen-schema validate, restore and open for v1–v3 with full data, a migration failing midway (rollback, kept copy), salvage of damaged v1/v2 databases, and concurrent first opens. The last exposed a race on the pre-migration copy's name (one open failed with EEXIST, 10 of 10 rounds when run alone), fixed in `keepBeforeMigration`; passed 3 of 3 alone afterwards.

- Sync folder hostile files (SA-5): `FolderTransportHostileFileTests` (7 tests: symlinked manifest/bundle, FIFO without blocking, oversize, symlinked device folder and sync tree, a hostile peer file becoming an issue while sync carries on); the symlink tests fail without the fix.
- Agent registration ordering (B5-2): `RegistrationOrderingTests` (3 tests with fake launchd calls; two fail without the fix).

Deferred runtime checks: a Start clicked during the first launch after an app update (B5-2); V-08 in the running app with system smart quotes and dashes on (body, shortcut, variable value, form field); the CLI refusals (`agent start`, `sync setup`) in an isolated session; a backup to the data folder refused from the app's save panel.

**S6 — Manual DMG visual inspection (`Keyloom-1.0.0.dmg`), macOS 27.4 (2026-12-19): PASS.** Maintainer inspected `Keyloom-1.0.0.dmg` (version `1.0.0`, build `25`, SHA-256 `6cb0e44cc3be27ade36ca6684a2269a191ec818fe7e2068467b4485a038a8bca`) in both Light Mode and Dark Mode: PASS, no defects reported; detached cleanly (`NO_LEFTOVER_MOUNTS`).

**S6 — in-place DMG upgrade (`1.0.0-beta.3 (23) → 1.0.0 (25)`), macOS 27.4, account `Anurag` (2026-12-19): PASS.** Backup taken first at `~/KeyloomTest/backup-before-1.0.0/` (`Keyloom-build23.app`, `app-prefs.plist`, `keyloom.sqlite3`). Replaced `/Applications/Keyloom.app` from `Keyloom-1.0.0.dmg` and detached the volume (`NO_LEFTOVER_MOUNTS`). Read-only verification of `/Applications/Keyloom.app`: `1.0.0` / build `25`, `codesign --verify --strict --deep` PASS, app/CLI/agent CDHashes equal S0 (`5adc659c…`, `188cdbc9…`, `474417ca…`), `Authority=Keyloom Release`; `launchd` job `com.keyloom.agent` reconciled and started automatically (`state = running`, `pid = 17683`, `runs = 2`); `keyloom status` reports `keyloom.sqlite3` (110592 bytes, schema v3, 0 snippets) and `agent: running`. Permissions, app launch, and DMG install reported PASS by maintainer. **Not tested by this step:** `beta.2 → 1.0.0` upgrade and clean install in a second macOS account.

**S6 — packaging, artifacts and identity, 1.0.0 build 25 (2026-12-19): PASS for this part only.** `~/KeyloomRelease/dist-1.0.0`: `shasum -a 256 -c SHA256SUMS.txt` OK for `Keyloom-1.0.0.zip` (`d23ed101f6197f88456123b1a4362415e602c28326290a47a3fe4acd186c5adb`, 3,857,845 bytes) and `Keyloom-1.0.0.dmg` (`6cb0e44cc3be27ade36ca6684a2269a191ec818fe7e2068467b4485a038a8bca`); `hdiutil verify` OK; LICENSE and NOTICE present. The app extracted from the ZIP and the app on the DMG (mounted read-only, hidden from Finder, then detached) both pass `codesign --verify --strict --deep`, and their app, CLI and agent CDHashes equal S0's (`5adc659c…`, `188cdbc9…`, `474417ca…`). The DMG has the `Applications` link, the Finder layout file, the background folder, and LICENSE/NOTICE identical to the out folder. The DMG itself is unsigned (expected: it is code-signed only on the notarisation path). **Update manifest: PASS** (verified independently): `manifest.json` has `version` `1.0.0`, `build` 25, `minimumSystemVersion` `14.0`, the `v1.0.0` ZIP URL, `sha256` and `size` equal to the ZIP, `publishedAt` `2026-12-19T00:59:01Z`, `expiresAt` `2027-03-19T00:59:01Z` (re-sign a fresh manifest before then, [updates.md](updates.md)); `manifest.json.sig` verifies `VALID` with the public key alone (`Packaging/update-public-key.txt`); the key volume is detached. The version-equals-tag check waits for the tag. **Still open in S6:** the visual Manual DMG inspection (Light and Dark), the clean install, the beta.2 → 1.0.0 upgrade, and the post-publication checks.

**S1 — TE-01 isolated runtime test, 1.0.0 build 25 (2026-12-19): PASS.** Option A (`com.keyloom.agent.test.te01`, no `MachServices`, no `KEYLOOM_LAUNCHD_JOB`) run against `~/KeyloomRelease/v100-b25/Keyloom.app` (`faa4cab`) and disposable DB `~/KeyloomTest/beta3-accept/db/keyloom.sqlite3` (6 snippets, schema v3, link count 1). Test agent (`pid 8150`) inherited TCC grants (no exit 77), loaded 6 snippets, and held `agent.lock`; candidate app (`pid 8173`) ran under `test-isolation`. Production job `gui/<uid>/com.keyloom.agent` stayed `state = not running`, `runs = 1` before, during, and after the session; `/usr/bin/log show` recorded `0` `Successfully spawned` events for `gui/<uid>/com.keyloom.agent [`. Fail-closed teardown: app exited, `com.keyloom.agent.test.te01` booted out, 15 s quiet check passed (`agent.lock` free, zero `KeyloomAgent` processes), marker and temp plist removed, candidate bundles unregistered (`lsregister -u`), production DB SHA-256 unchanged (`48ed6b42c5a681c9ec9475c3d64528f479e64568cdc5217194d3738b2a7b30c4`), shared state files unchanged, `com.keyloom.app` preferences restored (semantically identical via `plutil -p`; binary plist bytes differed). Evidence: `~/KeyloomTest/s1-b25-20261219-060011/`.

**S0 — release-signed build, 1.0.0 build 25 (2026-12-19): PASS.** Maintainer-run on commit `faa4cab15690e4283da04f214536c68b48efc04bd02b34d210115bc8919c9763` (clean tree, no `SIGN_ID`/`KEYLOOM_*`/`NOTARY_PROFILE` set): `Scripts/test.sh` 635 tests in 9 runs, all runs passed (2 skipped by design; `cancellationStopsTheTransferAndDeletesTheFile` reports "cancelled" by design, as in every run); `Scripts/test-cli.sh` 210 ok; `Scripts/release-sign.sh --out ~/KeyloomRelease/v100-b25 --scratch ~/KeyloomRelease/scratch-b25` ended with `release keychain locked`. Read-only verification of `~/KeyloomRelease/v100-b25/Keyloom.app`: `codesign --verify --strict --deep` valid and satisfies its designated requirement; app `com.keyloom.app` CDHash `5adc659cce00195a5489fa39c111c83d0d20b0af`, CLI `com.keyloom.cli` CDHash `188cdbc9e42609fc3fc7d59950ad1f2a1e17e306`, agent `com.keyloom.agent` CDHash `474417ca8c12b9668921619c04d3a7dee59cf53f`; all three `Authority=Keyloom Release`, `flags=0x10000(runtime)`, leaf SHA-1 `BE887DBF11D6AF665CC040DA89B184375A27048A` (= `Packaging/release-signing-sha1.txt`); no entitlements; arm64 only; app and agent `Info.plist` `1.0.0` / 25 / `1.0.0`; agent designated requirement `identifier "com.keyloom.agent" and certificate leaf = H"be887dbf…048a"`; bundled `update-public-key.txt` identical to `Packaging/`; LICENSE and NOTICE in Resources. Evidence class 4 (signed artifact); nothing installed or run.

**1.0.0 retarget (unreleased, 2026-12-19).** Version set to `1.0.0`, build 25, in both Info.plists (rc.1/build 24 never built). Clean build (fresh scratch folder): 0 warnings. `Scripts/test.sh`: 635 tests, 0 failed, 2 skipped by design; `Scripts/test-cli.sh`: 210 ok, 0 FAIL. Same code as the blocker round apart from the version label, the split sensitive-flag tests and the compat harness's bounded wait (`compat-run.sh`: `bash -n` only, not run). No runtime, signing or distribution evidence yet.

**Blocker round (unreleased, 2026-12-19, later the same day).** Clean build (fresh scratch folder): 0 warnings. `Scripts/test.sh`: 634 tests, 0 failed, 2 skipped by design; `Scripts/test-cli.sh`: 210 ok, 0 FAIL (load average up to 16 during the run). Two earlier clean runs that day failed one test each, both diagnosed rather than retried: `queuedStartAtLoginChangesKeepTheirOrder` (a real ordering defect, fixed in `AgentMonitor`; the test now checks the last choice wins, and passed 5 of 5 alone) and `dateFormattersAreReusedWithoutChangingOutput` (pre-existing: it read the count of a process-wide cache that parallel tests also fill; now checked through its own key). New or changed tests: `SensitiveBackupTests` (5 after the pre-commit correction, which split the remote-update and keep-remote cases into two deterministic tests; conflict copies and synced hashes of variables marked sensitive later are left out of backups without sensitive data; restore keeps non-sensitive conflicts; a remote update or keep-remote no longer clears the local sensitive flag), `RegistrationOrderingTests` (deterministic start signal, last-choice test). `Scripts/compat-run.sh` passed `sh -n` only; the harness itself was not run. New tests were not run against the unfixed code.

**Audit fixes (unreleased, 2026-12-19).** Clean build (fresh scratch folder): 0 warnings. `Scripts/test.sh`: 630 tests, 0 failed, 2 skipped by design (`signedFixtureSelftest`, run via `update-signing-selftest.sh`; `matcherComparison`); `Scripts/test-cli.sh`: 210 ok, 0 FAIL. The gate before these fixes (same day, load average ~15) had failed only two wall-clock template-budget tests (2.70 s against 2 s, 5.38 s against 3 s); run alone at load ~4.5 they took 0.20 s and 2.30 s, so the cause was load, not code. New or changed tests:
- `MaliciousPayloadTests`: CPU-time bounds and a load-independent shared-budget assertion (V-22).
- `RegistrationOrderingTests`: `stopDuringReconcileIsNotUndone`, `queuedStartAtLoginChangesEndInTheLastChoice` (SA2-1, SA2-2); the start and stop tests wait for the reconcile to signal it has started instead of sleeping (SA2-3).
- `TestIsolationTests`: `symlinkedOrSpecialMarkerRefusesInsteadOfFallingBackToTheRealDatabase` (SA3-3).
The new tests were not run against the unfixed code. Not checked at runtime: the sync "Experimental" labels in Settings and CLI help.

**Styled DMG window (unreleased).** The background generator ran and passed its self-check (640 × 400 pt, 1x + 2x, 53 KB). `package-dist.sh` passed `sh -n` only. The Finder layout step has not run (it needs a release-signed app and Automation permission). At the next release packaging, open the DMG and check: background shown, no toolbar, Keyloom.app and Applications centred on the light tiles with readable labels, LICENSE and NOTICE present on the mounted volume and reachable by scrolling (also in list view), and the layout still there after re-mounting the DMG. Cleanup: force one failure after the mount (for example, deny Finder Automation) and check that `hdiutil info` shows no leftover `Keyloom <v>` volume and that no `keyloom-dist.*` folder with `rw.dmg` is left in `$TMPDIR`. Until this is done the DMG is not visually accepted. This work is separate from TE-01 and V-28 and changes neither their status nor the beta.3 acceptance evidence.

**Database maintenance lifecycle (build 23, fixture tests only).** `swift build`, the new `MaintenanceLifecycleTests` and the `KeyloomAppModelTests` target (177 tests) passed. They cover:
- a failed shutdown leaving login items, the key and the data untouched;
- a delayed agent exit, with login items changed only after the lock proof;
- a cross-process lock conflict and the retry afterwards;
- restore resuming sync with the restored identity;
- a failed restore;
- settings changed during maintenance;
- discarded queued work;
- multiple, cancelled and timed-out registration waiters.

*Not verified:*
- real launchd shutdown, KeepAlive and agent-lock behavior with the bundled agent;
- the CLI lock paths (`Scripts/test-cli.sh` was not run; run later: 210 ok, and the cross-process run 52/52, below);
- concurrency with a real second process (the tests simulate it with a separate descriptor; real child processes were used later: `MaintenanceCrossProcessTests`).

Tools that don't take the lock, such as a `sqlite3` shell, are not coordinated.

**Locking review follow-up (build 23, fixture tests only).** A source review confirmed two defects. Both are fixed:
1. **Connections outliving a replacement.** A read-write connection opened before a CLI restore could outlive it and write to the replaced file. This affected the agent's counter transaction, the app's import commit and other short-lived writers.
   - Every read-write `SnippetStore` now holds the shared maintenance lock for its whole lifetime.
   - SnippetLibrary keeps an idle connection and revalidates it under a per-access lock.
2. **Lock file deleted while held.** Delete All deleted the folder holding the lock files while they were held, so another process could lock a new file at the same path. Delete All now renames the folder away atomically before removing it.

Also changed:
- The in-process lock registry uses real paths (`/var` and `/private/var` are one folder).
- Sync reconciliation compares a digest of the sync key, not only its presence. The digest is never logged or stored.

The new tests in `MaintenanceLifecycleTests`, plus the storage, sync and lifecycle suites, passed.

Confirmed unchanged:
- The agent takes `agent.lock` before any database access and holds it for life. A rejected start exits with code 0 before touching the database or the tap. Exception: `KeyloomAgent --diagnose` takes no lock; since the locking round below it opens the database read-only and never creates, migrates or seeds it.
- Holding `agent.lock` proves that no agent can be using the database. It doesn't prove a process has exited: an agent that is still launching exits as soon as it finds the lock taken.

**Cross-process validation plan (not run; needs approval).** Use throwaway data only: `KEYLOOM_DB` pointing to a temp folder, or the review build's test library. Never the real library or the real agent.
1. **Shared writer blocks restore:** while `keyloom add` is paused in a debugger, or a held `sqlite3` session is simulated by a second `keyloom` process, `keyloom restore --yes` fails with "another Keyloom process" and the database is unchanged.
2. **Restore blocks writers:** during a `keyloom restore` (run against a large backup so it takes time), `keyloom add` fails with the busy message and nothing is written.
3. **Repair:** `keyloom doctor --repair` excludes writers the same way. A second `doctor --repair` is refused.
4. **App and CLI:** with the review app open on the test library, App → Restore while `keyloom add` loops, and `keyloom restore` while the app saves. Each side refuses cleanly, and the app reopens the restored file (no stale data).
5. **Delete All:** in a disposable `Keyloom` folder (fixture build only), concurrent `keyloom add` calls during Delete All. Afterwards there is either no folder or a fresh database, and no leftover `.Keyloom-deleting-*` folder.
6. **Live agent (separate approval, test agent only):** a launchd-managed test agent with KeepAlive. The app's restore proves exit via the lock, and a `launchctl kickstart` during maintenance exits with code 0 without opening the database.

**Expansion engine, beta.3 follow-ups (unit-tested only; agent re-signing and re-granting needed before any live run).**
- **Implemented:**
  - Matcher prefilter by last character (PERF-4).
  - `quick_check` on first open only (PERF-5).
  - Secure Input call warmed at launch (PERF-10).
  - Configured date formatters cached, and cleared on locale or time-zone change (PERF-9).
  - Pending-key guard for the deletion race (V-03).
  - Per-app terminal opt-in (V-27).
- **Not done:** one front-window read per expansion (PERF-6). `CGWindowListCreate` is unavailable in Swift, so there's no cheaper equivalent read; dropping a read weakens S-04 and needs the security owner.
- **Expected effect:** these changes don't target the dominant latency cost. The p95 target (V-26) is expected to stay open until it is measured.
- **Pending-key guard limits:**
  - It uses the HID keyDown counter, which needs no new permission.
  - Keys swallowed by another event tap within about 20 ms after a match drop that expansion instead of risking a wrong erase.
  - Keys that reached the HID layer before the matched key was handled are not covered.
- **Long-snippet insertion (investigation only, no code change).** The hypothesis: an unpaced loop of 20-UTF-16-unit events overruns the renderer queue in Chromium apps. The full measurement plan is under *Long-snippet measurement plan* below (needs approval). Change the chunk size only on that evidence. No live permission, update, sync-provider, compatibility, or performance campaign was run.

**Beta.3 freeze, open items (not verified).**
- Native rendering, keyboard and VoiceOver behavior of the robustness changes are not yet seen on screen. That is the checklist above, tracked as V-28.
- The Swift 6 actor-isolation warning in `Tests/KeyloomAppModelTests/SnippetSortTests.swift` is fixed (the earlier note named the wrong folder).
- Expansion-engine work is deferred to the next phase:
  - latency and long-snippet insertion;
  - races between rapid typing and deletion;
  - multiline insertion into integrated terminals;
  - memory and energy;
  - database maintenance across processes.

  The earlier note here ("no engine code changed in beta.3") was wrong. Beta.3 changed the matcher (PERF-4), reload (PERF-5), Secure Input warm-up (PERF-10), date formatters (PERF-9), the pending-key guard, terminal matching and the agent's keyDown handling, lock acquisition and reload. Status of the beta.2 measurements:
  - **Stale, re-run needed:** p95 latency and 1,000/1,000 (V-26, V-13), idle CPU, wakeups and footprint (V-13), and the 12 ms/key deletion race (V-03).
  - **Still stand:** long-body integrity and timings (V-03; `Insertion.swift` and the chunk size are unchanged) and Terminal's multi-line refusal (V-04; matching only got wider).

**Engine and locking round (build 23, fixture tests only; app and agent not launched).**
- **Locking review, per concern:**
  1. *Connection lifetime across replacement:* connections cleared (every read-write store holds the shared lock; SnippetLibrary revalidates its idle connection). **Confirmed, fixed:** the agent cached the new file stamp after a reload refused by the maintenance lock, so `keyloom reload` reported success without re-reading and the agent kept the pre-restore index (also at startup). The agent now forgets the stamp on transient failures (`StoreError.isTransient`: maintenance conflict, `SQLITE_BUSY`, `SQLITE_LOCKED`); corrupt files are still cached. `keyloom restore` and `doctor --repair` release the lock before posting the change.
  2. *Lock-file inode during Delete All:* rename-away, `O_NOFOLLOW`, registry and `O_CLOEXEC` cleared. **Confirmed, fixed (low likelihood):** `open` and `flock` were separate steps, so a process stopped between them through a whole Delete All locked an unlinked file. Lock acquisition now compares `fstat(fd)` with `lstat(path)` (device, inode), retries once, then reports busy. The agent takes `agent.lock` through the same check (`DatabaseMaintenanceLock.tryHoldAgentLock`).
  3. *Agent lifetime lock:* cleared for normal runs. **Confirmed, fixed:** `KeyloomAgent --diagnose` opened the database read-write without `agent.lock`, and during Delete All could recreate the folder and a seeded database. It now opens read-only and reports a missing database as "no database yet".
  4. *Sync-key identity:* digest handling cleared (never logged or stored, nil fails closed). **Confirmed, fixed:** the key digest was taken before in-flight runs and queued key operations drained, so this Mac's own key merge or rotation left sync paused with "settings changed". It is now taken after the queue barrier, still before the database is touched.
- **Engine items:**
  - 5 (terminal multi-line): terminal bundle IDs, built-in and opt-in, now match ignoring case and whitespace. Before, a hand-typed opt-in such as `com.microsoft.vscode ` was ignored. Every insertion path (plain, template, form) checks the final text; no other gap found.
  - 6 (latency): investigation only, no change. No confirmed cost was removable without benchmarks or weakening S-04 (PERF-6).
  - 7 (long snippets): investigation only. Plan below, needs approval.
  - 8 (rapid typing and deletion): `PendingKeys` arithmetic has no defect (new test for a backwards HID counter). **Confirmed, fixed in the agent:** a key typed during the synchronous insertion loop lands between posted chunks but reached the engine as if it followed the expansion. The agent's own keyDowns now reset the engine. Cost: a shortcut partly typed during an insertion must be retyped.
  - 9 (testability): no refactor needed; the guard, backoff, rejection, classification and terminal logic are already pure functions.
  - 10 (memory and energy): no defect. Caches are bounded, observers registered once, no idle wakeups found.
- **Tests run (exact):**
  - `swift build`: passed (all targets, final tree).
  - `Scripts/test.sh --filter "lockOnAFileRenamedAwayIsNotTreatedAsHeld|onlyLockAndBusyFailuresAreTransient|keyChangedByADrainedRun|secondInstanceLock|readOnly|ReadOnly|restore|Restore|Maintenance|maintenance|Lock|SyncTests|sync|Sync"`: 117 tests in 7 runs, 0 failures.
  - `keyChangedByADrainedRunDoesNotPauseSyncAfterMaintenance` with the old ordering restored temporarily: failed as expected, passed with the fix.
  - `Scripts/test.sh --filter KeyloomCoreTests`: 98 tests, 2 suites, passed.
  - `Scripts/test.sh --filter KeyloomStorageTests`: 92 tests, passed (includes `DatabaseLockIdentityTests`).
  - `Scripts/test.sh --filter KeyloomAppModelTests`: 183 tests; 2 failures in about 28 repeated runs, both in cross-process lock tests (see the flake below). Last run after the test-timing fix: 183/183.
  - `Scripts/test-cli.sh`: exit 0, 210 ok, 0 FAIL (includes `restore --yes` and `doctor --repair`).
- **Pre-existing lock-test flake (fixed, V-29):** `maintenanceLockExcludesOtherDescriptorsAndReleasesOnClose`, `readWriteConnectionsHoldTheSharedLockForTheirLifetime` and `ownMaintenanceGrants…` fail about 1 run in 8 to 10, also on the pre-round tree (5 of 25). Cause found: a child process spawned by another test shares the lock's open file until its exec, so `close` alone doesn't release the `flock`. Fix (`flock(fd, LOCK_UN)` before `close` in `DatabaseMaintenanceLock.deinit`, plus a regression test) was verified in a disposable copy (30/30 runs) and is now applied: the regression test passes, and `KeyloomAppModelTests` passed 11 of 11 runs (183 tests each). In production the effect is a brief spurious "busy" refusal while the app spawns `launchctl` or `open` (fail-safe, inferred, not observed). `delayedAgentExitIsAwaitedAndLoginItemsChangeOnlyAfterProof` was also timing-flaky; its fake agent's exit delay is now 1.0 s (0 failures in 30 runs in the copy).
- **Not verified:** the agent-side reload fix, `--diagnose` read-only behaviour and the keyDown reset (all in the agent executable, no unit test); real multi-process interleavings (only a single-process rename test); bundle IDs reported live for each terminal; latency and long-body timings (no benchmarks run). `InstanceLock` (KeyloomCore) still lacks the identity check; the agent no longer uses it (removed in round 2).

**Engine and locking round 2 (build 23; fixture tests and a CLI-only cross-process run; app and agent not launched).**
- **Locking, re-inspected against the current tree:** the five concerns of the previous round (connection lifetime, lock-file inode during Delete All, agent lifetime lock, sync-key identity after restore, cross-process maintenance lock) were re-read in `DatabaseMaintenanceLock`, `SnippetStore` (open, restore), `AppModel` (restore, Delete All, `stopAgent`), `LocalData.erase`, `SnippetLibrary.withStore`, `SyncCoordinator` (maintenance baseline) and the CLI's `restore` and `doctor --repair`. No new defect. Removed: `InstanceLock` (KeyloomCore), unused since the agent switched to `tryHoldAgentLock`, and lacking its file-identity check; its test went with it.
- **CLI cross-process validation (steps 1 to 3 of the cross-process plan; first real multi-process run):** script `cli-lock-e2e.sh` (kept outside the repo, in the session scratchpad), `KEYLOOM_DB` in a `mktemp` folder, debug `keyloom`. A separate `python3` process held a real `flock` on `data-maintenance.lock`. Result: **52 checks, 0 failures.**
  - Another process holding the shared lock: `restore --yes` and `doctor --repair` refused (exit 5, "another Keyloom process"), database checksum unchanged, no `.before-restore-*` file; `add` allowed.
  - Holding the exclusive lock: `add` and `edit` refused (exit 4), a second `restore` and `doctor --repair` refused (exit 5), checksum unchanged; `list` still works (read-only opens take no lock, by design).
  - After release: `add` and `restore` work.
  - Two real `keyloom` processes, 6 rounds: `restore` of a 20,001-snippet backup (85 MB, about 1.1 s) while `add` looped from 0.3 to 0.8 s after the restore started. Every restore succeeded and kept the previous file; 44 of 46 concurrent adds were refused busy, the other 2 succeeded and each was found in the live or the kept file (no write reached a replaced file); an add after each restore landed in the live file; integrity check passed, no leftover journal, lock-file inode unchanged across all restores. An earlier variant, with adds started together with the restore, showed the opposite order: the restore was refused busy by an in-flight add and replaced nothing.
  - Exit codes: a busy writer exits 4 (`.conflict` maps to "invalid"), busy maintenance exits 5. Unchanged, documented here.
  - Not covered: steps 4 to 6 (app, Delete All, live agent) need the app or a test agent.
- **Expansion engine (subagent audit, owned files only):**
  - *Rejection before erasing:* no defect. Every path (plain, template before and after the counter commit, form) runs its context, terminal and PostEvent checks before the first backspace.
  - **Confirmed, fixed: the terminal guard refused only CR and LF.** Template output (clipboard, form values) can carry other C0 controls that shells bind to commands (⌃O runs the line in bash and zsh, ⌃D, ⌃C, Esc sequences). `TerminalSafety.hasLineBreak` is now `hasCommandCharacter`: in terminals any C0 control except Tab is refused (fail-closed; DEL and U+0085 still pass). The refusal reuses the multi-line flag and beep. Whether terminals act on these characters from Unicode-string key events is unverified (V-31).
  - **Confirmed, fixed: the agent never re-checked stored bodies.** `ShortcutIndex` re-validated only the shortcut, so a row that bypassed write validation could have an empty body (erases the shortcut, types nothing) or an unbounded one (one long synchronous main-thread loop, S-02). `ShortcutIndex.init` now rejects empty bodies and bodies over `SnippetRules.maxContentLength` / `maxContentUTF16` (V-32). Side effect: the editor's plain preview (`ExpansionPreview`) disappears for a draft over 20,000 characters, which can't be saved anyway.
  - *Races and reload during typing:* no new defect (typing generation, snippet-body comparison at match time, sources captured with the match). Theoretical edge, not fixed: `formTargetPID` holds one target, so a second form opened within the 1.5 s focus wait of a first one stops input to the first app from bumping `formGeneration`.
  - *Matcher:* no defect; no evidence-based optimization left in the per-key path. Known limit: a combining mark typed as a separate keystroke can't complete a precomposed shortcut.
  - *Long-snippet insertion:* no code defect (chunks split on grapheme clusters). A nil `CGEvent` silently skips a chunk (practically never happens; not changed). Chunk size unchanged pending V-30.
  - *Testability:* both fixes are in KeyloomCore; no refactor needed.
- **Tests run (exact):**
  - `swift build`: Build complete (all targets, final tree).
  - `Scripts/test.sh --filter "KeyloomCoreTests|EditorFidelityTests"`: 99 tests in 2 suites passed; 9 tests in 1 suite passed.
  - The two new tests failed with the fixes temporarily reverted (2 tests, 10 issues) and pass with them.
  - `Scripts/test-cli.sh` was not re-run: no CLI code changed this round (last result above: 210 ok).
- **Not verified:** everything at runtime in the agent (control-character refusal, skipped bodies, the agent-side call path); app-side restore and Delete All across processes.

**Final acceptance round (build 23, 2026-12-14; no production app or agent, no TCC changes, throwaway data only).**
- **V-32, agent load path, runtime (real agent binary):** `KeyloomAgent` built with `-DKEYLOOM_NO_TAP` in a separate scratch build (no event tap, no permission checks), `CFFIXED_USER_HOME` redirected to a temp folder (agent.lock and state files there), `KEYLOOM_DB` throwaway. Rows written behind Keyloom's back: empty, 20,001 characters, and 11,000 family emoji (88,000 UTF-16 units). Result, 7/7: only the 2 valid of 5 enabled rows indexed ("index skipped 3 invalid entries" in the unified log), `keyloom status` agreed, reload after `delete`/`add` correct (still skipping the two over-limit rows), SIGTERM exit 0, real `agent.lock` not touched. An earlier run used 7,000 emoji (56,000 units, under the 80,000 limit) and correctly accepted it: fixture error, not a defect. Darwin notifications are global, so the test agent's status and reload posts were visible system-wide while it ran (no real Keyloom process was running). *Not covered:* typing such a shortcut (needs a tap with TCC grants).
- **V-31:** not run (needs a tap and PostEvent). Code: the terminal check runs in `expand()` before `insertion.insert`, on every path. Menu text and agent log now name "line breaks or control characters".
- **App-side maintenance with real processes:** `MaintenanceCrossProcessTests` (5 tests): a `/usr/bin/perl` child holds a real `flock`. (1) restore with an "agent" child holding the agent lock: SIGTERM, waits for the lock, restores, integrity ok, one kept file; (2) Delete All the same way, folder gone, no `.Keyloom-deleting-*`; (3) an agent ignoring SIGTERM: both refuse with `agentNotStoppedMessage`, database byte-identical; (4) a shared-lock writer child: both refuse busy, agent never stopped, both succeed after it exits; (5) an exclusive holder: both refuse and a read-write open throws the busy conflict. 10/10 runs passed; `MaintenanceLifecycleTests` 14/14; `--filter Maintenance` 22 tests passed 3/3 (no V-29-style descriptor inheritance). *Not covered:* the real agent binary, launchd, login items, the real app UI.
- **Edge cases, both fixed in the agent (compiled only, V-33):**
  - **Confirmed: form stale-result race.** `formTargetPID` held one target; a second form opened while a submitted form waited for focus (≤ 1.5 s) replaced it, so input to the first app stopped bumping `formGeneration` and the first result could erase newly typed characters. Fix: `submittedTargets` (pid → count) for submitted forms until they finish; input to any of them bumps the generation.
  - **Confirmed: silent partial insertion.** A nil `CGEvent` skipped that backspace or chunk, typing a corrupted body or leaving part of the shortcut. Fix: all events are built first; if any is nil nothing is posted, the engine resets, an error is logged and `expand` returns false (forms then offer the text for copying).
- **Release-readiness review (read-only subagent):** `swift build -c release` passed; `KEYLOOM_SYNC_KEYSTORE` and `FileKeyStore` absent from the release CLI, the tap path present in the release agent; version metadata consistent (`1.0.0` / `23` / `KeyloomVersion 1.0.0-beta.3`). Blockers: V-26 open, no runtime acceptance on build 23, no beta.3 release notes. Stale docs fixed this round: the isolation note above, the InstanceLock note, security-review B5-1, "Sync tab" in usage.md, pending items moved to CHANGELOG "Known issues". Left for release preparation: README/installation/SECURITY/troubleshooting version references, compatibility.md re-baselining from the beta.2 harness, the beta.1-era "Verified/Known defects" sections below, the p95 threshold mismatch (V-26 < 10 ms vs AGENTS.md < 20 ms).
- **Tests run (exact):** `swift build` complete; `Scripts/test.sh --filter "MaintenanceCrossProcessTests|TerminalSafetyTests|OnboardingMenuTests|ShortcutIndexTests"`: 14 + 5 + 5 tests passed; V-32 script 7/7.

**Release-documentation round (build 23, 2026-12-15; nothing launched, nothing run at runtime).**
- **V-26 not run:** `bench-isolated.sh` drives the installed `/Applications/Keyloom.app`, which is beta.2 build 22 (checked: `KeyloomVersion` 1.0.0-beta.2, `CFBundleVersion` 22, release leaf `be887dbf…`); a run now would measure the wrong build. `KeyloomBench.app` isn't built. Moved to the approval-gated acceptance session, block D. The build 22 attempt of 2026-12-08 was found to be invalid (aborted before plain latency) and is recorded in [benchmarks.md](benchmarks.md).
- **Performance standard agreed:** plain p95 < 20 ms hard release ceiling, < 10 ms preferred (AGENTS.md, benchmarks.md, V-13, V-26 aligned). The metric was checked to be agent detection plus posting, excluding app drawing.
- **Release docs:** draft `docs/releases/1.0.0-beta.3.md`, CHANGELOG `[1.0.0-beta.3] — Unreleased (draft, build 23)`, README, SECURITY.md, installation, troubleshooting and compatibility (re-baselined on the build 22 harness evidence, build 23 marked untested). Stale "TextEdit only" and beta.1 status headers annotated as superseded.
- **Session prepared** (since removed; results are in VALIDATION_BACKLOG.md): setup, D, E, M, optional L in a disposable macOS account for V-09, teardown, approvals. iTerm is not installed on this Mac, so its control-character behaviour stays untested.
- **Tests run:** none (documentation only).

**Long-snippet measurement plan (item 7; not run; needs approval).**
1. Fixtures in `Scripts/gen-dataset.py`: `/long1k` (1,000 ASCII), `/long5k` (5,000 mixed, multi-line), `/longmax` (20,000 at `SnippetRules.maxContentLength`, with emoji and ZWJ clusters), `/longcjk` (5,000 CJK).
2. One bench case per fixture, 300 s timeout. Record `T_post` (the agent's posting loop) separately from `T_visible` (last agent event seen plus text read back).
3. Apps: Chrome, VS Code, Safari, TextEdit, Terminal. Chunk sizes 20 (baseline), 50, 100, 200 UTF-16 units; optional 1 ms yield every 64 events. 3 repetitions: 240 runs, about 3 to 4 h over 2 to 3 short sessions, on a throwaway build.
4. Pass per cell: byte-identical body (no dropped, duplicated or reordered clusters, no split surrogates) and no `tapDisabledByTimeout`.
5. Adopt a size only if it passes integrity in every app, `/longmax` `T_visible` ≤ 10 s in Chromium (target; beta.2 measured about 90 s), no native-app regression over 10 %, and `T_post` ≤ 250 ms per 1,000 chunks. Otherwise keep 20 and document pasting for large bodies.

**Runtime acceptance plan, beta.3 engine and locking (not run; needs approval).** One batched session covering what this beta changed and unit tests can't reach. The `DatabaseMaintenanceLock.deinit` fix (V-29) is applied, so one re-sign covers everything.
- **Setup (once):** throwaway data only (`KEYLOOM_DB` or the isolation marker pointing to a temp folder); the review build and the test agent only, never the real agent or library. One `Scripts/bundle-app.sh`, one Input Monitoring and Accessibility grant for the test agent. Record the real database checksum, defaults hash and `/Applications/Keyloom.app` CDHash first.
- **A. CLI only, before granting (about 10 min):**
  1. `KeyloomAgent --diagnose` against an empty temp folder: reports "no database yet"; the folder and database are not created (lock-3).
  2. Steps 1 to 5 of the *Cross-process validation plan* above (V-09).
- **B. Test agent running (about 15 min):**
  1. `keyloom restore --yes b.db`, five times alternating two backups with different counts: after each, `keyloom status` shows the restored count and only the restored snippets expand. Same for `keyloom doctor --repair` (lock-1).
  2. If the agent log shows "reload failed, keeping last index", `keyloom reload --wait` re-reads and the count is correct (lock-1).
  3. Step 6 of the cross-process plan: app Restore and Delete All prove the agent exited, and a `launchctl kickstart` during maintenance exits 0 without opening the database. After Delete All, open Settings → Permissions: no `Keyloom` folder is recreated (V-09, lock-2, lock-3).
- **C. Engine (about 15 min):**
  1. Expand the existing 20k `--verify-long` fixture into TextEdit, type a few characters during insertion, then a shortcut ending in those characters: no wrong erase, body intact (V-03, item 8).
  2. Re-run the 12 ms/key deletion-race case in VS Code (V-03; beta.2: 2/26 failed).
  3. `defaults write com.keyloom.agent AdditionalTerminalBundleIDs -array-add "com.microsoft.vscode "` (wrong case, trailing space), restart the test agent: a multi-line snippet in VS Code's integrated terminal is refused, a single-line one expands (V-27). In Terminal a multi-line snippet is still refused (V-04 regression check). Delete the key afterwards.
- **D. Hands-off, last (about 4 min):** `Scripts/bench-isolated.sh`: p95 < 10 ms, 1,000/1,000, no resource regression (V-26, V-13).
- **Teardown:** stop the test agent, remove the isolation marker only after every review process is confirmed gone, and verify the recorded checksums unchanged. Record results in VALIDATION_BACKLOG.md.
- **Not covered:** sync-key reconciliation (lock-4) needs two Macs and a key rotation; it stays unit-tested only. A process stopped between `open` and `flock` through a Delete All needs a debugger and is not worth a session.

**Beta.3 UI foundation:** design-system unit tests (`KeyloomAppTests`) cover the appearance preference, the expansion and permission status mapping, and shortcut notation. Phase 2 adds tests for the sidebar counts and the list heading. Phase 3 adds tests that every Insert-menu expression compiles, for the save-state text and for the editor's compile cache. The editor layout (header, inspector, preview, action bar) at the minimum window size, in light and dark, is also not yet checked at runtime. **Not yet checked at runtime:** the main-window layout (column widths, about 60 pt rows, the toolbar split button, empty states) in light and dark, live appearance switching (including the menu-bar menu and the form panel), the Liquid Glass and fallback surfaces, VoiceOver, and the rendering of the previews. Phases 3.5–6 and 8A/8B add `WorkspaceEditorTests` (5), `SettingsNavigationTests` (4), `OnboardingMenuTests` (2), `FormsExamplesTests` (4), `SupportingDialogsTests` (4), `LibraryPerformanceTests` (5), `FocusedConflictTests` (2, including a 4,000-case randomised comparison with the full conflict check) and `DataIsolationTests` (1). After integration, `swift build`, `swift build -c release` and `swift test --filter "KeyloomAppTests|KeyloomAppModelTests|KeyloomCoreTests"` passed (270 tests: 93 + 28 + 149, 0 failures); the full suite wasn't rerun. **Pending visual review (nothing visually verified):** the Settings sidebar inside the Settings scene, including a possible duplicate title; onboarding fit at 520 × 460 pt with help open; initial form focus for wrapped controls; the name field's focus ring; the "Expands" label in a narrow layout; the 120 pt preview in short windows; the menu-bar order; the recovery-code reveal; VoiceOver on the new labels. **Known limitation (pre-existing, since fixed):** Delete All Local Data is now refused entirely under test isolation (`AppModel.deleteAllLocalData`, `isolationMessage`). Not yet addressed: the trial form nests a `Form` in the inspector's `Form`, the Settings Stop button doesn't confirm (the menu does), and only Sync uses `SectionHeading`.

**Beta.3 launch hang (fixed; runtime-checked once).** *Observed:* the isolated review build (`com.keyloom.app.review`, test database) ran at 100 % CPU; the menu-bar icon didn't respond and the main window wasn't usable. The first process exited without a crash report. *Measured:* a main-thread sample (`~/KeyloomTest/beta3-review/hang-sample.txt`) shows `graphDidChange` → `makeMainMenu` → `KeyloomCommands.body`, and the MenuBarExtra status-item update → KVO (`MenuBarExtraController.observeValue`) → the `isInserted` binding setter → `AppSettings.showMenuBarIcon` setter → defaults write → `@AppStorage` `UserDefaultObserver`, recurring throughout the sampled call tree. *Suspected, not confirmed at runtime:* MenuBarExtra writes the unchanged value back; the setter notified Observation and wrote defaults on every equal write, re-invalidating the scene graph and main menu, amplified by beta.3's `@AppStorage("editor.inspectorShown")` in `KeyloomCommands`. *Fix in code:* the setter ignores equal assignments (no notification, no defaults write); persistence, the registered default (`true`) and the Settings toggle are unchanged. `MenuBarVisibilityTests` (1) covers silent equal writes, notification and persistence of real changes. *Teardown failure:* a relaunch started with a relative executable path wasn't matched by the teardown script, so the isolation marker was removed about 1 minute before that process was killed; afterwards the real database checksum, real defaults, `/Applications/Keyloom.app` (CDHash, mtime) and the keychain sync item were verified unchanged. *Isolation hardening:* `TestIsolation` now latches: a process that resolved a test database refuses (never falls back to the real one) when the marker later disappears or points elsewhere; processes that never saw a marker are unaffected; 3 latch tests, the existing 5 use a fresh latch. The review scripts (`~/KeyloomTest/beta3-review/{procs,launch,teardown}.sh`, outside the repo) verify each process by its resolved executable path before every signal and keep the marker unless every review process is confirmed gone. *Residual risk:* a long-running real agent that loaded the test database under a marker keeps serving the test library from memory after the marker is removed, until restarted (`launch.sh` refuses to start while the agent runs). **Relaunch (2026-12-09, one isolated run):** the window opened, the menu-bar menu responded, CPU settled (0–18 % in the first 30 s, about 5 % after 4 min by `ps`; not an idle measurement), and a 1 s main-thread sample had no `makeMainMenu` or `showMenuBarIcon` frames. The cause is consistent with the suspected loop but was not isolated by an A/B run. Teardown stopped the verified review process before removing the marker; the protected resources were unchanged. **Partial visual review:** 9 of 24 planned shots (`~/KeyloomDesign/Beta3VisualReview/INDEX.md`). Found: in the template editor the preview pushes the action bar (status, Revert, Save) out of the window; Settings sidebar labels truncate at 190 pt ("Background…", "Data & Back…"); a filled-looking Save button on a saved snippet in light mode (to check). Not yet visually verified: Expansion, Templates, Permissions, Background Agent, Sync, Privacy, Data & Backups, onboarding, inspector, Insert menu, Template Help, trial form, Examples, minimum window size. **Design-fidelity batch (2026-12-09; implemented, not visually verified):** a second pass against the two approved mockups (main workspace and editor; Settings → Appearance), with a shared spec in `~/KeyloomDesign/DesignSpec/`. Compiled; targeted tests pass (app UI 40, app model and isolation 156, latch 8). It fixes the clipped action bar, truncated Settings labels, prominent-looking disabled Save, empty new-snippet preview, the static Appearance caption, the stopped-agent menu footnote, disabled-snippet preview wording, Try Form nesting, Stop confirmation (one shared alert), the "Discard new snippet" dialog text, and adds `TestIsolation.isActive` gating: an isolated process refuses agent start/stop/restart, login-item changes and keychain writes (sync uses an in-memory key). **Known limitation:** under isolation, app preferences still use the process's standard defaults domain; the review copy's distinct bundle ID (`com.keyloom.app.review`) keeps the real domain untouched, and teardown verifies its hash. **Not yet visually verified:** everything in this batch; the preview height cap uses a fixed 321 pt estimate of the surrounding editor chrome (the action bar can't be pushed out; at the minimum size the text area may shrink below 80 pt with extra warnings). **Final mockup-fidelity batch (2026-12-09; implemented, not visually verified):** toolbar (filled New Snippet, right-aligned actions, bundle-artwork icon), sort menu (`SnippetSort`, persisted), Sync sidebar section (truthful in-memory state only), Interface Density (Compact/Balanced/Spacious, idempotent setter, applied through shared tokens), Appearance page per M2, editor accent segmented control, optional line-number gutter (TextKit 2 `NSRulerView`, off by default, `usesRuler = false`), measured preview cap, version 1.0.0-beta.3 (23). Targeted tests pass (app UI 54, sort, density, line numbers, isolation). Visual plan: `~/KeyloomDesign/Beta3VisualReview/CAPTURE_PLAN_3.md`; predicted fidelity and accepted deviations: `~/KeyloomDesign/DesignSpec/FIDELITY_REVIEW.md`.

**Interface density + Settings M2 pass (2026-12-09; implemented, not visually verified):** `InterfaceDensity` (compact / balanced / spacious, default balanced, key `interfaceDensity`, silent equal writes) drives shared tokens in `SettingsPage`, `SettingsRow`, `AppearanceTile`, `PreviewCard` and `ActionBar`; balanced keeps the previous values. Settings window is 960 × 640 pt with a 220 pt sidebar; Appearance adds the Interface Density segmented control and moves the card titles inside the cards. Tests: `InterfaceDensityTests` (1), one density-token test in `DesignFoundationTests`. **To check visually:** sidebar labels untruncated at 220 pt, the three Appearance cards against M2 in light and dark, and each density on the main window and every Settings page (compact must not clip rows).

Application compatibility is automated by the [compatibility harness](compat-harness.md) (`Scripts/compat-run.sh`). Under the incremental testing policy (AGENTS.md), run it only for changes that affect insertion, matching or app interaction, or for an approved release candidate.

What has been checked at runtime, beyond the automated tests. Nothing is described as verified unless it was. Status as of 1.0.0-beta.1 (build 15); later results are in [VALIDATION_BACKLOG.md](../VALIDATION_BACKLOG.md) and the rounds above, which supersede this section where they differ (for example, apps beyond TextEdit were run on build 22: V-01, V-02, V-04).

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
