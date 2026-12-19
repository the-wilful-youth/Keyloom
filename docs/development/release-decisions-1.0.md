# 1.0.0 release decisions and preparation (DRAFT)

**Draft, 2026-12-19, prepared from a read-only review. Nothing here changes a decision or authorises a step.** **Applied 2026-12-19 at the maintainer's request:** the source is
now `1.0.0`, build 25; rc.1 (build 24) was never built or published, so S0–S6 run once, on build 25.

## 1. Distribution and notarisation

**Current documented decision:** releases are not notarised; no paid Apple Developer Program membership, by project
policy ([release-process.md](release-process.md), [code-signing.md](code-signing.md)). Notarisation is therefore **not
performed** by maintainer decision; it is neither passed nor "not applicable".

| | A. Developer ID + notarisation | B. Mac App Store | C. Self-signed + Gatekeeper disclosure (current) |
|---|---|---|---|
| Prerequisites | Apple Developer Program, $99/year (<https://developer.apple.com/programs/>; regional pricing and fee waivers not checked) | same membership plus App Store Connect | none |
| Install | notarised, stapled download opens after the standard download confirmation (Apple Platform Security, Gatekeeper) | App Store install | "can't verify" alert → Done → System Settings → Privacy & Security → **Open Anyway**; on macOS 15+ the Control-click Open shortcut no longer bypasses Gatekeeper (<https://developer.apple.com/news/?id=saqachfa>) |
| Security | Apple malware scan; certificate and notarisation can be revoked | App Review and sandbox | no scan; a leaked self-signed key can't be revoked; integrity from SHA256SUMS and the Ed25519 manifest |
| Permissions on switch | certificate change alters the designated requirement **once for every user**: re-grant; background-item repair after a certificate change untested | Apple distribution certificate: same re-grant | stable: grants kept across upgrades 9→10 and 14→15 (measured, one Mac) |
| Changes | `release-sign.sh` signs by SHA-1, so `bundle-app.sh` never adds `--timestamp` (it checks for a `Developer ID` name): fix before any Developer ID build; replace the pinned leaf in `Packaging/release-signing-sha1.txt`; import the Apple certificate into the release keychain; docs. `package-dist.sh` already notarises and staples with `NOTARY_PROFILE`; the XPC peer check already supports a Team ID (`AgentXPC.swift:52-55`) | sandbox, container migration, removing the self-updater (guideline 2.4.5(vii) forbids other update mechanisms), CLI and agent redesign; `CGEventPost` is sandbox-compatible per Apple DTS but has been rejected in review | none |
| Schedule | S0 redone; a new approved upgrade/re-grant test | not compatible with 1.0.0 | none |

**Recommendation (decision is the maintainer's):** keep C for 1.0.0, the only option with measured upgrade evidence
and no re-grant churn. If A is wanted later, switch at a major version, fix the `--timestamp` gap first and plan an
approved upgrade and re-grant test. Sources not fully read: Apple's notarisation, SMAppService and sandboxed-helper
documentation pages; statements resting on them are inferences.

## 2. 1.0.0 change map (applied 2026-12-19, except results that need S0–S6)

**Build number:** `CFBundleVersion` is a monotonic integer raised for each new candidate build (15 beta.1, 21→22
beta.2, 23 beta.3 draft, 24 rc.1; [updates.md](updates.md): keep it monotonic). `KeyloomVersion` lives in the
Info.plist, so 1.0.0 needs a new build: **25** (or the next free number if an rc.2 is cut first).

| File | Change |
|---|---|
| `Configuration/Keyloom-Info.plist`, `Configuration/KeyloomAgent-Info.plist` | `CFBundleVersion` 24 → 25; `KeyloomVersion` `1.0.0-rc.1` → `1.0.0` (`CFBundleShortVersionString` stays `1.0.0`) |
| `CHANGELOG.md` | new `[1.0.0] — <date> (build 25)` section; rc.1 heading gets its real status; compare links |
| `README.md` | badge and Download link to `v1.0.0`; status note from S5 results; install file names `Keyloom-1.0.0.*`; benchmark paragraph from S4 |
| `SECURITY.md` | supported: latest release (1.0.0) and `main`; betas and release candidates unsupported |
| `docs/README.md` | add the 1.0.0 notes; rc.1 status |
| `docs/user-guide/installation.md`, `troubleshooting.md`, `compatibility.md`, `usage.md` | status lines and supported-systems tables from S5 |
| `docs/releases/1.0.0.md` | new, from the draft below, with every placeholder replaced by recorded results |
| GitHub release | `v1.0.0` must be a **normal** release marked latest, not a pre-release: a stable build skips pre-releases by default (`UpdateChecker.swift:100-101`, `:161`) |
| Not changed | `Package.swift` (no version), CLI (`version` reads `KeyloomVersion`), tests (no pinned version), packaging scripts and the Homebrew cask (version from the plist / filled at publish time), `release-process.md` |

**Behaviour change:** a 1.0.0 build stops seeing pre-releases unless `updateIncludePrereleases` is set; beta.2 and rc.1
builds see 1.0.0 as the newest release. **S0 and S6 must be re-run on the build-25 artifacts** (new CDHashes; the rc.1
DMG inspection doesn't carry over); S1–S5 results carry over only if no code changed after rc.1.

## 3. Draft release notes for 1.0.0

```markdown
# Keyloom 1.0.0

> DRAFT — not built, signed, tested or published. Replace every <PLACEHOLDER> with a recorded result from
> docs/development/testing.md before publication.

1.0.0 (build 25) is the first stable release of Keyloom. It contains everything in 1.0.0-rc.1 (build 24)<, plus …>.
Upgrade from 1.0.0-beta.2 (build 22)<, or from 1.0.0-rc.1 if published>.

## Before you install
- Not notarised (maintainer decision: no paid Apple Developer Program membership). Approve the first launch in System
  Settings → Privacy & Security → Open Anyway (on macOS 15 and later the only way). Never disable Gatekeeper.
- Self-signed release certificate "Keyloom Release" (SHA-1 BE887DBF11D6AF665CC040DA89B184375A27048A); it can't be
  revoked. Compare the download with SHA256SUMS.txt. Ad-hoc-signed builds are unsupported.
- Updates: Check for Updates verifies an Ed25519-signed manifest; a stable build is offered stable releases only.
- Permissions unchanged: Keyloom Agent needs Input Monitoring and permission to post keyboard events.

## Supported systems
| System | Status |
|---|---|
| macOS 14 / 15 / 26 (<version, build, Mac>) | <S5 results> |
| macOS 27.3, Apple M1 | <S1–S4, S6 results for build 25> |
| Intel Macs | <decision> |

## Scope of 1.0
- Sync is not part of the supported 1.0 scope (experimental; not tested with real providers).
- Text stays literal in Keyloom's own fields. Edit-menu substitution changes may be reset when the text view is rebuilt
  and last at most until the application quits. <V-08 result>

## What was verified (build 25)
| Session | Result |
|---|---|
| S0 signing (commit, Authority, leaf ×3, CDHashes) | <result> |
| Scripts/test.sh, Scripts/test-cli.sh on the release commit | <counts> |
| S1 TE-01 | <result> |
| S2 V-28 (17 rows), V-08 | <result> |
| S3 lifecycle and data | <results or accepted limitations> |
| S4 V-14 idle, V-15 100k | <results> |
| S5 macOS 14 / 15 / 26 | <results> |
| S6 DMG, artifact identity, manifest VALID, clean install, upgrade, live update check | <results> |
| Plain-expansion p95 (ceiling 20 ms) | <result, or "build 23: 11.55 ms"> |

## Known limitations
<carry from rc.1; remove only items closed above>
```
