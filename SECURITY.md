# Security policy

Keyloom is a local-first macOS text expander. Its background agent holds the **Input Monitoring** and **PostEvent** permissions, so it can see and type keystrokes. We treat security bugs in Keyloom as serious, and we welcome reports.

## Supported versions

Keyloom is in public beta. Only the latest beta (or, later, the latest release) and the `main` branch get security fixes. There are no backports: please update.

| Version | Supported |
|---|---|
| latest published release (currently 1.3.0) / `main` | ✅ |
| older releases, betas and release candidates (including the pre-beta.1 1.0.0 candidates), 0.x builds | ❌ |

## Reporting a vulnerability

**Please don't open a public issue for security problems.**

Use **GitHub private vulnerability reporting**: open the repository's **Security** tab → **Report a vulnerability**, or go directly to <https://github.com/the-wilful-youth/Keyloom/security/advisories/new>. The report is visible only to you and the maintainers. There is no security email address.

Please include:
- the Keyloom version or commit, the macOS version and the Mac model (Apple Silicon or Intel);
- how Keyloom was installed: downloaded release, Homebrew, or built from source, and with which signing (ad-hoc, self-signed, Developer ID);
- steps to reproduce, the impact you expect, and a proof of concept if you have one;
- whether the issue is already public or being exploited.

Don't include other people's personal data, or real secrets from your own snippets, in the report.

## What to expect

These are goals, not guarantees. This is a small volunteer project.

- Acknowledgement within **7 days**.
- A first assessment (accepted, needs more information, or out of scope) within **14 days**.
- A fix or mitigation as soon as practical for the severity. We'll agree a disclosure date with you, by default **within 90 days** of the report, or sooner once a fix ships.
- Credit in the release notes and advisory if you want it.

Please give us a reasonable chance to fix the issue before you disclose it publicly. Don't access data that isn't yours, don't degrade other people's systems, and only test against installations you own. We won't pursue or support legal action against good-faith research that follows this policy.

## Scope

In scope: code in this repository and the release artifacts built from it.
- **KeyloomAgent:** the keystroke tap, the typing buffer, insertion, template evaluation, XPC listener, and the files it creates.
- **Keyloom.app, the `keyloom` CLI** and their storage, import/export, backup/restore, sync, and update verification.
- **Packaging and signing scripts, launchd plists**, and the update manifest format.

Examples of what we especially want to hear about:
- Any way for code that doesn't hold Input Monitoring to obtain keystrokes through Keyloom, for example by injecting into or impersonating the agent.
- Keystrokes or snippet content ending up in logs, files, the network, or any IPC reply.
- XPC or notification handling that lets an unauthorized process control the agent or receive expanded text.
- Text typed into the wrong window, or erased from the wrong place, in a way an attacker can trigger.
- Crafted archives, imports, backups, sync bundles or templates that run code, escape limits, or corrupt data.
- Weaknesses in the sync encryption or update signature checks.

Out of scope (see [threat-model.md](docs/security/threat-model.md) §6 for the reasoning):
- Attacks that need root or admin rights, a disabled SIP, MDM or configuration profiles.
- Malware already running as the same user reading or modifying Keyloom's files. The database isn't encrypted at rest; this is documented. Reports about **privilege gain** through Keyloom (e.g. inheriting its TCC grants) are in scope.
- Other apps that hold Input Monitoring or Accessibility.
- Gatekeeper warnings on unsigned or ad-hoc builds. They are expected and documented in [installation.md](docs/user-guide/installation.md).
- Vulnerabilities in macOS itself. Please report those to Apple.
- Social engineering of the maintainer, and physical access to an unlocked Mac.

## Signing, updates and network use

These facts describe the code in this repository; check them against the release notes of the build you run.

- **Code signing.** Public releases are signed with one persistent, self-signed certificate, "Keyloom Release" (SHA-1 `BE887DBF11D6AF665CC040DA89B184375A27048A`; [release-process.md](docs/development/release-process.md)). They are **not notarised**, and macOS requires explicit approval of the first launch ("Open Anyway"). Other Macs don't trust the certificate automatically, so the signature identifies builds made with the same key, not a verified developer. Ad-hoc-signed builds are unsupported. Its private key is kept in a separate, locked keychain and an encrypted offline backup. The update-manifest public key is `ISyX3cFZ7SkGMeh4fJbLNwNRNOMb5LMGOlRcuWH3KaI=`. Every build has the hardened runtime and no entitlements. The local development identity (`Scripts/dev-signing-cert.sh`) has its key only in the developer's login keychain, never in the repository, and `package-dist.sh` refuses to package an app signed with it.
- **Downloads.** Each release lists SHA-256 checksums (`SHA256SUMS.txt`); see [installation.md](docs/user-guide/installation.md).
- **Updates.** The app (never the agent or CLI) checks when you click **Check for Updates**, and once a day while it's open unless **Check for updates automatically** is off (Settings → About). A check lists releases through the GitHub Releases API (`api.github.com`, unauthenticated; drafts ignored; beta builds see pre-releases, stable builds don't; nothing equal or older is offered), fetches the newest eligible release's `manifest.json` and its detached Ed25519 signature over HTTPS from GitHub, verifies the signature with the public key bundled in the app before decoding, requires the signed version to equal the release tag, and applies expiry, replay and channel rules. A found update is downloaded and its size and SHA-256 checked. Nothing is installed without your click: **Install and Relaunch** verifies that the new app has the expected identifier and version and is signed by the same certificate as the installed copy, replaces it and moves the old version to the Trash. With a missing or invalid bundled key the app makes no request and only opens the releases page. Key handling and the manifest format: [updates.md](docs/development/updates.md).
- **Network.** The update check above is the only network code (`URLSession` in `UpdateChecker`, app only; hosts `api.github.com`, `github.com` and GitHub's download redirects). The background agent has no network code. Sync exchanges encrypted files through a folder you choose; Keyloom itself opens no network connection for it. No accounts, analytics or telemetry.

## Security documentation

- [threat-model.md](docs/security/threat-model.md): assets, trust boundaries, threats and residual risks.
- [security-review.md](docs/security/security-review.md): review findings and their status.
- [permissions.md](docs/user-guide/permissions.md): what each macOS permission is used for.
- [privacy.md](docs/user-guide/privacy.md): what Keyloom observes, stores and sends.
- [code-signing.md](docs/development/code-signing.md): development signing and why one stable identity is needed.
- [release-process.md](docs/development/release-process.md): the release certificate, key ceremony and packaging.
- [updates.md](docs/development/updates.md): the update signature scheme and key handling.
