# Keyloom documentation

## User guide

| Document | Contents |
|---|---|
| [Installation](user-guide/installation.md) | supported systems, install, upgrade, roll back, uninstall, build from source |
| [Permissions](user-guide/permissions.md) | the two permissions, the permission screen, pane names per macOS version |
| [Using Keyloom](user-guide/usage.md) | first run, snippets, folders, triggers, templates, forms, import/export, sync (outside the 1.0 scope), updates, CLI |
| [Template language](user-guide/templates.md) | full template reference: grammar, functions, forms, conditionals, calculations, limits |
| [Workflows](user-guide/workflows.md) | practical form-based templates and the bundled examples |
| [Import and export](user-guide/migration.md) | supported formats, limits, Espanso and Text Replacements mapping, backup and restore |
| [Sync](user-guide/sync.md) | encrypted folder sync (not part of the supported 1.0 scope): keys, file format, conflict rules, limitations |
| [Troubleshooting](user-guide/troubleshooting.md) | common problems and fixes, reporting a problem |
| [Privacy](user-guide/privacy.md) | what Keyloom observes, stores, syncs and sends |
| [Compatibility](user-guide/compatibility.md) | macOS versions, apps and keyboard layouts |

## Development

| Document | Contents |
|---|---|
| [Architecture](development/architecture.md) | processes, modules, design decisions (ADRs), data flow, lifecycle |
| [Design system](development/design-system.md) | beta.3 UI tokens, components, appearance and screen specifications |
| [Building](development/building.md) | build commands, local signing, branches, CI, branch protection |
| [Testing](development/testing.md) | test commands, CI, validation status, known defects |
| [Compatibility harness](development/compat-harness.md) | automated multi-app compatibility runs |
| [Validation backlog](VALIDATION_BACKLOG.md) | deferred runtime and hardware checks |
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

- [1.3.0](releases/1.3.0.md) (not yet published)
- [1.2.1](releases/1.2.1.md)
- [1.2.0](releases/1.2.0.md)
- [1.1.1](releases/1.1.1.md)
- [1.1.0](releases/1.1.0.md)
- [1.0.0](releases/1.0.0.md)
- [1.0.0-rc.1](releases/1.0.0-rc.1.md) (candidate, never built or published; superseded by 1.0.0)
- [1.0.0-beta.3](releases/1.0.0-beta.3.md) (draft, never published; superseded by 1.0.0)
- [1.0.0-beta.2](releases/1.0.0-beta.2.md)
- [1.0.0-beta.1](releases/1.0.0-beta.1.md)
- [Changelog](../CHANGELOG.md)

## Project

[Contributing](../CONTRIBUTING.md) · [Code of Conduct](../CODE_OF_CONDUCT.md) · [Rules for coding agents](../AGENTS.md) · [License](../LICENSE)
