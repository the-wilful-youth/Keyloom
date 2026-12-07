<div align="center">

<img src="Resources/AppIcon.png" width="104" height="104" alt="Keyloom" />

# Keyloom

### Native, local-first text expansion for macOS — fast, script-free, and private by architecture.

[![Release](https://img.shields.io/badge/release-v1.0.0--beta.1-orange?style=flat-square)](https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0-beta.1)
[![macOS](https://img.shields.io/badge/macOS-14.0%2B-000000?style=flat-square&logo=apple&logoColor=white)](docs/INSTALL.md)
[![Swift](https://img.shields.io/badge/Swift-5.10%2B-F05138?style=flat-square&logo=swift&logoColor=white)](Package.swift)
[![Dependencies](https://img.shields.io/badge/dependencies-zero-2ea44f?style=flat-square)](Package.swift)
[![License](https://img.shields.io/badge/license-Apache%202.0-blue?style=flat-square)](LICENSE)

[Download Beta](https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0-beta.1) · [Install Guide](docs/INSTALL.md) · [Build from Source](#-build-from-source) · [Template Language](docs/TEMPLATE_LANGUAGE.md) · [Architecture](#-architecture) · [Docs](#-documentation)

</div>

---

Keyloom expands short triggers like `;sig` into full snippets, dynamic templates, or interactive forms across macOS. Its background agent watches keystrokes via a listen-only `CGEventTap`, holds **zero network code**, and never links `AppKit` or sync libraries.

> [!NOTE]
> **Public Beta (`v1.0.0-beta.1`, build 15).** Runtime-validated on Apple M1 (`macOS 27.3`, build `26C5056a`). See the [release notes](docs/RELEASE_NOTES_1.0.0-beta.1.md) and [known limitations](#-known-limitations) before installing.

---

## Performance & Verification Snapshot

Measured on `MacBookAir10,1` (Apple M1, `macOS 27.3`) against a 1,000-snippet dataset unless noted otherwise. Targets are engineering budgets; measured values come from [docs/BENCHMARKS.md](docs/BENCHMARKS.md) and [CHANGELOG.md](CHANGELOG.md).

| Metric | Budget | Measured (`1.0.0-beta.1` / RC) | Scope & Notes |
| --- | --- | --- | --- |
| **Expansion accuracy** | `100%` | `1,000 / 1,000` | TextEdit stress run + `17 / 17` edge cases |
| **Expansion latency (p95)** | `< 20 ms` | `8.76 ms` | Direct-exec beta candidate (`7.64 ms` on RC) |
| **Idle CPU / wakeups** | `< 0.1%` / `0` | `0.000%` / `0` | Measured over `60 s` (launchd-managed; 30-min run pending) |
| **Memory footprint** | `< 10 MiB` at 1k | `4.9 MB` (launchd) · `7.4 MB` (1k stress) | `0` Keyloom leaks (`368 B` one-time in Apple `libxpc`) |
| **Automated checks** | `100%` pass | `391 / 391` unit · `210 / 210` CLI | `Scripts/test.sh` and `Scripts/test-cli.sh` |
| **Third-party deps** | `0` | `0` | SwiftPM + Apple system frameworks + `libsqlite3` |

---

## Key Capabilities

| Capability | Details |
| --- | --- |
| **Instant & Delimited Snippets** | Match immediately or on word-boundary delimiters. Organize into folders, search instantly, pause expansion, or exclude individual apps. |
| **Dynamic Template Engine** | Safe, sandboxed AST evaluator (no shell or filesystem access): dates/times with offsets & time zones, persistent counters, variables, clipboard, `{cursor}` placement, nested snippets, `Decimal` math, conditionals, and `each` loops. |
| **Interactive Forms** | Prompt at expansion time for text, multiline, numbers, selects, radios, checkboxes, multi-selects, dates, and times — with `if=` / `requiredif=` visibility and validation. |
| **End-to-End Encrypted Sync** | Optional folder-based sync (iCloud Drive, Syncthing, Dropbox) using AES-GCM + HKDF key epochs, recovery-code pairing, and `baseRevision` conflict resolution. No servers or accounts. |
| **Migration & Backups** | Import Keyloom JSON, CSV/TSV, Espanso YAML, and macOS Text Replacements. Export selectively or create/restore verified backups. |
| **First-Class CLI (`keyloom`)** | Manage snippets, folders, variables, counters, exclusions, templates, backups, sync, and the background agent from scripts or Terminal. |

### Template & CLI Examples

Create a dynamic template in the editor:

```text
Reference INV-{date:yyyy}-{counter:invoice|4}
```

Or manage your library from Terminal (with `Keyloom.app` installed in `/Applications`):

```sh
KEYLOOM=/Applications/Keyloom.app/Contents/MacOS/keyloom
"$KEYLOOM" add --shortcut ';addr' --name Address --content '123 Example Street'
"$KEYLOOM" list
"$KEYLOOM" template check 'INV-{date:yyyy}-{counter:invoice|4}'
```

---

## Installation

1. Download **`Keyloom-1.0.0-beta.1.dmg`** or **`Keyloom-1.0.0-beta.1.zip`** from [GitHub Releases](https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0-beta.1).
2. Verify the checksum against `SHA256SUMS.txt` and follow the [Installation Guide](docs/INSTALL.md).

> [!IMPORTANT]
> Keyloom is **not notarised** and is signed with a self-signed release certificate. On first launch, approve it via **System Settings → Privacy & Security → Open Anyway**. Ad-hoc-signed builds are unsupported.

| Platform | Status |
| --- | --- |
| `macOS 27.3 (26C5056a)` · Apple M1 | **Validated** (dev-signed build; release-signed validation pending) |
| `macOS 14.0+` · Apple Silicon | Expected, untested (`14.0` minimum) |
| Intel Macs | Untested |

---

## Build from Source

Requires **macOS 14.0+** and Xcode or Command Line Tools (**Swift 5.10+**).

Create a free local signing certificate once (stored in your login keychain) and assemble `Keyloom.app`:

```sh
Scripts/dev-signing-cert.sh
Scripts/package-app.sh --out "$HOME/Desktop/keyloom-build"
```

1. Move `Keyloom.app` to `/Applications` and launch it.
2. Complete onboarding to grant **Input Monitoring** and **Post keyboard events** to **KeyloomAgent**.
3. Create `;sig` → `Best regards, Alex`, save, and type `;sig` in TextEdit.

> [!TIP]
> Signing with `Scripts/dev-signing-cert.sh` preserves macOS TCC permissions and launchd background-agent registration across local rebuilds. Ad-hoc builds lose grants on every rebuild ([Signing Guide](docs/SIGNING.md)).

---

## Architecture

Keyloom isolates keystroke capture from networking, sync, and UI across separate processes and SwiftPM modules:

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

| Target | Responsibility | Linked by Agent |
| --- | --- | --- |
| `KeyloomCore` | `ShortcutIndex`, `TypingBuffer`, `KeystrokeEngine`, `InsertionContext`, `AppExclusions`, `PendingForm`, `Snippet` rules, `InstanceLock` | Yes |
| `KeyloomTemplates` | Lexer, parser, validator, evaluator, interactive `TemplateField`s, `Decimal` math, `each` loops, workflow examples | Yes |
| `KeyloomStorage` | System `libsqlite3` wrapper, schema v3 migrations, folders, variables, counters, exclusions, backup/restore, sync journal | Yes |
| `KeyloomIPC` | Code-sign-checked `NSXPCConnection` protocols (`AgentXPC`, `InteractiveXPC`) | Yes |
| `KeyloomSync` | Encrypted folder sync (`SyncEngine`, `FolderTransport`, AES-GCM, HKDF key epochs, `SyncKeyStore`) | **No** |
| `KeyloomMigration` | Importers for Keyloom JSON, CSV/TSV, Espanso YAML subset, and macOS Text Replacements | **No** |
| `KeyloomUpdate` | Ed25519-signed update manifest verification and SemVer channel comparison | **No** |
| `KeyloomService` | `SMAppService` and `launchctl` lifecycle management | **No** |
| `KeyloomAppModel` | Unit-tested non-UI app state (library, editor, form sessions, sync coordinator, update checker) | **No** |
| `KeyloomApp` | SwiftUI views, menu bar, onboarding, settings, and form window | **No** |
| `KeyloomAgent` | Background LaunchAgent (no AppKit, SwiftUI, ServiceManagement, or networking) | — |
| `keyloom` | Bundled CLI tool (`Sources/KeyloomCLI`) | **No** |
| `KeyloomBench` | Black-box benchmark harness (`Benchmarks/KeyloomBench`, not shipped) | **No** |

</details>

---

## Security & Privacy

- **Zero-Network Agent:** `KeyloomAgent` imports no networking APIs and never links `KeyloomSync` or `KeyloomUpdate`. Keystrokes remain in a bounded `≤ 66`-character RAM buffer and are never persisted or logged.
- **Owner-Only Storage:** The local database (`~/Library/Application Support/Keyloom/keyloom.sqlite3`) is created with `0600` permissions (unencrypted at rest by Keyloom).
- **Context Safety:** Respects macOS Secure Input, pauses during IME composition, resets buffers on sleep/wake, screen lock, and app/focus switches, and enforces per-app exclusions.
- **Plain-Text Insertion:** Expansions use synthetic `CGEvent` keystrokes; chat apps and terminals may treat `\n` as send/execute ([Compatibility Matrix](docs/COMPATIBILITY.md)).

### Known Limitations (`v1.0.0-beta.1`)

- Background agent upgrades rely on undocumented `launchd` reconciliation behavior (tested on `macOS 27.3` only; [Background Items](docs/BACKGROUND_ITEMS.md)).
- The 30-minute idle stability test is outstanding on the beta candidate (`60 s` idle measured).
- **Check for Updates** is manual-only and opens GitHub Releases until the release signing key ceremony is completed ([Updates](docs/UPDATES.md), [Key Ceremony](docs/KEY_CEREMONY.md)).
- Only TextEdit has been runtime-tested; other apps, Escape form cancellation, typed form values, logout/login, and uninstall flows are tracked in the [Validation Backlog](docs/VALIDATION_BACKLOG.md).

---

## Development

```sh
swift build           # Build all targets
Scripts/test.sh       # Run Swift Testing unit suites
Scripts/test-cli.sh   # Run CLI integration checks
```

---

## Documentation

| User & Reference | Architecture, Security & Operations |
| --- | --- |
| [User Guide](docs/USER_GUIDE.md) | [Architecture](ARCHITECTURE.md) |
| [Template Language](docs/TEMPLATE_LANGUAGE.md) | [Privacy Policy](docs/PRIVACY.md) · [Security Policy](SECURITY.md) |
| [Form Workflows](docs/WORKFLOWS.md) | [Threat Model](docs/THREAT_MODEL.md) · [Security Review](docs/SECURITY_REVIEW.md) |
| [Migration & Import](docs/MIGRATION.md) | [Signing](docs/SIGNING.md) · [Release Signing](docs/RELEASE_SIGNING.md) |
| [Encrypted Folder Sync](docs/SYNC.md) | [Benchmarks](docs/BENCHMARKS.md) · [Validation Backlog](docs/VALIDATION_BACKLOG.md) |
| [Installation](docs/INSTALL.md) · [Permissions](docs/PERMISSIONS.md) | [Changelog](CHANGELOG.md) · [Contributing](CONTRIBUTING.md) |
| [Troubleshooting](docs/TROUBLESHOOTING.md) · [Compatibility](docs/COMPATIBILITY.md) | [Release Notes (`1.0.0-beta.1`)](docs/RELEASE_NOTES_1.0.0-beta.1.md) |

---

## License

Licensed under the [Apache License 2.0](LICENSE) ([NOTICE](NOTICE)).  
Found a bug? [Open an issue](https://github.com/the-wilful-youth/Keyloom/issues). For vulnerabilities, see [SECURITY.md](SECURITY.md).
