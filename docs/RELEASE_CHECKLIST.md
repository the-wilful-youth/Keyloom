# Release checklist

Every gate must be checked by the maintainer before a public release. **Agents prepare; they never tag, upload, publish or announce anything.** Current state: no gate is passed (docs/PHASE11.md).

## Gates

| # | Gate | Evidence | Owner | State |
|---|---|---|---|---|
| 1 | **License chosen** and `LICENSE` added | Apache-2.0 adopted: `LICENSE` and `NOTICE` in the repo (copyright "The Keyloom Authors"), README "License" updated; **still to verify:** `LICENSE` and `NOTICE` inside the ZIP and DMG built by `package-dist.sh` (backlog P9-9) | maintainer | decided; packaging check open |
| 2 | **Update signing key generated** outside the repo, public key in `Packaging/update-public-key.txt`, private key backed up offline | file no longer says `PLACEHOLDER`; `UpdateVerifier` loads it (`publicKeyFile` test) | maintainer | open |
| 3 | **Every backlog row Done or accepted** (P0–P9, RC) | docs/VALIDATION_BACKLOG.md statuses; accepted rows list the limitation and where it's documented | maintainer, lead | open |
| 4 | **Budgets met on the RC** (idle CPU < 0.1 %, 0 idle wakeups, < 10 MiB at 1k snippets, p95 < 20 ms) | RC section in docs/BENCHMARKS.md with raw files | lead | open |
| 5 | **Security findings closed** or explicitly accepted; S-01 validated (runtime flag + injection test); no open high/medium without acceptance | docs/SECURITY_REVIEW.md statuses | owners, maintainer | open |
| 6 | **Packaging decision**: signing identity (ad-hoc, self-signed, Developer ID) and notarisation yes/no; Homebrew tap yes/no | decision recorded in docs/DISTRIBUTION.md | maintainer | open |
| 7 | **Packaging verified**: clean install from ZIP and DMG, "Open Anyway" flow, upgrade, uninstall, checksums (P9-2, P9-5, P9-6, P9-8); notarised and stapled if chosen (P9-3) | backlog rows | maintainer | open |
| 8 | **Intel claim decided**: tested on Intel hardware (P9-1) or documented as unsupported | INSTALL.md, README | maintainer | open |
| 9 | **Docs reviewed** against the final build: README, USER_GUIDE (strings checked against the final build), INSTALL, PRIVACY, TROUBLESHOOTING, COMPATIBILITY (no "expected" entries presented as results), CHANGELOG version and date, SECURITY.md contact filled in | review notes | maintainer, J | open |
| 10 | **Version** bumped in `Configuration/Keyloom-Info.plist`; CHANGELOG `[Unreleased]` → `[1.0.0] — date` | diff | maintainer | open |
| 11 | **Release artifacts** built from the tagged commit: ZIP, DMG, `SHA256SUMS.txt`, `manifest.json` + `.sig` | `package-dist.sh` output; `shasum -c` passes; manifest verifies with the public key | maintainer | open |
| 12 | **Maintainer approval** | explicit sign-off | maintainer | open |

## Known blockers today

- License adopted (Apache-2.0); its inclusion in the release artifacts isn't verified yet (P9-9).
- Update key placeholder.
- All runtime validation pending (Phase 10 not run).
- Security: S-04 partial, S-12 open; fixed findings not runtime validated.
- Text Blaze adapter blocked (needs a sample export); macOS Text Replacements format unconfirmed.
- SECURITY.md security contact placeholder.

## Publishing (maintainer only)

1. Tag the release commit.
2. Upload ZIP, DMG, `SHA256SUMS.txt`, `manifest.json`, `manifest.json.sig` to the GitHub Release (docs/DISTRIBUTION.md "Maintainer release flow").
3. Update the Homebrew tap if one exists.
4. Verify the published files: checksums, manifest signature, the app's Check for Updates from the previous build.
