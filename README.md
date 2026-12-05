# Keyloom

A native, local-first macOS text expander. The background agent sees keystrokes but has no network code, no AppKit and no timers.

**Status: Phase 4** (dynamic templates: [docs/TEMPLATE_LANGUAGE.md](docs/TEMPLATE_LANGUAGE.md), [docs/PHASE4.md](docs/PHASE4.md)). Development is feature-first: features through Phase 9, one comprehensive validation in Phase 10 ([docs/VALIDATION_BACKLOG.md](docs/VALIDATION_BACKLOG.md)). Phase 0 is tagged `phase0-validated`; Phase 1 (SQLite snippets, `keyloom` CLI, hot reload) is implemented, validation deferred. Design: [ARCHITECTURE.md](ARCHITECTURE.md); phases: [docs/PHASE1.md](docs/PHASE1.md), [docs/PHASE2.md](docs/PHASE2.md); measurements: [docs/BENCHMARKS.md](docs/BENCHMARKS.md); permissions: [docs/PERMISSIONS.md](docs/PERMISSIONS.md).

Requires macOS 14+.

## Build and test

```sh
swift build -c release
Scripts/test.sh          # unit tests (Swift Testing)
Scripts/test-cli.sh      # end-to-end CLI checks against a throwaway database
```

## The app

```sh
APP=$(Scripts/bundle-app.sh | tail -1)        # Keyloom.app: SwiftUI app + embedded agent + CLI + LaunchAgent plist
open "$APP"                                   # first launch shows the welcome guide (permissions, start at login)
"$APP/Contents/MacOS/keyloom" agent status    # login item, launchd job, process
"$APP/Contents/MacOS/keyloom" agent stop|start|restart|enable|disable
```

The app manages snippets: folders (including empty ones), search, and an editor with a preview. Snippets can be plain text or **dynamic templates**, e.g. `Hi {var:name|there}, see you {date:EEEE|+1d}.{cursor}` (full syntax in docs/TEMPLATE_LANGUAGE.md). From the menu bar you can pause or resume expansion; pausing persists across restarts. Starting at login is optional: the agent can always be started, stopped and paused manually. Quitting the app leaves expansion running; stopping the agent is a separate action. See docs/PHASE3.md.

The agent restarts only after a crash. A clean stop, or exit 77 for missing permissions, stays stopped until the next login or until you open Keyloom.app. Signing uses your "Apple Development" certificate when one exists, so permissions survive rebuilds; otherwise it falls back to ad-hoc (`Scripts/sign-id.sh`).

## Run the agent directly

`Scripts/bundle-agent.sh` builds an ad-hoc-signed `KeyloomAgent.app` (bundle ID `com.keyloom.agent`). Launched with `open`, the app holds its own permissions instead of borrowing a terminal's:

```sh
APP=$(Scripts/bundle-agent.sh | tail -1)
open -n --stderr /tmp/keyloom.err "$APP" --args --diagnose   # read-only report: permissions + snippet count
open -n --stderr /tmp/keyloom.err "$APP"                     # run; `pkill -x KeyloomAgent` to stop
```

It needs **Input Monitoring** and **post-events** permission; see docs/PERMISSIONS.md. With an ad-hoc signature, every rebuild changes the binary hash, so you have to grant the permissions again after each rebuild.

## Manage snippets

```sh
K=$(swift build -c release --show-bin-path)/keyloom
$K add --shortcut /sig --name Signature --content 'Best regards,\nAnu'     # \n and \t escapes are allowed
printf 'Line 1\nLine 2\n' | $K add --shortcut /two --content -           # multiline from stdin
$K add --shortcut brb --content 'be right back' --trigger delimiter       # expands after space/punctuation
$K add --shortcut ;inv --content 'INV-{date:yyyy}-{counter:invoice|4}' --template   # dynamic template
$K list
$K show /sig
$K search regards
$K edit /sig --content 'Kind regards'
$K disable /sig
$K delete /sig
$K export backup.json
$K import --dry-run backup.json
$K import backup.json
$K status
$K doctor
$K reload --wait
$K help
```

- **Database:** `~/Library/Application Support/Keyloom/keyloom.sqlite3`, mode 0600 in a 0700 directory. `KEYLOOM_DB=/path` overrides it (tests, benchmarks).
- **Not encrypted at rest.** Only file permissions and FileVault protect it. Exports are clear text (written 0600).
- **Hot reload:** every successful CLI change posts a Darwin notification; the agent re-reads the database in a few milliseconds.
- **Exit codes:** 0 ok, 1 error, 2 usage, 3 not found, 4 invalid/conflict, 5 storage/corruption.
- **Corruption:** `keyloom doctor --repair` moves the damaged file aside (it's never deleted) and recovers readable snippets. The agent keeps its last good index until then.

## Benchmarks

`Scripts/bench-dataset.sh N` (N = 10, 100, 1000, 10000) generates a dataset, runs the granted agent on it and measures it. It needs a separately granted `KeyloomBench.app` (`Scripts/bundle-bench.sh`). Idle runs: `Scripts/measure-idle.sh 1800 30`.
