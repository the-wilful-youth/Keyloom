# Security policy

Keyloom is a local-first macOS text expander. Its background agent holds the **Input Monitoring** and **PostEvent** permissions, so it can see and type keystrokes. We treat security bugs in Keyloom as serious, and we welcome reports.

## Supported versions

Keyloom is **pre-1.0**. Only the latest release, and the `main` branch, get security fixes. Older pre-releases don't get backports: please update.

| Version | Supported |
|---|---|
| latest 0.x release / `main` | ✅ |
| older 0.x releases | ❌ |

When 1.0 ships, this table will list which minor versions get fixes.

## Reporting a vulnerability

**Please don't open a public issue for security problems.**

- **GitHub private vulnerability reporting**, if it is enabled for this repository: go to the repository's **Security** tab → **Report a vulnerability**.
- Or email **`<SECURITY CONTACT: maintainer to fill in>`**. If you want to encrypt the report, ask for a key in your first message.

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

Out of scope (see `docs/THREAT_MODEL.md` §6 for the reasoning):
- Attacks that need root or admin rights, a disabled SIP, MDM or configuration profiles.
- Malware already running as the same user reading or modifying Keyloom's files. The database isn't encrypted at rest; this is documented. Reports about **privilege gain** through Keyloom (e.g. inheriting its TCC grants) are in scope.
- Other apps that hold Input Monitoring or Accessibility.
- Gatekeeper warnings on unsigned or ad-hoc builds. They are expected and documented in `docs/DISTRIBUTION.md`.
- Vulnerabilities in macOS itself. Please report those to Apple.
- Social engineering of the maintainer, and physical access to an unlocked Mac.

## Security documentation

- `docs/THREAT_MODEL.md`: assets, trust boundaries, threats and residual risks.
- `docs/SECURITY_REVIEW.md`: source-level review findings and their status.
- `docs/PERMISSIONS.md`: what each macOS permission is used for.
