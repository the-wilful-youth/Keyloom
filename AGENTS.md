# Instructions for coding agents

These rules apply to any automated assistant working in this repository (Claude Code, Codex, Copilot agents, etc.).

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

## Architecture budgets (non-negotiable)

- **Agent:** idle CPU < 0.1 % with 0 idle wakeups, < 10 MiB footprint at 1,000 snippets, expansion p95 < 20 ms.
- **No** polling, timers in the agent, network code in the agent, persisted keystrokes, third-party dependencies, or paid Apple services as requirements.
- **Agent ↔ GUI separation:** the agent links neither AppKit, SwiftUI nor ServiceManagement. Business logic lives in Core/Storage/Templates, not in views.
- **Templates:** no code evaluation, scripting runtimes, shell or filesystem access (docs/user-guide/templates.md).

## Documentation

Update docs/development/architecture.md, README.md and `docs/development/testing.md` ("Validation status" section) with every change. Keep measured, reported and target numbers apart; never invent results or citations.
