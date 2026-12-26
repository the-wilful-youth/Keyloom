# Application compatibility harness

`Tools/KeyloomCompat` drives real apps against the installed Keyloom and records what actually appears in them. It's a
development tool. It's never bundled into Keyloom.app or any distribution artifact: `bundle-app.sh` and
`package-dist.sh` copy explicit binaries only.

## Run it

```sh
Scripts/bundle-compat.sh   # once per change to the harness
Scripts/compat-run.sh      # each release; options: --apps textedit,terminal  --cases cursor,stress  --repeat 25
Scripts/bench-isolated.sh  # the beta.1-equivalent performance run, under the same isolation (needs KeyloomBench grants)
```

Every release runs the full matrix once plus `--apps chrome,vscode,textedit --cases cursor,stress --repeat 25`, so rare
failures get a measured rate instead of a single lucky pass.

**One-time setup:** grant Accessibility to `~/KeyloomTest/tools/KeyloomCompat.app`. Open System Settings → Privacy &
Security → Accessibility, drag the app into the list and switch it on.
- It's signed with the local development identity, so the grant survives rebuilds.
- It never gets Input Monitoring.

**Before the run:** Keyloom's permissions must already be active, as shown on its Permissions screen. Keep your hands
off the keyboard and mouse for the few minutes it runs.

## What a run does

1. **Fresh fixtures.** Seeds a new test database with `Scripts/compat-check.sh`, in
   `~/KeyloomTest/compat/<version>-<stamp>/`.
2. **Fail-closed isolation.** Refuses to start while Keyloom.app is open (it never kills it), asks the production job to
   stop and waits up to 30 s until no `KeyloomAgent` of this user is left (otherwise it exits 5 without writing the
   marker), writes the test-isolation marker and starts the installed agent as a temporary launchd job
   `com.keyloom.agent.test.compat` (no Mach service, no XPC listener; `keyloom agent start` is refused under the
   marker since rc.1).
   - It proves the test agent and a diagnose child are both on the test database.
   - Whether the temporary job inherits the agent's Input Monitoring and PostEvent grants is **not yet verified at
     runtime** (the same open question as TE-01, R3); the run stops if the agent logs a missing permission.
   - The harness itself refuses to run unless the marker names `--db`.
3. **Per app.** Opens a disposable document or field, types real key events and reads the text back.
4. **Teardown.** Boots out exactly `com.keyloom.agent.test.compat` (no `pkill`, no PID kill), waits up to 30 s, and
   removes the marker only once no `KeyloomAgent` of this user and no test job remain; otherwise it leaves the marker,
   warns and exits 5. It compares the real database's SHA-256 before and after,
   and fails loudly on any change. The agent is left stopped.

**Outputs:**
- `matrix.md`: app × case;
- `cases.md`: expected vs actual for every case;
- `results.json`;
- `harness.log`;
- `real-db-checksum.txt`.

## Apps and how each is driven

| App | Framework | Disposable target | Closed by |
|---|---|---|---|
| TextEdit | AppKit NSTextView | `.txt` in the run folder | save (own file), close |
| Pages | iWork | `.rtf` in the run folder | close, discard |
| Xcode | native code editor | `.txt` in the run folder | save (own file), close |
| Safari | WebKit | local page with a `<textarea>` (no form, no script) | close tab |
| Google Chrome | Chromium | the same page, **separate instance** with its own profile folder | quit that instance |
| Visual Studio Code | Electron | `.txt`, **separate instance** with its own profile | quit that instance |
| Terminal | terminal + zsh line editor | a `vared` loop: lines go into a variable and are discarded, **never executed** | stop the loop, close |
| Microsoft Word | Office | `.docx` made by `textutil` | close, don't save |

**Never driven** (listed as untested, with the reason):
- **Discord, Teams:** Return or an inserted newline can send a message.
- **Mail:** drafts sync to the account.
- **Notes:** syncs to the account.

