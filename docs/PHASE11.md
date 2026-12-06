# Phase 11 — Release readiness

Status: **pending. Keyloom is not release-ready.** This phase prepares the documents and the checklist; it publishes nothing. Agents never tag, upload or publish; the maintainer does.

Gate list: [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md). Planned contents: [CHANGELOG.md](../CHANGELOG.md).

## Done in this phase (documentation)

- USER_GUIDE checked against the final app strings and CLI help (2026-12-06).
- README rewritten for users; ARCHITECTURE.md brought up to date (modules, ADR-11 … ADR-16, sync, roadmap).
- The README leads with a source build and first expansion, with detailed compatibility and performance results in the linked reports.
- Phase documents 5–11, user guide, privacy, troubleshooting, compatibility (hypotheses only), changelog, contributing guide, release checklist, validation plan.
- Validation backlog extended with Phases 5–9 and release-candidate rows.

## Blockers

| Blocker | Owner | Notes |
|---|---|---|
| ~~No license chosen~~ resolved | maintainer | Apache-2.0 adopted (`LICENSE`, `NOTICE`, copyright "The Keyloom Authors"). Remaining: verify both files are in the ZIP and DMG (P9-9) |
| **Update signing key is a placeholder** | maintainer | `Packaging/update-public-key.txt` reads `PLACEHOLDER`; the app treats updates as unverifiable. Generate the key outside the repo and back it up offline (docs/DISTRIBUTION.md) |
| **All runtime validation pending** | maintainer + lead | Phase 10 has not run; every P*-row is Open or Unit-tested (docs/VALIDATION_BACKLOG.md) |
| **Text Blaze sample export** | maintainer (user) | Adapter blocked; refuse-with-message ships unless a sample arrives |
| **macOS Text Replacements real export** | maintainer (user) | Format assumed; one real export confirms it (P7-5) |
| **Open security findings** | owners per SECURITY_REVIEW.md | S-01 fixed in scripts, needs the re-grant and injection test; S-04 partial; S-12 open; most others fixed in code, not runtime validated (docs/PHASE8.md) |
| **Security contact** | done | GitHub private vulnerability reporting is enabled; SECURITY.md links to it (no email) |
| **Distribution decision** | maintainer | Ad-hoc / self-signed vs Developer ID + notarisation; Homebrew tap or not |

## What a 1.0.0 release would contain

Summarised in CHANGELOG.md "1.0.0 (unreleased)". Nothing there is a promise until the release checklist passes.

## Not in 1.0 (known, documented)

AX or clipboard insertion strategies, search panel hotkey, rich text, Text Blaze import (unless unblocked), CloudKit, per-device signatures in sync, re-encryption of sync history, Intel support (unless validated).
