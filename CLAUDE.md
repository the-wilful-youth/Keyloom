# Claude Code

Follow [AGENTS.md](AGENTS.md); it is the single source of the repository rules.

The essentials:
- **No git integration operations.** No commit, stage, push, merge, rebase, cherry-pick, reset, stash, PRs or tags. The maintainer does all of it.
- **Checks:** compilation and fast unit tests only. Don't launch the app, register login items or request permissions.
- **Layout:** `macos/` is the Mac app (the Swift package; run its commands there), `linux/` and `windows/` are the other platforms, and `docs/sync-format.md` is the format all of them share. Mac paths in AGENTS.md are relative to `macos/`.
- **Deferred tests** go into `macos/docs/development/testing.md` ("Validation status" section) for the Mac app.
- **Incremental testing** (AGENTS.md, "Incremental testing policy"):
  - Test only new or changed functionality and the components it directly affects; reuse earlier results for everything unchanged.
  - Never re-run the harness, benchmarks, permission tests or manual sessions without a relevant code change.
  - No new release gates without approval.
  - Batch any unavoidable manual steps into one short session.
  - Document known limitations instead of re-investigating them.

Useful commands (in `macos/`):

```sh
swift build                 # all targets
swift build -c release
Scripts/test.sh             # unit tests (Swift Testing)
Scripts/test-cli.sh         # CLI end-to-end against a throwaway database
Scripts/bundle-app.sh       # assembles Keyloom.app (re-signs the agent: only when needed)
```
