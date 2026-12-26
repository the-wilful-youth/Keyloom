<div align="center">

<img src="macos/Resources/AppIcon.png" width="112" height="112" alt="Keyloom app icon" />

# Keyloom

**A few keys. Endless possibilities.**

Native, local-first text expansion for macOS.

[![Release](https://img.shields.io/github/v/release/the-wilful-youth/Keyloom?style=flat-square&color=2ea44f)](https://github.com/the-wilful-youth/Keyloom/releases/latest)
[![macOS](https://img.shields.io/badge/macOS-14.0%2B-000000?style=flat-square&logo=apple&logoColor=white)](macos/docs/user-guide/installation.md)
[![Swift](https://img.shields.io/badge/Swift-5.10%2B-F05138?style=flat-square&logo=swift&logoColor=white)](macos/docs/development/building.md)
[![Build](https://img.shields.io/github/actions/workflow/status/the-wilful-youth/Keyloom/build.yml?branch=main&style=flat-square&label=build)](https://github.com/the-wilful-youth/Keyloom/actions/workflows/build.yml)
[![License](https://img.shields.io/badge/license-Apache%202.0-blue?style=flat-square)](LICENSE)

[**Download**](https://github.com/the-wilful-youth/Keyloom/releases/latest) · [Install](macos/docs/user-guide/installation.md) · [User guide](macos/docs/user-guide/usage.md) · [Documentation](macos/docs/README.md) · [Changelog](macos/CHANGELOG.md)

</div>

---

Type `;sig` and it becomes your signature, in any app. Keyloom turns short abbreviations into text, dynamic templates and fill-in forms. A small background agent recognises your shortcuts and types the expansion, while everything you type stays on your Mac.

- **Private by design:** the agent has no network code, keeps at most the last 66 typed characters in memory and never stores what you type.
- **Native:** Swift, SwiftUI and AppKit. No Electron, no third-party dependencies.
- **Free and open source:** Apache 2.0, no account, no server, no telemetry.

> [!NOTE]
> **Keyloom 1.2.0** is the current release ([release notes](macos/docs/releases/1.2.0.md)). It is signed with the project's own certificate but **not notarised by Apple**, so macOS asks you to approve the first launch. Runtime verification so far covers macOS 27.3 on Apple silicon; Intel Macs are untested. Back up your snippets before upgrading — and if you use sync, update every Mac to 1.2.0 before setting a sync password.

## Platforms

| Platform | Folder | Status |
|---|---|---|
| macOS 14+ | [`macos/`](macos/) | Released |
| Linux | [`linux/`](linux/) | 0.1.0-alpha.1 in preparation, not yet tested on real distributions |
| Windows | [`windows/`](windows/) | Planned |

Every platform implements the same encrypted [sync format](docs/sync-format.md), so your snippets can follow you between them. Everything below is about the macOS app.

## Contents

[Platforms](#platforms) · [Features](#features) · [How it works](#how-it-works) · [Installation](#installation) · [Permissions](#permissions) · [Quick start](#quick-start) · [Updates](#updates) · [Privacy and security](#privacy-and-security) · [Performance](#performance) · [Building from source](#building-from-source) · [Documentation](#documentation) · [Contributing](#contributing)

## Features

| | |
|---|---|
| **Snippets** | Immediate or delimiter-triggered expansion (after a space or punctuation), folders, search, enable/disable, pause, per-app exclusions |
| **Templates** | Dates and times with offsets, shifts and time zones; variables; persistent counters; clipboard; cursor placement; nested snippets; conditionals; Decimal maths and number formatting; loops. No code evaluation, shell or file access ([template language](macos/docs/user-guide/templates.md)) |
| **Forms** | Text, multiline, number, select, radio, checkbox, multi-select, date and time fields, with conditional visibility and validation ([workflows](macos/docs/user-guide/workflows.md)) |
| **Import and export** | Keyloom JSON, CSV/TSV, Espanso and macOS Text Replacements ([migration](macos/docs/user-guide/migration.md)) |
| **Backups** | Verified backups and restore, plus optional daily or weekly automatic backups to a folder you choose |
| **Command line** | The bundled `keyloom` CLI manages snippets, templates, import/export, backups and the background agent |
| **Interface** | Three-column library, inspector, System/Light/Dark appearance, three densities, Liquid Glass on macOS 26 |
| **Sync** *(experimental)* | End-to-end encrypted sync with a sync password, either by signing in with Google Drive (or OneDrive when configured) or through a shared folder (iCloud Drive, Google Drive, OneDrive, Dropbox). App-only; agent and CLI stay network-free ([sync](macos/docs/user-guide/sync.md), [cloud-sync](macos/docs/development/cloud-sync.md)) |

## How it works

```
 ┌───────────────────────── your Mac ──────────────────────────┐
 │                                                             │
 │  Keyloom Agent (always on, no network)    Keyloom.app       │
 │  ├─ listen-only keyboard event tap        ├─ library, editor│
 │  ├─ typing buffer: ≤ 66 chars, RAM only   ├─ settings       │
 │  └─ types the expansion                   └─ updates, sync  │
 │            │          ▲  XPC (signature-pinned)  │          │
 │            ▼          └──────────────────────────┘          │
 │      SQLite library  ◀──── keyloom CLI                      │
 │                                                             │
 └─────────────────────────────────────────────────────────────┘
```

The agent is a separate signed helper started by launchd, so expansion keeps working when the app is closed. It never touches the network; updates and sync run only in the app. Details: [architecture](macos/docs/development/architecture.md) and [background agent](macos/docs/development/background-agent.md).

## Installation

1. Download `Keyloom-<version>.dmg` (or `.zip`) and `SHA256SUMS.txt` from [GitHub Releases](https://github.com/the-wilful-youth/Keyloom/releases/latest) and verify the download:

   ```sh
   shasum -a 256 -c SHA256SUMS.txt --ignore-missing
   ```

2. Drag **Keyloom.app** to `/Applications` and open it.
3. When macOS warns about an unidentified developer, click **Done** (not Move to Trash), then go to **System Settings → Privacy & Security → Open Anyway**. Never disable Gatekeeper.

Releases are signed with the self-signed **Keyloom Release** certificate (SHA-1 `BE887DBF11D6AF665CC040DA89B184375A27048A`). One stable signature keeps your permissions and the background agent working across upgrades; ad-hoc-signed builds are unsupported. Upgrading, rolling back and uninstalling: [installation guide](macos/docs/user-guide/installation.md).

## Permissions

Only the background helper, **Keyloom Agent**, needs permissions. Keyloom.app itself needs none.

| Permission | Used to |
|---|---|
| **Input Monitoring** | recognise your shortcuts |
| **Text expansion** (posting keyboard events): *System & App Protection Override* on macOS 27.3+, *Device Control and Data Access* on 27.0–27.2, *Accessibility* before 27 | type the expansion |

Keyloom shows a single permission screen: click **Allow Access**, drag the **Keyloom Agent** tile into the System Settings list (or add it with **+**) and switch it on. Keyloom notices the change by itself. macOS 27.3 shows no prompt for these permissions, so this manual step is expected ([permissions](macos/docs/user-guide/permissions.md)).

## Quick start

1. Click **New Snippet**, enter the shortcut `;sig` and the text `Best regards, Alex`, then **Save**.
2. Type `;sig` in any text field.
3. Try a template that numbers your invoices:

   ```text
   Reference INV-{date:yyyy}-{counter:invoice|4}
   ```

The same from Terminal:

```sh
KEYLOOM=/Applications/Keyloom.app/Contents/MacOS/keyloom
"$KEYLOOM" add --shortcut ';addr' --name Address --content '123 Example Street'
"$KEYLOOM" list
printf '%s' 'INV-{date:yyyy}-{counter:invoice|4}' > /tmp/keyloom-template.txt
"$KEYLOOM" template check --file /tmp/keyloom-template.txt
```

More in the [user guide](macos/docs/user-guide/usage.md).

## Updates

**Check for Updates…** (Keyloom menu, menu bar or Settings → About) finds the release on GitHub, verifies a manifest signed with the project's Ed25519 key and downloads it, checking size and SHA-256. Keyloom also checks once a day in the background unless you turn off **Check for updates automatically** (Settings → About): when it finds an update it downloads and verifies it quietly, then asks once, the next time Keyloom is in front. Nothing is installed without your click.

**Install and Relaunch** replaces the app in place after verifying that the update is signed by the same certificate as your installed copy, and moves the old version to the Trash (Put Back rolls back). After updating, the first launch shows a **What's New** window (also under **Help → What's New in Keyloom**). See [updates](macos/docs/development/updates.md#in-app-install).

## Privacy and security

- Keystrokes are matched in memory and never written to disk or logs. Secure Input (password fields) is respected.
- The agent has no network code; it accepts XPC connections only from Keyloom signed with the same certificate.
- Templates can't run code, open files or reach the network.
- Sync and backups are end-to-end encrypted with AES-GCM under a key unlocked by a sync password you choose; sensitive variables are excluded from sync and from backups unless you choose otherwise. If you turn on sign-in sync, Keyloom connects only to Google Drive's hidden app folder or OneDrive's `Apps/Keyloom` folder with encrypted files they can't read.
- Updates are verified with Ed25519 signatures, with replay and downgrade protection.

Read more in [privacy](macos/docs/user-guide/privacy.md), the [threat model](macos/docs/security/threat-model.md) and the [security review](macos/docs/security/security-review.md).

## Performance

Measured with 1,000 snippets on an Apple M1 running macOS 27.3 ([benchmarks](macos/docs/development/benchmarks.md)):

| Metric | Budget | Measured |
|---|---|---|
| Expansion success | 100 % | 1,000 / 1,000 |
| Expansion latency | p95 < 20 ms | p95 8.76 ms on the beta.1 candidate; 11.55 ms on build 23 (on battery) |
| Agent idle CPU / wakeups | < 0.1 % / 0 | 0.000 % / 0 over 60 s |
| Agent memory | < 10 MiB | 4.9–7.4 MB |
| Leaks | 0 | 0 in Keyloom code |

Later builds haven't been re-benchmarked; the benchmark page lists every run and its conditions.

## Building from source

Requires macOS 14 or later and Xcode or the Command Line Tools (Swift 5.10+). No paid Apple Developer membership is needed.

```sh
git clone https://github.com/the-wilful-youth/Keyloom.git && cd Keyloom/macos
swift build                                            # all targets
Scripts/test.sh                                        # unit tests (Swift Testing)
Scripts/test-cli.sh                                    # CLI end-to-end checks
Scripts/dev-signing-cert.sh                            # once: free local signing identity
Scripts/package-app.sh --out ~/Desktop/keyloom-build   # signed Keyloom.app
```

Sign local builds with the local identity: ad-hoc builds lose their permissions on every rebuild. See [building](macos/docs/development/building.md) and [code signing](macos/docs/development/code-signing.md).

<details>
<summary><b>Project layout (macOS)</b></summary>

| Module | Role |
|---|---|
| `KeyloomCore` | Matching engine, snippet rules, safety checks (pure Swift) |
| `KeyloomTemplates` | Template parser, validator and evaluator |
| `KeyloomStorage` | SQLite storage on the system library, migrations, backups |
| `KeyloomSync` | Encrypted sync engine and folder transport (CryptoKit) |
| `KeyloomCloud` | OAuth 2.0 + PKCE sign-in, Google Drive and OneDrive transports (app only) |
| `KeyloomMigration` | Importers for CSV/TSV, Espanso and macOS Text Replacements |
| `KeyloomUpdate` | Signed update manifests and version policy |
| `KeyloomIPC` | App ↔ agent XPC protocol and code-signature checks |
| `KeyloomService` | Login item and launchd control |
| `KeyloomAppModel` | App state and logic (unit-tested) |
| `KeyloomApp` | SwiftUI and AppKit interface |
| `KeyloomAgent` | Background agent with the event tap |
| `KeyloomCLI` | The `keyloom` command |

</details>

## Documentation

| | |
|---|---|
| **Users** | [Installation](macos/docs/user-guide/installation.md) · [Permissions](macos/docs/user-guide/permissions.md) · [Usage](macos/docs/user-guide/usage.md) · [Templates](macos/docs/user-guide/templates.md) · [Workflows](macos/docs/user-guide/workflows.md) · [Migration](macos/docs/user-guide/migration.md) · [Sync](macos/docs/user-guide/sync.md) · [Troubleshooting](macos/docs/user-guide/troubleshooting.md) · [Privacy](macos/docs/user-guide/privacy.md) · [Compatibility](macos/docs/user-guide/compatibility.md) |
| **Developers** | [Architecture](macos/docs/development/architecture.md) · [Building](macos/docs/development/building.md) · [Testing](macos/docs/development/testing.md) · [Design system](macos/docs/development/design-system.md) · [Updates](macos/docs/development/updates.md) · [Release process](macos/docs/development/release-process.md) |
| **Security** | [Threat model](macos/docs/security/threat-model.md) · [Security review](macos/docs/security/security-review.md) · [Security policy](SECURITY.md) |

Full index: [docs/README.md](macos/docs/README.md).

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md) first. Bug and app-compatibility reports go to [GitHub Issues](https://github.com/the-wilful-youth/Keyloom/issues).

**Security issues:** please report them privately through [GitHub private vulnerability reporting](https://github.com/the-wilful-youth/Keyloom/security/advisories/new), never in a public issue. See [SECURITY.md](SECURITY.md).

## License

Keyloom is released under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attributions.
