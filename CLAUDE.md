# Claude Code

Follow [AGENTS.md](AGENTS.md); it is the single source of the repository rules.

The essentials:
- **No git integration operations.** No commit, stage, push, merge, rebase, cherry-pick, reset, stash, PRs or tags. The maintainer does all of it.
- **Checks:** compilation and fast unit tests only. Don't launch the app, register login items or request permissions.
- **Deferred tests** go into `docs/development/testing.md` ("Validation status" section).
- **Incremental testing** (AGENTS.md, "Incremental testing policy"):
  - Test only new or changed functionality and the components it directly affects; reuse earlier results for everything unchanged.
  - Never re-run the harness, benchmarks, permission tests or manual sessions without a relevant code change.
  - No new release gates without approval.
  - Batch any unavoidable manual steps into one short session.
  - Document known limitations instead of re-investigating them.

Useful commands:

```sh
swift build                 # all targets
swift build -c release
Scripts/test.sh             # unit tests (Swift Testing)
Scripts/test-cli.sh         # CLI end-to-end against a throwaway database
Scripts/bundle-app.sh       # assembles Keyloom.app (re-signs the agent: only when needed)
```
