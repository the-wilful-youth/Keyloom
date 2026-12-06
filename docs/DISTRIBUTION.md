# Signing and distribution without a paid Apple Developer membership

Constraint (maintainer, 2026-12-05): no paid Apple Developer Program membership for now. Keyloom must build, run and ship without one, and later switch to Developer ID + notarisation with no architectural change. Statements marked *verify* are expectations, not results, and are tracked in docs/VALIDATION_BACKLOG.md.

## Identities, in order of preference (`Scripts/sign-id.sh`)

| Identity | Cost | Who it's for | TCC grants across rebuilds/updates | Gatekeeper on other Macs |
|---|---|---|---|---|
| `$SIGN_ID` explicit (any of the below, or Developer ID later) | – | CI, releases | depends on the identity | depends |
| Free **Apple Development** certificate (Xcode → Accounts, personal team) | free | the maintainer's own Mac | expected to survive rebuilds: the designated requirement is identifier + certificate rather than the CDHash (*verify*, P2-7). **Not guaranteed**: certificate renewal changes it | not for distribution |
| **`Keyloom Local Development`**, a self-signed identity in the login keychain (`Scripts/dev-signing-cert.sh`, [SIGNING.md](SIGNING.md)) | free | local development on one Mac | expected to survive rebuilds, same reason (*verify*, SIGNING.md) | not for distribution: no other Mac trusts it |
| **Project release certificate** (self-signed, one persistent key held and backed up by the maintainer; [RELEASE_SIGNING.md](RELEASE_SIGNING.md)) | free | public releases, from 1.0.0-beta.1 on | same DR for every release; grants held across 3 upgrades on one Mac with the development certificate standing in, untested with the release certificate itself | "Open Anyway": no other Mac trusts it |
| **Ad-hoc** (`-`), the fallback | free | building from source without a certificate; **unsupported for releases** | every build is a new identity: re-grant Input Monitoring + PostEvent after each rebuild or update; the background agent can't be repaired after an in-place update | "unidentified developer" if downloaded |

All Apple Silicon code must be signed; ad-hoc satisfies that. **None of the free identities is notarised**, and a self-signed certificate is trusted by nobody but the Mac that created it. Every identity gets the hardened runtime.

### (a) Local development