**App settings the harness changes:** the VS Code instance runs with screen-reader mode on, so its text is readable,
and with suggestions off, so Return is always a newline. These are harness settings, not Keyloom behaviour.

## Cases

Each case starts on a new line after a unique marker (`KLC01`…). The text after the marker is compared with the
expectation; line endings are unified and trailing whitespace is dropped.

| Case | Keys | Expected |
|---|---|---|
| delimiter | `kdel␣` | the `kdel` snippet: positive control for the delimiter trigger |
| plain | `;kplain` | the stored body, exact |
| multiline | `;kml` | three lines, exact |
| unicode | `;kuni` | exact Unicode scalars. If the app re-normalises, it's still verified and noted |
| template | `;ktpl`, Return, `;ktpl` | today's date, the time within ±2 min, and a counter that goes up by exactly 1 |
| cursor | `;kcur` then `X` | `<b>X</b>` |
| rapid | `;kplain` ×5, 40 ms per key, no pauses | five bodies, nothing extra |
| stress | the same at 12 ms per key (keys arrive while the agent inserts) | each shortcut expanded **or left exactly as typed** (skipped because typing continued); anything else is a failure: erased or interleaved characters |
| ⌥⌫ (K-01) | `see you kdelx` ⌥⌫ `␣` | the app's own result for `see you zzzzx` ⌥⌫ `␣`, and no expansion |
| ⌘⌫ | the same with ⌘⌫ | the same rule |
| long, max | `;klong` (2,000 characters), `;kmax` (19,998) | every numbered token, in order |
| multiline in Terminal | `;kml` | **refused** (TerminalSafety): `;kml` stays, the agent sets its "blocked" flag, and the shell sink records **no submitted line** |

Expected bodies are read from the test database, so they always match the fixtures.

**Statuses:**
- **verified:** the expected text was read back.
- **FAILED:** mismatch; expected and actual are in `cases.md`.
- **unsupported:** the text can't be read in this app.
- **untested:** not installed, never driven, or aborted (reason given).

## Safety rules

- **Typing guard:** before every key, the target app must be frontmost; before every case and every cleanup key, its
  focused window must be the harness's own (`keyloom-compat` in the title). Otherwise the app is aborted and its
  remaining cases are untested. Nothing is typed anywhere else.
- **No submitting, no user documents:** nothing is submitted or sent, and no user document is opened. Cleanup presses
  only discard buttons, on the harness's own window.
- **Reading text:** Accessibility first. If an app doesn't expose its text, the fallback is ⌘A ⌘C, after which the
  clipboard is restored exactly (every item and type). Clipboard managers may still record the copy.
- **Safari history:** Safari isn't isolated, so the local test page appears in its history.

## Other modes (no typing)

- `--watch-permissions SECONDS`: logs Keyloom's permission rows next to the agent's own published state, every 250 ms. A
  row saying "active" while the agent isn't READY is a defect.
- `--dump BUNDLE_ID`: the windows' Accessibility contents (e.g. which System Settings rows exist).
- `--probe KEY`, `--windows BUNDLE_ID`, `--list`: diagnosis.

## Permissions on macOS 27.3 (found with these modes)

- The "System & App Protection Override" row is Accessibility-class: it covers **both** listening and posting. Resetting
  only Input Monitoring or PostEvent changes nothing while it exists.
- Its switch is inside the row's ⓘ Details sheet, not in the list.
- `tccutil reset <service> com.keyloom.agent` (per bundle, never all apps) is the reproducible way to revoke while running.
- Revoking doesn't stop a running tap: the agent stays up but receives nothing. The app detects this with a fresh check and
  restarts the agent (`restartRevoked`).

## Extending

To add an app, add a `Target` in `Tools/KeyloomCompat/main.swift`:
- bundle ID;
- disposable document kind;
- shared or isolated launch.

If driving it could send, submit or sync something, set `unsafe`. Run `KeyloomCompat --self-test` (also run by
`bundle-compat.sh`) after changing the comparison helpers.
