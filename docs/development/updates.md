# Updates: signed manifests, keys and threat model

Keyloom has its own update signing: an **Ed25519 signature over a JSON manifest**, and the manifest pins the **SHA-256 and size** of the release ZIP. This is **not** Apple code signing and **not** notarisation. Release builds are signed with the project's self-signed release certificate (docs/development/release-process.md; ad-hoc releases are unsupported) and are not notarised, so Gatekeeper's "Open Anyway" step still applies to every downloaded build. The update signature only answers one question: "did the holder of Keyloom's update key publish this manifest, and is this ZIP the one it names?"

## Architecture

| Piece | Where | Role |
|---|---|---|
| `UpdateVerifier` | `Sources/KeyloomUpdate` (Foundation + CryptoKit, no networking) | parses the public key file, verifies the detached signature over the exact manifest bytes **before** decoding, validates fields (https URL, ASCII 64-hex SHA-256, size > 0, strict SemVer), and hashes the downloaded file through one open descriptor |
| `UpdatePolicy` | same module, pure logic | expiry, replay/rollback floor per channel, prerelease opt-in, "newer than running" decision |
| `UpdateChecker` | `Sources/KeyloomAppModel/UpdateChecker.swift` | network access only when the user clicks **Check for Updates** and **Download**. Discovers the release through the GitHub Releases API per channel (*Channels and release discovery*). Loads the public key from `Bundle.main` (`Contents/Resources/update-public-key.txt`) and persists the floor in UserDefaults (`updateLastAcceptedManifest`). Downloads into a private 0700 temporary directory, verifies that exact file and makes it read-only (0400) |
| `UpdateInstaller` | `Sources/KeyloomAppModel/UpdateInstaller.swift` | **Install and Relaunch** (only on a click, see *In-app install*); otherwise the file is revealed in Finder |
| `Scripts/release-sign-manifest.swift` | maintainer machine | key generation and manifest signing |
| `Scripts/release-selftest.sh` | maintainer machine | regression checks of the signing script with disposable keys |
| `Scripts/update-signing-selftest.sh` | maintainer machine | end-to-end check with a disposable key: signs test manifests with the real script and verifies them with the real `KeyloomUpdate` code (see *Self-test*) |

The agent has no network code and isn't involved. Keyloom installs only when the user clicks **Install and Relaunch** (*In-app install*); otherwise the user replaces the app by hand (docs/user-guide/installation.md).

### Check flow

1. With the `PLACEHOLDER` key (or an invalid one), the state is `unverifiable`. **No network request is made**, and the app offers only **Open Releases Page**.
2. Discover the release through the GitHub Releases API (see *Channels*), then fetch that release's `manifest.json` (≤ 1 MiB) and `manifest.json.sig` (≤ 4 KiB) assets.
3. Verify the signature, then decode and validate the fields. Nothing is trusted before the signature check. The signed `version` must equal the release tag's version, or the check fails ("doesn't match release"), so a validly signed older manifest can't be attached to a newer tag.
4. `UpdatePolicy.evaluate`, in this order:
   - `expiresAt` set and not in the future → **reject** (`expired`).
   - Prerelease version (`1.2.0-beta.1`) and the user hasn't opted in → ignore it. It isn't recorded either, so it can't poison the stable floor.
   - `publishedAt` older than the newest manifest accepted before **on the same channel** → **reject** (`staleManifest`).
   - Otherwise record `(version, publishedAt)` if it is newer than the stored floor, and offer the update only if `version` > the running version (SemVer precedence). Equal or older versions give "up to date".
5. Check `minimumSystemVersion` against the running macOS.
6. On **Download**: the ZIP goes into `$TMPDIR/Keyloom-update-<uuid>/` (0700) and is named `Keyloom-<validated version>.zip`, never after the URL's last path component. Size and SHA-256 are computed from one file descriptor. A mismatch deletes the directory. A match makes the file 0400, and that file is the one revealed in Finder.

