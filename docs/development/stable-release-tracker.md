# Keyloom 1.0.0 stable-release tracker

Central record of what stands between the current beta and a stable 1.0.0. Statuses use only: PASS, FAIL, PARTIAL,
NOT RUN, NOT VERIFIED, ACCEPTED LIMITATION, NOT APPLICABLE. Source-only review is never runtime verification; a unit
test is not an integration test; an integration test is not a real launchd/TCC session. Runtime checks are tracked one
per row in [VALIDATION_BACKLOG.md](../VALIDATION_BACKLOG.md) and recorded in [testing.md](testing.md#validation-status).

## 1. Objective and baseline

**Objective:** a reliable, documented, reproducibly packaged 1.0.0 that promises only what has evidence.

| Item | Value |
|---|---|
| Branch / HEAD | `chore/beta3-isolation-and-dmg-polish` at `f42ea10`, plus uncommitted stable-audit fixes (2026-12-18) and the DMG inspection gate in [release-process.md](release-process.md) |
| Version | **1.0.0, build 25** in source (both Info.plists; decided 2026-12-19, rc.1/build 24 never built or published); not built or signed. Public download: beta.2, build 22 |
| Build | clean build (fresh scratch folder): 0 warnings |
| Unit tests | 626 passed, 0 failed (`Scripts/test.sh`) before the login-start check and the rc.1 label; after them Core (104) and Update (23) passed, full suite not re-run; `Scripts/test-cli.sh`: 210 ok, 0 FAIL (after) |
| CI | PASS: Swift 6.1.2, 601 tests on `f42ea10` (before today's fixes) |
| Performance | V-26 PASS: build 23 plain p95 11.55 ms (ceiling < 20 ms; preferred < 10 ms missed) ([benchmarks.md](benchmarks.md)) |
| Verdict | **NOT READY FOR STABLE RELEASE** |

## 2. v1.0.0 feature specification

Maturity: Implemented · Tested (unit / harness / runtime) · Partially tested · Not tested · Known limitation · Not in 1.0 scope.

| # | Feature | Maturity | Evidence |
|---|---|---|---|
| 1–3 | Snippet create / edit / delete | Tested (unit, CLI end to end); beta.3 UI not runtime-tested | tests; V-28 |
| 4 | Shortcut matching | Tested (unit, harness build 22) | V-01 |
| 5 | Text expansion | Tested (harness, 7 apps, build 22) | V-01, [compatibility.md](../user-guide/compatibility.md) |
| 6 | Case sensitivity | Implemented; per-behaviour test mapping not done | KeyloomCoreTests |
| 7 | Word-boundary behaviour | Implemented; per-behaviour test mapping not done | KeyloomCoreTests |
| 8 | Cursor placement (`{cursor}`) | Tested (harness, build 22) | V-01 |
| 9 | Multiline content | Tested (harness); refused in terminals | V-01, V-04 |
| 10 | Large snippets | Partially tested (2k/20k intact; typing during 20k insertion open) | V-03, V-30 |
| 11 | Special characters / Unicode | Tested (harness, build 22); IMEs not tested | V-01, V-17 |
| 12 | Emoji / grapheme clusters | Tested (harness, build 22) | V-01 |
| 13 | Dynamic templates | Tested (unit, fuzzed 100k) | [security-review.md](../security/security-review.md) |
| 14 | Form templates | Partially tested (two-form race, Escape, focus return open) | V-33 |
| 15 | Variables and calculations | Tested (unit); field substitution fix unit-tested only | `TextSubstitutionTests`, V-08 |
| 16 | Conditional behaviour | Tested (unit, fuzzed) | KeyloomTemplatesTests |
| 17 | Folder organisation | Tested (unit) | KeyloomAppModelTests |
| 18 | Search and filtering | Tested (unit) | KeyloomAppModelTests |
| 19 | Import and export | Tested (unit, ~30k fuzz cases); real Espanso/large CSV not tested; Text Blaze refused | [migration.md](../user-guide/migration.md) |
| 20 | Database backup | Tested (unit); data-folder target refused (SA-3) | `backupTargetInTheRealDataFolderIsRefused` |
| 21 | Database restore | Tested (unit, cross-process); live with agent running NOT VERIFIED | V-09 |
| 22 | Database integrity / migrations | Tested (unit): released v1–v3 schemas pinned, rollback, salvage, concurrent open | `ReleasedSchemaTests` |
| 23 | Duplicate shortcut handling | Implemented; tested (unit) | KeyloomCoreTests (`FocusedConflictTests`) |
| 24 | Keyboard shortcut conflicts | Partially tested (⌥⌫/⌘⌫ in 7 apps) | V-02 |
| 25 | Pause / resume | Implemented (XPC); not separately runtime-checked on build 23 | — |
| 26 | Background agent lifecycle | Partially tested (start reports, exit 77 verified; tap re-enable, sleep/wake open) | V-10, V-11, V-12, V-19 |
| 27 | Login at startup | Not tested (real logout/login) | V-19 |
| 28 | Settings persistence | Tested (unit) | KeyloomAppModelTests |
| 29 | CLI | Tested (end to end, throwaway DB) | `Scripts/test-cli.sh` |
| 30 | Sync | Not in 1.0 scope (decided 2026-12-19); ships, off by default; tested (unit, crypto), real provider not tested | V-20, [sync.md](../user-guide/sync.md) |
| 31 | Error handling | Tested (unit) for storage/import/restore paths | KeyloomStorageTests |
| 32 | Accessibility (VoiceOver, keyboard) | Not tested | V-28 |
| 33 | Onboarding | Partially tested (readiness on build 20; beta.3 UI not) | V-24, V-28 |
| 34 | Privacy and security disclosures | Implemented (docs); "no network with sync on" NOT VERIFIED | [privacy.md](../user-guide/privacy.md), [threat-model.md](../security/threat-model.md) |

**Decided 2026-12-18 (maintainer):** supported macOS range: keep the 14.0 minimum and test 14, 15 and 26 before 1.0.0 (session S5); candidate label `1.0.0-rc.1`, build 24.
**Decided 2026-12-19 (maintainer, conveyed by the user):** sync is excluded from the advertised 1.0 scope unless validated and reinstated; beta.3 is not published before rc.1/stable; final branding deferred, the current icon stays; D-3 documented as a limitation (see the D-3 row).

## 3. Task table

| ID | P | Task | Depends on | Owner | Approval | Evidence | Status |
|---|---|---|---|---|---|---|---|
| P0-1 | P0 | TE-01 runtime evidence (Option A) | candidate build; spec gaps G1–G3 fixed | maintainer | yes (launchd, marker, prefs) | VALIDATION_BACKLOG TE-01; `~/KeyloomTest/s1-b25-20261219-060011/` | PASS (build 25, 2026-12-19) |
| P0-2 | P0 | V-28: 17 UI / keyboard / VoiceOver checks | candidate build | maintainer | yes (app session) | V-28; S2 can't cover the XPC-dependent rows (U1 status, P1) | ACCEPTED LIMITATION (untested on build 25; maintainer decision 2026-12-19) |
| P0-3 | P0 | Supported macOS range: test 14, 15 and 26 (minimum stays 14.0) | access to those systems | maintainer | yes (S5) | V-16 | ACCEPTED LIMITATION (only macOS 27.x verified; maintainer decision 2026-12-19) |
| P0-4 | P0 | Clean-account install (DMG, Open Anyway) and in-place upgrade | candidate, packaging | maintainer | yes | [testing.md](testing.md#validation-status) | PARTIAL: in-place `beta.3 (23) → 1.0.0 (25)` PASS (2026-12-19); `beta.2 → 1.0.0` & 2nd-account clean install NOT RUN |
| P0-5 | P0 | Manual DMG inspection on the exact artifact | packaging | maintainer | yes | [testing.md](testing.md#validation-status) | PASS (Light & Dark, macOS 27.4, 2026-12-19) |
| P1-1 | P1 | V-08 editor literal fidelity at runtime | candidate | maintainer | yes | source fix + `TextSubstitutionTests` | ACCEPTED LIMITATION (unit-tested only; runtime NOT RUN, 2026-12-19) |
| P1-2 | P1 | V-09 restore / Delete All live with agent | candidate, disposable data | maintainer | yes | V-09 | ACCEPTED LIMITATION (maintainer decision 2026-12-19; NOT RUN) |
| P1-3 | P1 | V-33 form race, Escape, non-default values | candidate | maintainer | yes | V-33 | ACCEPTED LIMITATION (maintainer decision 2026-12-19; NOT RUN) |
| P1-4 | P1 | V-31 terminal control-character refusal | candidate | maintainer | yes | V-31 | ACCEPTED LIMITATION (maintainer decision 2026-12-19; NOT RUN) |
| P1-5 | P1 | V-19, V-12 sleep/wake, logout/login, tap re-enable | candidate | maintainer | yes | V-12, V-19 | ACCEPTED LIMITATION (maintainer decision 2026-12-19; NOT RUN) |
| P1-6 | P1 | V-14 30-minute idle, V-15 100k snippets | candidate | maintainer | yes (long run) | V-14, V-15 | ACCEPTED LIMITATION (maintainer decision 2026-12-19; NOT RUN) |
| P1-7 | P1 | V-21 / S-05 injection and unsigned XPC client on running agent | candidate | maintainer | yes | V-21 | ACCEPTED LIMITATION (maintainer decision 2026-12-19; NOT RUN) |
| P1-8 | P1 | Sync: real provider, or limit 1.0 claim | decision | maintainer | — | V-20; docs say "not part of the supported 1.0 scope" (README, sync.md, usage.md, rc.1 notes) | NOT APPLICABLE (1.0): excluded 2026-12-19 |
| P1-9 | P1 | Check for Updates against live GitHub API | candidate | maintainer | yes | [testing.md](testing.md) Outstanding | NOT RUN |
| P1-10 | P1 | Migration compatibility matrix | — | agent | — | `ReleasedSchemaTests`; all released builds shipped schema v3 | PASS (unit tests) |
| P1-11 | P1 | Docs accuracy (README, beta wording) | release decision | agent | yes (docs) | README and benchmarks V-26 fixed 2026-12-18; rc.1 notes, CHANGELOG, beta.3 wording and sync scope reconciled 2026-12-19 | PARTIAL (no runtime evidence for build 24 yet) |
| P1-12 | P1 | CI green on release code | — | agent | — | Swift 6.1.2, 601 tests, `f42ea10` | PASS (re-run needed on final commit) |
| P1-13 | P1 | Delta review since 2026-12-07 | — | agent | — | storage, lock, isolation, agent, CLI, editor reviewed; SA-1–SA-5, UI-1–UI-3, B5-2 and the migration-copy race fixed in source (SA-4 documented); AgentService, sync, forms/IPC, updates and import reviewed | PARTIAL: not reviewed: UI files other than the editor |
| P2-1 | P2 | V-22 flaky timing test threshold | — | agent | — | CPU-time bound + budget assertion (2026-12-19) | fixed; see §3a |
| P2-2 | P2 | B5-2 reconcile outside serial launchctl queue | — | agent | — | `RegistrationOrderingTests` | PASS (unit tests); real app update NOT RUN |
| P2-3 | P2 | V-03 / V-30 insertion pacing | bench session | maintainer | yes | V-03, V-30 | NOT RUN |
| P2-4 | P2 | V-05, V-17, V-18: disclose or test | — | maintainer | — | backlog | ACCEPTED LIMITATION (beta) |
| P2-5 | P2 | V-25 Pages / Antigravity in harness | — | agent | — | V-25 | NOT RUN |
| P2-6 | P2 | User guide: backup-folder rule; architecture note on `IsolationPolicy` | — | agent | yes (docs) | usage.md, migration.md, architecture.md | PASS (docs) |
| P3-1 | P3 | Final brand identity | decision | maintainer | yes | — | deferred 2026-12-19: current icon kept for 1.0 |
| P3-2 | P3 | Text Blaze import | schema undocumented | — | — | `Importer.swift` TODO | NOT APPLICABLE (1.0) |
| P3-3 | P3 | Developer ID notarisation | paid membership (excluded by policy) | — | — | [code-signing.md](code-signing.md) | ACCEPTED LIMITATION |
| P3-4 | P3 | S-13, S-21, S-22, S-23 informational findings | — | — | — | security-review | ACCEPTED LIMITATION |
| D-1 | — | Login-start path (`KEYLOOM_LOGIN_START`) has no isolation check | — | agent | — | TE-02; `loginStartIsSkippedOnlyWhenIsolated` | PASS (unit tests): decided 2026-12-18, the login starter exits without touching the production job when isolated |
| D-2 | — | Keep auto-capitalisation and period substitution off (beyond quotes, dashes, replacement, spelling)? | — | maintainer | — | `KeyloomApp.textSubstitutionKeys` | decided 2026-12-18: keep all six |
| D-3 | — | Edit-menu substitution changes may be reset when the text view is rebuilt and last at most until the application quits: accept or persist | — | maintainer | — | `disableTextSubstitution`; documented in usage.md, rc.1 notes, CHANGELOG | ACCEPTED LIMITATION (documented 2026-12-19); runtime NOT VERIFIED, incl. whether the Edit menu shows the items (S2 observation) |

## 3a. Multi-agent audit round (2026-12-19)

Five read-only audits (engineering, security and data integrity, runtime runbooks, release engineering, docs), each
reconciled here; every finding below was re-checked in source by the orchestrator before acting. Evidence class: 1
(source) unless a test is named; tests are class 2.

| ID | P | Category | Finding | Resolution | Status |
|---|---|---|---|---|---|
| SA2-1 | P2 | lifecycle | Start-at-login changes queued behind a reconcile could apply in any order (dictionary-order wake-up, and `offMain` hops through the global executor), so ON→OFF→ON could end OFF | waiters woken in arrival order, and each change applies the user's latest choice when it runs (`startAtLoginChoice`, `AgentMonitor.swift`); test `queuedStartAtLoginChangesEndInTheLastChoice`. The first fix (order only) failed the clean gate under load on 2026-12-19, which exposed the executor hop | fixed (class 2) |
| SA2-2 | P2 | lifecycle | A Stop clicked during an update's reconcile was undone when the reconcile restarted a previously running agent | last manual start/stop recorded; the reconcile honours a later Stop; test `stopDuringReconcileIsNotUndone` | fixed (class 2) |
| SA2-3 | P2 | test robustness | `startDuringReconcileIsNotUndone` assumed the reconcile task was suspended after a 50 ms settle | the fake reconcile signals when it has started (after the monitor counted it pending and took its snapshots); same in the stop test; no production change | fixed (class 2) |
| P2-1 / V-22 | P2 | test robustness | Two template-budget tests used wall-clock limits and failed under load (2.70 s / 5.38 s at load ~15) | thread CPU time plus a load-independent shared-budget assertion (`MaliciousPayloadTests.swift`) | fixed (class 2) |
| SA3-1 | P1 (validation tooling) | tooling | `Scripts/compat-run.sh` ran `keyloom agent start` under the marker (refused since rc.1) and `pkill -x KeyloomApp` | the isolated agent runs as temporary job `com.keyloom.agent.test.compat`, stopped only by `launchctl bootout` of that label; refuses (never kills) an open Keyloom.app; marker removed only when no agent from that path remains; docs in compat-harness.md | fixed in source (`sh -n` only; harness NOT RUN; test-job permission inheritance NOT VERIFIED) |
| SA3-2 | P2 | privacy (sync) | Plaintext conflict copies were already cleared by a v3 trigger, but a backup without sensitive data kept the variable's `sync_state` hash and `remote_hash` (brute-forceable for short secrets); separately, a remote update or keep-remote cleared the local sensitive flag, so the variable could sync out | backup copy drops `sync_conflicts`/`sync_state` rows of sensitive variables; remote writes keep the local flag (`MAX`); `SensitiveBackupTests` (5) | fixed (class 2) |
| SA3-3 | P2 | isolation | A dangling-symlink marker read as "no marker" (fail open to the real database); a symlink to a FIFO was read unbounded | marker `lstat`ed; anything but a missing marker or a regular file refuses (`TestIsolation.swift`); test `symlinkedOrSpecialMarkerRefusesInsteadOfFallingBackToTheRealDatabase` | fixed (class 2) |
| SA3-4 | P2 | release pipeline | Default scratch/output in shared `/private/tmp`; key ACL lets any same-user process sign while unlocked | S0 now builds with `--out` and `--scratch` under `$HOME`; ACL residual risk documented in release-process.md | mitigated (procedure) |
| SA3-5 | P3 | data | Backups in a subfolder of the data folder are allowed (deliberate, tested) but Delete All removes them | docs now say "directly in" and warn about subfolders | documented |
| SA7-1 | P1 | docs | README Quick-start `template check '<text>'` fails (takes a ref or `--file`) | example uses `--file` | fixed |
| SA7-* | P2 | docs | stale usage.md banner; sync recommended in troubleshooting; README list break; uninstall and Gatekeeper gaps; restore wording; PATH note; D-3 wording | applied | fixed |
| C-1/2/5 | P2 | UI/CLI | Sync shown with no experimental label in Settings and CLI help | labels added (`SettingsView.swift`, `SyncSettingsView.swift`, CLI help); sidebar title unchanged (asserted by tests) | fixed (class 1; UI not runtime-checked) |
| TT-1 | P2 | test robustness | `dateFormattersAreReusedWithoutChangingOutput` read the count of a process-wide cache that parallel tests also fill (failed once 2026-12-19) | checked through a test-only key and the output | fixed (class 2) |
| SA5 | — | runbooks | XPC flows can't be tested in an isolated own-account session (isolated app never connects); status displays don't need XPC | S2 corrected; drafts for S3/S4 in [runtime-procedures-draft.md](runtime-procedures-draft.md) | drafted, review pending |
| SA6 | — | release eng | S0/S6 runbook inaccuracies (env overrides, leaf check wording, DMG app signature unchecked, manifest field types, notarisation N/A) | S0 and S6 rewritten | fixed (docs) |

## 4. Release acceptance matrix

| Release area | Required evidence | Status |
|---|---|---|
| Core expansion | Functional regression tests | PARTIAL (harness build 22; unit tests current) |
| Unicode | Unicode and emoji tests | PARTIAL (IMEs, non-US layouts not tested) |
| Database | Integrity and migration tests | PASS (unit tests) |
| Restore | Disposable-database recovery tests | PARTIAL (unit; live V-09 NOT VERIFIED) |
| Agent lifecycle | Runtime lifecycle validation | PARTIAL |
| XPC | Integration validation | NOT VERIFIED |
| TE-01 | Real isolated runtime evidence | NOT RUN |
| Security | Threat-model review and fixes | PARTIAL |
| Privacy | Verified behaviour and documentation | PARTIAL |
| Performance | Reproducible benchmark | PARTIAL (V-26 PASS; V-14, V-15 NOT RUN) |
| macOS compatibility | Supported-version evidence | PARTIAL (27.3 only) |
| UI | Manual acceptance | NOT RUN |
| Accessibility | VoiceOver and keyboard acceptance | NOT RUN |
| CLI | Functional regression tests | PASS (test-cli, throwaway DB) |
| Import/export | Compatibility tests | PARTIAL |
| Sync | Full validation, if advertised | NOT APPLICABLE (not advertised for 1.0); NOT VERIFIED |
| Packaging | Signed artifact verification | PARTIAL: S0 PASS (build 25 signed and verified 2026-12-19); packaging (S6) NOT RUN |
| DMG | Final manual inspection | NOT RUN |
| Documentation | Accuracy review | PARTIAL |
| CI | Reproducible build and test evidence | PARTIAL (green before today's fixes) |
| Release notes | Final approved release notes | PARTIAL: 1.0.0 draft written ([1.0.0.md](../releases/1.0.0.md)), results pending, not approved |

## 5. Approval-gated operations and order

Each needs its own explicit maintainer approval, at the point it is needed:

1. Changing version and build numbers (done: 1.0.0, build 25, 2026-12-19; rc.1/24 skipped).
2. Unlocking the release keychain and signing a candidate.
3. Installing or replacing `/Applications/Keyloom.app`.
4. Any `launchctl` bootstrap / bootout (TE-01 test job).
5. Creating or removing the test-isolation marker.
6. Backing up / restoring `com.keyloom.app` preferences.
7. TCC, LaunchServices (`lsregister -u`) or login-item changes.
8. Running the app or driving the keyboard (V-28, harness, lifecycle sessions).
9. Long runs (30-minute idle, 100k snippets).
10. Packaging a distributable DMG.
11. Docs changes and this tracker's updates.
12. Any commit, merge, tag, push or GitHub release.

Recommended order:

1. Maintainer decisions: all made (macOS range, D-1, D-2 and the rc.1 label 2026-12-18; sync scope, no beta.3, branding deferred and D-3 2026-12-19).
2. Integrate the 2026-12-18 fixes (maintainer commits), CI green on that commit (P1-12).
3. Signed build, 1.0.0 build 25 (operations 1–3).
4. Session 1: TE-01 Option A (P0-1).
5. Session 2: V-28 + V-08 (P0-2, P1-1).
6. Session 3: V-09, V-33, V-31, V-12, V-19, V-21/S-05 (P1-2…P1-7).
7. Long runs: V-14, V-15.
8. macOS 14, 15 and 26 (V-16, S5; required).
9. RC packaging, DMG gate, clean-account install, upgrade, live update check (P0-4, P0-5, P1-9).
10. Docs and release notes; final acceptance matrix; maintainer approval; publication by the maintainer.

## 6. Known limitations to disclose

- Not notarised (no paid Apple membership); first launch needs Open Anyway. Ad-hoc builds unsupported.
- Verified on one Mac (macOS 27.3, Apple M1) unless P0-3 adds evidence; Intel untested.
- Preferred latency target (p95 < 10 ms) missed: build 23 p95 11.55 ms (ceiling < 20 ms met).
- Browser address-bar autocomplete (V-05), non-US layouts and IMEs (V-17), remote desktop / VM (V-18).
- Multi-line expansion is refused in terminals; integrated editor terminals need opt-in (V-27).
- Long insertions in Chromium apps are slow (~90 s for 20k characters, V-30).
- Sync: outside the supported 1.0 scope; no real provider tested (V-20).
- Edit-menu substitution changes may be reset when the text view is rebuilt and last at most until the application quits. (D-3)
- Test isolation: the restore hard-link window (TE-03).
- Text Blaze import unsupported.

Last updated: 2026-12-19 (1.0.0 retarget)
