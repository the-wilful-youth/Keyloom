# keyloom-update

Port of `macos/Sources/KeyloomUpdate` (manifest verification, version policy, capped downloads) plus the release
discovery half of the Mac's `UpdateChecker` and the Linux manifest extension. No networking: callers pass bytes, a
`Read` body or a fetch closure. Trust model, threat model, key ceremony and rotation are the Mac's:
[`macos/docs/development/updates.md`](../../../macos/docs/development/updates.md). Same Ed25519 key
(`update-public-key.txt`, kept identical to `macos/Packaging/update-public-key.txt` by a test).

## Linux releases

- Tagged **`linux-v<version>`** (for example `linux-v0.1.0`, `linux-v0.1.0-alpha.1`). Discovery
  (`newest_eligible_release`) reads `GET https://api.github.com/repos/the-wilful-youth/Keyloom/releases?per_page=30&page=N`
  (at most 5 pages) and considers only those tags. Mac (`v…`) and other tags are skipped. Drafts are always skipped.
  Stable builds see only releases that aren't marked pre-release and whose version has no prerelease suffix.
- Each release carries exactly `manifest.json` and `manifest.json.sig`. Their `browser_download_url` must be `https` on
  `github.com` or `objects.githubusercontent.com`, with no port and no user info.
- `manifest.json.sig` is the base64 of the raw 64-byte Ed25519 signature over the **exact bytes** of `manifest.json`.
  Nothing in the manifest is read before the signature checks out. The signed `version` must equal the tag's version
  (`ReleaseError::VersionMismatch`). `UpdatePolicy` then applies expiry, the per-channel replay floor, the prerelease
  opt-in and "newer than running", exactly as on macOS.

## Manifest

The Mac fields, all still required (the top-level `url`/`sha256`/`size` describe the default artifact, which should be
the x86_64 tarball), plus `artifacts`:

```json
{
  "version": "0.2.0",
  "build": 2,
  "minimumSystemVersion": "0",
  "url": "https://github.com/the-wilful-youth/Keyloom/releases/download/linux-v0.2.0/keyloom-0.2.0-x86_64.tar.gz",
  "sha256": "<64 hex>",
  "size": 4123456,
  "releaseNotes": "…",
  "publishedAt": "2027-01-15T12:00:00Z",
  "expiresAt": "2027-04-15T12:00:00Z",
  "artifacts": [
    { "format": "deb",    "arch": "x86_64",  "url": "https://github.com/…/linux-v0.2.0/keyloom_0.2.0_amd64.deb",        "sha256": "<64 hex>", "size": 3999999 },
    { "format": "deb",    "arch": "aarch64", "url": "https://github.com/…/linux-v0.2.0/keyloom_0.2.0_arm64.deb",        "sha256": "<64 hex>", "size": 3888888 },
    { "format": "rpm",    "arch": "x86_64",  "url": "https://github.com/…/linux-v0.2.0/keyloom-0.2.0-1.x86_64.rpm",     "sha256": "<64 hex>", "size": 4011111 },
    { "format": "rpm",    "arch": "aarch64", "url": "https://github.com/…/linux-v0.2.0/keyloom-0.2.0-1.aarch64.rpm",    "sha256": "<64 hex>", "size": 3900000 },
    { "format": "tar.gz", "arch": "x86_64",  "url": "https://github.com/…/linux-v0.2.0/keyloom-0.2.0-x86_64.tar.gz",    "sha256": "<64 hex>", "size": 4123456 },
    { "format": "tar.gz", "arch": "aarch64", "url": "https://github.com/…/linux-v0.2.0/keyloom-0.2.0-aarch64.tar.gz",   "sha256": "<64 hex>", "size": 4000000 }
  ]
}
```

| Field | Rule |
|---|---|
| `version` | strict SemVer, equal to the tag (`linux-v0.2.0` → `0.2.0`). A prerelease version is the prerelease channel |
| `minimumSystemVersion` | required for format compatibility; ignored on Linux (write `"0"`) |
| `url`, `sha256`, `size` | `https`; 64 ASCII hex digits; > 0 |
| `expiresAt` | optional; refused at or after this instant |
| `artifacts[].format` | `deb`, `rpm` or `tar.gz` |
| `artifacts[].arch` | `x86_64` or `aarch64` (Rust's `std::env::consts::ARCH` names) |
| `artifacts[].url`, `sha256`, `size` | same rules as the top-level fields (`InsecureUrl` / `MalformedManifest`) |

At most one artifact per (format, arch). Unknown formats or architectures (a newer manifest) are accepted but never
chosen, so older clients keep working. The Mac app ignores `artifacts` (unknown keys are ignored there).

## Choosing the artifact

`UpdateManifest::artifact_for_this_system()` uses `Arch::current()` and `PackageFormat::detect(command_exists)`:
dpkg + apt → `deb`, rpm + dnf or zypper → `rpm`, otherwise `tar.gz`. Callers that know Keyloom was installed from the
tarball use `artifact(Arch::current(), PackageFormat::TarGz)` instead. `None` means the release has no build for this
system: show the releases page.

## Downloading

`UpdateVerifier::receive_artifact(body, file, artifact, cancelled)` creates `file` exclusively (0600, never through an
existing file or symlink), stops at the first byte past the signed size (256 MiB hard cap), checks size and SHA-256
through one descriptor, and makes it 0400. Any failure or cancellation deletes the file. `UpdateDownload::collect`
caps release-list pages and the manifest (1 MiB) and the signature (4 KiB).