Prereleases: a build whose own version is a prerelease (`KeyloomVersion`, e.g. `1.0.0-beta.1`) includes prereleases automatically; stable builds opt in with `defaults write com.keyloom.app updateIncludePrereleases -bool true` (an explicit setting always wins). Downloads are streamed with hard caps (manifest 1 MiB; artifact stops at the first byte past the signed size, 256 MiB max) and the temporary file is deleted on any failure or cancellation.

### Automatic checks

`UpdateChecker.checkIfDue()` runs from an hourly timer in the app (first tick a minute after launch). It goes through only when `updateAutomaticChecks` (Settings → **Check for updates automatically**, default on) isn't `false`, nothing is in progress, and `updateLastCheck` (set by every check that reaches the network, manual or automatic) is at least 24 hours old or in the future (a clock set back). A found update is downloaded and verified like a manual one; then `UpdateFlow` asks once (**Install and Relaunch** / **Later**), right away if Keyloom is active, otherwise the next time it becomes active, so it never interrupts typing in another app. Meanwhile the menu item reads **Install Update…**. Up to date, failures and **Later** leave no trace until the next day. GitHub's unauthenticated limit (about 60 requests per hour per address) is far above one check a day.

### Channels and release discovery

GitHub Releases is the only host. `releases/latest` never resolves to a GitHub pre-release, so `UpdateChecker` asks the API instead: `GET https://api.github.com/repos/the-wilful-youth/Keyloom/releases?per_page=30&page=N` (unauthenticated, `UpdateChecker.releasesAPI`). It runs inside **Check for Updates** and in the daily background check (*Automatic checks*), nowhere else.

- **Pages:** newest-created first, 30 per page, at most 5 pages (150 releases). Reading stops at a page with fewer than 30 entries. Every page is read, because the API sorts by creation date, not version (a stable release can sit behind newer-created betas). Each response is streamed with the 1 MiB cap.
- **Eligibility:** drafts are always ignored. A **stable build** (running `KeyloomVersion` has no prerelease suffix and `updateIncludePrereleases` isn't `true`) considers only releases that are not marked pre-release *and* whose tag isn't a SemVer prerelease. A **beta build** (running version is a prerelease, or the explicit opt-in) considers pre-releases and stable releases. An explicit `updateIncludePrereleases = false` turns prereleases off even on a beta build.
- **Choice:** the highest eligible tag by SemVer precedence (a leading `v` is stripped, unparseable tags are skipped). Nothing is downloaded if it isn't newer than the running version (equal = up to date, never a downgrade). A beta build therefore moves to the final release: `1.0.0-beta.2` installed and `1.0.0` published → `1.0.0` offered.
- **Assets:** exactly `manifest.json` and `manifest.json.sig`, taken from the asset's `browser_download_url`, which must be `https` on `github.com` or `objects.githubusercontent.com` (no port, no user info). Otherwise the check fails before any download.
- **Incomplete newest release:** if the highest eligible release lacks either asset, the check reports "update information … incomplete" instead of offering an older release, because silently falling back would hide the newest (possibly security) release.
- **Errors:** HTTP 403/429 → "GitHub's limit for update checks was reached" (the unauthenticated API allows about 60 requests per hour per IP; one check uses 1–5 requests plus 2 asset downloads); other statuses name the code; malformed JSON or an API error object → "release list couldn't be read"; no releases → up to date.

Everything after discovery (signature, expiry, replay floor, minimum macOS, streamed artifact with checksum and size caps) is unchanged.

### Manifest format

```json
{
  "version": "1.0.0",
  "build": 100,
  "minimumSystemVersion": "14.0",
  "url": "https://github.com/the-wilful-youth/Keyloom/releases/download/v1.0.0/Keyloom-1.0.0.zip",
  "sha256": "<64 lowercase hex of the ZIP>",
  "size": 2930875,
  "releaseNotes": "…",
  "publishedAt": "2027-01-15T12:00:00Z",
  "expiresAt": "2027-04-15T12:00:00Z"
}
```

`expiresAt` is optional, and older builds ignore it. `manifest.json.sig` contains the base64 of the raw 64-byte Ed25519 signature over the exact bytes of `manifest.json`. Don't reformat the file after signing.

## In-app install

One prompt offers **Install and Relaunch** for a found update (a manual check) or one the daily check already downloaded; that click downloads if needed, verifies and installs (`UpdateInstaller`). A copy that can't replace itself (step 1's location checks) gets **Download** instead, which reveals the file in Finder:

