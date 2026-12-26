# Instructions for coding agents

These rules apply to any automated assistant working in this repository (Claude Code, Codex, Copilot agents, etc.).

## Repository layout

| Folder | What |
|---|---|
| `macos/` | The macOS app (Swift package). Its commands run there; Mac paths below (`Scripts/…`, `docs/…`) are relative to it. |
| `linux/` | The Linux app (next). |
| `windows/` | The Windows app (later). |
| `docs/sync-format.md` | The sync format every platform implements, with test vectors. A change to it needs matching changes and vectors in every platform that exists. |

The rules below apply to every platform; the architecture budgets and macOS details apply to `macos/`. Releases are tagged per platform: macOS `vX.Y.Z` (the Mac updater reads only these), Linux `linux-vX.Y.Z`, Windows `windows-vX.Y.Z`. Never give another platform a plain `v` tag: the Mac updater would pick it up and fail to find its manifest. Don't mark a Linux or Windows release as GitHub's "latest release" either: the README's Download button points there.

## Git: the maintainer integrates, agents never do

Never commit, stage (`git add`), push, merge, rebase, cherry-pick, reset, stash, create pull requests, create tags or rewrite history.

Allowed:
- read-only inspection: `git status`, `log`, `diff`, `show`, `fetch`, `branch --list`;
- creating or switching to a working branch with a conventional prefix (`feat/`, `fix/`, `refactor/`, `chore/`, `docs/`, `test/`).

Before starting:
- Inspect the working tree and branch ancestry.
- If a prerequisite change isn't on `main` yet, report it and wait.
- Don't carry unrelated uncommitted changes across branches.

When finished: report the branch, the changed files grouped by logical change, a suggested commit message and the suggested next branch.

## Development model

- **Feature-first:** Phases 2–9 build features, and Phase 10 is one comprehensive validation campaign (docs/development/architecture.md §12).
- Write unit and regression tests with every change, but run only compilation checks and the fast unit tests (`swift build`, `Scripts/test.sh`, `Scripts/test-cli.sh`).
- Don't launch the app, register login items, request macOS permissions or drive the keyboard unless the maintainer asks.
- Never rebuild or re-sign the permission-holding bundles without a reason; TCC grants are tied to the signature (docs/development/code-signing.md).
- Record every deferred test in `docs/development/testing.md` ("Validation status" section). Never describe something as validated unless it was.
- Known correctness and security defects are fixed when found, not deferred.

## Incremental testing policy (permanent)

Test what changed, reuse what didn't. Development time goes to features, product maturity, usability and performance,
not to repeating validation.

- **Targeted tests only:**
  - Test only when a new feature, bug fix or architectural change is implemented.
  - Test the new functionality and the components it directly affects.
  - Reuse earlier results for unchanged components, citing where they were recorded.
- **No repeats without a relevant change:**
  - Don't re-test validated, unchanged functionality.
  - Don't re-run the compatibility harness, performance benchmarks, permission tests or manual validation sessions unless a relevant implementation change calls for it.
- **Full-system regression:** only for major architectural changes or a release candidate the maintainer explicitly approves.
- **No new release gates** without the maintainer's explicit approval.
- **Manual involvement:**
  - Ask for the maintainer's help only when it's physically unavoidable.
  - Batch whatever is necessary into one short session.
- **Known limitations:** document them, in `docs/VALIDATION_BACKLOG.md` and the release notes. Don't investigate them repeatedly without an implementation plan.
- **Fast checks:** compilation and the fast unit tests (`swift build`, `Scripts/test.sh`, `Scripts/test-cli.sh`) are still part of every change.

All Git, security, privacy, signing and resource-efficiency rules in this file still apply.

## Architecture budgets (non-negotiable)

- **Agent:** idle CPU < 0.1 % with 0 idle wakeups, < 10 MiB footprint at 1,000 snippets, expansion p95 < 20 ms (hard release ceiling; preferred target < 10 ms, see docs/development/benchmarks.md).
- **No** polling, timers in the agent, network code in the agent, persisted keystrokes, third-party dependencies, or paid Apple services as requirements.
- **Agent ↔ GUI separation:** the agent links neither AppKit, SwiftUI nor ServiceManagement. Business logic lives in Core/Storage/Templates, not in views.
- **Templates:** no code evaluation, scripting runtimes, shell or filesystem access (docs/user-guide/templates.md).

## Documentation

Update docs/development/architecture.md, README.md and `docs/development/testing.md` ("Validation status" section) with every change. Keep measured, reported and target numbers apart; never invent results or citations.
