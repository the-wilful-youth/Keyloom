# Keyloom

A native, local-first macOS text expander. The background agent sees keystrokes but has no network code, AppKit or timers.

**Status: Phase 0.** The agent expands one hard-coded shortcut, `/kl`. See [ARCHITECTURE.md](ARCHITECTURE.md) for the design and roadmap.

## Build and run (Command Line Tools are enough for Phase 0)

```sh
swift build -c release
.build/release/KeyloomAgent      # Ctrl-C to stop
Scripts/test.sh                  # unit tests (Swift Testing)
Scripts/measure-idle.sh 1800 30  # 30-min idle baseline → Benchmarks/results/
```

The first run asks for **Input Monitoring** and **Accessibility**. macOS gives these to the app that launched the agent (Terminal, iTerm or VS Code), not to `KeyloomAgent` itself. Turn on both in System Settings → Privacy & Security, quit that app completely and reopen it, then run the agent again. To test, type `/kl` in TextEdit.

### Running as its own app (recommended)

`Scripts/bundle-agent.sh` builds an ad-hoc-signed `KeyloomAgent.app` (bundle ID `com.keyloom.agent`). Launched with `open`, the app holds its own permissions instead of borrowing Terminal's:

```sh
APP=$(Scripts/bundle-agent.sh | tail -1)
open -n --stderr /tmp/keyloom.err "$APP" --args --diagnose   # read-only permission report
open -n --stderr /tmp/keyloom.err "$APP"                     # run; pkill -f KeyloomAgent.app to stop
```

With an ad-hoc signature, every rebuild changes the binary hash, so you have to grant the permissions again after each rebuild.

Requires macOS 14+.