1. Refused up front, falling back to Show in Finder with the manual steps, when the running copy is not an `.app`, runs from `/Volumes/…` or an `AppTranslocation` path, its folder isn't writable by the user, the artifact isn't a ZIP, or a snippet has unsaved changes (checked before anything changes on disk, so a cancelled quit can't leave a replaced app running).
2. `ditto -x -k` unpacks the 0400 ZIP inside the same private directory. The archive must hold exactly one `Keyloom.app` (not a symlink) whose `CFBundleIdentifier` equals the running app's and whose `KeyloomVersion` equals the signed manifest's version.
3. **Signer pin:** the new app must pass the running app's designated requirement, and its nested agent the installed agent's, with strict validation of all architectures and nested code. Both requirements must name a certificate, so ad-hoc and development builds always fall back to the manual path. A leaked update key alone therefore can't install anything; it also needs the code-signing key.
4. The new app is moved next to the old one under a hidden temporary name, the old app goes to the Trash, and the new one is renamed into place. If that rename fails, the old app is moved back.
5. A detached `/bin/sh` waits for the app's pid to exit and runs `open` on the installed path (passed as an argument, never interpolated); the app then terminates. The first launch re-registers the agent and restarts an old one (`recoverFromVersionMismatch`), as after a manual upgrade.

**Check on real builds (opt-in, no publishing):** with two release-signed builds, N as an app and N+1 as its `package-dist.sh` ZIP:

```sh
KEYLOOM_E2E_CURRENT_APP=/path/to/N/Keyloom.app KEYLOOM_E2E_NEW_ZIP=/path/to/Keyloom-<N+1>.zip \
  Scripts/test.sh --filter UpdateInstallerE2ETests
```

It copies N into a temporary folder (the original is never touched), installs N+1 with the real signer pin and checks the result still verifies, then confirms a tampered copy and an ad-hoc re-signed copy are refused. Without both variables the suite is skipped. Relaunch and the agent restart are not covered.

The downloaded file carries no quarantine attribute, so Gatekeeper doesn't show "Open Anyway" for an in-app install; the signer pin in step 3 replaces that first-launch approval, which the user already gave to the same certificate.

## Threat model

| Attacker | Protected? |
|---|---|
| Compromised download host, mirror, CDN or GitHub release asset swap (without the key) | **Yes.** A changed manifest fails the signature, and a changed ZIP fails SHA-256/size |
| Network attacker | **Yes.** HTTPS (ATS defaults) plus the signature. The signature still holds if TLS is broken |
| Replay of an older, validly signed manifest to hide a newer (security) release | **Yes, after the first check:** rejected once a newer manifest was seen on this Mac (`staleManifest`). Downgrades are never offered |
| Freeze: keep serving the latest manifest *at some point in time* forever | **Only with `expiresAt`.** Without it, a frozen manifest is indistinguishable from "no new release". Recommendation: set `expiresAt` to about 90 days and re-sign a fresh manifest (new `publishedAt`) before it lapses |
| First check on a new install (empty floor) | Trust on first use: any validly signed manifest is accepted. That can't be worse than the build the user installed by hand |
| Prerelease pushed to stable users | **Yes.** Ignored unless opted in |
| Holder of the private key | **No.** They can sign anything. See *Revocation* |
| Malware already running as the user | **No.** It can modify `Keyloom.app`, the UserDefaults floor or the downloaded file before the user opens it. Same-user attackers are outside this design (docs/security/threat-model.md) |
| Malicious code in a correctly signed release (compromised build machine or source) | **No.** Signing proves origin, not safety |
| Gatekeeper/notarisation guarantees | **None.** Not notarised. Users see "Open Anyway" |

## Producing the key (maintainer, once)

Done on 2026-12-07; the public key in `Packaging/update-public-key.txt` is `ISyX3cFZ7SkGMeh4fJbLNwNRNOMb5LMGOlRcuWH3KaI=`. The full ceremony, including the release certificate, is in [release-process.md](release-process.md#key-ceremony-once). The production key pair is separate from any test key and is generated **only by the maintainer**. No script or agent generates it. Recommended ceremony: generate the key straight onto an encrypted volume, so the private key never sits unencrypted on the internal disk.

```sh
# 1. Encrypted container (hdiutil asks for a passphrase; store that passphrase in your password manager, NOT with the image)
hdiutil create -size 20m -fs APFS -encryption AES-256 -volname KeyloomKeys ~/KeyloomKeys.dmg
hdiutil attach ~/KeyloomKeys.dmg
# 2. Key pair, from the repository root
swift Scripts/release-sign-manifest.swift --generate-key /Volumes/KeyloomKeys/update-key
# 3. Note the printed "public key:" line, then detach
hdiutil detach /Volumes/KeyloomKeys
```

A plain directory such as `~/KeyloomReleaseKeys` also works with the script, but it leaves the key unencrypted at rest (only FileVault protects it). Before the first real run, `Scripts/update-signing-selftest.sh` should pass.

- The target directory must be **outside every git work tree**. The script resolves symlinks and `..`, refuses the Keyloom repo, refuses any directory with a `.git` above it, and also asks `git rev-parse --is-inside-work-tree` (read-only). It must either not exist yet (it's then created 0700) or be yours with mode 0700.
- It writes `keyloom-update-private-key.b64` (created exclusively with `O_CREAT|O_EXCL|O_NOFOLLOW`, mode 0600 set with `fchmod`, so the umask doesn't matter) and `keyloom-update-public-key.b64`. It never overwrites an existing key.
- The key comes from CryptoKit's `Curve25519.Signing.PrivateKey()` (system CSPRNG).
- The script prints **only** the paths and the **public** key. No code path prints, logs or copies the private key. Error messages name paths, never contents (checked by `Scripts/release-selftest.sh`).
- Don't put the directory in iCloud Drive, Dropbox or another synced folder. `.gitignore` also ignores `*.keyloom-key`, `keyloom-update-private*`, `update-private-key*` and `*private-key*.b64` as a second line of defence.

### Installing the public key

1. In `Packaging/update-public-key.txt`, the first non-comment line is the `public key:` line the script printed (the same text as `keyloom-update-public-key.b64`). Keep the comment lines.
2. Commit that file yourself. `Scripts/bundle-app.sh` copies it to `Keyloom.app/Contents/Resources/update-public-key.txt`, which is where `UpdateChecker` reads it (never from Application Support or the environment).
3. Builds made **before** this change stay `unverifiable` forever and only offer the releases page.

### Backup

- Make **two offline, encrypted copies**: copy `KeyloomKeys.dmg` to two USB drives (or two APFS-encrypted USB volumes), kept in different places and away from the Mac. The **passphrase is stored separately** from both copies (password manager, or paper in a third place). A copy plus its passphrase in one place is one theft away from a leak.
- Delete `~/KeyloomKeys.dmg` from the Mac afterwards if you don't sign often. Attach a USB copy for each release instead.
- Also record the public key (it isn't secret) with the backups, so you can tell which key a copy belongs to.
- Test a backup once: sign a throwaway manifest with the restored copy in a temp directory and compare the printed public key.

### Recovery (key lost, not compromised)

Consequence: **no more verified updates** for every build carrying the lost key. Those installs never see a newer release in-app (a manifest signed by any other key fails as `badSignature`), and their users must download the next release manually. No new manifest can be signed for existing installs. Generate a new key, put its public key in `Packaging/update-public-key.txt`, and publish the next release with a release note and website/README notice that users must **download it manually** (checksum from `SHA256SUMS.txt`). After that, in-app checks work again for users on the new build.

### Rotation (planned)

1. Generate the new key in a new directory.
2. Release N is still signed with the **old** key, but its bundle already carries the **new** public key in `update-public-key.txt`.
3. Keep signing with the old key until most users run release N or later (the overlap). Users on older builds can still verify manifests signed with the old key.
4. From release N+1 on, sign with the new key. Users who skipped release N must install manually once.
5. Destroy the old key and all its backups when the overlap ends.

This is the only rotation path the code supports: the new key reaches users **only inside a release that is itself verified with the old key** (the public key is read from the app bundle, never from the manifest, Application Support or the environment), and the user installs that release by hand like any update. The verifier accepts exactly one key per build. Accepting two keys in one build isn't implemented, so the overlap comes from the release sequence above.

### Revocation (key compromised)

There is no online revocation, and none is possible without a server Keyloom doesn't have. Be honest with users:

1. Publish a security advisory (GitHub Security Advisory, README and release notes) stating the date and the compromised public key.
2. Generate a new key and ship a release with the new public key. Users must **reinstall manually** from GitHub Releases or the website and verify `SHA256SUMS.txt`.
3. Until users reinstall, the attacker can sign manifests that existing installs accept. The replay floor and expiry don't help against a key holder. The user still has to choose Download and replace the app by hand, and Gatekeeper still shows the non-notarised prompt, which limits but doesn't prevent abuse.

## Self-test (disposable key)

`Scripts/update-signing-selftest.sh [WORK_DIR]` (default `/private/tmp/claude-<uid>/keyloom-upd`, wiped each run, must be under `/private/tmp`) generates two throwaway key pairs and a tiny test ZIP, writes manifests with the script, signs them with `release-sign-manifest.swift`, then runs `Tests/KeyloomUpdateTests/SelftestFixtureTests.swift` (skipped unless `KEYLOOM_UPD_SELFTEST_DIR` is set) against the public `KeyloomUpdate` API. It checks: valid signature accepted, offered, artifact verified; another key's signature and a bit-flipped signature rejected; tampered `version`/`size`/`sha256` rejected; same-size tampered ZIP rejected (checksum); ZIP longer than the declared size, and a signed manifest declaring the wrong size, rejected; replayed older manifest rejected after the newer one was recorded; downgrade not offered; expired manifest rejected; `1.0.0-beta.1` ignored without opt-in, offered with it, superseded by `1.0.0`. Size enforcement *during* the download is covered separately by `Tests/KeyloomUpdateTests/UpdateDownloadTests.swift` (oversized stream aborted early, declared-size mismatch, cancellation cleanup). It leaves `WORK_DIR/manifest.json` + `.sig` as a signed test manifest. These are never published and never in the repo. The production key isn't involved. Delete `WORK_DIR` when done.

## Versions, builds and the beta channel

- There's **no `channel` field**. The channel is derived from `version`: a SemVer prerelease (`1.0.0-beta.1`) is the `prerelease` channel, anything else is `stable`. Unknown JSON keys are ignored, so adding `"channel"` would have no effect.
- `version` is compared with SemVer precedence (`1.0.0-beta.1 < 1.0.0-beta.2 < 1.0.0-rc.1 < 1.0.0`). `build` is decoded but not compared (see the open P3 below). Still, keep it equal to `CFBundleVersion` and monotonic.
- The running version is the Info.plist key `KeyloomVersion` (SemVer, e.g. `1.0.0-beta.1`), falling back to `CFBundleShortVersionString` (numeric, `1.0.0`). `package-app.sh` refuses a build whose `KeyloomVersion` core differs from `CFBundleShortVersionString`.
- Betas are published as GitHub **pre-releases**, never as normal releases (decision: maintainer, 2026-12-07). Beta builds find them through the API (*Channels*); stable builds never see them.

For v1.0.0-beta.1: Info.plist `KeyloomVersion = 1.0.0-beta.1`, `CFBundleShortVersionString = 1.0.0`, `CFBundleVersion = 15`; manifest `"version": "1.0.0-beta.1"`, `"build": 15`, no channel field; tag `v1.0.0-beta.1`.

## Signing a release manifest (per release)

0. Attach the key volume (`hdiutil attach` a USB copy of `KeyloomKeys.dmg`), and detach it after step 3.
1. Bump the version in `Configuration/Keyloom-Info.plist`, then run `Scripts/package-app.sh` and `Scripts/package-dist.sh`. The second script prints the ZIP's SHA-256 and size.
2. Write `manifest.json` (format above): set `publishedAt` to now (UTC) and optionally `expiresAt`.
3. Sign it:
   `swift Scripts/release-sign-manifest.swift --key /Volumes/KeyloomKeys/update-key/keyloom-update-private-key.b64 --manifest manifest.json`
   The script refuses keys that are symlinks, not owned by you, readable or writable by group/others, or inside a git work tree. It validates the manifest (https, hex, size, ISO 8601 dates, `publishedAt` not in the future, `expiresAt` after `publishedAt` and in the future), signs, self-verifies and writes `manifest.json.sig`. Check that the public key it prints matches `Packaging/update-public-key.txt`.
4. Upload the ZIP, DMG, `SHA256SUMS.txt`, `manifest.json` and `manifest.json.sig` to the GitHub Release (that's the maintainer's job; no script uploads anything). Asset names are exact, one manifest pair **per release**, and the tag (`v<version>`) must equal the manifest's `version`.
5. Optionally update the Homebrew tap: `Scripts/release-homebrew-cask.sh <version> Keyloom-<version>.zip` (Packaging/homebrew-tap/README.md).

Publishing a **beta** (same steps, plus):
- `KeyloomVersion` and the manifest `version` carry the suffix (`1.0.0-beta.2`), the tag is `v1.0.0-beta.2`, and the manifest `url` points into that tag's download path.
- Create the GitHub release with **"Set as a pre-release"** checked, attach the five assets, then publish it (a draft is invisible to the checker). Never mark it "latest".
- Check: the API lists it with `"prerelease": true` and both manifest assets; a stable build still reports "up to date".
- The final `1.0.0` is a normal release; beta users are then offered it automatically.

To re-sign before an expiry: write the same manifest with a new `publishedAt` and `expiresAt`, sign it, and replace the two manifest assets.

## Security review of the update path

Reviewed 2026-12-06; UP-10 added with the GitHub Releases discovery.

Classes: P0 critical security/data loss · P1 release-blocking · P2 significant · P3 polish.

| ID | Class | Finding | Fix | Regression test |
|---|---|---|---|---|
| UP-1 | P1 | No replay/freeze protection (SECURITY_REVIEW D-UP-1): a stale, validly signed manifest could be served indefinitely to hide a security release | `UpdatePolicy` with a per-channel `(version, publishedAt)` floor persisted by `UpdateChecker`, plus optional `expiresAt` | `policyRejectsReplayedOlderManifest`, `policyRejectsExpiredManifest`, `replayedOlderManifestIsRejectedAfterANewerOneWasSeen`, `expiredManifestIsRejected` |
| UP-2 | P2 | Prereleases were offered to stable users (D-UP-4) | Prerelease channel ignored unless `updateIncludePrereleases`; separate floors per channel | `policySeparatesPrereleaseChannel`, `prereleasesNeedOptIn` |
| UP-3 | P2 | Key generation: `FileManager.createFile(…, attributes: 0600)` writes the file before applying the mode (brief umask-dependent exposure); check-then-create race; symlinks followed; existing world-readable directory accepted; only this repo refused, not other git work trees (e.g. a dotfiles repo in `~`); public key file overwritable | `open(O_CREAT\|O_EXCL\|O_NOFOLLOW)` + `fchmod` + `fsync`; directory created 0700 or required to be 0700 and owned; realpath + `.git` walk-up + `git rev-parse`; exclusive public key write | `Scripts/release-selftest.sh` (umask 000, repo, symlink into the repo, foreign work tree, 0755 directory, no overwrite) |
| UP-4 | P2 | Signing accepted a symlinked key, a key owned by someone else or a key inside a git work tree (mode check only, via the path) | `O_NOFOLLOW` open, `fstat` regular file + owner + mode, work-tree refusal | selftest: 0644 key, symlinked key |
| UP-5 | P3 | `verifyArtifact` stat'ed the path, then opened it (TOCTOU, D-UP-3); the verified file stayed writable | Size and hash from one descriptor, bytes-read check; file set to 0400 after verification; the verified file is the one revealed | `hashAndSizeMismatch`, `downloadIsVerifiedSafelyNamedAndReadOnly` |
| UP-6 | P3 | Downloaded file named from the manifest URL's last path component (`..` would escape the private directory; only exploitable by the key holder); SemVer prerelease identifiers allowed `/`, spaces and non-ASCII | Name `Keyloom-<SemVer>.zip`/`.dmg`; identifiers restricted to `[0-9A-Za-z-]`, non-empty | `downloadIsVerifiedSafelyNamedAndReadOnly`, `prereleaseIdentifiersAreStrict` |
| UP-7 | P3 | `isHexDigit` accepted full-width digits (failed closed) | ASCII check in the verifier and the script | `nonASCIIHexRejected` |
| UP-8 | P3 | A manifest with a future `publishedAt` would raise the floor and block later legitimate manifests | Script refuses `publishedAt` > now + 1 day | selftest (expired/invalid dates) |
| UP-10 | P2 | Beta builds could never see betas (`releases/latest` skips GitHub pre-releases) | API discovery with channel rules; manifest version must equal the tag; asset hosts allowlisted; newest release without a manifest reported, not skipped | `UpdateChannelTests.swift` (13 tests) |
| UP-9 | P3 | Placeholder-key builds must never touch the network | Already correct; covered again through a real bundle layout | `updateCheckerNeverFetchesWithThePlaceholderKey`, `publicKeyIsReadFromTheBundleResources` |

Open, not fixed (reported):
- **P2 (residual, design):** freeze protection depends on the maintainer using `expiresAt`. The first check after install is trust on first use.
- **P3:** `build` isn't compared monotonically (D-UP-2, partial). Version and `publishedAt` cover the practical cases.
- **P3:** Swift can't reliably zero the private key in memory. The script is short-lived.
- **P3:** The existing `updateCheckerVerifiesSignatureVersionAndArtifact` test (Tests/KeyloomAppModelTests/WorkflowAndDataTests.swift) builds `UpdateChecker` with `UserDefaults.standard`, so it now writes the floor into the test host's defaults. It should pass an isolated suite, as UpdateCheckerSecurityTests does.
- **P3:** No UI for the prerelease opt-in.
- Checking the unpacked app's code requirement after download (D-UP-3, second half) doesn't apply: Keyloom never unpacks or installs. The user opens the ZIP.

## Renewing the manifest before it expires

Every published manifest carries `expiresAt` (90 days after signing). Once it passes, installed apps reject that manifest as `expired` and show no update. The current release's manifest (1.3.0) expires **2027-03-26** (22:40 UTC). Renew it at least two weeks earlier, or replace it with a newer release:

1. Attach the key image: `hdiutil attach ~/KeyloomKeys.dmg` (or a USB copy), then confirm `/Volumes/KeyloomKeys`.
2. Copy the published `manifest.json` from the release, and update **only** `publishedAt` (now) and `expiresAt` (now + 90 days). Leave `version`, `build`, `url`, `sha256` and `size` unchanged; the ZIP isn't rebuilt.
3. Sign: `swift Scripts/release-sign-manifest.swift --key /Volumes/KeyloomKeys/update-key/keyloom-update-private-key.b64 --manifest manifest.json`. Check that the printed public key equals `Packaging/update-public-key.txt`.
4. Detach: `hdiutil detach /Volumes/KeyloomKeys`.
5. On the GitHub release, replace the `manifest.json` and `manifest.json.sig` assets with the new pair; same names, same tag.

A renewed manifest with a newer `publishedAt` raises installed apps' replay floor. Never re-sign an older manifest with an earlier `publishedAt`, because apps that have seen the newer one reject it.
