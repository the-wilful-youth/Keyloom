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

Requires macOS 14+.