Create the self-signed identity once with `Scripts/dev-signing-cert.sh`; `sign-id.sh` then picks it automatically (setup and what it does and doesn't fix: [SIGNING.md](SIGNING.md)). Keep **one** installed copy that holds the permissions. `bundle-app.sh`, `package-app.sh` and `package-dist.sh` unregister their build, scratch and output copies from LaunchServices after verifying them, because TCC resolves `com.keyloom.agent` through LaunchServices and can otherwise store the requirement of a stale copy ([PERMISSION_INVESTIGATION.md](PERMISSION_INVESTIGATION.md)). Opening a copy registers it again, so don't launch agents from `.build/`, `artifacts/` or `/private/tmp` unless you mean to.

### (b) Public free distribution

**Requirement:** public releases are signed with **one persistent project release certificate from the first release on**, never ad-hoc and never the local development identity (`package-dist.sh` refuses the latter). Creating, backing up and using that certificate: [RELEASE_SIGNING.md](RELEASE_SIGNING.md) (gate 6 in [RELEASE_CHECKLIST.md](RELEASE_CHECKLIST.md)). Reasons, all measured on one Mac with macOS 27.3 ([SIGNING.md](SIGNING.md)):
- The background agent's launch constraint pins the exact executable (no Team ID), so every update needs the app's repair-and-verify reconcile ([SIGNING.md](SIGNING.md) §7). That reconcile works for certificate builds and not for ad-hoc builds, whose requirement is the CDHash.
- BTM keeps the requirement of the app that first registered the job, and TCC grants bind to the designated requirement. One certificate keeps both stable. Grants held across 3 upgrades on one Mac ([SIGNING.md](SIGNING.md) §5).
- The key must be backed up. Losing or rotating it is, for every user, the same as an ad-hoc update. It is a code-signing key and is separate from the update-manifest key (docs/UPDATES.md).

What a self-signed release does not change:
- It is **not notarised** (that needs the paid Developer ID). Users must explicitly approve the first launch with **Open Anyway** ([INSTALL.md](INSTALL.md)), once per downloaded version; other Macs don't trust the certificate automatically.
- The repair path the reconcile relies on is undocumented launchd/BTM behaviour (tested on macOS 27.3 only). Recovery steps for users: [TROUBLESHOOTING.md](TROUBLESHOOTING.md) "Background agent won't start".

## Packaging (Phase 9)

All scripts write to an output directory (default `/private/tmp/claude-501/keyloom-dist`), build in their own SwiftPM scratch path, and never install or launch anything. Their scratch and output copies are unregistered from LaunchServices after verification (never anything under `/Applications` or `~/Applications`). The permission-holding `.build/…/KeyloomAgent.app` is not touched.

| Step | Command | Result |
|---|---|---|
| Icons (only when the design changes) | `swift Scripts/make-icon.swift` | `Resources/AppIcon.icns`, `Resources/MenuBarIconTemplate.pdf` (committed) |
| App bundle | `Scripts/package-app.sh [--out DIR] [--scratch DIR] [--universal]` | `DIR/Keyloom.app`, signed inside-out, verified with `codesign --verify --strict --deep`, `plutil -lint` and `lipo -archs` |
| Release artifacts | `Scripts/package-dist.sh [--app PATH] [--out DIR]` | `Keyloom-<v>.zip` (`ditto -c -k --keepParent`), `Keyloom-<v>.dmg` (UDZO, `Applications` symlink), `SHA256SUMS.txt` |
| Update manifest | `swift Scripts/release-sign-manifest.swift --key KEY --manifest manifest.json` (docs/UPDATES.md) | `manifest.json.sig` |
| Signing-script self-test | `Scripts/release-selftest.sh` | disposable keys only, deleted on exit |
| Homebrew cask | `Scripts/release-homebrew-cask.sh <version> <zip> [--tap DIR]` | `Casks/keyloom.rb` with version + sha256 |

- **Version** comes from `CFBundleShortVersionString` / `CFBundleVersion` in `Configuration/Keyloom-Info.plist`; bump it there before packaging.
- **Architecture:** the default build is the host architecture (`uname -m`). `--universal` builds `--arch arm64 --arch x86_64` and checks every Mach-O with `lipo`. If the toolchain can't build x86_64 the script fails with a clear message. Don't advertise Intel support unless a universal build succeeded *and* was tested on an Intel Mac. Measured 2026-12-06 (HEAD 2bde1b5 snapshot, Xcode 27.2, Apple Silicon host): the universal build succeeds, and the SDK warns that x86_64 is deprecated for the macOS 27.2 deployment target. All three Mach-Os contain `x86_64 arm64`, and the x86_64 CLI slice ran `--help` under Rosetta. The app and agent were not run as x86_64, and nothing was tested on Intel hardware, so Intel support is **not validated**.
- **Signing:** `Scripts/sign-id.sh` (table above), inside-out: agent, then CLI, then app. The agent is copied into the app with `ditto`, not re-signed, and `codesign --verify --strict --deep` checks the nested signature. Every identity gets `--options runtime`; a `Developer ID Application` identity also gets `--timestamp`.
- **Notarisation** is opt-in: `NOTARY_PROFILE=<profile> Scripts/package-dist.sh` (profile created once with `xcrun notarytool store-credentials`; credentials stay in the maintainer's keychain, never in the repo or scripts). It refuses to run unless the app is Developer ID-signed, then submits and staples the app and the DMG.
- **LICENSE / NOTICE (Apache-2.0):** `bundle-app.sh` copies both into `Keyloom.app/Contents/Resources` (so the ZIP carries them inside the signed app). `package-dist.sh` also puts them at the DMG root and next to the artifacts, and fails if either one is missing.
- `spctl --assess` output is printed for information. Non-notarised builds are expected to be rejected there; users take the "Open Anyway" route (docs/INSTALL.md).
- Re-signing changes the CDHash. With ad-hoc signing every release needs Input Monitoring and PostEvent granted again; with the persistent release certificate the DR stays the same (grants held across upgrades on the tested Mac). Don't assume a change of signing identity keeps TCC grants.

## App icon and menu bar icon

Generated by `Scripts/make-icon.swift` (CoreGraphics, deterministic; re-run after changing the geometry).

- **App icon:** Apple's macOS grid, an 824-pt rounded tile (185-pt radius) centred on a 1024 canvas with a soft drop shadow. The tile is a deep slate-indigo with only a slight tone shift from top to bottom, so it reads as a surface and not a gradient effect. On it sits a single keycap: a warm off-white top face lifted above a darker skirt, which gives the depth of a physical key without bevels or gloss. On the keycap, a blue text cursor (I-beam) is followed by three lines of decreasing length: typing a short key produces longer text at the cursor. Palette: three neutrals plus one accent. The text lines are left out at 16 and 32 px, where they would blur. The cursor and keycap still read at those sizes.
- **Menu bar icon:** `MenuBarIconTemplate.pdf`, vector, 18×18 pt, pure black with alpha: a keycap outline with the I-beam and two short lines. The `Template` suffix makes `NSImage(named: "MenuBarIconTemplate")` a template image, so macOS tints it for light, dark and highlighted menu bars.
- Sizes in the `.icns`: 16, 32, 128, 256 and 512 pt at @1x and @2x (up to 1024 px).

## Updates: manual, verified, user-driven

No background polling, no silent install, no network code in the agent. The user clicks **Check for Updates**. The app fetches a manifest signed with Keyloom's own Ed25519 key (not Apple code signing, not notarisation), verifies it, applies the replay/expiry/channel rules and, only if the user confirms, downloads the ZIP, checks its SHA-256 and size, and reveals that exact file in Finder. Keyloom never replaces itself.

Architecture, manifest format, threat model, key generation, backup, rotation, revocation, the release signing steps and the Phase 10 review findings: **docs/UPDATES.md**.

**Replacement and rollback (user):** see docs/INSTALL.md. The database is forward-migrated, so export the snippets before upgrading if you might roll back across a schema change.

## Homebrew

- `Packaging/homebrew-tap/`: the content of a personal tap (`the-wilful-youth/homebrew-keyloom`, not published). `Casks/keyloom.rb` points at the GitHub Release ZIP. `Scripts/release-homebrew-cask.sh <version> <zip>` writes `version` and `sha256`. `uninstall_preflight_steps` runs the bundled `keyloom agent uninstall` (LaunchAgent + login item), and `zap` removes `~/Library/Application Support/Keyloom` and the preferences. The caveats cover "Open Anyway", opening Keyloom once after an upgrade so it re-registers the background agent, and re-granting permissions if they stop working. Usage: Packaging/homebrew-tap/README.md. Checked with `ruby -c` and `brew style` (no offenses). `brew audit`, install and uninstall were not run, and whether Homebrew's step sandbox lets `SMAppService.unregister` through is unverified.
- The official `homebrew/cask` repository has been tightening its rules for apps that don't pass Gatekeeper. Check the current policy before submitting. This is uncertain and not part of the plan.

## Moving to Developer ID later (no architectural change)

The bundle layout is already the one notarisation expects: nested agent app, CLI in `Contents/MacOS`, LaunchAgent plist in `Contents/Library/LaunchAgents`, inside-out signing. Moving to Developer ID means:
1. `SIGN_ID="Developer ID Application: …"`.
2. Nothing to add: `bundle-app.sh` already signs with the hardened runtime and adds `--timestamp` for Developer ID (Keyloom needs no runtime exceptions).
3. `xcrun notarytool submit … --wait`, then `xcrun stapler staple Keyloom.app`.
4. Users re-grant once, because the identity changes from the previous signing. The BTM record also keeps the old certificate's requirement, so the move needs testing first (not done; no membership).

## Paid-only features, kept optional

- **CloudKit sync** needs the iCloud entitlement and a provisioning profile, i.e. the paid program. Phase 6 chose encrypted sync through a user-chosen folder instead (docs/SYNC.md); CloudKit is not in 1.0.
- Nothing else in the roadmap requires a paid service.
