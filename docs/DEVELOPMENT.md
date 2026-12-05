# Development workflow

## Branches and commits

- Branch from `main` with a conventional prefix: `feat/…`, `fix/…`, `chore/…`, `docs/…`, `test/…`, `refactor/…`.
- Commits use the same types (`feat(agent): …`, `fix(core): …`). Keep each one buildable.
- Open a pull request into `main`. Don't force-push shared branches or rewrite `main`.

## CI (`.github/workflows/build.yml`)

Runs on every pull request and every push to `main`, on GitHub's `macos-15` runner (free for public repositories):
1. `swift build --build-tests` (every target, including tests and the bench harness)
2. `swift build -c release`
3. `swift test` (unit tests: pure logic plus temporary SQLite files, about a second)

CI never needs keyboard permissions, signing certificates, an Apple Developer membership or a GUI session. Benchmarks and permission-dependent tests stay manual (docs/VALIDATION_BACKLOG.md). The workflow token is read-only (`contents: read`). Checkout is a plain `git fetch` with no token: the repository uses SHA-256 object IDs, which `actions/checkout` doesn't support.

Why it exists: on 2026-12-05 a merge of `main` into a feature branch silently kept stale copies of 6 files. `main` then didn't compile until the files were restored (commit `8333836`). A required build check would have blocked that merge.

## Recommended branch protection for `main`

Settings → Branches → Add rule (or a ruleset) for `main`:

| Setting | Value | Why |
|---|---|---|
| Require a pull request before merging | on (approvals: 0 for a solo maintainer) | no direct pushes that bypass CI |
| Require status checks to pass | on, required check **`build`** | the regression above |
| Require branches to be up to date before merging | on | the check runs on the merged result, not a stale base |
| Block force pushes | on | shared history is never rewritten |
| Restrict deletions | on | |
| Require linear history | optional | squash or rebase merges make bad merges like the one above less likely |

The workflow has no path filters on purpose: a required check that is skipped for docs-only PRs would leave them unmergeable.

## After a merge

If a merge needed conflict resolution, compare the result with both parents before pushing, for example `git diff <feature-tip> <merge> -- Sources Tests` should show only the other side's intended changes.
