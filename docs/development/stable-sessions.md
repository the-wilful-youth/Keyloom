# Stable-release sessions (1.0.0)

Batched runbook for the remaining maintainer-run validation (AGENTS.md: batch manual involvement). **Every session is
NOT RUN.** Nothing here authorises a step: each session lists its own approvals, requested at the point they're needed.
For every result record: build, macOS version and build, Mac model, date, outcome (PASS / FAIL / NOT RUN / NOT
VERIFIED), defects, in [testing.md](testing.md#validation-status) and [VALIDATION_BACKLOG.md](../VALIDATION_BACKLOG.md).
Production data is never used for destructive or state-changing checks; use disposable databases.

Candidate: **1.0.0, build 25** (decided 2026-12-19: 1.0.0-rc.1 / build 24 was never built or published; the sessions run on the final build) (`KeyloomVersion` and `CFBundleVersion` in both Info.plists). Upgrade testing starts
from 1.0.0-beta.2 (build 22), the latest published build; beta.3 was never published.

Order: S0 → S1 → S2 → S3 → S4; S5 any time (other hardware); S6 last, on the final artifact. S3 and V-15 (S4) are
**BLOCKED** until their procedures are written and reviewed.

## S0 — Release-signed build (1.0.0, build 25) — PASS (2026-12-19)

Result: commit `faa4cab`, output `~/KeyloomRelease/v100-b25/Keyloom.app`; CDHashes app `5adc659c…`, CLI `188cdbc9…`, agent `474417ca…` (full values and checks in [testing.md](testing.md#validation-status)). Use these for S1 P1 and the S6 identity check.

- **Prerequisites:** the 2026-12-18 and 2026-12-19 fixes committed on the release branch by the maintainer (an
  uncommitted tree gives an artifact that can't be traced to a commit); version `1.0.0`, build 25, in
  `Configuration/Keyloom-Info.plist` and `Configuration/KeyloomAgent-Info.plist` (done in source;
  [release-process.md](release-process.md#packaging): `package-app.sh` refuses a `KeyloomVersion` core that differs
  from `CFBundleShortVersionString`); release keychain available ([release-process.md](release-process.md)).
- **Why / effect / risk:** produces the release-signed candidate every later session uses. Nothing is installed,
  launched or registered; the output copies are unregistered from LaunchServices. While the keychain is unlocked (the
  second, near no-op build plus signing; up to its 300 s auto-lock if the run is killed) any process of the same user
  can sign with it ([release-process.md](release-process.md)).
- **Steps** (maintainer, repository root, on the release commit):
  ```sh
  git status --porcelain                                  # must print nothing
  git rev-parse HEAD                                      # record
  env | grep -E '^(SIGN_ID|KEYLOOM_|NOTARY_PROFILE)='     # must print nothing (stray overrides change the identity)
  for p in Configuration/Keyloom-Info.plist Configuration/KeyloomAgent-Info.plist; do
    plutil -extract KeyloomVersion raw "$p"; plutil -extract CFBundleVersion raw "$p"; done   # 1.0.0 / 25, twice
  Scripts/test.sh && Scripts/test-cli.sh
  DIR="$HOME/KeyloomRelease/v100-b25"; test ! -e "$DIR" && mkdir -p "$DIR"      # new, outside the repo, owned by you
  Scripts/release-sign.sh --out "$DIR" --scratch "$HOME/KeyloomRelease/scratch-b25"
  ```
  `--scratch` (passed through to `package-app.sh`) keeps the build out of the shared `/private/tmp` default, which
  another local account could pre-create (security audit SA3-4). Type the keychain password only into the script's own
  prompt.
- **Script behaviour to know** (`release-sign.sh`, `package-app.sh`, `bundle-app.sh`, `sign-id.sh`): honours
  `KEYLOOM_RELEASE_SHA1` and `KEYLOOM_RELEASE_KEYCHAIN` (hence the `env` check); the warm-up prints sign-id.sh's
  "ad-hoc signing … permissions must be re-granted" note, which is expected here; builds only in the scratch path, never
  in `.build`; unregisters its outputs from LaunchServices (`lsregister -u`). It replaces `DIR/Keyloom.app` (`rm -rf`),
  so **never pass `/Applications` as `DIR`**. The warm-up already leaves an **ad-hoc** `DIR/Keyloom.app`; if signing
  fails, delete it. `release-sign.sh` checks that the identity is in the keychain before signing but doesn't verify the
  signed output's leaf certificate; `package-app.sh` prints `Authority` for the app only. Check all three here.
- **Verification:**
  ```sh
  A="$DIR/Keyloom.app"; codesign --verify --strict --deep --verbose=2 "$A"
  for b in "$A" "$A/Contents/MacOS/keyloom" "$A/Contents/Library/LoginItems/KeyloomAgent.app"; do
    echo "== $b"; codesign -dvvv "$b" 2>&1 | grep -E '^(Identifier|Authority|CodeDirectory|CDHash)'; done
  T=$(mktemp -d); for b in "$A" "$A/Contents/MacOS/keyloom" "$A/Contents/Library/LoginItems/KeyloomAgent.app"; do
    rm -f "$T"/leaf*; (cd "$T" && codesign -d --extract-certificates=leaf "$b" 2>/dev/null)
    echo "$(shasum -a 1 <"$T/leaf0" | cut -c1-40 | tr a-f A-F)  $b"; done; rm -rf "$T"
  for p in "$A/Contents/Info.plist" "$A/Contents/Library/LoginItems/KeyloomAgent.app/Contents/Info.plist"; do
    plutil -extract KeyloomVersion raw "$p"; plutil -extract CFBundleVersion raw "$p"; done
  codesign -d -r- "$A/Contents/Library/LoginItems/KeyloomAgent.app"
  ```
  **Expected:** identifiers `com.keyloom.app`, `com.keyloom.cli`, `com.keyloom.agent`; `Authority=Keyloom Release` and
  `flags=…(runtime)` on all three; three leaf lines equal to `Packaging/release-signing-sha1.txt`
  (`BE887DBF11D6AF665CC040DA89B184375A27048A`); `1.0.0` / `25` twice; the designated requirement names
  `com.keyloom.agent` and the certificate (record its exact form); `release keychain locked` printed at the end (the
  trap prints it on failure paths too, so it doesn't by itself mean success). Record the three CDHashes for S1 P1.
- **Stop if / recovery:** tests fail (nothing signed); warm-up fails (keychain never unlocked); wrong password or
  "identity … is not in …" (the trap re-locks; `rm -rf "$DIR"`; a missing identity is restored with
  `Scripts/release-signing-setup.sh --restore`, [release-process.md](release-process.md)); no `release keychain locked`
  line (`security lock-keychain ~/Library/Keychains/keyloom-release.keychain-db`); another authority or leaf
  (`rm -rf "$DIR"`, don't package, re-check the `env` output).
- **Closes:** release checklist items 2–3 for the candidate; item 1 once the tag exists and matches CHANGELOG and
  [release notes](../releases/1.0.0.md).
- **Approvals:** unlocking the release keychain and signing; the LaunchServices unregister the script performs.

## S1 — TE-01 isolated runtime test — PASS (2026-12-19)

Result: build 25 (`faa4cab`), Option A (`com.keyloom.agent.test.te01`, `pid 8150`), candidate app (`pid 8173`), production `com.keyloom.agent` stayed `state = not running`, `runs = 1`, `0` `Successfully spawned` events in `/usr/bin/log show`, prod DB unchanged (`48ed6b42…b30c4`), prefs restored (`plutil -p` identical). Evidence: `~/KeyloomTest/s1-b25-20261219-060011/` ([testing.md](testing.md#validation-status)).

Follow [te01-option-a.md](te01-option-a.md) exactly (preflight, runtime, teardown, failure handling, verdicts).
- **Prerequisites:** S0 build (1.0.0, build 25); the installed build-23 app not running.
- **Closes:** TE-01 (and records TE-02's CLI refusals only if exercised; see S3).
- **Approvals:** the eight listed in that document, separately.

## S2 — Interface, keyboard, VoiceOver and text fidelity — NOT RUN

- **Prerequisites:** S1 PASS (it proves the isolated setup below doesn't reach the production agent); S0 candidate.
- **What this setup can't test.** The TE-01 temporary job has **no `MachServices`** and no `KEYLOOM_LAUNCHD_JOB`, so
  the agent starts no XPC listener ([te01-option-a.md](te01-option-a.md), specification and explicit limitations).
  XPC-backed flows can't be validated here: **forms** (the form panel at expansion time), **Pause/Resume**, agent
  details and the **permission request**; an isolated app doesn't even open an XPC connection
  (`AgentMonitor.swift:882`, `connect` returns nil under isolation). **Status displays don't use XPC** (source
  inspection 2026-12-19): the running state comes from the agent's Darwin notification state, accepted only for a live,
  identity-checked candidate agent (`readStatus`, `AgentMonitor.swift:371-385`), and the Permissions rows from that
  status plus an `--diagnose` run of the embedded agent. So source predicts U1's status and P1's rows show the agent
  running; this is evidence class 1 only, so U1 and P1 are judged at runtime (PASS / FAIL), not assumed. Agent details
  (version, snippet count) and Pause stay unavailable here. The XPC-backed flows need the disposable-account session
  (draft procedure B0 in [runtime-procedures-draft.md](runtime-procedures-draft.md)).
- **Disposable database (exact).** Before preflight, with no marker present, using the candidate CLI (`KEYLOOM_DB` set
  only on these commands, never exported, so P4's "`KEYLOOM_DB` unset" holds afterwards). These are the build-23 test
  snippets, read from `~/KeyloomTest/beta3-accept/db/keyloom.sqlite3` on 2026-12-19:
  ```sh
  K="<OUT>/Keyloom.app/Contents/MacOS/keyloom"        # the S0 candidate CLI
  W="$HOME/KeyloomTest/v100-s2"                         # must not exist yet
  mkdir -m 700 "$W" "$W/db"
  KEYLOOM_DB="$W/db/keyloom.sqlite3" "$K" add --shortcut ';kok' --content 'plain ok'
  KEYLOOM_DB="$W/db/keyloom.sqlite3" "$K" add --shortcut ';kclip' --template --content '[{clipboard}]'
  KEYLOOM_DB="$W/db/keyloom.sqlite3" "$K" add --shortcut ';kform' --template --content '{field:name|label=Name} done'
  KEYLOOM_DB="$W/db/keyloom.sqlite3" "$K" list         # expect exactly these three
  ```
  The name defaults to the shortcut and the trigger to immediate, as in build 23. Each `add` posts Keyloom's change
  notification (`ChangeNotification.post()` in the CLI), so a running agent re-reads its own database; it doesn't
  change any database but the one in `KEYLOOM_DB`. This step needs approval (2) of te01-option-a.md. P4 then uses
  `$W/db/keyloom.sqlite3`.
- **Setup and launch (exact):** use [te01-option-a.md](te01-option-a.md) unchanged: preflight P1–P11 (including the
  mandatory preference backup P9 and the marker P11, whose first line is `$W/db/keyloom.sqlite3`), then runtime R1–R4
  (bootstrap the test job; R2 identity; R3 agent still running with no Input Monitoring denial in its log; open only
  `<OUT>/Keyloom.app` by path and confirm its CDHash). **S2 skips R5 and R6** and gives **no TE-01 verdict**. After the
  checks below run R7 (production spawn check) and teardown T1–T10, including the preference restore T8. The app writes
  six text-substitution keys into `com.keyloom.app` at launch, which is why P9 and T8 are mandatory. Failure handling
  F1–F4 applies.
- **Results file:** `~/KeyloomTest/v100-s2/v28-results-build25.md`. Copy the table below into it with the columns ID,
  Action, Expected, Actual, Result (PASS / FAIL / NOT RUN / NOT VERIFIED), Notes; add V-08 results under it. Then
  record the summary in [testing.md](testing.md#validation-status) and V-28 / V-08 in
  [VALIDATION_BACKLOG.md](../VALIDATION_BACKLOG.md).
- **Don't reuse** the build-23 helper `~/KeyloomTest/beta3-accept/v28-session.sh`: its teardown uses `pkill`, which is
  not allowed. Don't reuse the build-23 results file either.
- **V-28 steps (17 checks).** Copied 2026-12-19 from `~/KeyloomTest/beta3-accept/v28-results.md` (build-23 checklist,
  outside the repository); R2, R3 and R4 refer to te01-option-a.md. Don't save edits: use Revert. VoiceOver on/off:
  ⌘F5; VO = Control-Option.

  | ID | Action | Expected |
  |---|---|---|
  | U1 | App opens (R4) | main window appears with sidebar (Library, Folders + counts), snippet list, editor; toolbar status shows the agent running (source predicts it without XPC; judge at runtime) |
  | U2 | Drag the main window to its smallest size, then back to large | min about 760 × 480; nothing clipped or overlapping; Save/Revert bar stays visible; list and editor usable |
  | U3 | At the smallest width, View → Show Inspector (⌥⌘I) | inspector opens as a sheet, closes cleanly |
  | E1 | Click `;kok` | name as heading, shortcut `;kok`, trigger and Enabled row, text "plain ok" |
  | E2 | Type one character in the text, then Revert | Revert asks for confirmation; after confirming, text is "plain ok" again; no freeze |
  | E3 | Click `;kclip`; collapse and expand the preview; open the Insert menu | preview shows `[…clipboard…]`; toggle works; Insert menu opens and closes |
  | E4 | Click `;kform` | form fields / Try Form visible in the inspector; nothing clipped (don't run Try Form: forms are XPC-backed) |
  | S1 | ⌘, then click each of the 10 Settings categories | each opens its own page; labels readable; long labels wrap, none cut off |
  | S2 | Settings → Appearance: switch Dark, Light, System (restored by T8) | whole app switches without restart; text readable in both |
  | O1 | Settings → Show Welcome Guide; step through with Continue/Back only; close it | steps readable and understandable; don't click grant or Start buttons |
  | P1 | Settings → Permissions | the original expects states matching System Settings (agent running, permissions granted), nothing claiming missing. Evidence to compare with: R2 is identity only (pid, path, CDHash); permission evidence is P5 (`input-monitoring-requested` present) and R3 (no denial in the agent log). Source predicts the rows without XPC (status plus `--diagnose`); judge at runtime |
  | M1 | Click the menu bar icon | menu opens: status, Pause/Resume, Stop Expansion Agent…, snippets, Settings, updates, Quit Keyloom. Look only; don't click Stop or Pause (XPC-backed) |
  | K1 | VoiceOver off: Tab / Shift-Tab through main window, editor, Settings | focus ring visible, reaches every control, no trap; ⌘S and ⌥⌘I work |
  | VO1 | VoiceOver on, main window: VO-arrows through sidebar, list, toolbar | each item has a meaningful name and role; snippet rows read name and shortcut; **+** split button announced with its menu |
  | VO2 | VoiceOver, editor (`;kok`) | name, shortcut, trigger, Enabled switch, text, Save, Revert, preview toggle ("Show/Hide preview") announced with label and role; no unnamed button |
  | VO3 | VoiceOver, Settings | category list and each page's controls labelled; Permissions rows read state |
  | VO4 | VoiceOver, menu bar: VO-M twice (menu extras), open Keyloom's menu | icon announced as Keyloom; status line ("Expansion: …") and items read |

  Further expected behaviour: the UI robustness list in [testing.md](testing.md#validation-status).
- **V-08 steps (without forms):** turn System Settings → Keyboard → Text Input "Use smart quotes and dashes" (and Text
  Replacement) ON. In the body, the shortcut and a variable value (Settings → Templates), type `"x"`, `--`,
  `https://example.com/a?b=1` and `{"k":1}`; save; quit (⌘Q) and reopen by path as in R4; check the stored text;
  expand the plain snippet in TextEdit. Restore the system setting. While the app is open, also note (observation
  only) whether the Edit menu shows a Substitutions submenu and, if so, whether its items are off (D-3). The
  **form-field** part of V-08 is not run here (forms are XPC-backed) and stays open.
- **Expected:** all 17 rows PASS; V-08 text identical in body, shortcut and variable value
  after save, reopen and expansion.
- **Stop if:** a freeze, data loss, or unsaved-edit loss; any accessibility blocker (record and continue the rest).
- **Closes:** all 17 V-28 rows if they pass, and V-08 (runtime half) for body, shortcut and variable value. The V-08
  form field and the XPC-backed flows (forms, Pause, details) stay open for the disposable-account session.
- **Approvals:** the te01-option-a.md approvals for the disposable database, setup and teardown (marker, preference
  backup and restore, test job, opening the candidate app, LaunchServices); VoiceOver use; the temporary change to
  the system smart-quotes setting.

## S3 — Lifecycle and data (disposable data only) — BLOCKED

**BLOCKED:** no S3 check may run until its procedure is written down (exact commands, setup, expected result,
teardown, evidence) and reviewed. **Draft procedures now exist** for every item except V-12 in
[runtime-procedures-draft.md](runtime-procedures-draft.md) (drafted from source 2026-12-19, **not yet reviewed**); each
item stays BLOCKED until the maintainer reviews and approves its draft. What the drafts resolve is noted below the table.
Original gaps:

| Check | What's missing | Status |
|---|---|---|
| **V-09** restore and Delete All with app and agent running: no freeze, agent stopped first, windows reopen | the disposable setup with a test agent: how the agent runs against a disposable database so that "agent stopped first" is exercised without touching the production job | BLOCKED |
| **V-33** two forms raced (stale result refused), all-or-nothing insertion; Escape cancels; non-default values typed | forms need the agent's XPC service, which the TE-01 test job doesn't provide; how to produce the race reproducibly | BLOCKED |
| **V-31** a template whose `{clipboard}` holds ⌃O, ⌃D or Esc is refused in Terminal (beep, nothing erased); Tab still expands | a reviewed procedure. The build-23 helper `~/KeyloomTest/beta3-accept/repro-v31.sh` (reviewed 2026-12-19) must **not** be reused: its teardown runs `pkill -x KeyloomAgent`, it starts the agent with `open -n`, writes and deletes the `com.keyloom.agent` preferences (including `rm` of the plist) and replaces the clipboard | BLOCKED |
| **V-12** tap disabled by timeout is re-enabled with backoff | how to make macOS disable the event tap by timeout | BLOCKED |
| **V-19** sleep/wake, logout/login with start at login, fast user switching: expansion resumes, no duplicate agent | the steps and the accounts; how the production login items are protected | BLOCKED |
| **S-05 / V-21** an unsigned XPC client is rejected; `DYLD_INSERT_LIBRARIES` against the agent has no effect (hardened runtime); no network activity with sync on | the unsigned client and the injection probe; for the network part, `Scripts/measure-network.sh PID LABEL` (reviewed 2026-12-19: one `lsof` and one `nettop` sample of one pid, a `kill -0` existence probe, writes `Benchmarks/results/net-LABEL-*.txt`, git-ignored) is only a single snapshot, so the duration, which process (sync runs in the app) and the sync setup are still missing | BLOCKED |
| **TE-02** under isolation, candidate CLI `keyloom agent start` and `keyloom sync setup <tmp>` are refused or use no Keychain; `agent status` and `agent stop` work | the isolated setup (marker, which agent is running, where `sync.json` lands) and when `agent stop` may run | BLOCKED |
| **SA-3** Export Backup from the app's save panel into the data folder (or onto a lock file) is refused | the isolated app setup and the exact target paths | BLOCKED |

- **Draft status:** V-31, SA-3, TE-02, V-19a (sleep/wake), S-05a (DYLD) and V-21 (network) have isolated drafts in this
  account; V-09 is partly isolated (restore) and needs account B for "agent stopped first" and Delete All; V-33, V-19b
  (logout, fast user switching) and S-05b (non-matching XPC client) need the disposable account B, because an isolated
  app never opens XPC. **V-12 has no reviewed procedure** (no known safe way to make macOS time out the tap).
- **Stop if (once unblocked):** any production-database change; an agent that won't stop (no `pkill`, no PID kill);
  identity uncertain.
- **Closes (once run):** V-09, V-33, V-31, V-12, V-19, V-21, S-05 runtime, TE-02 runtime, SA-3 runtime.
- **Approvals:** each item's setup separately (test agent and launchd steps, marker, logout/login, security probes).

## S4 — Long runs — PARTLY BLOCKED

- **V-14 (available):** `Scripts/measure-idle.sh 1800 30` against the candidate agent (installed and granted); don't
  type during the run. The script never starts, stops or rebuilds the agent (it only probes the pid with `kill -0`),
  and picks the first process matching `KeyloomAgent.app/Contents/MacOS/KeyloomAgent` unless `KEYLOOM_PID` is set:
  check with `ps -o command= -p <pid>` that the pid is the installed candidate agent and pass it as
  `KEYLOOM_PID=<pid>`; also set `KEYLOOM_AGENT_APP` to the candidate agent bundle, or the script's CDHash line
  describes the `.build` agent (`measure-idle.sh:31`). Expected: idle CPU < 0.1 %, 0 idle wakeups, no footprint growth (AGENTS.md budgets).
- **V-15 — BLOCKED.** **Do not run `Scripts/bench-dataset.sh` in release validation.** It runs
  `pkill -x KeyloomAgent` (line 22), restarts an agent against the generated dataset with
  `open -n --env KEYLOOM_DB=…` (by default the `.build` release agent, not the candidate, unless `KEYLOOM_AGENT_APP` is
  set), leaves that agent running on the dataset, and doesn't use the test-isolation marker. Don't replace its `pkill`
  with a manual PID kill or any other unreviewed way of stopping processes. V-15 stays BLOCKED until a reviewed
  procedure exists. A `pkill`-free draft (dataset database under the marker, a temporary test job, an existing granted
  KeyloomBench.app run with `open -g -W -n`) is in [runtime-procedures-draft.md](runtime-procedures-draft.md), not yet
  reviewed. (`Scripts/gen-dataset.py N OUT.json [TEMPLATES]` only writes a JSON archive.)
- **Stop if:** the agent isn't the candidate build; unexplained CPU or memory growth (record, don't retune).
- **Closes:** V-14 (V-15 when unblocked).
- **Approvals:** each run separately (long duration; installing the candidate).

## S5 — macOS 14, 15 and 26 — NOT RUN (required before 1.0.0)

- **Decision (maintainer, 2026-12-18):** the minimum stays macOS 14.0, and 1.0.0 requires testing on 14, 15 and 26.
- **Steps:** on each of macOS 14, 15 and 26 (Apple Silicon; Intel only if claimed): install, grant, expand in TextEdit,
  Safari and one Electron app, start at login, upgrade from beta.2. Record version, build and model.
- **Closes:** V-16.
- **Approvals:** access to other Macs.

## S6 — Packaging and install — IN PROGRESS

So far (2026-12-19): steps 1, 3 and 4 PASS: artifacts in `~/KeyloomRelease/dist-1.0.0`, checksums OK, ZIP and DMG app CDHashes equal S0, manifest fields correct and signature `VALID` ([testing.md](testing.md#validation-status)). Open: step 2 (visual DMG inspection), 4.vi (manifest version = tag, after tagging), 5–6 (clean install, beta.2 upgrade), 7–8 (after publication).

- **Prerequisites:** S0–S4 done or their limitations explicitly accepted by the maintainer; final release commit.

**Before publication**

**Notarisation and stapling: not performed.** Maintainer decision: no paid Apple Developer Program membership, so no Developer ID ([release-process.md](release-process.md), [code-signing.md](code-signing.md)); options compared in [release-decisions-1.0.md](release-decisions-1.0.md). With `NOTARY_PROFILE` unset,
`package-dist.sh` prints `note: notarisation skipped …` and leaves the DMG itself unsigned (it is code-signed only on the
notarisation path); with it set, the script stops because the app isn't Developer ID-signed. So
`env | grep NOTARY_PROFILE` must print nothing.

1. `Scripts/package-dist.sh --app <S0 app> --out DIR` (a GUI session; the terminal asks once for Finder Automation).
   It prints the notarisation-skipped note, `SHA256SUMS.txt`, the line `size Keyloom-1.0.0.zip: N bytes (for the
   update manifest)`, `gatekeeper: … rejected` lines (expected for a non-notarised build) and finally the ZIP and DMG
   paths.
2. The mandatory [Manual DMG inspection](release-process.md#manual-dmg-inspection), exactly as written there.
3. **Artifact identity:** the app in the ZIP and in the DMG must be the S0 candidate. With `S0=<S0 DIR>/Keyloom.app`:
   ```sh
   cdh() { codesign -dvvv "$1" 2>&1 | sed -n 's/^CDHash=//p'; }
   same() { for rel in "" /Contents/MacOS/keyloom /Contents/Library/LoginItems/KeyloomAgent.app; do
     a=$(cdh "$S0$rel"); b=$(cdh "$1$rel"); [ -n "$a" ] && [ "$a" = "$b" ] && echo "same: ${rel:-app}" || echo "DIFFERENT: ${rel:-app}"; done; }
   X=$(mktemp -d); ditto -x -k DIR/Keyloom-1.0.0.zip "$X"; same "$X/Keyloom.app"; rm -rf "$X"
   same "/Volumes/Keyloom 1.0.0/Keyloom.app"   # while the DMG is mounted for the inspection (before its step 10)
   codesign --verify --strict --deep "/Volumes/Keyloom 1.0.0/Keyloom.app"   # package-dist checks only the image
   cmp Packaging/update-public-key.txt "$S0/Contents/Resources/update-public-key.txt"
   ```
   If a second copy is mounted, Finder appends " 1" to the volume name: eject it first.
   Expected: six `same:` lines. `package-dist.sh` copies the app with `ditto` into both artifacts and already checks
   the extracted ZIP with `codesign --verify --strict --deep`; this step adds the identity comparison.
4. **Update manifest** (`Scripts/release-sign-manifest.swift`; [updates.md](updates.md#signing-a-release-manifest-per-release)):
   1. Attach the key volume (a copy of `KeyloomKeys.dmg`); detach it after step iii.
   2. Write `DIR/manifest.json` in the [manifest format](updates.md#manifest-format). The script requires `version`,
      `build`, `minimumSystemVersion`, `url`, `sha256`, `size`, `releaseNotes` and `publishedAt`: `"version":
      "1.0.0"`, `"build": 25`, `"minimumSystemVersion": "14.0"`, `url`
      `https://github.com/the-wilful-youth/Keyloom/releases/download/v1.0.0/Keyloom-1.0.0.zip`, `sha256`
      **only the 64-character hex value** from the `Keyloom-1.0.0.zip` line of `DIR/SHA256SUMS.txt` (not the
      whole line), `size` the number from step 1, `publishedAt` the current UTC time (ISO 8601; the script refuses one
      more than a day in the future), and optionally `expiresAt` (after `publishedAt` and in the future; updates.md
      recommends about 90 days). Types matter: `build` and `size` are JSON integers, `releaseNotes` a string, dates
      without fractional seconds. The script checks only that `version`, `build`, `minimumSystemVersion` and
      `releaseNotes` are present (it validates `url` https, `sha256`, `size` and the dates); a wrong type, for example
      `"build": "24"`, would be signed and then fail to decode in the app.
   3. From the repository root:
      `swift Scripts/release-sign-manifest.swift --key /Volumes/KeyloomKeys/update-key/keyloom-update-private-key.b64 --manifest DIR/manifest.json`.
      It refuses a key that is a symlink, not owned by you, accessible by group or others, or inside a git work tree;
      validates the fields above; signs; self-verifies; writes `DIR/manifest.json.sig`; and prints `public key: …`,
      which must equal the key line of `Packaging/update-public-key.txt`.
   4. **Independent verification with the public key only.** These are the verification lines of the "Check the
      update key" block in [release-process.md](release-process.md#key-ceremony-once), with this release's paths. Do
      **not** run that block's test-manifest lines (`mkdir … printf …`, the `--key` signing line) or its cleanup
      (`rm -rf /private/tmp/keyloom-keycheck`):
      ```sh
      PUB=$(grep -v '^#' Packaging/update-public-key.txt | head -1)
      swift - "$PUB" DIR/manifest.json DIR/manifest.json.sig <<'EOF'
      import CryptoKit; import Foundation
      let a = CommandLine.arguments
      let key = try Curve25519.Signing.PublicKey(rawRepresentation: Data(base64Encoded: a[1])!)
      let sig = Data(base64Encoded: try String(contentsOfFile: a[3], encoding: .utf8).trimmingCharacters(in: .whitespacesAndNewlines))!
      print(key.isValidSignature(sig, for: try Data(contentsOf: URL(fileURLWithPath: a[2]))) ? "VALID" : "INVALID")
      EOF
      ```
      Expected: `VALID`. Don't reformat `manifest.json` after signing.
   5. Compare the manifest's `sha256` with the hex value of the ZIP line in `DIR/SHA256SUMS.txt`, and its `size` with
      step 1; then in `DIR`: `shasum -a 256 -c SHA256SUMS.txt` passes.
   6. **Not checkable yet:** that the manifest `version` equals the tag `v1.0.0` (release checklist item 8). The
      tag doesn't exist until the maintainer creates it; check it then, before publishing.
5. **Clean second account, unquarantined:** install the candidate from the DMG into `/Applications`, onboarding,
   grants, expansion. **BLOCKED for the quarantined path:** no reviewed way exists to give a local copy the quarantine
   attribute a download would have before publication, so Open Anyway on a downloaded copy can't be checked here (see
   step 8).
6. In-place upgrade beta.2 → candidate on an account with data: grants and snippets kept, agent re-registered
   ([release-process.md](release-process.md#release-checklist) item 4).

**After publication** (the maintainer publishes separately, as a **normal** GitHub release marked latest, not a pre-release: stable builds skip pre-releases, `UpdateChecker.swift:100-101`, `:161`)

7. Check for Updates against the live GitHub API from beta.2 (a prerelease build, so it includes all releases): 1.0.0 is offered with its verified manifest.
8. In the clean account, download the published DMG with a browser and check that it carries the quarantine attribute
   (`xattr -p com.apple.quarantine <dmg>` prints a value); install, Open Anyway, onboarding, grants, expansion.

- **Expected:** every inspection step passes; the artifacts contain the S0 app; the manifest signs, self-verifies and
  verifies `VALID` with the public key; install and upgrade keep data and permissions; update discovery behaves per
  channel.
- **Stop if:** the DMG inspection fails (don't publish); any CDHash differs; the manifest doesn't verify or its public
  key differs; data or grants lost on upgrade.
- **Closes:** release checklist items 4, 8 (once the tag check in 4.vi is done) and 9; the DMG gate; the
  install/upgrade/update items in [testing.md](testing.md#outstanding).
- **Approvals:** packaging a distributable artifact; attaching the update key volume and signing the manifest; the
  clean account; installing over `/Applications`; publishing stays a separate maintainer step.
