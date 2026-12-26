# Release process

How a Keyloom release is signed, packaged and published. Maintainer only: **agents and contributors prepare; they never tag, upload, publish or announce anything.**

Related: [code-signing.md](code-signing.md) (development signing and why one stable identity is needed), [updates.md](updates.md) (update manifest, channels, key rotation).

## Signing model

Keyloom has two long-lived release secrets, both held by the maintainer:

| Secret | Purpose | Public part (committed) |
|---|---|---|
| **"Keyloom Release"** code-signing identity (self-signed, RSA-3072) | signs the app, the agent and the CLI | certificate SHA-1 in `Packaging/release-signing-sha1.txt`: `BE887DBF11D6AF665CC040DA89B184375A27048A` |
| **Ed25519 update-manifest key** | signs `manifest.json` for Check for Updates | `Packaging/update-public-key.txt`: `ISyX3cFZ7SkGMeh4fJbLNwNRNOMb5LMGOlRcuWH3KaI=` |

Releases are **not notarised** (no paid Developer ID); users approve the first launch with "Open Anyway". **Ad-hoc-signed releases are unsupported**: the background agent can't be re-registered after an update and permissions are lost every time. The local development identity (`Keyloom Local Development`) is never used for releases; `package-dist.sh` refuses it.

### Why the release key needs protecting

Every bundle's designated requirement (DR) is `identifier "<id>" and certificate leaf = H"<leaf SHA-1>"`. TCC (Input Monitoring, PostEvent), the agent's background-item record and the agent's XPC peer check all pin that DR. Whoever can sign with the release key can produce a binary that every user's Mac treats as *the* Keyloom agent, inheriting the user's keystroke grants.

| | Development (`Keyloom Local Development`) | Release (`Keyloom Release`) |
|---|---|---|
| Created by | `Scripts/dev-signing-cert.sh` | `Scripts/release-signing-setup.sh` |
| Keychain | login (unlocked while you are logged in) | own keychain, password-protected, locked except while signing (lock on sleep, 300 s inactivity lock) |
| In the keychain search list | yes, so `sign-id.sh` finds it | no; `codesign` gets `--keychain` |
| Private key exportable | yes | no (`-x`); the encrypted offline backup is the only other copy |
| Used by | `bundle-app.sh`, `package-app.sh` (auto-selected) | `Scripts/release-sign.sh` only |
| Accepted by `package-dist.sh` | refused | the only identity accepted |
| Scope of a leak | this Mac | every user's Mac |

Residual risks: while the release keychain is unlocked (the seconds of the signing step, or up to 300 s if a run is killed with SIGKILL) any process of the same user can sign with it; while locked, a `codesign` call from another process makes macOS show an unlock dialog. Only type the keychain password into `release-sign.sh`'s own prompt. A compromised user account defeats this design. Recommended: sign from a dedicated, clean macOS account or Mac that checks out the tagged commit fresh.

## Key ceremony (once)

Done for 1.0.0-beta.1 on 2026-12-07. Repeat only for a new key (loss or rotation). Rules:

- Type every secret **only into the Terminal prompt that asks for it** (hdiutil, `security`, openssl). Never into chat, an issue, a commit, a file or a command line.
- One step at a time, in one Terminal window; stop at the first error.
- Three secrets come up: the **image passphrase**, the **keychain password** and the **backup passphrase**. Store each in a password manager as you choose it.

```sh
cd /path/to/Keyloom
openssl version                                    # must start with "OpenSSL 3" (not LibreSSL)
ls ~/Library/Keychains/keyloom-release.keychain-db # expected: No such file or directory

# Encrypted offline storage (asks for the image passphrase)
hdiutil create -encryption AES-256 -size 50m -fs APFS -volname KeyloomKeys ~/KeyloomKeys.dmg
hdiutil attach ~/KeyloomKeys.dmg                   # expect /Volumes/KeyloomKeys

# Release certificate: asks for the keychain password, then the backup passphrase; prints "certificate SHA-1: …"
Scripts/release-signing-setup.sh --backup /Volumes/KeyloomKeys/keyloom-release.p12
security find-certificate -c "Keyloom Release" -Z ~/Library/Keychains/keyloom-release.keychain-db | grep SHA-1
openssl pkcs12 -in /Volumes/KeyloomKeys/keyloom-release.p12 -nokeys -clcerts | openssl x509 -noout -fingerprint -sha1

# Update-manifest key (no prompt; prints "public key: …")
swift Scripts/release-sign-manifest.swift --generate-key /Volumes/KeyloomKeys/update-key

hdiutil detach /Volumes/KeyloomKeys
```

