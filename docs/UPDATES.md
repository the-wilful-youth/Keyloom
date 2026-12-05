# Updates: signed manifests, keys and threat model

Keyloom has its own update signing: an **Ed25519 signature over a JSON manifest**, and the manifest pins the **SHA-256 and size** of the release ZIP. This is **not** Apple code signing and **not** notarisation. Release builds are ad-hoc code-signed and not notarised (docs/DISTRIBUTION.md), so Gatekeeper's "Open Anyway" step and the permission re-grant after each update still apply. The update signature only answers one question: "did the holder of Keyloom's update key publish this manifest, and is this ZIP the one it names?"

## Architecture

| Piece | Where | Role |
|---|---|---|
| `UpdateVerifier` | `Sources/KeyloomUpdate` (Foundation + CryptoKit, no networking) | parses the public key file, verifies the detached signature over the exact manifest bytes **before** decoding, validates fields (https URL, ASCII 64-hex SHA-256, size > 0, strict SemVer), and hashes the downloaded file through one open descriptor |
| `UpdatePolicy` | same module, pure logic | expiry, replay/rollback floor per channel, prerelease opt-in, "newer than running" decision |
| `UpdateChecker` | `Sources/KeyloomAppModel/UpdateChecker.swift` | network access only when the user clicks **Check for Updates** and **Download**. Loads the public key from `Bundle.main` (`Contents/Resources/update-public-key.txt`) and persists the floor in UserDefaults (`updateLastAcceptedManifest`). Downloads into a private 0700 temporary directory, verifies that exact file, makes it read-only (0400) and reveals it in Finder |
| `Scripts/release-sign-manifest.swift` | maintainer machine | key generation and manifest signing |
| `Scripts/release-selftest.sh` | maintainer machine | regression checks of the signing script with disposable keys |

The agent has no network code and isn't involved. Keyloom never installs anything: the user replaces the app by hand (docs/INSTALL.md).

### Check flow

1. With the `PLACEHOLDER` key (or an invalid one), the state is `unverifiable`. **No network request is made**, and the app offers only **Open Releases Page**.
2. Fetch `manifest.json` (≤ 1 MiB) and `manifest.json.sig` (≤ 4 KiB) from `…/releases/latest/download/`.
3. Verify the signature, then decode and validate the fields. Nothing is trusted before the signature check.
4. `UpdatePolicy.evaluate`, in this order:
   - `expiresAt` set and not in the future → **reject** (`expired`).
   - Prerelease version (`1.2.0-beta.1`) and the user hasn't opted in → ignore it. It isn't recorded either, so it can't poison the stable floor.
   - `publishedAt` older than the newest manifest accepted before **on the same channel** → **reject** (`staleManifest`).
   - Otherwise record `(version, publishedAt)` if it is newer than the stored floor, and offer the update only if `version` > the running version (SemVer precedence). Equal or older versions give "up to date".
5. Check `minimumSystemVersion` against the running macOS.
6. On **Download**: the ZIP goes into `$TMPDIR/Keyloom-update-<uuid>/` (0700) and is named `Keyloom-<validated version>.zip`, never after the URL's last path component. Size and SHA-256 are computed from one file descriptor. A mismatch deletes the directory. A match makes the file 0400, and that file is the one revealed in Finder.

Opting into prereleases (there is no UI yet): `defaults write com.keyloom.app updateIncludePrereleases -bool true`.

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
| Malware already running as the user | **No.** It can modify `Keyloom.app`, the UserDefaults floor or the downloaded file before the user opens it. Same-user attackers are outside this design (docs/THREAT_MODEL.md) |
| Malicious code in a correctly signed release (compromised build machine or source) | **No.** Signing proves origin, not safety |
| Gatekeeper/notarisation guarantees | **None.** Not notarised. Users see "Open Anyway" |

## Producing the key (maintainer, once)

Run this from the repository root, on the machine where you sign releases:

```sh
swift Scripts/release-sign-manifest.swift --generate-key ~/KeyloomReleaseKeys
```

