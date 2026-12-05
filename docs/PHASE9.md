# Phase 9 — Packaging, signing and updates

Status: **implemented, not runtime validated.** The packaging scripts ran once on a snapshot of HEAD `2bde1b5` (docs/DISTRIBUTION.md); nothing was installed, notarised or published. The app's **Check for Updates…** (Keyloom menu, menu bar, Settings → About) is wired to `UpdateChecker`; until the maintainer generates the update key it reports "Updates can't be verified in this build" and offers only Open Releases Page. Deferred tests: docs/VALIDATION_BACKLOG.md P9-*.

References: [DISTRIBUTION.md](DISTRIBUTION.md) (signing, packaging, updates, Homebrew), [INSTALL.md](INSTALL.md) (user install, upgrade, rollback, uninstall).

## What was built

| Area | What | Owner |
|---|---|---|
| Icons | `Scripts/make-icon.swift` (deterministic CoreGraphics): `Resources/AppIcon.icns`, `Resources/MenuBarIconTemplate.pdf` | I |
| App bundle | `Scripts/package-app.sh [--universal]`: signed inside-out, verified with `codesign --verify --strict --deep`, `plutil -lint`, `lipo -archs`; own scratch path; never installs or launches | I |
| Release artifacts | `Scripts/package-dist.sh`: ZIP (`ditto`), DMG (UDZO with an Applications link), `SHA256SUMS.txt`; optional notarisation with `NOTARY_PROFILE` (refuses unless Developer ID) | I |
| Hardened runtime | `--options runtime` for every identity, ad-hoc included, checked by `bundle-app.sh` (S-01, ADR-14) | lead, I |
| Signed updates | `KeyloomUpdate`: Ed25519 manifest verification before decoding, HTTPS URL, SHA-256 and size checks, SemVer; `Scripts/release-sign-manifest.swift` (key generation outside the repo, signing); `UpdateChecker` in the app model | I, E |
| Homebrew | `Packaging/homebrew/keyloom.rb.template` for a personal tap | I |

## Decisions

1. **No paid Apple Developer membership required.** Ad-hoc, a free Apple Development certificate or a project self-signed certificate; Developer ID + notarisation later with no architectural change.
2. **Hardened runtime everywhere**, so the permission-holding agent can't be injected (ADR-14).
3. **Updates are manual and signed** (ADR-15). No background checks, no self-replacement. A placeholder key means "unverifiable": only the releases page is offered.
4. **Intel support isn't claimed** until a universal build is tested on Intel hardware.
5. **No license file is invented.** Choosing one was the maintainer's decision; Apache-2.0 has since been adopted (`LICENSE`, `NOTICE`, copyright "The Keyloom Authors"). `package-dist.sh` includes `LICENSE` only if it exists; whether `NOTICE` ships too is checked in P9-9.

## Limitations and open items

- License: Apache-2.0 adopted after this phase; inclusion of `LICENSE` and `NOTICE` in the ZIP/DMG not yet verified (P9-9).
- **Update public key is `PLACEHOLDER`** (maintainer action).
- Universal build: built and the x86_64 CLI ran `--help` under Rosetta; app and agent never ran as x86_64; nothing tested on Intel hardware. The SDK warns x86_64 is deprecated for the macOS 27.2 target.
- Not notarised: users go through "Open Anyway" once per downloaded version. Ad-hoc releases need the permissions granted again after every upgrade.
- **Agent binary size:** the release `KeyloomAgent` is now 1,514,960 bytes (Phase 0: 98,864 bytes; Phase 4: about 758 KB). Its effect on resident memory and the 10 MiB budget is **not measured** (RC-1, P4-8).
- Homebrew's official cask repository policy for non-notarised apps wasn't checked as current; a personal tap is the plan.

## Tests (automated, by target)

| Target | Relevant tests |
|---|---|
| `KeyloomUpdateTests` (7) | round trip, tampered manifest, wrong key, signed-but-insecure URL, hash and size mismatch, version comparison, public key file |
| `KeyloomCoreTests` | bundle configuration consistency, LaunchAgent and login starter plists |
| scripts | `package-app.sh` self-checks (signature, runtime flag, plist lint, architectures) |

## Deferred validation

P9-1 … P9-8 (Intel, clean install from ZIP/DMG, notarisation if chosen, update check with a real key, upgrade, uninstall, icons, checksums), and P8-7 (hardened runtime injection check).
