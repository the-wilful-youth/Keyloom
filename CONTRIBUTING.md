# Contributing to Keyloom

Thanks for helping. Keyloom is a small, local-first macOS text expander whose background agent can see keystrokes, so the bar for privacy, performance and honesty in docs is high.

> **License:** Keyloom is licensed under the [Apache License, Version 2.0](LICENSE) (copyright "The Keyloom Authors", see [NOTICE](NOTICE)). Contributions are accepted under the same license (inbound = outbound, as in section 5 of the license): by submitting a pull request you agree that your contribution is licensed under Apache-2.0. No contributor license agreement (CLA) is required unless the maintainer decides otherwise and announces it here.

Security issues: don't open a public issue; see [SECURITY.md](SECURITY.md). Everyone taking part follows the [Code of Conduct](CODE_OF_CONDUCT.md).

## Rules (from AGENTS.md)

These apply to people and to coding agents ([AGENTS.md](AGENTS.md) is the source):

- **Architecture budgets are non-negotiable:** agent idle CPU < 0.1 % with 0 idle wakeups, < 10 MiB footprint at 1,000 snippets, expansion p95 < 20 ms.
- **No** polling, timers in the agent, network code in the agent, persisted keystrokes, **third-party dependencies**, or paid Apple services as requirements.
- **Agent ↔ GUI separation:** the agent links neither AppKit, SwiftUI nor ServiceManagement. Business logic lives in Core/Storage/Templates, not in views.
- **Templates:** no code evaluation, scripting runtimes, shell or filesystem access.
- **Tests with every change.** Unit and regression tests in Swift Testing.
- **Permission-dependent tests are deferred**, not skipped: record them under "Validation status" in [testing.md](macos/docs/development/testing.md#validation-status). Never describe something as validated unless it was.
- **Known correctness and security defects are fixed when found.**
- **Docs with every change:** [architecture.md](macos/docs/development/architecture.md), README.md and the validation status in [testing.md](macos/docs/development/testing.md). Keep measured, reported and target numbers apart; never invent results or citations.
- Coding agents never commit, push, merge or open PRs; the maintainer integrates.

## Branches and commits

- Branch from `main`: `feat/…`, `fix/…`, `refactor/…`, `chore/…`, `docs/…`, `test/…`.
- Conventional commits: `feat(agent): …`, `fix(storage): …`. Keep each commit buildable.
- Open a pull request into `main`; CI must pass ([building.md](macos/docs/development/building.md), [testing.md](macos/docs/development/testing.md#continuous-integration)). Fill in the pull request checklist.

## Build and test

The macOS app lives in `macos/`; run these commands there. Requires Xcode or the Command Line Tools (Swift 5.10+) on macOS 14+.

```sh
cd macos
swift build                    # all targets
swift build -c release
Scripts/test.sh                # unit tests (adds the Testing framework path for CLT-only setups)
Scripts/test-cli.sh            # CLI end-to-end against a throwaway database
```

**Scratch paths.** Building in the default `.build` can replace the permission-holding `KeyloomAgent.app` you granted. When you only need to compile or test, use a separate scratch path:

```sh
swift build --scratch-path /private/tmp/keyloom-build-<you>
Scripts/test.sh --scratch-path /private/tmp/keyloom-build-<you>
KEYLOOM_SCRATCH=/private/tmp/keyloom-build-<you> Scripts/test-cli.sh
```

Never delete `.build/` or run `swift package clean` casually: it deletes the granted bundle.

## What not to do without a reason

- Launch the app, register login items, request permissions or drive the keyboard in automated work.
- Rebuild or re-sign the permission-holding bundles (`Scripts/bundle-agent.sh`, `Scripts/bundle-app.sh`): TCC grants are tied to the signature ([code-signing.md](macos/docs/development/code-signing.md)).
- Use your real snippet database for tests: set `KEYLOOM_DB=/tmp/…`.
- `tccutil reset`, edit `TCC.db`, disable SIP or Gatekeeper.

## Where things are

Module map: [architecture.md](macos/docs/development/architecture.md) §2. Tests, CI and validation status: [testing.md](macos/docs/development/testing.md). Template language: [templates.md](macos/docs/user-guide/templates.md). All docs: [docs/README.md](macos/docs/README.md).

## Reporting bugs and requesting features

Use the issue templates on GitHub. For bugs include the Keyloom version (`keyloom version`), macOS version and build, Mac model, the app you typed into and `keyloom agent status`. Don't paste real snippet content or secrets.
