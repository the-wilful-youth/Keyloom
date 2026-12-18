<div align="center">

<img src="Resources/AppIcon.png" width="104" height="104" alt="Keyloom" />

# Keyloom

**A few keys. Endless possibilities.**

Native, local-first text expansion for macOS.

[![Release](https://img.shields.io/badge/release-v1.0.0--beta.2-orange?style=flat-square)](https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0-beta.2)
[![macOS](https://img.shields.io/badge/macOS-14.0%2B-000000?style=flat-square&logo=apple&logoColor=white)](docs/user-guide/installation.md)
[![Build](https://github.com/the-wilful-youth/Keyloom/actions/workflows/build.yml/badge.svg)](https://github.com/the-wilful-youth/Keyloom/actions/workflows/build.yml)
[![License](https://img.shields.io/badge/license-Apache%202.0-blue?style=flat-square)](LICENSE)

[Download](https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0-beta.2) · [Install](docs/user-guide/installation.md) · [Documentation](docs/README.md) · [Changelog](CHANGELOG.md)

</div>

Keyloom expands short abbreviations such as `;sig` into longer text, dynamic templates or fill-in forms, in any app. A small background agent recognises your shortcuts with a listen-only event tap and types the expansion. It has no network code, keeps at most the last 66 typed characters in memory, and never stores what you type. Free and open source, no account, no server, no third-party dependencies.

> [!NOTE]
> **Public beta: 1.0.0-beta.2 (build 22)** is the current download. Verified on one Mac (macOS 27.3, Apple M1), including automated checks in seven apps. Other macOS versions and Intel Macs are untested. Read the [release notes](docs/releases/1.0.0-beta.2.md), including the known limitations, before installing, and back up your snippets.
>
> **1.0.0-rc.1 (build 24) is the next release, a candidate for 1.0.0**: not yet built, signed, runtime-tested or published. It includes the changes of the unpublished beta.3 draft (build 23). [Draft notes](docs/releases/1.0.0-rc.1.md).

## Features

- **Snippets:** immediate or delimiter-triggered (expand after a space or punctuation), folders, search, pause, per-app exclusions.
- **Templates:** dates and times with offsets and time zones, variables, persistent counters, clipboard, cursor placement, nested snippets, conditionals, Decimal calculations and loops. No code evaluation, shell or file access ([template language](docs/user-guide/templates.md)).
- **Forms:** text, multiline, number, select, radio, checkbox, multi-select, date and time fields, with conditional visibility and validation ([workflows](docs/user-guide/workflows.md)).
- **Import, export, backup:** Keyloom JSON, CSV/TSV, Espanso, macOS Text Replacements; verified backups and restore.
- **Command line:** the bundled `keyloom` CLI manages snippets, templates, backups and the background agent.
- **Manual, verified updates:** Check for Updates runs only when you click it and verifies an Ed25519-signed manifest. Keyloom never updates itself.

Encrypted folder sync is included but **not part of the supported 1.0 scope**: it hasn't been tested with real sync providers ([sync](docs/user-guide/sync.md)).

## Installation

1. Download `Keyloom-1.0.0-beta.2.dmg` or `.zip` and `SHA256SUMS.txt` from [GitHub Releases](https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0-beta.2), and check it: `shasum -a 256 -c SHA256SUMS.txt --ignore-missing`.
2. Drag `Keyloom.app` to `/Applications` and open it.
3. Keyloom is **not notarised**: when macOS warns, click **Done** (not Move to Trash), then approve it in System Settings → Privacy & Security → **Open Anyway** (once per downloaded version). Never disable Gatekeeper.

Releases are signed with a self-signed "Keyloom Release" certificate (SHA-1 `BE887DBF11D6AF665CC040DA89B184375A27048A`), which keeps permissions and the background agent working across upgrades. Ad-hoc-signed builds are unsupported. Upgrade, roll back and uninstall: [installation guide](docs/user-guide/installation.md).

## Permissions

The background helper, **Keyloom Agent**, needs two permissions; Keyloom.app itself needs none.

| Permission | Why |
|---|---|
| Input Monitoring | recognise your shortcuts |
| Text Expansion (post keyboard events): *System & App Protection Override* on macOS 27.3+, *Device Control and Data Access* on 27.0–27.2, *Accessibility* before 27 | type the expansion |

Keyloom shows one permission screen. Click **Allow Access**, drag the **Keyloom Agent** tile into the System Settings list (or add it with **+**) and switch it on; Keyloom detects the change by itself. macOS 27.3 shows no permission dialog for these permissions, so this manual step is expected. Details: [permissions](docs/user-guide/permissions.md).

## Quick start

1. Create a snippet: shortcut `;sig`, content `Best regards, Alex`. Save.
2. Type `;sig` in any text field.
3. Try a template:

   ```text
   Reference INV-{date:yyyy}-{counter:invoice|4}
   ```

From Terminal:

```sh
KEYLOOM=/Applications/Keyloom.app/Contents/MacOS/keyloom
"$KEYLOOM" add --shortcut ';addr' --name Address --content '123 Example Street'
"$KEYLOOM" list
printf '%s' 'INV-{date:yyyy}-{counter:invoice|4}' > /tmp/keyloom-template.txt
"$KEYLOOM" template check --file /tmp/keyloom-template.txt
```

More: [using Keyloom](docs/user-guide/usage.md).

## Performance

Measured on an Apple M1 (macOS 27.3) with 1,000 snippets on the **beta.1 candidate (2026-12-07)**, before the beta.2 and beta.3 engine changes ([benchmarks](docs/development/benchmarks.md)). These are not beta.3 results: build 21 (beta.2) measured p95 11.38 ms, build 22 has no valid plain-latency run, and build 23 (beta.3) measured p95 11.55 ms (p50 6.27, p99 12.59; 2026-12-15, on battery). Release ceiling p95 < 20 ms; preferred target p95 < 10 ms.

| Metric | Budget | Measured (beta.1 candidate) |
|---|---|---|
| Expansion success | 100 % | 1,000 / 1,000 |
| Expansion latency | p95 < 20 ms | p50 6.13, p95 8.76, p99 11.07, max 14.33 ms |
| Agent idle CPU / wakeups | < 0.1 % / 0 | 0.000 % / 0 over 60 s (30-minute run outstanding) |
| Agent memory | < 10 MiB | 4.9–7.4 MB |
| Leaks | 0 | 0 in Keyloom code (one-time 368 B allocation inside Apple's libxpc) |

## Documentation

- **Users:** [installation](docs/user-guide/installation.md), [permissions](docs/user-guide/permissions.md), [usage](docs/user-guide/usage.md), [templates](docs/user-guide/templates.md), [troubleshooting](docs/user-guide/troubleshooting.md), [privacy](docs/user-guide/privacy.md), [compatibility](docs/user-guide/compatibility.md)
- **Developers:** [architecture](docs/development/architecture.md), [building](docs/development/building.md), [testing](docs/development/testing.md), [release process](docs/development/release-process.md)
- **Security:** [threat model](docs/security/threat-model.md), [security review](docs/security/security-review.md)

Full index: [docs/README.md](docs/README.md).

The current source (rc.1, and the unpublished beta.3 draft before it) includes **Settings → Appearance** with System, Light and Dark and three interface densities. In narrow windows the inspector opens as a sheet, and the editor keeps Save and Revert in view. Revert asks before discarding edits. [Design system reference](docs/development/design-system.md)

## Building from source

Requires macOS 14+ and Xcode or the Command Line Tools (Swift 5.10+). No paid Apple membership.

```sh
git clone https://github.com/the-wilful-youth/Keyloom.git && cd Keyloom
swift build                                              # all targets
Scripts/test.sh                                          # unit tests
Scripts/test-cli.sh                                      # CLI end-to-end checks
Scripts/dev-signing-cert.sh                              # once: free local signing identity
Scripts/package-app.sh --out ~/Desktop/keyloom-build     # signed Keyloom.app
```

Sign local builds with the local identity: ad-hoc builds lose their permissions on every rebuild. See [building](docs/development/building.md) and [code signing](docs/development/code-signing.md).

## Contributing

Contributions are welcome. Read [CONTRIBUTING.md](CONTRIBUTING.md) and the [Code of Conduct](CODE_OF_CONDUCT.md). Bugs and compatibility reports: [open an issue](https://github.com/the-wilful-youth/Keyloom/issues).

## Security

Please report vulnerabilities privately through [GitHub private vulnerability reporting](https://github.com/the-wilful-youth/Keyloom/security/advisories/new), not in public issues. See [SECURITY.md](SECURITY.md).

## License

[Apache License 2.0](LICENSE). See [NOTICE](NOTICE).