The three SHA-1 outputs must match (openssl adds colons). Write the SHA-1 to `Packaging/release-signing-sha1.txt` and the public key to `Packaging/update-public-key.txt`, then commit both (they are public).

What the setup script does: generates the certificate (CN `Keyloom Release`, code signing only, 20-year validity) in a 0700 temporary directory; creates `~/Library/Keychains/keyloom-release.keychain-db`; imports the key non-extractable with only `/usr/bin/codesign` in its ACL; writes an AES-256 PKCS#12 backup (PBKDF2, 600,000 iterations); deletes the temporary files and locks the keychain. If any step fails or is interrupted after the keychain was created, it deletes the keychain and any backup it wrote, so a key never exists without its backup. It refuses keychain or backup paths inside a git work tree. The key generator likewise refuses paths inside a git work tree and writes the private key with mode 0600.

**Check the update key** with a throwaway manifest outside the repository, signed with the private key and verified with the public key only:

```sh
mkdir -p /private/tmp/keyloom-keycheck && printf '%s\n' '{"version":"0.0.0-keycheck","build":0,"minimumSystemVersion":"14.0","url":"https://example.invalid/keycheck.zip","sha256":"0000000000000000000000000000000000000000000000000000000000000000","size":1,"releaseNotes":"Key check only, never published.","publishedAt":"2026-12-01T00:00:00Z"}' > /private/tmp/keyloom-keycheck/manifest.json
swift Scripts/release-sign-manifest.swift --key /Volumes/KeyloomKeys/update-key/keyloom-update-private-key.b64 --manifest /private/tmp/keyloom-keycheck/manifest.json

PUB='<public key>'
swift - "$PUB" /private/tmp/keyloom-keycheck/manifest.json /private/tmp/keyloom-keycheck/manifest.json.sig <<'EOF'
import CryptoKit; import Foundation
let a = CommandLine.arguments
let key = try Curve25519.Signing.PublicKey(rawRepresentation: Data(base64Encoded: a[1])!)
let sig = Data(base64Encoded: try String(contentsOfFile: a[3], encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines))!
print(key.isValidSignature(sig, for: try Data(contentsOf: URL(fileURLWithPath: a[2]))) ? "VALID" : "INVALID")
EOF
rm -rf /private/tmp/keyloom-keycheck
```

Expected: `VALID`, and `INVALID` after changing one byte of the manifest.

**Back up offline.** Copy `~/KeyloomKeys.dmg` to two offline USB drives, compare with `shasum -a 256`, eject, and keep them in different places away from the Mac. Keep the passphrases in a password manager plus a paper copy in a third place, never with a medium. Both keys share one container: a medium plus the image passphrase holds both. Optionally delete `~/KeyloomKeys.dmg` afterwards and attach a USB copy for each release.

### Restore, loss, rotation

