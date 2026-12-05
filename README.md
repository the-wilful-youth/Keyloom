# Keyloom

A native, local-first text expander for macOS. Type a short abbreviation anywhere, such as `;sig` or `;addr`, and Keyloom replaces it with your text, a dynamic template, or a short form you fill in.

> **Status: pre-release, not validated, not release-ready.** Phases 0–9 are implemented; Phase 10 (one comprehensive validation campaign) is in progress and Phase 11 (release) is pending. Only Phase 0 has been validated on hardware (tag `phase0-validated`, TextEdit only). Everything built since Phase 2 is **implemented, not runtime validated**: it compiles and passes its automated tests (220 unit tests, 160 CLI checks as of 2026-12-06), but hasn't run with real macOS permissions on a release candidate. Details: [docs/PHASE10.md](docs/PHASE10.md), [docs/VALIDATION_BACKLOG.md](docs/VALIDATION_BACKLOG.md), [docs/RELEASE_CHECKLIST.md](docs/RELEASE_CHECKLIST.md).

## Why

Keyloom aims to be a lightweight, private alternative to cloud-based expanders such as Text Blaze: your snippets live in a local database on your Mac, the process that sees your keystrokes has no network code, and nothing needs an account. It doesn't claim feature parity with Text Blaze or any other product.

## Features (implemented)

- **Snippets** with immediate or delimiter (after space/punctuation) triggers, folders, search, enable/disable, multiline and Unicode text.
- **Dynamic templates:** dates and times with offsets and zones, variables, counters, clipboard, cursor placement, nested snippets, text transformations ([docs/TEMPLATE_LANGUAGE.md](docs/TEMPLATE_LANGUAGE.md)).
- **Forms and workflows:** text, number, select, checkbox, date and other fields; conditional sections; Decimal calculations; lists ([docs/WORKFLOWS.md](docs/WORKFLOWS.md)).
- **Safety:** nothing is typed if the target window may have changed; no expansion in password fields or while an input method is active; per-app exclusions; pause.
- **Import/export:** Keyloom JSON, CSV/TSV, Espanso, macOS Text Replacements; backup and restore ([docs/MIGRATION.md](docs/MIGRATION.md)).
- **Optional encrypted sync** through a folder you choose (iCloud Drive, Syncthing, Dropbox…), no server ([docs/SYNC.md](docs/SYNC.md)). Set up in Settings → Sync or with `keyloom sync`.
- **Manual, signed update check** (nothing auto-installs).
- **`keyloom` command-line tool** for everything above.

## How it works

```
KeyloomAgent (always-on LaunchAgent)          Keyloom.app (opens on demand)
  listen-only keyboard tap, ≤ 66 chars in RAM    SwiftUI library, editor, settings
  matching, template evaluation                  form window, menu bar
  types expansions (CGEvent)          ◄─ XPC ─►  import/export, backup, sync, updates
  no network, no AppKit, no timers               keyloom CLI
                 ~/Library/Application Support/Keyloom/keyloom.sqlite3
```

The agent is a separate small process holding the two keyboard permissions. The app and CLI manage the library; the agent reloads within milliseconds when it changes. Design, decisions and budgets: [ARCHITECTURE.md](ARCHITECTURE.md).

## Local-first

- Your library is a local SQLite file (owner-only permissions). It works fully offline, forever.
- No telemetry, analytics or accounts. The agent contains no networking code; the app goes online only when you click Check for Updates.
- Sync is optional, end-to-end encrypted, and uses a folder you control.
- No third-party dependencies and no paid Apple services required.

## Install

See [docs/INSTALL.md](docs/INSTALL.md). No release has been published yet; you can build from source:

```sh
Scripts/package-app.sh --out ~/Desktop/keyloom-build   # release build, ad-hoc signed, verified
```

Keyloom needs **Input Monitoring** and **post keyboard events** for KeyloomAgent ([docs/PERMISSIONS.md](docs/PERMISSIONS.md)).

## Usage

Open Keyloom, follow the welcome steps, create a snippet with a shortcut and content, and type the shortcut anywhere. Full guide: [docs/USER_GUIDE.md](docs/USER_GUIDE.md).

```sh
K=/Applications/Keyloom.app/Contents/MacOS/keyloom
$K add --shortcut ';sig' --name Signature --content 'Best regards,\nAnu'
$K add --shortcut brb --content 'be right back' --trigger delimiter
$K add --shortcut ';inv' --content 'INV-{date:yyyy}-{counter:invoice|4}' --template
$K list
$K export ~/keyloom-backup.json
```

