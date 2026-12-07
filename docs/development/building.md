# Building

## Build and test

Requires macOS 14+ and Xcode or the Command Line Tools with Swift 5.10+. No third-party dependencies, no paid Apple membership.

```sh
swift build                    # every target (debug)
swift build -c release
Scripts/test.sh                # unit tests (Swift Testing; also works with Command Line Tools only)
Scripts/test-cli.sh            # CLI end to end against a throwaway database (never the real one)
Scripts/dev-signing-cert.sh    # once: local self-signed signing identity (below)
Scripts/bundle-app.sh          # assembles Keyloom.app from .build (signs with Scripts/sign-id.sh's identity)
Scripts/package-app.sh --out DIR   # isolated release build of Keyloom.app into DIR
```

Bundling re-signs the app, and an ad-hoc signature change invalidates permission grants; rebuild bundles only when needed.

## Branches and commits

- Branch from `main` with a conventional prefix: `feat/…`, `fix/…`, `chore/…`, `docs/…`, `test/…`, `refactor/…`.
- Commits use the same types (`feat(agent): …`, `fix(core): …`). Keep each one buildable.
- Open a pull request into `main`. Don't force-push shared branches or rewrite `main`.

## CI (`.github/workflows/build.yml`)

Runs on every pull request and every push to `main`, on GitHub's `macos-15` runner (free for public repositories):
1. `swift build --build-tests` (every target, including tests and the bench harness)
2. `swift build -c release`
3. `swift test` (unit tests: pure logic plus temporary SQLite files, about a second)

CI never needs keyboard permissions, signing certificates, an Apple Developer membership or a GUI session. Benchmarks and permission-dependent tests stay manual ([testing.md](testing.md)). The runner's Swift is older than most local toolchains; see [testing.md](testing.md#continuous-integration). The workflow token is read-only (`contents: read`). Checkout is a plain `git fetch` with no token: the repository uses SHA-256 object IDs, which `actions/checkout` doesn't support.

Why it exists: on 2026-12-05 a merge of `main` into a feature branch silently kept stale copies of 6 files. `main` then didn't compile until the files were restored (commit `8333836`). A required build check would have blocked that merge.

## Local signing and bundles

- Run `Scripts/dev-signing-cert.sh` once: `Scripts/sign-id.sh` then signs every bundle with the free self-signed `Keyloom Local Development` identity instead of ad-hoc, so the designated requirement survives rebuilds ([code-signing.md](code-signing.md)). It's for this Mac only; releases follow [release-process.md](release-process.md).
- Keep one installed copy that holds the permissions. `bundle-app.sh` and the `package-*.sh` scripts unregister their own build and scratch copies from LaunchServices after verification; opening a copy (`open -n …`) registers it again.
- Replacing an installed, certificate-signed app with a rebuild: the next app launch or `keyloom agent start` re-registers and verifies the background agent (about 15–25 s once; [architecture.md](architecture.md) ADR-9c). Ad-hoc rebuilds can't be repaired that way: [troubleshooting.md](../user-guide/troubleshooting.md#background-agent-wont-start-after-an-update).
- The local identity is never used for releases: `package-dist.sh` refuses it ([release-process.md](release-process.md)).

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
