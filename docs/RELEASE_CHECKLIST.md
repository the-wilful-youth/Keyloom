# Release checklist

Every gate must be checked by the maintainer before a public release. **Agents prepare; they never tag, upload, publish or announce anything.** The first public release is the beta **1.0.0-beta.1**; its gates come first. The full 1.0.0 gates follow.

## Beta gates (1.0.0-beta.1)

A beta may ship with documented limitations instead of full validation, but nothing may be described as validated unless it was.

| # | Gate | Evidence | State (2026-12-07) |
|---|---|---|---|
| B1 | Release certificate created, backed up offline, and used for the app, agent and CLI; `codesign -dvv` Authority is the release certificate, not `Keyloom Local Development`, not ad-hoc | [KEY_CEREMONY.md](KEY_CEREMONY.md), [RELEASE_SIGNING.md](RELEASE_SIGNING.md); `Packaging/release-signing-sha1.txt`; `package-dist.sh` output | open (pending maintainer ceremony) |
| B2 | Version strings set for the beta in `Configuration/Keyloom-Info.plist` and `KeyloomAgent-Info.plist`, matching the tag, CHANGELOG and release notes | diff | set in the working tree: `KeyloomVersion` 1.0.0-beta.1, CFBundleShortVersionString 1.0.0, build 10 in both; confirm on the release commit |
| B3 | Update key: either the real public key in `Packaging/update-public-key.txt`, or the placeholder kept and the release notes say Check for Updates only opens the releases page | [UPDATES.md](UPDATES.md), [KEY_CEREMONY.md](KEY_CEREMONY.md) §D | open (pending maintainer ceremony) |
| B4 | Unit and CLI tests pass on the release commit | `Scripts/test.sh`, `Scripts/test-cli.sh` | last run 368/368, 210/210 on the working tree (2026-12-07, [SECURITY_AUDIT.md](SECURITY_AUDIT.md) "Beta re-audit"); rerun on the release commit |
| B5 | Lifecycle re-check with the **release-signed** build: install, launchd start, one upgrade over a previous release-signed build, permissions kept | [LIFECYCLE_VALIDATION.md](LIFECYCLE_VALIDATION.md) (done with the development certificate only, which does not count) | **pending** (no release certificate yet) |
| B6 | Quarantined download → **Open Anyway** → onboarding → first expansion, from the ZIP and the DMG (P9-2); checksums verify (P9-8); uninstall leaves nothing behind (P9-6) | backlog rows | open |
| B7 | No open P0/P1 defects; P2 security findings fixed or accepted with the limitation documented (RC-S1 concerns development machines only) | [SECURITY_REVIEW.md](SECURITY_REVIEW.md), tracker | no P0/P1 known |
| B8 | Docs state the beta limits: not notarised; self-signed certificate not trusted automatically; explicit approval needed; ad-hoc unsupported; upgrade repair relies on undocumented macOS behaviour; validated only on macOS 27.3 (26C5056a), Apple M1; Intel and other versions untested; 30-minute idle run outstanding | README, [INSTALL.md](INSTALL.md), [RELEASE_NOTES_1.0.0-beta.1.md](RELEASE_NOTES_1.0.0-beta.1.md), [COMPATIBILITY.md](COMPATIBILITY.md) | done (documentation) |
| B9 | Security contact live: GitHub private vulnerability reporting enabled and linked in SECURITY.md | API check 2026-12-07: enabled | done |
| B10 | Release marked as a **pre-release** on GitHub (not a draft: drafts are invisible to Check for Updates), tag `v1.0.0-beta.1`, with the release notes, `SHA256SUMS.txt`, `manifest.json` and `manifest.json.sig` attached; the signed manifest's `version` equals the tag (`1.0.0-beta.1`), or every client reports "doesn't match release" | GitHub release page; [UPDATES.md](UPDATES.md) "Channels and release discovery" | open (maintainer) |
| B11 | Maintainer approval | explicit sign-off | open |

Recommended before 1.0.0 but not blocking the beta: the 30-minute idle run (RC-1), form Escape/typed values, UI walkthrough, apps beyond TextEdit, real logout/login, the Login Items switch-off.

## Full release gates (1.0.0)

Current state (2026-12-07): no gate is fully passed; partial evidence is noted per gate (docs/PHASE11.md, docs/IMPLEMENTATION_TRACKER.md).

