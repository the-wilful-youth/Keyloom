# Keyloom

Keyloom is a native, local-first text expander for macOS. Type `;sig` to insert your signature, or use a template to fill in a date, generate a reference number, or prompt for details.

**Pre-release.** Keyloom is available to build from source. Earlier builds were measured in TextEdit. The current release candidate still needs permission, compatibility, and performance testing. See the [validation backlog](docs/VALIDATION_BACKLOG.md) and [release checklist](docs/RELEASE_CHECKLIST.md).

## Build and try Keyloom

You’ll need macOS 14 or later and Xcode or the Command Line Tools with Swift 5.10 or later. macOS 14 is the deployment minimum. Intel runtime compatibility is still unverified.

From the repository root, build a local app bundle:

```sh
Scripts/package-app.sh --out "$HOME/Desktop/keyloom-build"
```

1. Move the resulting `Keyloom.app` to `/Applications` and open it.
2. Follow the welcome guide to grant **Input Monitoring** and **Post keyboard events** to **KeyloomAgent**.
3. Create a snippet with the shortcut `;sig` and the content `Best regards, Alex`. Save it, then type `;sig` in a TextEdit document.

See the [installation guide](docs/INSTALL.md) for signing, upgrades, and uninstalling, and the [permissions guide](docs/PERMISSIONS.md) for setup and troubleshooting.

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
