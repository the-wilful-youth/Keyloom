# Permission investigation: KeyloomAgent shows ON in System Settings but preflight is false

Date: 2026-12-06. macOS 27.3 (26C5056a). This was a read-only investigation: nothing in TCC, LaunchServices, `artifacts/`, `/Applications` or `~/Library/Application Support/Keyloom` was changed. The evidence comes from `tccd` unified logs, `lsregister -dump`, `codesign` and `spctl`. Raw extracts are in `/private/tmp/claude-501/diag-A/` (`tcc-all-6h.log`, `tcc-diag.log`, `ls.dump`).

## Root cause (supported by tccd's own log lines)

**TCC records a code requirement for a different `com.keyloom.agent` bundle than the one that runs.**

1. Every copy is ad-hoc signed. An ad-hoc designated requirement is just `cdhash H"…"`, so each build is a separate code identity. TCC still keys its rows by bundle ID (`com.keyloom.agent`).
2. When a row is toggled or added in System Settings (`TCCAccessSetInternal`), tccd resolves the bundle ID through LaunchServices. It then stores the csreq of the bundle it finds. LaunchServices currently has **9 registrations** of `com.keyloom.agent`. Every agent toggle in the last 6 h resolved to the oldest one, `.build/arm64-apple-macosx/release/KeyloomAgent.app` (CDHash `72aca70c…`, Phase‑1, no hardened runtime). It never resolved to the RC binary (`75baabb3…`):
   ```
   02:18:28 REQUEST … function=TCCAccessSetInternal            (System Settings)
   02:18:28 static code for: identifier com.keyloom.agent … at …/Keyloom/.build/arm64-apple-macosx/release/KeyloomAgent.app
   02:18:28 Publishing <TCCDEvent: type=Modify, service=kTCCServiceListenEvent, identifier=com.keyloom.agent>
   ```
   The same resolution shows up at 20:42:46, 20:43:07, 02:10:41, 02:11:22 and 02:18:28.
3. When the RC agent (nested copy or the `/private/tmp` copy, both `75baabb3…`) checks access, the stored requirement does not match. tccd treats the row as not applying to this binary:
   ```
   02:15:52 Failed to match existing code requirement for subject com.keyloom.agent and service kTCCServiceListenEvent
            cdhash H"72aca70cb466ed7443a325dc576fa6c079bf9328"   <- stored (the .build/release agent)
            cdhash H"75baabb3f262b4f94a6479d5d6c09a09fc348078"   <- running RC agent
   ```
   The same pair appears at 02:15:53, 02:18:40 and 02:18:41. That includes the run right after the "remove → self-request → toggle" attempt. Earlier, at 22:04, the stored value was `4ee7a9d2…` (an `artifacts/phase1-integration` build).
4. This explains every observation:
   - The toggle shows ON because the row exists and is allowed.
   - The preflight is false because the csreq doesn't match.
   - The standalone copy fails too, for the same reason.
   - Phase 0/1 worked because the agent was then the `.build/release` copy, which is the one LaunchServices resolves.
   - KeyloomBench works because the copy LaunchServices resolves for `com.keyloom.bench` is the oldest registration, which is the `.build` bench itself. That is luck: two `artifacts/*/KeyloomBench.app` copies are registered as well.
   - Accessibility (which backs PostEvent) fails the same way.
   - The app has the same exposure: at 02:11:22 the `com.keyloom.app` toggle resolved to `.build/arm64-apple-macosx/release/Keyloom.app`.

**Current state (02:30):** System Settings deleted the ListenEvent rows for agent, bench and app at 02:22:39, and the Accessibility rows at 02:22:52. Since then only `com.keyloom.app` ListenEvent has been re-added (02:24:12). The agent's latest checks return `Auth Right: Unknown (None)` / `authValue=1` (no row), not "denied". If the Settings UI still shows a KeyloomAgent row as ON, it is stale. Bench should now also preflight false until it is re-granted.

## Hypotheses

