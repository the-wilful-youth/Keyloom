# Signing and distribution without a paid Apple Developer membership

Constraint (maintainer, 2026-12-05): no paid Apple Developer Program membership for now. Keyloom must build, run and ship without one, and later switch to Developer ID + notarisation with no architectural change. Statements marked *verify* are expectations, not results, and are tracked in docs/VALIDATION_BACKLOG.md.

## Identities, in order of preference (`Scripts/sign-id.sh`)

| Identity | Cost | Who it's for | TCC grants across rebuilds/updates | Gatekeeper on other Macs |
|---|---|---|---|---|
| `$SIGN_ID` explicit (any of the below, or Developer ID later) | – | CI, releases | depends on the identity | depends |
| Free **Apple Development** certificate (Xcode → Accounts, personal team) | free | the maintainer's own Mac | expected to survive rebuilds: the designated requirement is identifier + certificate rather than the CDHash (*verify*, P2-7). **Not guaranteed**: certificate renewal changes it | not for distribution |
| **Self-signed** code-signing certificate held by the project | free | GitHub Releases builds | expected to survive updates if every release is signed with the same certificate (*verify*) | "unidentified developer" on first open |
| **Ad-hoc** (`-`), the fallback | free | anyone building from source | every build is a new identity: re-grant Input Monitoring + PostEvent after each rebuild or update | "unidentified developer" if downloaded |

All Apple Silicon code must be signed; ad-hoc satisfies that. None of the free identities are notarised.

## GitHub Releases (planned for Phase 9)

- Artifact: `Keyloom-<version>.zip` containing `Keyloom.app` (`ditto -c -k --keepParent`), plus a SHA-256 checksum. Built on a tag by a workflow, or locally by `Scripts/bundle-app.sh`.
- First launch of a downloaded, non-notarised app: macOS blocks it. On current macOS the user goes to System Settings → Privacy & Security → **Open Anyway** (Control-click → Open no longer bypasses this on recent releases, *verify* per macOS version). The README will document this honestly.
- Updates: with ad-hoc signing every update needs the two permissions granted again. A project self-signed certificate is the free way to avoid that. Its private key would live in a GitHub Actions secret (or stay local, with releases built by the maintainer). *Verify* before relying on it.
- No auto-updater yet. Phase 9 decides between none (manual download) and a signed appcast; either way no third-party framework is mandatory.

## Homebrew (optional)

- The official `homebrew/cask` repository has been tightening its rules for apps that don't pass Gatekeeper (unsigned / not notarised). Check the current policy before submitting; don't plan on it.
- Free route: a project tap (`the-wilful-youth/homebrew-keyloom`) with a cask pointing at the GitHub Release zip and its SHA-256. Users are told about the Gatekeeper step.
- Alternative: a formula that builds from source with the user's Swift toolchain. The result is ad-hoc signed locally and not quarantined, at the cost of a toolchain dependency. Phase 9 picks one.

## Moving to Developer ID later (no architectural change)

The bundle layout is already the one notarisation expects: nested agent app, CLI in `Contents/MacOS`, LaunchAgent plist in `Contents/Library/LaunchAgents`, inside-out signing. Moving to Developer ID means:
1. `SIGN_ID="Developer ID Application: …"`.
2. Add `--options runtime --timestamp` to the `codesign` calls (hardened runtime; Keyloom needs no runtime exceptions).
3. `xcrun notarytool submit … --wait`, then `xcrun stapler staple Keyloom.app`.
4. Users re-grant once, because the identity changes from the previous signing.

## Paid-only features, kept optional

- **CloudKit sync** (Phase 6) needs the iCloud entitlement and a provisioning profile, i.e. the paid program. Sync therefore stays an optional provider behind `SyncProvider`. Keyloom is fully functional offline, and a free provider (for example, an encrypted export/import file in a user-chosen synced folder) can exist alongside it. Phase 6 decides.
- Nothing else in the roadmap requires a paid service.
