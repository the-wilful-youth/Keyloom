<div align="center">

<img src="Resources/AppIcon.png" width="96" height="96" alt="Keyloom icon" />

# Keyloom

**A fast, native, local-first text expander for macOS.**  
Type `;sig` to insert your signature, or build dynamic templates with dates, counters, calculations, and interactive forms.

![macOS 14+](https://img.shields.io/badge/macOS-14%2B-000000?style=flat-square&logo=apple)
![Swift 5.10+](https://img.shields.io/badge/Swift-5.10%2B-F05138?style=flat-square&logo=swift&logoColor=white)
![Zero Dependencies](https://img.shields.io/badge/dependencies-0-2ea44f?style=flat-square)
![License Apache-2.0](https://img.shields.io/badge/license-Apache%202.0-blue?style=flat-square)
![Status Beta](https://img.shields.io/badge/status-1.0.0--beta.1%20(unreleased)-orange?style=flat-square)

[Install](#-install-a-release) · [Build from Source](#-build-from-source) · [Features](#-features) · [Architecture](#-architecture) · [Docs](#-documentation)

</div>

---

> [!NOTE]
> **Public beta (`1.0.0-beta.1`, unreleased).** Runtime-validated on one machine (`macOS 27.3` build `26C5056a`, Apple M1 `MacBookAir10,1`) with a development-signed build: `1,000 / 1,000` expansions in TextEdit (`p95 8.8 ms`, `7.4 MB` footprint at 1k snippets), `0.000%` idle CPU / `0` wakeups over `60 s` (`4.9 MB` launchd-managed), and `368/368` unit + `210/210` CLI checks passing. Release-signed validation awaits the maintainer's [key ceremony](docs/KEY_CEREMONY.md). Read the [release notes](docs/RELEASE_NOTES_1.0.0-beta.1.md) before installing.

## Why Keyloom?

- **Tiny & Quiet:** A listen-only `CGEventTap` + `O(distinct lengths)` hash matcher keeps idle CPU at `0.000%` with zero idle wakeups and sub-10 ms expansion latency.
- **Privacy by Architecture:** Keystrokes stay in a bounded RAM buffer (`≤ 66` chars) inside `KeyloomAgent`, which has **no networking code** and never links `KeyloomSync` or `AppKit`.
- **Powerful Templates & Forms:** Insert formatted dates/times with offsets and time zones, atomic counters, clipboard text, cursor placement, `Decimal` math, conditionals, `each` loops, and interactive form prompts.
- **Zero Dependencies:** Pure SwiftPM, Apple system frameworks (`CoreGraphics`, `SwiftUI`, `ServiceManagement`, `CryptoKit`), and system `libsqlite3`.

---

## ✨ Features

| Feature | What it does |
|---|---|
| **Text Snippets** | Expand shortcuts immediately or after a delimiter. Organize with folders, search the library, pause expansion, or exclude specific apps. |
| **Dynamic Templates** | Insert dates/times (offsets & zones), variables, persistent counters, clipboard content, random values, UUIDs, nested snippets, and `{cursor}` placement. |
| **Interactive Forms** | Prompt for text, multiline, numbers, selects, radios, checkboxes, multi-selects, dates, or times at expansion time with `if=` / `requiredif=` logic and `Decimal` calculations. |
| **Encrypted Folder Sync** | Optional end-to-end encrypted sync (AES-GCM + HKDF) via any shared folder (iCloud Drive, Syncthing, Dropbox) while the app is open. No server, no account. |
| **Import & Backup** | Import Keyloom JSON, CSV/TSV, Espanso YAML, or macOS Text Replacements. Export selectively or create/restore full backups. |
| **Command Line (`keyloom`)** | Scriptable CLI for managing snippets, folders, variables, counters, exclusions, templates, backups, sync, and agent lifecycle. |

### Quick Example

Choose **Dynamic template** in the snippet editor:

```text
Reference INV-{date:yyyy}-{counter:invoice|4}
```

Or manage snippets from Terminal after installing `Keyloom.app` in `/Applications`:

```sh
KEYLOOM=/Applications/Keyloom.app/Contents/MacOS/keyloom
"$KEYLOOM" add --shortcut ';addr' --name Address --content '123 Example Street'
"$KEYLOOM" list
"$KEYLOOM" --help
```

---

## 📦 Install a Release

Download the ZIP or DMG from [GitHub Releases](https://github.com/the-wilful-youth/Keyloom/releases) and follow the [installation guide](docs/INSTALL.md).

> [!IMPORTANT]
> Keyloom is **not notarised** and is signed with a self-signed release certificate that macOS does not trust automatically. Approve the first launch via **System Settings → Privacy & Security → Open Anyway**. Ad-hoc-signed builds are unsupported.

| System | Status |
|---|---|
| `macOS 27.3 (26C5056a)`, Apple M1 (`MacBookAir10,1`) | **Validated** (dev-signed build) |
| `macOS 14.0+`, other Apple Silicon Macs | Expected, untested (`14.0` minimum) |
| Intel Macs | Untested |

---

## 🛠 Build from Source

Requires **macOS 14+** and Xcode or Command Line Tools with **Swift 5.10+**.

Create a free local signing identity once (kept in your login keychain) and build `Keyloom.app`:

```sh
Scripts/dev-signing-cert.sh
Scripts/package-app.sh --out "$HOME/Desktop/keyloom-build"
```

1. Move `Keyloom.app` to `/Applications` and open it.
2. Follow onboarding to grant **Input Monitoring** and **Post keyboard events** to **KeyloomAgent**.
3. Create a snippet with shortcut `;sig` and content `Best regards, Alex`, save it, and type `;sig` in TextEdit.

Without a stable local certificate, builds are ad-hoc signed: every rebuild resets TCC permissions and prevents background agent repair after updates ([signing guide](docs/SIGNING.md)).

---

## 🏗 Architecture

```text
┌────────────────────── user GUI session ───────────────────────┐
│                                                               │
│  KeyloomAgent (LaunchAgent, always on)       Keyloom.app       │
│  ├─ CGEventTap (listen-only)                 (menu bar / UI)  │
│  ├─ TypingBuffer (≤ 66 chars, RAM only)      ├─ SwiftUI 3-col │
│  ├─ ShortcutIndex (immutable snapshot)       ├─ form window   │
│  ├─ Template eval (cached ASTs)              ├─ onboarding    │
│  ├─ Inserter (CGEvent keys)                  ├─ SQLite writer │
│  ├─ SQLite (reads; counters only write)      ├─ folder sync   │
│  └─ XPC listener (code-sign checked) ◄──XPC──┤ update check   │
│        no network, no AppKit                 └─ examples      │
│                                                               │
│  keyloom CLI ──XPC/notify──► agent (status/pause/reload)      │
│                          └─ SQLite writer for CLI & import    │
└───────────────────────────────────────────────────────────────┘
        ~/Library/Application Support/Keyloom/keyloom.sqlite3
```

<details>
<summary><strong>13 SwiftPM Targets (zero third-party dependencies)</strong></summary>

| Target | Responsibility |
|---|---|
| `KeyloomCore` | Pure Foundation logic: `ShortcutIndex`, `TypingBuffer`, `KeystrokeEngine`, `InsertionContext`, `AppExclusions`, `PendingForm`, `Snippet` rules, `InstanceLock` |
| `KeyloomTemplates` | Lexer, parser, validator, evaluator, interactive `TemplateField`s, `Decimal` math, `each` loops, bundled workflow examples |
| `KeyloomStorage` | System `libsqlite3` wrapper, schema v3 migrations, folders, variables, counters, exclusions, backup/restore, sync journal & conflicts |
| `KeyloomSync` | Encrypted folder sync (`SyncEngine`, `FolderTransport`, AES-GCM, HKDF key epochs, `SyncKeyStore`) — never linked by the agent |
| `KeyloomMigration` | Importers for Keyloom JSON, CSV/TSV, Espanso YAML subset, and macOS Text Replacements |
| `KeyloomUpdate` | Ed25519-signed update manifest verification and SemVer channel comparison |
| `KeyloomService` | `SMAppService` and `launchctl` lifecycle management |
| `KeyloomIPC` | Code-sign-checked `NSXPCConnection` protocols (`AgentXPC`, `InteractiveXPC`) |
| `KeyloomAppModel` | Unit-tested non-UI app state (library, editor, form sessions, sync coordinator, update checker) |
| `KeyloomApp` | SwiftUI views, menu bar, onboarding, settings, and form window |
| `KeyloomAgent` | Background LaunchAgent (no AppKit, SwiftUI, ServiceManagement, or networking) |
| `keyloom` | Bundled CLI tool (`Sources/KeyloomCLI`) |
| `KeyloomBench` | Black-box benchmark harness (`Benchmarks/KeyloomBench`, not shipped) |

</details>

---

## 🔒 Privacy, Security & Compatibility

- **Local-First Storage:** Snippets live in `~/Library/Application Support/Keyloom/keyloom.sqlite3` with owner-only (`0600`) permissions, unencrypted by Keyloom. Optional folder sync encrypts exchanged bundles end-to-end.
- **Context Safety:** Respects macOS Secure Input, pauses during IME composition, resets buffers on sleep/wake, screen lock, focus change, and app switches, and honors per-app exclusions.
- **Plain-Text Insertion:** Expansions use synthetic `CGEvent` keystrokes. Chat clients and terminals may treat `\n` as send/execute — see the [compatibility matrix](docs/COMPATIBILITY.md) and [troubleshooting guide](docs/TROUBLESHOOTING.md).

### Known Limitations (`1.0.0-beta.1`)

- Background agent upgrades rely on undocumented macOS `launchd` reconciliation behavior (tested on `macOS 27.3` only; [background items](docs/BACKGROUND_ITEMS.md)).
- The 30-minute idle stability test is outstanding on the beta candidate (idle CPU was measured over `60 s`).
- **Check for Updates** is manual-only and opens GitHub Releases until the release update key is generated ([updates](docs/UPDATES.md)).
- Only TextEdit has been runtime-tested; other apps, Escape form cancellation, typed form values, logout/login, and uninstall flows remain in the [validation backlog](docs/VALIDATION_BACKLOG.md).

---

## 🧪 Development

```sh
swift build
Scripts/test.sh       # Swift Testing unit suites
Scripts/test-cli.sh   # CLI integration checks
```

See [CONTRIBUTING.md](CONTRIBUTING.md), [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md), and [docs/BENCHMARKS.md](docs/BENCHMARKS.md).

---

## 📚 Documentation

| Guides & Reference | Operations, Security & Release |
|---|---|
| [User Guide](docs/USER_GUIDE.md) | [Architecture](ARCHITECTURE.md) |
| [Template Language](docs/TEMPLATE_LANGUAGE.md) | [Privacy Policy](docs/PRIVACY.md) · [Security](SECURITY.md) |
| [Form Workflows](docs/WORKFLOWS.md) | [Threat Model](docs/THREAT_MODEL.md) · [Security Audit](docs/SECURITY_AUDIT.md) |
| [Migration & Import](docs/MIGRATION.md) | [Signing](docs/SIGNING.md) · [Release Signing](docs/RELEASE_SIGNING.md) |
| [Encrypted Folder Sync](docs/SYNC.md) | [Benchmarks](docs/BENCHMARKS.md) · [Validation Backlog](docs/VALIDATION_BACKLOG.md) |
| [Permissions](docs/PERMISSIONS.md) · [Troubleshooting](docs/TROUBLESHOOTING.md) | [Changelog](CHANGELOG.md) · [Release Checklist](docs/RELEASE_CHECKLIST.md) |

---

## 📄 License

[Apache License 2.0](LICENSE) · [Attribution](NOTICE)  
Found a bug? [Open an issue](https://github.com/the-wilful-youth/Keyloom/issues). For security issues, see [SECURITY.md](SECURITY.md).