- **Keychain lost, backup intact:** `Scripts/release-signing-setup.sh --restore /Volumes/KeyloomKeys/keyloom-release.p12` recreates the same identity (same SHA-1); nothing changes for users.
- **Release key lost without a backup, or rotated after a leak:** the DR changes once for every user. TCC grants stop matching (users re-grant), the background-item record keeps the old requirement (repair path or manual reset; untested for a certificate change), and an old running agent rejects the new app over XPC until it restarts. Announce it in the release notes and CHANGELOG, update `Packaging/release-signing-sha1.txt`, and document the re-grant in [troubleshooting.md](../user-guide/troubleshooting.md). A self-signed certificate can't be revoked: builds signed with a leaked key stay valid on users' Macs. A new key needs a new keychain path.
- **Update key:** loss, leak, rotation and revocation are in [updates.md](updates.md#recovery-key-lost-not-compromised).

## Packaging

All scripts write to an output directory, build in their own SwiftPM scratch path and never install or launch anything. Scratch and output copies are unregistered from LaunchServices after verification (never anything under `/Applications` or `~/Applications`).

| Step | Command | Result |
|---|---|---|
| Icons (only when the design changes) | `swift Scripts/make-icon.swift` | `Resources/AppIcon.icns`, `Resources/MenuBarIconTemplate.pdf` (committed) |
| Release-signed app | `Scripts/release-sign.sh [--universal] [--out DIR]` | `DIR/Keyloom.app`, signed inside-out with the release identity, verified |
| Release artifacts | `Scripts/package-dist.sh [--app PATH] [--out DIR]` | `Keyloom-<v>.zip`, `Keyloom-<v>.dmg` (styled install window with `Applications` symlink), `SHA256SUMS.txt` |
| Update manifest | `swift Scripts/release-sign-manifest.swift --key KEY --manifest manifest.json` | `manifest.json.sig` ([updates.md](updates.md#signing-a-release-manifest-per-release)) |
| Signing-script self-tests | `Scripts/release-selftest.sh`, `Scripts/update-signing-selftest.sh` | disposable keys only, deleted on exit |
| Homebrew cask | `Scripts/release-homebrew-cask.sh <version> <zip> [--tap DIR]` | `Packaging/homebrew-tap/Casks/keyloom.rb` with version and sha256 |

- **`release-sign.sh`** first runs a warm-up build signed ad-hoc (no key involved), so the keychain isn't unlocked during the long compile. Then it unlocks the release keychain (password prompt), reruns `package-app.sh` (a no-op build) and signs agent, CLI and app with `SIGN_ID=<release SHA-1>` and `--keychain`. A trap locks the keychain again on every exit.
- **`package-dist.sh`** extracts the leaf certificate of the app, the bundled CLI and the nested agent, and refuses to package unless all three match `Packaging/release-signing-sha1.txt` (or `KEYLOOM_RELEASE_SHA1`). Ad-hoc, `Keyloom Local Development`, Apple Development and any other certificate are refused. It copies `LICENSE` and `NOTICE` to the DMG root and next to the artifacts (`bundle-app.sh` also puts them in `Contents/Resources`) and fails if either is missing. The DMG window (background `Packaging/dmg-background.tiff`, regenerated with `swift Scripts/make-dmg-background.swift`; icon positions) is laid out by Finder over AppleScript on a writable image, so it needs a GUI session, and the terminal asks once for Automation access to Finder. It fails if `/Volumes/Keyloom <v>` is already mounted. `spctl --assess` output is informational; non-notarised builds are expected to be rejected there.
- **Version** comes from `Configuration/Keyloom-Info.plist` and `KeyloomAgent-Info.plist`: `KeyloomVersion` (SemVer, e.g. `1.0.0-beta.1`), `CFBundleShortVersionString` (`1.0.0`) and `CFBundleVersion` (build number, monotonic). `package-app.sh` refuses a build whose `KeyloomVersion` core differs from `CFBundleShortVersionString`.
- **Architecture:** the default build is the host architecture. `--universal` builds arm64 + x86_64 and checks every Mach-O with `lipo`. The universal build compiles (the SDK warns that x86_64 is deprecated for the macOS 27.2 target), but app and agent never ran on Intel hardware, so Intel support is **not claimed**.
- **Signing order:** agent, then CLI, then app. The agent is copied into the app with `ditto`, not re-signed, and `codesign --verify --strict --deep` checks the nested signature. Every identity gets `--options runtime`; a Developer ID identity also gets `--timestamp`.
- **Notarisation** (only with a future Developer ID): `NOTARY_PROFILE=<profile> Scripts/package-dist.sh` submits and staples the app and the DMG. Credentials stay in the maintainer's keychain. The bundle layout already matches what notarisation expects; moving to Developer ID changes the DR once, so users would re-grant (untested).
- **Homebrew:** `Packaging/homebrew-tap/` is the content of a personal tap (not published). Its cask runs `keyloom agent uninstall` on uninstall and removes the support folder on `zap` ([README](../../Packaging/homebrew-tap/README.md)). `brew audit`, install and uninstall have not been run.

## Release checklist

Every gate is checked by the maintainer before a public release. A beta may ship with documented limitations instead of full validation, but nothing may be described as verified unless it was.

1. **Version** set in both Info.plists, matching the tag, CHANGELOG and release notes.
2. **Tests** pass on the release commit: `Scripts/test.sh`, `Scripts/test-cli.sh` ([testing.md](testing.md)).
3. **Release-signed build**: `codesign -dvv` shows `Authority=Keyloom Release` on app, agent and CLI; `package-dist.sh` accepts it.
4. **Runtime checks** on the release-signed build: install, launchd start, both permissions, expansion, and an in-place upgrade over the previous release with permissions and data kept. Record results in [testing.md](testing.md#validation-status).
5. **No open P0/P1 defects**; P2 security findings fixed or accepted with the limitation documented ([security-review.md](../security/security-review.md)).
6. **Docs** state the limits: not notarised; self-signed certificate; Open Anyway; ad-hoc unsupported; upgrade repair relies on undocumented macOS behaviour; which macOS versions and hardware were verified.
7. **Security contact** live: GitHub private vulnerability reporting enabled and linked in [SECURITY.md](../../SECURITY.md).
8. **Artifacts** built from the tagged commit: ZIP, DMG, `SHA256SUMS.txt`, `manifest.json`, `manifest.json.sig`; `shasum -c` passes; the manifest verifies with the public key and its `version` equals the tag.
9. **Manual DMG inspection** passed and recorded ([below](#manual-dmg-inspection)).
10. **Maintainer approval.**

Additional gates for 1.0.0: the 30-minute idle run and the remaining items in [testing.md](testing.md#outstanding); an Intel decision (tested, or documented as unsupported); the Homebrew decision.

## Manual DMG inspection

Before publishing a release, the maintainer must:

1. Record the SHA-256 checksum of the exact DMG to be inspected (`shasum -a 256 Keyloom-<v>.dmg`) and verify it against `SHA256SUMS.txt` (`shasum -a 256 -c SHA256SUMS.txt`). Run both commands from the `--out` directory (or the default output directory if `--out` was not supplied), because `SHA256SUMS.txt` contains bare filenames. The inspected DMG must be the same artifact intended for publication.
2. Mount the generated release DMG in Finder.
3. Verify the Keyloom application icon and Applications shortcut are visible and correctly positioned. Expected layout (set by `package-dist.sh`): icon centres at (160,190) for `Keyloom.app` and (480,190) for `Applications`, in points from the top-left of the window, each centred on its light background tile.
4. Verify the custom background renders correctly without clipping.
5. Verify the Finder toolbar is hidden and icons are shown at the expected 128 px icon size.
6. Confirm the Applications shortcut opens the correct Applications destination.
7. Verify LICENSE and NOTICE are present on the mounted volume and accessible by scrolling or switching to list view.
8. Inspect the mounted DMG in both macOS Light Mode and Dark Mode. Confirm the Keyloom and Applications labels remain readable against the light background tiles. Record any contrast or clipping problems.
9. Confirm the final compressed DMG opens correctly after packaging.
10. Eject the mounted DMG (`hdiutil detach "/Volumes/Keyloom <v>"`) and confirm no temporary writable image remains: `hdiutil info` lists no `rw.dmg`, and no `keyloom-dist.*` folder is left in `$TMPDIR` (or `/private/tmp` when `TMPDIR` is unset).
11. Record the inspection result in [testing.md](testing.md#validation-status) under Validation status before publication: DMG filename, version, SHA-256 checksum, macOS version, appearance modes inspected (Light, Dark), result, and any defects.

If the DMG is repackaged, modified, notarised or stapled after inspection, repeat the inspection on the final artifact.

If the inspection fails, do not publish the DMG until the issue is resolved and the inspection passes.

## Publishing (maintainer)

1. Tag the release commit (`v<version>`, e.g. `v1.0.0-beta.1`).
2. Create the GitHub release. Betas: check **"Set as a pre-release"** and never mark them "latest". Attach ZIP, DMG, `SHA256SUMS.txt`, `manifest.json` and `manifest.json.sig` (exact names), then publish. A draft is invisible to Check for Updates.
3. Update the Homebrew tap if one exists.
4. Verify the published files: checksums, manifest signature, and Check for Updates from the previous build (a beta build must be offered the new beta; a stable build must not).
5. Renew the manifest before its `expiresAt` ([updates.md](updates.md#renewing-the-manifest-before-it-expires)). The current release's manifest (1.3.0, published 2026-12-27) expires on 2027-03-26 (22:40 UTC).
