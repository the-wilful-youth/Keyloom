# Keyloom

Keyloom is a native, local-first text expander for macOS. Type `;sig` to insert your signature, or use a template to fill in a date, generate a reference number, or prompt for details.

**Public beta (1.0.0-beta.1, unreleased).** Validated on one Mac only: macOS 27.3 (build 26C5056a) on an Apple M1. There the beta candidate expanded 1,000 of 1,000 shortcuts in TextEdit with a p95 latency of 8.8 ms, and the background agent, forms, clipboard and cursor templates, app exclusions and upgrades passed runtime checks with a development-signed build. Validation with the release-signed build is still pending (the release keys await the maintainer's [key ceremony](docs/KEY_CEREMONY.md)). Everything else is expected but untested. Read the [release notes](docs/RELEASE_NOTES_1.0.0-beta.1.md) before installing.

## Install a release

Download the ZIP or DMG from GitHub Releases and follow the [installation guide](docs/INSTALL.md). Keyloom is **not notarised** and is signed with a self-signed release certificate that your Mac doesn't trust automatically, so you approve the first launch yourself with **Open Anyway**. Ad-hoc-signed builds are unsupported.

| System | Status |
|---|---|
| macOS 27.3 (26C5056a), Apple M1 (MacBookAir10,1) | validated |
| macOS 14.0 or later, other Apple Silicon Macs | expected, untested (14.0 is the minimum) |
| Intel Macs | untested |

### Known limitations

- Upgrades rely on undocumented macOS behaviour to re-register the background agent (tested on macOS 27.3 only; [background items](docs/BACKGROUND_ITEMS.md)).
- The 30-minute idle stability test is outstanding; idle CPU was measured over 60 s.
- **Check for Updates** runs only when you click it; beta builds are offered betas and the final release, stable builds only stable releases ([updates](docs/UPDATES.md)). Until the update key exists it only opens the releases page.
- Only TextEdit has been tested; other apps are untested ([compatibility](docs/COMPATIBILITY.md)). Chat apps and terminals act on line breaks in expansions.
- Not exercised yet: form cancellation with Escape, typed form values, the full UI walkthrough, logout/login, the uninstall flow. Full list: [validation backlog](docs/VALIDATION_BACKLOG.md).

Found a bug? [Open an issue](https://github.com/the-wilful-youth/Keyloom/issues). Security problems: see [SECURITY.md](SECURITY.md), never a public issue.

## Build from source

You’ll need macOS 14 or later and Xcode or the Command Line Tools with Swift 5.10 or later.

From the repository root, create a free local signing identity once, then build a local app bundle:

```sh
Scripts/dev-signing-cert.sh
Scripts/package-app.sh --out "$HOME/Desktop/keyloom-build"
```

The identity stays in your login keychain and is trusted only on your Mac. With it, a rebuilt app can replace the installed one and Keyloom re-registers its background agent on the next launch. Without it, builds are ad-hoc signed: every rebuild needs new permissions and the background agent can't be repaired after an update ([signing](docs/SIGNING.md)).

1. Move the resulting `Keyloom.app` to `/Applications` and open it.
2. Follow the welcome guide to grant **Input Monitoring** and **Post keyboard events** to **KeyloomAgent**.
3. Create a snippet with the shortcut `;sig` and the content `Best regards, Alex`. Save it, then type `;sig` in a TextEdit document.

See the [installation guide](docs/INSTALL.md) for upgrades, rollback, and uninstalling, [troubleshooting](docs/TROUBLESHOOTING.md) if the background agent doesn't start after an update, and the [permissions guide](docs/PERMISSIONS.md) for setup and troubleshooting.

## What you can do

| Feature | How it works |
| --- | --- |
| Text snippets | Expand shortcuts immediately or after a delimiter. Organize snippets in folders, search the library, pause expansion, or exclude individual apps. |
| Templates | Insert dates, variables, counters, or clipboard text. Reuse other snippets and control where the cursor lands. |
| Forms | Prompt for values at expansion time and use the answers in conditional text, lists, or calculations. |
| Import and backup | Import Keyloom JSON, CSV/TSV, Espanso, or macOS Text Replacements. Export snippets or back up and restore the library. |
| Optional sync | Exchange encrypted changes through a shared folder while Keyloom is open. Review concurrent edits as conflicts. |
| Command line | Manage snippets, preview templates, and work with backups or sync from the bundled `keyloom` CLI. |

Choose **Dynamic template** in the snippet editor and enter this example:

```text
Reference INV-{date:yyyy}-{counter:invoice|4}
```

After installing the app in `/Applications`, you can also create and list snippets in Terminal:

```sh
KEYLOOM=/Applications/Keyloom.app/Contents/MacOS/keyloom
"$KEYLOOM" add --shortcut ';addr' --name Address --content '123 Example Street'
"$KEYLOOM" list
"$KEYLOOM" --help
```

[User guide](docs/USER_GUIDE.md) · [Template language](docs/TEMPLATE_LANGUAGE.md) · [Form examples](docs/WORKFLOWS.md) · [Migration](docs/MIGRATION.md) · [Sync](docs/SYNC.md)

## Privacy and compatibility

Snippets are stored in a local SQLite database at `~/Library/Application Support/Keyloom/keyloom.sqlite3`. The file is accessible only to the owning account and is unencrypted by Keyloom. Optional sync encrypts the files it exchanges. Local expansion works offline and requires no account.

A separate background agent matches shortcuts and types expansions. The agent keeps a bounded buffer in memory and has no networking code. The app handles optional folder sync and user-initiated update checks. See the [privacy policy](docs/PRIVACY.md) and [architecture](ARCHITECTURE.md).

Expansions insert plain text using synthetic keystrokes. Apps such as chat clients and terminals may treat line breaks as submission or execution. Consult the [compatibility matrix](docs/COMPATIBILITY.md) for app-specific test status and the [troubleshooting guide](docs/TROUBLESHOOTING.md) for common issues.

## Development

Keyloom uses SwiftPM, Apple system frameworks, and system SQLite. It has no third-party package dependencies.

```sh
swift build
Scripts/test.sh
Scripts/test-cli.sh
```

See [Contributing](CONTRIBUTING.md) for repository rules, the [development guide](docs/DEVELOPMENT.md) for the build workflow, and the [benchmark report](docs/BENCHMARKS.md) for historical measurements and their test conditions.

## License

[Apache License 2.0](LICENSE) · [Attribution](NOTICE)
