# Permissions and troubleshooting

## What the agent needs, and why

| Capability | TCC service | API that needs it | Without it |
|---|---|---|---|
| See keystrokes | Input Monitoring (`ListenEvent`) | listen-only `CGEvent.tapCreate` key delivery | Exit 77 (nothing useful to do) |
| Insert text | Post events (`PostEvent`) | `CGEvent.post` | **Degraded mode**: shortcuts are matched, expansion is skipped, and PostEvent is re-checked on each match |

The agent calls no Accessibility (AX) API, so it doesn't check `AXIsProcessTrusted()`. That check comes back in Phase 3 together with AX-based insertion.

## Who gets the permission

TCC grants belong to the **responsible process**:

| Launched by | Holder of the grants |
|---|---|
| `open KeyloomAgent.app`, launchd / SMAppService | `KeyloomAgent.app` (`com.keyloom.agent`) |
| Running the binary from Terminal, iTerm or VS Code | That terminal or editor app |

Run the agent as its own app. Granting a terminal gives keyboard access to everything that terminal runs.

## Identity: don't break the working grant

`KeyloomAgent.app` is **ad-hoc signed** (no Team ID; this machine has no signing certificate). For ad-hoc code, TCC ties the grant to the binary's **CDHash**, so:

- `Scripts/bundle-agent.sh` produces a new CDHash after any code change, which means granting again. Run it only when you intend to.
- `swift build` and `Scripts/bundle-bench.sh` don't touch `KeyloomAgent.app`.
- `swift package clean` or deleting `.build/` **deletes the granted bundle**.
- Validated Phase 0 identity: `com.keyloom.agent`, ad-hoc, CDHash `b67b415a1581b690f40f34f88ec553a3d488aea7` (leak-fixed). The earlier baseline `8daffbc6…` is kept in `artifacts/` for rollback. Check with `codesign -dvvv .build/arm64-apple-macosx/release/KeyloomAgent.app 2>&1 | grep CDHash`.
- Long term: a Developer ID or Apple Development certificate (`SIGN_ID=... Scripts/bundle-agent.sh`) keeps grants across rebuilds because TCC then matches the designated requirement instead of the hash.

- **Phase 1:** the integration build replaces the Phase 0 binary, so both `KeyloomAgent.app` and the rebuilt `KeyloomBench.app` (it has new edge cases) need granting again. Rollback copy of the Phase 0 agent: `artifacts/phase0-validated-b67b415a/KeyloomAgent.app`. The new CDHashes are recorded in docs/BENCHMARKS.md (Phase 1).
- The agent reads `KEYLOOM_DB` if set. Benchmarks launch it with `open -n --env KEYLOOM_DB=… KeyloomAgent.app`, so dataset runs never touch your real database. The environment variable doesn't change the app's identity or grants.

`KeyloomBench.app` (`com.keyloom.bench`) is a test harness with its own separate grants. Don't grant it on machines that aren't used for benchmarking.

## Troubleshooting

1. Run `open -n -W --stderr /tmp/k.err .build/arm64-apple-macosx/release/KeyloomAgent.app --args --diagnose; cat /tmp/k.err`. It prints `[listen]` and `[post]` separately and never prompts.
2. **`[listen] … tap created=true` with `preflight=false` doesn't mean it works.** On this machine, macOS created the listen-only tap without Input Monitoring. Creating the tap is not evidence that keystrokes will arrive. Trust the preflight value, or type a shortcut.
3. If preflight still says false after you granted it, check that the CDHash matches the build you granted (see above). Quit the agent (`pkill -f KeyloomAgent.app`) and relaunch it, because grants are read at launch.
4. Normal mode prints `PostEvent not granted; running degraded` and keeps listening. In that mode it logs `match detected; PostEvent unavailable` for each match and inserts nothing.
5. Never `tccutil reset`, edit `TCC.db`, or disable SIP. None of these are needed.

## macOS 27.3 (26C5056a): observations on this machine

| Date | Launcher | Input Monitoring | PostEvent | Result |
|---|---|---|---|---|
| 2026-12-04 | VS Code terminal | false | false | exit 77 |
| 2026-12-04 | Terminal.app | true | false | exit 77 (before degraded mode existed) |
| 2026-12-04 | `KeyloomAgent.app` via LaunchServices, before grant | false | false | exit 77; `--diagnose` tap created=true |
| 2026-12-04 | `KeyloomAgent.app` via LaunchServices, after grant | true | true | tap enabled, `/kl` expanded in TextEdit (maintainer-reported) |

The maintainer reports:
- granting through the **System & App Protection Override** pane worked for the app bundle, but granting Terminal did not;
- that pane, not the classic Accessibility list, is where 27.3 exposes the setting;
- Apple DTS has acknowledged a PostEvent regression in 27.3 Beta 2, citing developer.apple.com/forums/thread/857997, support.apple.com/en-us/149699, developer.apple.com/news/?id=oqng0zjk and developer.apple.com/go/?id=macos-27_3-rn.

**These references have not been checked by the Keyloom docs.** Confirm against Apple's release notes before relying on them.

## Narrower permission alternatives (investigation)

| Option | Grants needed | Trade-off | Verdict |
|---|---|---|---|
| **Current**: listen-only tap + `CGEvent.post` | Input Monitoring + PostEvent | Minimum for an event-tap expander; no AX, no Full Disk Access | Keep |
| AX insertion (`kAXSelectedTextAttribute`) | Accessibility (full AX: can read UI of all apps) | *Broader* than PostEvent | Use only where needed (Phase 3), not as a replacement |
| Clipboard paste | Still PostEvent (to send ⌘V) + pasteboard access | No reduction | Strategy, not a permission fix |
| **Input Method (InputMethodKit)** | None of the above. macOS routes keys to an input method only while the user has it selected | User must switch input source to Keyloom; can't run alongside another IME; never sees secure fields; insertion through `insertText` is first-class | Narrowest model. Worth a time-boxed spike as an opt-in "strict privacy" mode (Phase 3) |
| Services menu / Share extension | None | Not automatic: user picks text manually | Not an expander |

If "System & App Protection Override" grants more than PostEvent (its scope on 27.3 isn't documented here), Keyloom's code doesn't need anything beyond `ListenEvent` + `PostEvent`. Prefer the narrowest toggle the OS offers.

## Signing identity and Keyloom.app (Phase 2)

- `Scripts/sign-id.sh` picks the identity for every bundle script: `$SIGN_ID`, else the first **Apple Development** certificate in the login keychain, else ad-hoc (`-`).
- **Ad-hoc:** the designated requirement is the CDHash, so every rebuild needs Input Monitoring and PostEvent granted again.
- **Apple Development certificate:** the requirement is identifier + certificate, so grants survive rebuilds. To create one: Xcode → Settings → Accounts → add your Apple ID (a free account works) → Manage Certificates → + → Apple Development.
- **Inside Keyloom.app** the agent keeps its own bundle (`Contents/Library/LoginItems/KeyloomAgent.app`, `com.keyloom.agent`). The grant belongs to the agent, not to Keyloom.app or the CLI. `bundle-app.sh` copies the signed agent without re-signing it, so the copy inside the app and the standalone build have the same identity.
- Launched by launchd as a login item, the agent is its own responsible process, the same as when launched with `open`.
- Rollback copies of the granted builds: `artifacts/phase0-validated-b67b415a`, `artifacts/phase1-integration-4ee7a9d2` and `artifacts/phase1-fix-f28b6437` (local, git-ignored).