| # | Hypothesis | Verdict | Evidence |
|---|---|---|---|
| 1 | Duplicate bundle IDs plus LaunchServices make TCC store the wrong csreq | **Supported (root cause)** | See above. `lsregister -dump` lists `com.keyloom.agent` at: `.build/release/KeyloomAgent.app` (0x4604, oldest), `/private/tmp/claude-501/keyloom-dist/rc/…/KeyloomAgent.app` (stale), `.build/release/Keyloom.app/…/KeyloomAgent.app`, `/private/tmp/keyloom-session/KeyloomAgent.app`, 4× `artifacts/*/KeyloomAgent.app`, and `/Applications/Keyloom.app/…/KeyloomAgent.app` (0x468c, newest). |
| 2 | Designated requirement / CDHash | **Supported (mechanism)** | `codesign -d -r-`: every copy (agent, bench, app, artifacts) has `designated => cdhash H"…"` (ad-hoc), and each has a different CDHash. tccd prints the stored and actual cdhashes when it rejects. |
| 3 | Hardened runtime | Rejected | Bench is `adhoc,runtime` and works. tccd fails at the csreq match, before any runtime-related check. |
| 4 | Nested LoginItems structure | Rejected | The standalone ditto copy fails with the identical "Failed to match" line. |
| 5 | Info.plist differences | Rejected | Agent, bench and Phase‑0 agent have the same key set (`LSUIElement=true`, no `LSBackgroundOnly`). `CFBundleExecutable` matches the binary name in all of them. Only the version fields differ. |
| 6 | Quarantine / `com.apple.provenance` / Gatekeeper | Rejected | No `com.apple.quarantine` on any bundle. `com.apple.provenance` is on everything, bench included. `spctl -a -vv` says "rejected" for every bundle, bench and the Phase‑0 agent included. All signatures pass `codesign --verify --deep --strict`. |
| 7 | launchd vs LaunchServices launch / SMAppService / `AssociatedBundleIdentifiers` | Rejected as root cause | The failing runs were `open -n` launches. tccd attributes them to the agent itself (`Resp:{identifier=com.keyloom.agent}`), and they fail at the csreq match. `AssociatedBundleIdentifiers=com.keyloom.app` in the LaunchAgent plists did not redirect attribution for the observed runs. |
| 8 | Responsible-process attribution | Supported, as a test pitfall only | A `--diagnose` run straight from a terminal or IDE is attributed to that host (`responsible=com.google.antigravity-ide`), so its result says nothing about the agent. Only `open -n` / launchd runs are meaningful. |
| 9 | Agent vs bench code paths (preflight order, one-shot `input-monitoring-requested` marker, `--diagnose` path) | Rejected as root cause | In `--diagnose`, `CGPreflightListenEventAccess()` is the first call (`Sources/KeyloomAgent/main.swift:441-449`). tccd decides on code identity, not call order. The one-shot marker (`main.swift:471-477`) only means that a later start will not re-prompt. |
| 10 | "Listen-only tap created=true" proves the grant | Rejected | `--diagnose` printed `tap created=true` while tccd returned Unknown. Tap creation is not evidence of a grant, so don't rely on that line. |
| 11 | Red "!" with no toggle under System & App Protection Override | Undetermined | No tccd events reference this list. It is probably the same identity mismatch or an unsigned-app state, but this is unverified. |

No probe app was built. tccd logs both the stored and actual requirements and the path it resolved on each toggle, which answered the question directly without new prompts.

## Fix

- **Short term (this machine):** make the RC copy the only registered `com.keyloom.agent` / `com.keyloom.app`, then re-grant. See the procedure below.
- **Durable (code and packaging):**
  1. Sign with a stable identity. Use Developer ID, or for local RCs a self-signed "Code Signing" certificate in the login keychain. The DR then becomes `identifier "com.keyloom.agent" and certificate leaf = H"…"`. Every build signed with that identity satisfies it, so a resolved sibling copy stops mattering and grants survive rebuilds.
  2. Give dev and bench builds distinct bundle IDs, for example `com.keyloom.agent.dev`. That way `.build/` and `artifacts/` can never shadow the shipped identity.
  3. Store archived builds in `artifacts/` as `.zip`/`.tar` rather than bare `.app` directories, so LaunchServices and Spotlight never register them.

## Maintainer procedure (about 5 minutes)

Confirm the cause (read-only):
```sh
LSR=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
$LSR -dump | grep -E '^path:.*Keyloom(Agent)?\.app' -A2 | grep -E 'path:|identifier:'   # expect many com.keyloom.agent paths
# In another terminal, start streaming tccd, then toggle KeyloomAgent in Input Monitoring:
/usr/bin/log stream --info --predicate 'process == "tccd" AND (eventMessage CONTAINS "static code for: identifier com.keyloom" OR eventMessage CONTAINS "Failed to match existing code requirement")'
# A path other than /Applications/Keyloom.app/... on the toggle confirms the cause.
```

Fix (changes LaunchServices and TCC state; the maintainer runs these, not an agent):
1. Quit Keyloom and stop the agent (`launchctl bootout gui/$(id -u)/com.keyloom.agent 2>/dev/null`).
2. Unregister every non-RC copy:
   ```sh
   for p in "$PWD"/.build/arm64-apple-macosx/release/KeyloomAgent.app \
            "$PWD"/.build/arm64-apple-macosx/release/Keyloom.app \
            "$PWD"/.build/arm64-apple-macosx/release/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app \
            "$PWD"/artifacts/*/KeyloomAgent.app "$PWD"/artifacts/*/KeyloomBench.app \
            /private/tmp/keyloom-session/KeyloomAgent.app \
            /private/tmp/claude-501/keyloom-dist/rc/Keyloom.app \
            /private/tmp/claude-501/keyloom-dist/rc/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app; do
     $LSR -u "$p" 2>/dev/null; done
   ```
   Spotlight and the next `swift build` will re-register `.build`/`artifacts` copies. To keep them out, archive or rename the `artifacts/*.app` bundles, or move the `.build` bundles aside until the durable fix lands.
3. Re-register the RC copy: `$LSR -f -R /Applications/Keyloom.app`.
4. In System Settings → Privacy & Security, under both Input Monitoring and Accessibility: remove KeyloomAgent and Keyloom with "−", then add `/Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app` with "+" and turn it ON. With the `log stream` from above still running, the `static code for` line must now show the `/Applications/...` path.
5. Verify (the `--diagnose` run must be an `open -n` launch, not a terminal launch):
   ```sh
   open -n -W --stderr /tmp/kl-diag.txt /Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app --args --diagnose; cat /tmp/kl-diag.txt
   ```
   Expected: `Input Monitoring preflight=true` and `PostEvent preflight=true`. Note that this run reads the real snippet store; set `KEYLOOM_DB` via `open --env` to avoid that.
6. Re-grant KeyloomBench the same way if benchmarks are needed. Its rows were deleted at 02:22:39.