- The target directory must be **outside every git work tree**. The script resolves symlinks and `..`, refuses the Keyloom repo, refuses any directory with a `.git` above it, and also asks `git rev-parse --is-inside-work-tree` (read-only). It must either not exist yet (it's then created 0700) or be yours with mode 0700.
- It writes `keyloom-update-private-key.b64` (created exclusively with `O_CREAT|O_EXCL|O_NOFOLLOW`, mode 0600 set with `fchmod`, so the umask doesn't matter) and `keyloom-update-public-key.b64`. It never overwrites an existing key.
- The key comes from CryptoKit's `Curve25519.Signing.PrivateKey()` (system CSPRNG).
- The script prints **only** the paths and the **public** key. No code path prints, logs or copies the private key. Error messages name paths, never contents (checked by `Scripts/release-selftest.sh`).
- Don't put the directory in iCloud Drive, Dropbox or another synced folder. `.gitignore` also ignores `*.keyloom-key`, `keyloom-update-private*`, `update-private-key*` and `*private-key*.b64` as a second line of defence.

### Replace the placeholder public key

1. Open `Packaging/update-public-key.txt` and replace the line `PLACEHOLDER` with the `public key:` line the script printed (the same text as `keyloom-update-public-key.b64`). Keep the comment lines.
2. Commit that file yourself. `Scripts/bundle-app.sh` copies it to `Keyloom.app/Contents/Resources/update-public-key.txt`, which is where `UpdateChecker` reads it (never from Application Support or the environment).
3. Builds made **before** this change stay `unverifiable` forever and only offer the releases page.

### Backup

- Make **two offline copies** of `keyloom-update-private-key.b64`: for example, one on an encrypted USB volume (APFS encrypted or an encrypted disk image) stored apart from the Mac, and one in a password manager as a secure note or attachment.
- Also record the public key (it isn't secret) with the backups, so you can tell which key a copy belongs to.
- Test a backup once: sign a throwaway manifest with the restored copy in a temp directory and compare the printed public key.

### Recovery (key lost, not compromised)

No new manifest can be signed for existing installs. Generate a new key, put its public key in `Packaging/update-public-key.txt`, and publish the next release with a release note and website/README notice that users must **download it manually** (checksum from `SHA256SUMS.txt`). After that, in-app checks work again for users on the new build.

### Rotation (planned)

1. Generate the new key in a new directory.
2. Release N is still signed with the **old** key, but its bundle already carries the **new** public key in `update-public-key.txt`.
3. Keep signing with the old key until most users run release N or later (the overlap). Users on older builds can still verify manifests signed with the old key.
4. From release N+1 on, sign with the new key. Users who skipped release N must install manually once.
5. Destroy the old key and all its backups when the overlap ends.

The verifier accepts exactly one key per build. Accepting two keys in one build isn't implemented, so the overlap comes from the release sequence above.

### Revocation (key compromised)

There is no online revocation, and none is possible without a server Keyloom doesn't have. Be honest with users:

1. Publish a security advisory (GitHub Security Advisory, README and release notes) stating the date and the compromised public key.
2. Generate a new key and ship a release with the new public key. Users must **reinstall manually** from GitHub Releases or the website and verify `SHA256SUMS.txt`.
3. Until users reinstall, the attacker can sign manifests that existing installs accept. The replay floor and expiry don't help against a key holder. The user still has to choose Download and replace the app by hand, and Gatekeeper still shows the non-notarised prompt, which limits but doesn't prevent abuse.

## Signing a release manifest (per release)

1. Bump the version in `Configuration/Keyloom-Info.plist`, then run `Scripts/package-app.sh` and `Scripts/package-dist.sh`. The second script prints the ZIP's SHA-256 and size.
2. Write `manifest.json` (format above): set `publishedAt` to now (UTC) and optionally `expiresAt`.
3. Sign it:
   `swift Scripts/release-sign-manifest.swift --key ~/KeyloomReleaseKeys/keyloom-update-private-key.b64 --manifest manifest.json`
   The script refuses keys that are symlinks, not owned by you, readable or writable by group/others, or inside a git work tree. It validates the manifest (https, hex, size, ISO 8601 dates, `publishedAt` not in the future, `expiresAt` after `publishedAt` and in the future), signs, self-verifies and writes `manifest.json.sig`. Check that the public key it prints matches `Packaging/update-public-key.txt`.
4. Upload the ZIP, DMG, `SHA256SUMS.txt`, `manifest.json` and `manifest.json.sig` to the GitHub Release (that's the maintainer's job; no script uploads anything).
5. Optionally update the Homebrew tap: `Scripts/release-homebrew-cask.sh <version> Keyloom-<version>.zip` (Packaging/homebrew-tap/README.md).

To re-sign before an expiry: write the same manifest with a new `publishedAt` and `expiresAt`, sign it, and replace the two manifest assets.

## Security review of the update path (Phase 10, agent P, 2026-12-06)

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
| UP-9 | P3 | Placeholder-key builds must never touch the network | Already correct; covered again through a real bundle layout | `updateCheckerNeverFetchesWithThePlaceholderKey`, `publicKeyIsReadFromTheBundleResources` |

Open, not fixed (reported):
- **P2 (residual, design):** freeze protection depends on the maintainer using `expiresAt`. The first check after install is trust on first use.
- **P3:** `build` isn't compared monotonically (D-UP-2, partial). Version and `publishedAt` cover the practical cases.
- **P3:** Swift can't reliably zero the private key in memory. The script is short-lived.
- **P3:** The existing `updateCheckerVerifiesSignatureVersionAndArtifact` test (Tests/KeyloomAppModelTests/WorkflowAndDataTests.swift, owner B) builds `UpdateChecker` with `UserDefaults.standard`, so it now writes the floor into the test host's defaults. It should pass an isolated suite, as UpdateCheckerSecurityTests does.
- **P3:** No UI for the prerelease opt-in (owner B).
- Checking the unpacked app's code requirement after download (D-UP-3, second half) doesn't apply: Keyloom never unpacks or installs. The user opens the ZIP.
