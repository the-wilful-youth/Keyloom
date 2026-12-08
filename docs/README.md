# Keyloom documentation

## User guide

| Document | Contents |
|---|---|
| [Installation](user-guide/installation.md) | supported systems, install, upgrade, roll back, uninstall, build from source |
| [Permissions](user-guide/permissions.md) | the two permissions, the permission screen, pane names per macOS version |
| [Using Keyloom](user-guide/usage.md) | first run, snippets, folders, triggers, templates, forms, import/export, sync, updates, CLI |
| [Template language](user-guide/templates.md) | full template reference: grammar, functions, forms, conditionals, calculations, limits |
| [Workflows](user-guide/workflows.md) | practical form-based templates and the bundled examples |
| [Import and export](user-guide/migration.md) | supported formats, limits, Espanso and Text Replacements mapping, backup and restore |
| [Sync](user-guide/sync.md) | encrypted folder sync: keys, file format, conflict rules, limitations |
| [Troubleshooting](user-guide/troubleshooting.md) | common problems and fixes, reporting a problem |
| [Privacy](user-guide/privacy.md) | what Keyloom observes, stores, syncs and sends |
| [Compatibility](user-guide/compatibility.md) | macOS versions, apps and keyboard layouts |

## Development

| Document | Contents |
|---|---|
| [Architecture](development/architecture.md) | processes, modules, design decisions (ADRs), data flow, lifecycle |
| [Building](development/building.md) | build commands, local signing, branches, CI, branch protection |
| [Testing](development/testing.md) | test commands, CI, validation status, known defects |
| [Benchmarks](development/benchmarks.md) | methodology and current measurements |
| [Code signing](development/code-signing.md) | development vs release identities, why ad-hoc is unsupported, measurements |
| [Background agent](development/background-agent.md) | SMAppService registration, TCC attribution, update reconcile, recovery |
| [Updates](development/updates.md) | signed manifests, release channels, key handling, manifest renewal |
| [Release process](development/release-process.md) | key ceremony, signing, packaging, release checklist, publishing |

## Security

| Document | Contents |
|---|---|
| [Security policy](../SECURITY.md) | supported versions, reporting a vulnerability |
| [Threat model](security/threat-model.md) | assets, trust boundaries, threats, invariants |
| [Security review](security/security-review.md) | findings and current status |

## Releases

- [1.0.0-beta.1](releases/1.0.0-beta.1.md)
- [Changelog](../CHANGELOG.md)

## Project

[Contributing](../CONTRIBUTING.md) · [Code of Conduct](../CODE_OF_CONDUCT.md) · [Rules for coding agents](../AGENTS.md) · [License](../LICENSE)

## Audits and roadmap (2026-12-07)

- [Product maturity audit](PRODUCT_MATURITY_AUDIT.md)
- [Competitive analysis](COMPETITIVE_ANALYSIS.md) and [feature gap matrix](FEATURE_GAP_MATRIX.md)
- [UX audit](UX_AUDIT.md)
- [Security audit](SECURITY_AUDIT.md)
- [Performance audit](PERFORMANCE_AUDIT.md)
- [macOS compatibility matrix](MACOS_COMPATIBILITY_MATRIX.md)
- [Stable release roadmap](STABLE_RELEASE_ROADMAP.md) and [prioritised backlog](PRIORITISED_BACKLOG.md)

## beta.2 (in progress)

- [Implementation report](BETA2_IMPLEMENTATION_REPORT.md), [regression results](BETA2_REGRESSION_RESULTS.md), [release readiness](BETA2_RELEASE_READINESS.md)
- [Platform compatibility matrix](PLATFORM_COMPATIBILITY_MATRIX.md), [validation backlog](VALIDATION_BACKLOG.md)
- [Release notes draft](RELEASE_NOTES_1.0.0-beta.2.md)