| # | Gate | Evidence | Owner | State |
|---|---|---|---|---|
| 1 | **License chosen** and `LICENSE` added | Apache-2.0 adopted: `LICENSE` (official text) and `NOTICE` in the repo (copyright "The Keyloom Authors"), README "License" updated; `bundle-app.sh` puts both in `Contents/Resources`, `package-dist.sh` at the DMG root and next to the artifacts; the automated RC packaging check found them (tracker, 2026-12-06); maintainer confirms on the final artifacts (P9-9) | maintainer | decided; final-artifact check open |
| 2 | **Update signing key generated** outside the repo, public key in `Packaging/update-public-key.txt`, private key backed up offline | file no longer says `PLACEHOLDER`; `UpdateVerifier` loads it (`publicKeyFile` test) | maintainer | open |
| 3 | **Every backlog row Done or accepted** (P0–P9, RC) | docs/VALIDATION_BACKLOG.md statuses; accepted rows list the limitation and where it's documented | maintainer, lead | open |
| 4 | **Budgets met on the RC** (idle CPU < 0.1 %, 0 idle wakeups, < 10 MiB at 1k snippets, p95 < 20 ms) | RC section in docs/BENCHMARKS.md with raw files. §13 has a direct-execution run on RC 1.0.0 (4): p95 7.64 ms (beta candidate after S-04: p95 8.76 ms, tracker 2026-12-07 01:30), 7.0 MB, 0.000 % / 0 wakeups over 60 s only; §14 a launchd, cert-signed 60 s idle run (0.000 %, 0 wakeups, 4.9 MB); the 30-min idle and form latency are still missing | lead | partial |
| 5 | **Security findings closed** or explicitly accepted; S-01 validated (runtime flag + injection test); no open high/medium without acceptance | docs/SECURITY_REVIEW.md statuses | owners, maintainer | open |
| 6 | **Packaging decision**: signing identity (ad-hoc, project-held self-signed release certificate, Developer ID; never the local `Keyloom Local Development` identity) and notarisation yes/no; Homebrew tap yes/no | decision recorded in docs/DISTRIBUTION.md. Ad-hoc is not viable for releases (background agent can't be repaired after an update, docs/SIGNING.md §7): one persistent release certificate from the first release, key backed up | maintainer | open |
| 7 | **Packaging verified**: clean install from ZIP and DMG, "Open Anyway" flow, upgrade over the previous release (background agent starts without a launch-constraint error; permissions re-granted or kept as DISTRIBUTION.md says), uninstall, checksums (P9-2, P9-5, P9-6, P9-8); `codesign -dvv` Authority is the chosen identity; notarised and stapled if chosen (P9-3) | backlog rows | maintainer | open |
| 8 | **Intel claim decided**: tested on Intel hardware (P9-1) or documented as unsupported | INSTALL.md, README | maintainer | open |
| 9 | **Docs reviewed** against the final build: README, USER_GUIDE (strings checked against the final build), INSTALL, PRIVACY, TROUBLESHOOTING, COMPATIBILITY (no "expected" entries presented as results), CHANGELOG version and date | review notes | maintainer, J | open (security contact done: private vulnerability reporting) |
| 10 | **Version** bumped in `Configuration/Keyloom-Info.plist` and `KeyloomAgent-Info.plist` (1.0.0-beta.1, build 10 for the beta; final build number at release); CHANGELOG `[1.0.0] — unreleased` → `[1.0.0] — date` | diff | maintainer | open |
| 11 | **Release artifacts** built from the tagged commit: ZIP, DMG, `SHA256SUMS.txt`, `manifest.json` + `.sig` | `package-dist.sh` output; `shasum -c` passes; manifest verifies with the public key | maintainer | open |
| 12 | **Maintainer approval** | explicit sign-off | maintainer | open |

## Known blockers today

- Release signing certificate: self-signed project certificate chosen for the beta ([RELEASE_SIGNING.md](RELEASE_SIGNING.md)); not created yet (pending maintainer ceremony, [KEY_CEREMONY.md](KEY_CEREMONY.md)), so no release-signed validation exists. Releases must not ship ad-hoc or development-signed.
- Update key placeholder (`Packaging/update-public-key.txt`), pending the same ceremony.
- Runtime validation partial (one Mac, macOS 27.3): expansion, benchmarks, launchd lifecycle, TCC across 3 upgrades, clipboard/cursor templates, forms with default values, exclusions done; form Escape and typed values, UI walkthrough, compatibility beyond TextEdit, real logout/login and the 30-minute idle run pending.
- The update repair path relies on undocumented launchd/BTM behaviour, tested on macOS 27.3 only.
- Security: S-04 partial, S-12 open; fixed findings not runtime validated.
- Text Blaze unsupported for 1.0 (importer refuses it, documented); macOS Text Replacements verified with a real XML export (docs/MIGRATION.md).

## Publishing (maintainer only)

1. Tag the release commit.
2. Upload ZIP, DMG, `SHA256SUMS.txt`, `manifest.json`, `manifest.json.sig` to the GitHub Release (packaging: docs/DISTRIBUTION.md "Packaging"; manifest: docs/UPDATES.md "Signing a release manifest").
3. Update the Homebrew tap if one exists.
4. Verify the published files: checksums, manifest signature, the app's Check for Updates from the previous build (a beta build must be offered the new beta; a stable build must not).