### Template examples

```
Hi {var:first_name|there}, thanks for your order on {date:EEEE, d MMMM}.
It ships by {date:d MMM|+3d}. Reference: INV-{date:yyyy}-{counter:invoice|4}
{cursor}
```

```
Hi {field:name|there|label=First name},
Thanks for your message about {field:topic|label=Topic|required}.{if:{checkbox:attached|label=Attachment included}|
I've attached the file you asked for.|}
{select:closing|Best regards|Kind regards|Thanks|default=Best regards}
```

```
{field:item|required}: {number:qty|1} × {number:price|required} = {round:{mul:{value:qty}|{value:price}}|2}
```

## Sync

Optional and off by default. Macs exchange AES-GCM-encrypted files through a shared folder; pairing uses a recovery code you type on each Mac; concurrent edits become visible conflicts instead of silent overwrites. The local database itself isn't encrypted. Sync runs only while the app is open. Not yet tested with real providers. [docs/SYNC.md](docs/SYNC.md).

## Privacy

The agent keeps at most the last 66 typed characters in memory to match shortcuts, never writes or sends them, and never touches the clipboard except to read it for a `{clipboard}` template. [docs/PRIVACY.md](docs/PRIVACY.md), [docs/THREAT_MODEL.md](docs/THREAT_MODEL.md), [SECURITY.md](SECURITY.md).

## Performance

Budgets (targets, never relaxed): agent idle CPU < 0.1 % with 0 idle wakeups, < 10 MiB footprint at 1,000 snippets, expansion p95 < 20 ms.

Measured so far, only on **older builds**, on an Apple M1 MacBook Air with macOS 27.3, typing into TextEdit ([docs/BENCHMARKS.md](docs/BENCHMARKS.md)):

| Measurement | Phase 0 build `b67b415a` (2026-12-04, 1 snippet) | Phase 1 build `4ee7a9d2` (2026-12-05, 1k snippets) |
|---|---|---|
| Expansion latency p95 per batch | 7.34–7.97 ms | 5.95–7.92 ms |
| Idle CPU, 30 min | 0.000 %, 0 idle wakeups | 0.000 %, 0 idle wakeups (+0.11 s CPU time, unexplained) |
| Footprint | 4,160 KB after 10,020 expansions | 5,457 KB after 10,000 expansions |
| Leaks | 0 | 0 |

**Not re-measured since Phase 1.** The agent binary has grown from 98,864 bytes (Phase 0) to 1,514,960 bytes (current release build); the memory impact is not measured. Templates, forms, sync, the XPC listener and hardened runtime have all been added since; the release candidate is re-measured in Phase 10 (backlog RC-1).

## Supported macOS

macOS 14 or later (build minimum). Development and the measurements above are on macOS 27.3, Apple Silicon. Other macOS versions aren't validated. **Intel is not validated** (a universal build compiles; it hasn't run on Intel hardware).

## Known limitations

- Nothing since Phase 1 has run with permissions on a release candidate; per-app behaviour is unverified ([docs/COMPATIBILITY.md](docs/COMPATIBILITY.md)).
- Insertion uses synthetic keystrokes only: the shortcut may flash before it's erased; multiline text types Return (chat apps and terminals act on it); no rich text.
- Forms depend on an unverified macOS behaviour (keystroke target pid at the session tap, backlog P5-1); if it fails, forms fall back to Copy.
- Agent binary is now about 1.5 MB (Phase 0: 99 KB); its effect on the < 10 MiB footprint budget is unmeasured.
- Not notarised: "Open Anyway" once per download, and permissions must be granted again after each upgrade.
- Text Blaze import isn't supported (undocumented export format); the macOS Text Replacements format is assumed.
- The local database isn't encrypted at rest; FileVault protects it.
- Troubleshooting: [docs/TROUBLESHOOTING.md](docs/TROUBLESHOOTING.md).

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) and [AGENTS.md](AGENTS.md). Build and test:

```sh
swift build
Scripts/test.sh          # unit tests (Swift Testing)
Scripts/test-cli.sh      # CLI end-to-end checks against a throwaway database
```

Changes: [CHANGELOG.md](CHANGELOG.md). Phase history: [docs/PHASE1.md](docs/PHASE1.md) … [docs/PHASE11.md](docs/PHASE11.md).

## License

Keyloom is licensed under the [Apache License 2.0](LICENSE). See [NOTICE](NOTICE) for attribution. Keyloom has no third-party source dependencies; it uses Apple system frameworks and the SQLite library that ships with macOS.
