# macOS Compatibility Matrix and Expansion Engine Audit

Status: 1.0.0-beta.1 (build 15) tree, audited 2026-12-07 from source code, unit tests, the bench harness and the recorded validation results. **Nothing was run on hardware for this audit.** No cell is marked better than its evidence. Where this file and [user-guide/compatibility.md](user-guide/compatibility.md) or [development/testing.md](development/testing.md#validation-status) disagree, those files hold the runtime results and this file holds the code audit.

## Evidence levels

| Label | Meaning |
|---|---|
| **verified** | Observed at runtime on real hardware and recorded in testing.md or benchmarks.md |
| **reported** | An external tester said it works. Not independently verified, no diagnostics |
| **works-by-design, unverified** | The code handles the case and unit tests may cover the pure logic, but it hasn't been exercised at runtime |
| **theoretically supported** | No Keyloom-specific code stands in the way, but nothing has been tested (compatibility matrix only) |
| **untested** | No evidence either way |
| **Keyloom defect** | The code behaves wrongly. Priority P0 (data loss or security, ship-blocking) to P4 (cosmetic or docs) |
| **OS limitation** | macOS prevents it. Keyloom can only document it |
| **unknown** | Depends on app or OS behaviour nobody has checked |

### Limits of the existing runtime evidence

- **The benchmark doesn't use a real keyboard.** `KeyloomBench` posts synthetic events with `virtualKey: 0` and a Unicode string (Benchmarks/KeyloomBench/main.swift:123-137). Keyboard layouts, dead keys, IMEs, key repeat and real `keyboardGetUnicodeString` translation of hardware keys are not exercised by "1,000/1,000" or "17/17".
- **The benchmark checks what the agent posted, not what the app shows.** Its tap counts the agent's backspaces and decodes the agent's Unicode strings (main.swift:146-163). Whether TextEdit rendered the right text was checked by eye in the manual TextEdit session only.
- **One Mac, one app.** Everything verified is on macOS 27.3 (26C5056a), Apple M1 (MacBookAir10,1), in TextEdit.

---

## Part 1: Expansion engine audit

How it works (file:line references are to the current tree):

- A listen-only tap at `cgSessionEventTap`, tail-appended, receives keyDown and mouse-down events (Sources/KeyloomAgent/main.swift:243-249). It can't delay or swallow typing, so the shortcut always reaches the app first and is erased afterwards (ADR-2).
- Per keyDown (main.swift:55-92): skip the agent's own events (marker `0x4B4C4F4D`), bump `typingGeneration`, then reset the buffer if paused, an IME is active, Secure Input is on, ⌘ or ⌃ is held, or the app is excluded. Delete pops one character. Return, Tab, Esc, Forward Delete, arrows, Home/End and Page Up/Down reset. Otherwise the key's Unicode string is appended. A length of 0 (dead key) or a control character resets.
- Matching (Sources/KeyloomCore/ShortcutIndex.swift:77-95): immediate shortcuts first, longest first. Delimiter shortcuts need a whitespace or punctuation delimiter and a non-alphanumeric character (or the start of the buffer) before them.
- Insertion (Sources/KeyloomAgent/Insertion.swift:23-47): N × Delete keycode, then the text as Unicode-string keyDown/keyUp pairs on **virtual key 0** (`kVK_ANSI_A`) in chunks of at most 20 UTF-16 units that never split a grapheme cluster (ShortcutIndex.swift:125-141), then ← presses for `{cursor}`. `flags = []`, posted at `cghidEventTap`.
- Plain matches are posted on the next main-loop turn after a context check (`InsertionContext.rejection`, KeystrokeEngine.swift:66-73: paused, Secure Input, typing generation, front-window owner, snippet body unchanged). Templates are evaluated off the main thread and checked before and after any counter commit (main.swift:100-142).

### Phase 4 table

| # | Area | Current behaviour (code) | Test evidence | Classification | Pri |
|---|---|---|---|---|---|
| E1 | Fast typing | The buffer appends per keyDown. Plain insertion is deferred one main-loop turn and dropped if any user key or click arrived in between (main.swift:82-90) | Bench "rapid burst prefix 'abc/kl'" (bench main.swift:226). 1,000/1,000 at a 40 ms gap between iterations (benchmarks.md). Human typing speed with real keys: none | works-verified (synthetic, TextEdit) | – |
| E2 | Typing during insertion (listen-only race) | `typingGeneration` only covers keys the agent has already *processed*. A key the app received but the agent hasn't handled yet (listen-only tap, agent descheduled) isn't seen, so the backspaces can erase that key instead of the shortcut. The posting loop is synchronous, so keys typed during a long expansion land in the middle of it | None. `InsertionSafetyTests.swift:119` covers only the decision logic | Keyloom design risk (ADR-2 trade-off), unverified frequency | P3 |
| E3 | Rapid consecutive expansions | The buffer is cleared on a match (KeystrokeEngine.swift:32). The agent's own events are ignored (main.swift:56), so expansion text never feeds matching | Bench stress loop: 1,000 sequential expansions, 40 ms gap, Return every 20. Back-to-back (0 ms gap) not measured | works-verified (40 ms gap) | – |
| E4 | Overlapping triggers | Longest immediate shortcut wins, and immediate beats delimiter on the same key (ShortcutIndex.swift:76-95). The store reports duplicates and immediate shortcuts that would fire inside another shortcut (`SnippetRules.conflicts`, Snippet.swift:147) | `ShortcutIndexTests.swift:16`, `SnippetTests.swift:21,55`, `KeystrokeEngineTests.swift:130`. Bench "/email" vs "mail" (main.swift:233-234) | works-verified | – |
| E5 | Delimiter word boundary after a reset | The boundary check only sees the buffer, which starts empty after any reset or expansion (`start > 0`, ShortcutIndex.swift:88). Clicking into the middle of "foo" and typing `brb␣` expands although letters precede it on screen. The same happens right after an expansion that ends in a letter | Bench "xbrb␣ must not expand" covers only the in-buffer case | Keyloom defect (minor) | P4 |
| E6 | Unicode / emoji, UTF-16 surrogates | The buffer holds `Character`s, matching counts graphemes, `deleteCount` = grapheme count. Bodies are chunked at ≤ 20 UTF-16 units without splitting clusters. A single cluster over 20 units is sent alone (ShortcutIndex.swift:136); whether `CGEventKeyboardSetUnicodeString` truncates it is unknown | `ShortcutIndexTests.swift:43,48`, `KeystrokeEngineTests.swift:120`. Bench: precomposed `;café` (5 backspaces), emoji body `☕️ coffee 👩🏽‍💻`, prefix `é✓日本`, template `👩🏽‍💻` output (main.swift:212,227,230) | works-verified (precomposed text, single-key characters, TextEdit) | – |
| E7 | Grapheme clusters typed over several keystrokes | Each keystroke's `Character` is a separate buffer element (KeystrokeEngine.swift:30, ShortcutIndex.swift:112), but shortcut lengths are grapheme counts of the joined string (ShortcutIndex.swift:57). A shortcut whose cluster is built from several keys never matches: Devanagari/Indic vowel signs (क + ि = "कि"), Thai, Bengali, a separately typed combining accent. Reproduced against the real sources in a scratch build: `;कि` typed as `;`,`क`,`ि` → no match; typed as one event → match. The editor accepts these shortcuts without a warning | No test has multi-keystroke clusters | **Keyloom defect** (silent: nothing happens, no text lost) | **P2** |
| E8 | Backspace count vs the app's backspace unit | `deleteCount` counts grapheme clusters. Cocoa deletes a whole emoji cluster per backspace. For Indic scripts and terminals, backspace may delete one code point, which would leave part of the shortcut behind | Only precomposed Latin verified | unknown (Indic and terminals); works-verified for Latin and emoji in TextEdit | – |
| E9 | Multilingual keyboard layouts | Characters come from the event's Unicode string, which macOS translates with the active layout, so shortcuts match the characters the layout produces. Option is not a reset modifier (main.swift:64) | US only, Phase 0, old build (compatibility.md). Bench bypasses layouts | works-by-design, unverified | – |
| E10 | IME / marked text | If the selected source is an input method or input mode, every key resets and nothing matches (main.swift:61; SystemEvents.swift:33-39). Refreshed on `kTISNotifySelectedKeyboardInputSourceChanged` and at start (main.swift:534-540). Input *modes* include alphanumeric modes such as Japanese "Romaji/ABC", so expansion also pauses while typing plain Latin there (conservative). Marked text is never inspected | No unit test (TIS isn't testable in CI). Backlog P8-1 open (architecture.md F8) | works-by-design, unverified | P4 (limitation) |
| E11 | Dead keys / press-and-hold | Dead key: length 0 → reset (main.swift:77), so a shortcut with a composed character in the middle (`caf´e`) never matches. Whether the *next* key's string is the composed character is unknown. Press-and-hold accent picker: held-key repeats and the digit that picks the accent go into the buffer while the app shows one character, so the buffer can drift by one or more characters (see E14) | None | dead keys: works-by-design (conservative), unverified; press-and-hold: unknown | P3 |
| E12 | Keyboard layout changes | TIS notification → reset, bump generations, recompute the IME flag (main.swift:535-540; SystemEvents.swift:51-59). Per-document input-source switching posts the same notification | None at runtime | works-by-design, unverified | – |
| E13 | Backspace and cursor movement | Delete pops one character. Arrows, Home/End, Page Up/Down, Forward Delete, Tab, Return and Esc reset. Clicks (left, right, other) reset. ⌘/⌃ chords reset, which covers ⌘⌫, ⌃H, ⌃W and emacs keys | Bench "/kx⌫l" expands and "/k←l" doesn't (main.swift:224-225). `ShortcutIndexTests.swift:21`, `KeystrokeEngineTests.swift:88` | works-verified (plain Delete, ←) | – |
| E14 | **⌥⌫ (delete word)** | `keyCode == kVK_Delete` pops **one** character whatever the modifiers (main.swift:71), but ⌥⌫ deletes a whole word. The buffer then holds text that is no longer on screen, and the next match erases the user's text. Reproduced against the real sources: delimiter snippet `brb`; type `see you brbx`, ⌥⌫, space. On screen: `see you␣␣`. The engine matches `brb␣` with deleteCount 4, so the result is `see y` + "be right back ". Fix: reset on Delete with ⌥ (or any modifier) held | None. No test covers modified Delete | **Keyloom defect** (silently erases text the user didn't type as the shortcut) | **P1** |
| E15 | Text that arrives without keyDowns | Dictation, autocorrect replacements, accepted inline predictions, press-and-hold accents and Services insert text that the tap never sees. The buffer still holds the characters typed before, so the next match can count characters that are no longer there (same failure as E14, rarer). The emoji viewer is safe: ⌃⌘Space or the click resets | None | OS limitation of the listen-only design, plus a Keyloom risk | P3 |
| E16 | Selection replacement | Every way to make a selection (click/drag, ⇧+arrows, ⌘A, ⇧+Home/End) resets the buffer, so the shortcut is matched only from the first typed character. Typing over a selection replaces it with the first character, and the erase count stays correct | Indirect (caret case in the bench) | works-by-design, unverified | – |
| E17 | Multiline snippets | `\n` is posted as a **Unicode string on virtual key 0**, not as the Return key (Insertion.swift:28-35). Cocoa turns it into `insertNewline:`. How Electron/Chromium chat inputs, Terminal and Excel treat a keycode-0 "\n" is unknown. compatibility.md ("Known general limits") says multiline text "is typed with Return key events", which doesn't match the code | Bench `/ml`, `/kmlu` (agent output only). Manual TextEdit: "Multiline not recorded separately" | works-verified (agent output); rendering in apps unknown; docs inaccurate | P4 (doc) |
| E18 | Clipboard preservation | Insertion never touches the pasteboard. `{clipboard}` reads it (≤ 1 MiB, UTF-8 only) only while evaluating such a template (main.swift:190-204). Forms' Copy is an explicit button in the app. No paste strategy exists | Manual TextEdit `{clipboard}` template PASS. Preservation itself not checked | works-by-design, unverified | – |
| E19 | Undo | Keyloom has no undo-expansion feature. ⌘Z is a ⌘ chord, so it only resets the buffer. The app's own undo steps back through the synthetic keystrokes with its usual grouping (probably several ⌘Z per expansion) | None | unknown (per app); feature gap, not a defect | – |
| E20 | Application switching (S-04) | Key target pid change → reset (KeystrokeEngine.swift:24-26). Before posting, the front-window owner is compared with the key's target pid when they matched at match time, otherwise only the typing generation (KeystrokeEngine.swift:55-58; SystemEvents.swift:14-19). ⌘Tab resets anyway | `InsertionSafetyTests.swift:9-31,70,119`. P5-1 hardware probe: target pid equals the front owner, 11/11 keys and 3/3 clicks (architecture.md ADR-11) | works-verified (logic + probe); app switch during insertion not run | – |
| E21 | Secure Input | Checked on every key (main.swift:63) and again right before posting (main.swift:152). macOS withholds keys from taps while any process has Secure Input on, so expansion stops system-wide, including when another app leaves it on by mistake | No runtime test (testing.md "Outstanding") | works-by-design, unverified; system-wide block = OS limitation | – |
| E22 | Password managers | Their secure fields and windows hold Secure Input (E21). Autofill arrives via clicks or without keyDowns (E15) | None | unknown | – |
| E23 | Terminal / iTerm2 | Delete keycode → DEL to the shell, which works for ASCII. `\n` runs the line (E17). Secure Keyboard Entry blocks taps (E21). Wide characters vs backspace: E8. In vim/emacs modes keys are commands | None | unknown (expected to work for single-line ASCII) | – |
| E24 | Browsers | Unicode events normally work in text fields. **Address bars and search fields with inline autocomplete:** after the shortcut is typed, the inline suggestion is selected and the first backspace may remove the suggestion instead of a character, leaving part of the shortcut. Rich web editors may reformat | None | unknown (address-bar risk not in compatibility.md) | – |
| E25 | Electron apps (Slack, Discord, VS Code) | As browsers; multi-character Unicode keyDowns are expected to work via Chromium's text input | None | unknown | – |
| E26 | Native apps (TextEdit, Notes, Mail, SwiftUI) | Cocoa text system | TextEdit verified (1,000/1,000, 17/17, templates, forms, exclusion) | works-verified (TextEdit only) | – |
| E27 | IDEs (VS Code, Xcode, JetBrains) | Auto-closing brackets and quotes can duplicate characters, auto-indent adds indentation to multiline text, completion popups may consume ← or Return. JetBrains (Java/AWT) may ignore the Unicode string of a keycode-0 event or take only its first character: unknown | None | unknown | – |
| E28 | Remote desktop / VMs / screen sharing | Insertion events carry virtual key 0 (`kVK_ANSI_A`) plus a Unicode string. Clients that forward **scancodes** (common in VM and RDP keyboard modes) may type "a" or nothing; Delete and ← are real keycodes and would forward. Exclusion is the workaround | None | unknown, high risk | – |
| E29 | Permission revocation while running | Input Monitoring: there's no handler. The agent keeps running and receives nothing. XPC `status` reports live `CGPreflightListenEventAccess()` (main.swift:397), so the app can see it. If macOS sends repeated tap-disabled events, the agent re-enables each time (main.swift:225-230) without backoff. PostEvent: checked per match, publishes status, skips insertion (main.swift:208-216). Whether a revocation applies before relaunch is unknown: main.swift:209 says a later grant applies without relaunch, background-agent.md says grants apply only after a relaunch | None | unknown | P4 (inconsistent comment/doc) |
| E30 | Agent crash and recovery | launchd `KeepAlive {Crashed: true}`, `ThrottleInterval 10` (Configuration/com.keyloom.agent.plist). Crash-loop guard: 5 launchd starts within 120 s → exit 0 and stay stopped, marker file, status bit (main.swift:506-520; StartHistory.swift). `keyloom agent start/restart` clears it (AgentService.swift:338-367). Exits 0, 1 and 77 aren't restarted. A crash loses the buffer and any pending form (`unknownRequest`); open counter transactions roll back | `StartHistoryTests.swift:4,13,22`, `LifecycleTests.swift:12,23`. Runtime: "crash recovery, duplicate prevention" verified with the dev certificate (testing.md) | works-verified (27.3) | – |
| E31 | Sleep / wake, screen lock | IOKit power notifications (never vetoing sleep) and the undocumented `com.apple.screenIsLocked/Unlocked` reset the buffer and bump the generations (SystemEvents.swift:45-76). The tap surviving sleep isn't checked or re-armed (only tap-disabled events re-enable it) | None (testing.md "Outstanding") | works-by-design, unverified | – |
| E32 | Tap disabled by the system | Re-enabled at once; buffer and generations reset (main.swift:225-230) | None | works-by-design, unverified | – |

### Defects found

| ID | Pri | Defect | Where | Suggested fix (not applied) |
|---|---|---|---|---|
| E14 | **P1** | ⌥⌫ deletes a word but the engine pops one character, so a later match erases text the user didn't type as the shortcut | main.swift:65,71 | Reset when Delete is pressed with ⌥ (or any modifier). Add an engine test for this sequence |
| E7 | **P2** | Shortcuts whose grapheme clusters are typed over several keys (Indic scripts, Thai, combining accents) never match | KeystrokeEngine.swift:30; ShortcutIndex.swift:57,112 | Store the buffer as a `String` (or normalise on append) so element count = grapheme count. Add a test with `क`+`ि`. Then verify the backspace unit (E8) on hardware |
| E2 | P3 | Listen-only race: keys the app received but the agent hasn't processed aren't covered by the typing-generation check | main.swift:82-90 | Design trade-off (ADR-2). Document it; measure how often it happens |
| E15 / E11 | P3 | Dictation, autocorrect, press-and-hold and other insertions without keyDowns desynchronise the buffer | – | Mostly an OS limitation. Possibly reset on modifier-less keys the agent can't map, and document it |
| E5 | P4 | The delimiter boundary isn't checked against text before a reset | ShortcutIndex.swift:88 | Accept and document it, or treat buffer start as "unknown" for delimiter snippets |
| E17 | P4 | compatibility.md says multiline uses Return key events. The code posts `\n` as a Unicode string on keycode 0 | compatibility.md "Known general limits" | Fix the doc after measuring Slack and Terminal |
| E29 | P4 | Code comment (grant applies without relaunch) contradicts background-agent.md (relaunch required) | main.swift:209 | Measure, then align |
| E10 | P4 | Alphanumeric modes of an IME count as IME, so expansion pauses there too | SystemEvents.swift:37 | Document it |

---

## Part 2: Compatibility matrix

### macOS versions

Deployment target 14.0 (`Package.swift:7`, `LSMinimumSystemVersion`).

| Aspect | 14.x | 15.x | 26.x | 27.0–27.2 | 27.2.1 (26B131), Mac16,12 | 27.3 (26C5056a), M1 |
|---|---|---|---|---|---|---|
| App + agent launch | theoretically supported | theoretically supported | theoretically supported | theoretically supported | **reported** | **verified** |
| Input Monitoring grant (pane: Input Monitoring) | untested | untested | untested | untested | **reported** | **verified** (fresh-install onboarding, build 14) |
| PostEvent grant, pane name | Accessibility: untested (from docs) | Accessibility: untested | Accessibility: untested | "Device Control and Data Access": untested, third-party report | **reported** (pane not recorded) | "System & App Protection Override": **verified** in use (onboarding). Whether "Override System Protections" is also needed: untested |
| Permission prompt behaviour | dialog expected: untested | untested | untested | untested | untested | **verified**: no dialog for unentitled apps, not under "Recently Requested"; drag tile / "+" used |
| SMAppService registration + repair-and-verify reconcile | untested (undocumented launchd behaviour) | untested | untested | untested | **reported** (install, upgrade) | **verified** (7/7 dev upgrades, 9 → 10, 14 → 15) |
| Start at login (login starter job) | untested | untested | untested | untested | untested | unit-tested only (`LifecycleTests.swift:38`); real login **untested** |
| Logout / login | untested | untested | untested | untested | untested | **untested** (SIGTERM path in code, main.swift:548-563) |
| Login Items switched off | untested | untested | untested | untested | untested | unit-tested only |
| Sleep / wake, screen lock during a shortcut | untested | untested | untested | untested | untested | **untested** (handled in code, E31) |
| Fast user switching | untested | untested | untested | untested | untested | untested |
| In-place upgrade, grants kept | untested | untested | untested | untested | **reported** (14 → 15) | **verified** (14 → 15, release-signed) |
| Permission persistence across agent restarts | untested | untested | untested | untested | reported (implied by upgrade) | **verified** |
| Expansion (TextEdit) | untested | untested | untested | untested | not reported | **verified** |
| Hardened runtime / XPC peer check | untested | untested | untested | untested | untested | **verified** (unauthorised probe rejected, builds 9 → 10) |

`setConnectionCodeSigningRequirement` needs macOS 13+ (main.swift:379-380), which is below the deployment target. No API in the agent path is newer than 14.0 as far as the code shows, but nothing older than 27.2.1 has run it.

### Hardware

| Platform | Status |
|---|---|
| Apple M1 (MacBookAir10,1) | **verified** (macOS 27.3) |
| Mac16,12 (Apple Silicon) | **reported** (macOS 27.2.1) |
| Other Apple Silicon | theoretically supported, untested |
| Intel x86_64 | **untested**. `Scripts/release-sign.sh --universal` compiles and `lipo`-checks both slices (the SDK warns x86_64 is deprecated for the 27.2 target). It never ran on Intel, and whether the beta artifact is universal isn't recorded here |

### Keyboard layouts and input sources

| Input source | Expected (code) | Status |
|---|---|---|
| US | match on produced characters | **verified** (Phase 0, old build, TextEdit). The current build was verified only with synthetic input |
| UK, German, French AZERTY, other Latin layouts | match on produced characters (e.g. `/` = ⇧7 on German) | untested |
| US International / dead keys | dead key resets; composed characters mid-shortcut don't match (E11) | untested |
| Devanagari / Indic layouts (InScript etc.) | multi-key clusters never match (**defect E7**); backspace unit unknown (E8) | untested |
| Japanese / Chinese / Korean / Vietnamese IMEs, Hindi transliteration | matching paused while selected (E10) | untested (backlog P8-1) |
| Layout switching | buffer reset on TIS notification (E12) | untested |

### Background lifecycle

| Item | Status |
|---|---|
| launchd start via SMAppService, on-demand (`RunAtLoad false`) | **verified** 27.3 |
| Crash restart (`KeepAlive Crashed`) + crash-loop guard | **verified** 27.3 (dev cert); guard logic unit-tested |
| Single instance (`agent.lock`) | **verified** 27.3; `LifecycleTests.swift:12` |
| Pause persists across restarts | **verified** 27.3 (pause/resume) |
| Repair after Launch Constraint Violation on upgrade | **verified** 27.3 (self-signed / release-signed). Ad-hoc builds unsupported |
| Logout/login, reboot, fast user switching | untested |
| 30-minute or longer idle run | untested (60 s and about 2 min only) |

---

## Part 3: App compatibility

From code and comments only, except TextEdit. "Risk" is an untested hypothesis.

| App | Status | Code-derived risk |
|---|---|---|
| TextEdit | **verified** (27.3): plain 1,000/1,000, 17/17 edge cases, `{clipboard}`, `{cursor}`, forms with defaults + Return + focus return, app exclusion | Multiline, Escape on forms and typed form values not recorded |
| Notes, Mail, Pages, SwiftUI fields | untested | Cocoa: expected to behave like TextEdit. Mail subject: `\n` may move focus |
| Safari / Chrome / Firefox | untested | Address-bar inline autocomplete may swallow the first backspace (E24). Single-line inputs drop `\n` |
| Slack, Discord, Teams (Electron) | untested | `\n` may send the message (E17); behaviour with keycode 0 unknown |
| VS Code | untested | Auto-close and auto-indent (E27) |
| Xcode | untested | Auto-indent, completion popup |
| JetBrains IDEs | untested | Java/AWT handling of keycode-0 Unicode events unknown (E27) |
| Microsoft Word / Outlook / Excel | untested | Autoformat; Excel: `\n` commits the cell |
| Terminal / iTerm2 | untested | `\n` runs the line; Secure Keyboard Entry blocks expansion; wide-character backspace (E8, E23) |
| Remote desktop, VMs, Screen Sharing | untested | Scancode forwarding may type "a" for every Unicode event (E28). **Recommend excluding** until tested |
| Password fields, password managers | untested | Never expands under Secure Input (by design, E21/E22) |
| Other text expanders running too | untested | Both react to the same shortcut (compatibility.md) |

---

## Part 4: Test plan to fill the gaps

Rules: test databases only (`KEYLOOM_DB`), the release-signed agent that already holds the grants (no rebuilds, AGENTS.md), never `tccutil`. Record every result in testing.md "Validation status" with build, macOS version, Mac model and outcome.

**A. Unit tests (CI, no permissions). Add these first, they pin the defects.**

1. Engine: `brbx`, Delete-with-⌥ semantics, space → no match. Needs the reset moved into a testable spot, or tested at the engine level once the agent passes modifier information.
2. Engine: `;कि` typed as `;`,`क`,`ि` → match, deleteCount as decided. The same for `e` + U+0301.
3. Matcher: delimiter snippet right after a reset (E5); document whichever behaviour is chosen.

**B. Real-keyboard checks (hardware; the bench can't do these). TextEdit first, then Notes.**

| # | Test | Pass criterion |
|---|---|---|
| B1 | ⌥⌫ sequence from E14, before and after the fix | No characters other than the shortcut erased |
| B2 | US layout, current build, by hand: plain, delimiter, `{cursor}` | Correct text on screen |
| B3 | German and French AZERTY layouts: shortcut using a layout-specific character (`/` = ⇧7) | Expands |
| B4 | US International: dead key inside a shortcut, and a shortcut right after a dead-key character | No expansion in the first case, correct in the second; nothing wrong erased |
| B5 | Devanagari InScript: shortcut `;कि`; body with matras | Records E7 and E8: does it match, and how many characters does one backspace delete |
| B6 | Japanese Romaji, Pinyin, Korean 2-Set, ABC/alphanumeric mode inside the IME | No expansion while composing; record the alphanumeric-mode behaviour |
| B7 | Switch layouts mid-shortcut (Globe key) | No expansion |
| B8 | Press-and-hold accent, then complete a shortcut | Nothing wrong erased |
| B9 | Dictation between two halves of a shortcut | Nothing wrong erased (records E15) |
| B10 | Fast typing: type the next word immediately after a delimiter snippet, 50 times | Count wrong erasures (E2) |

**C. App matrix (bench can drive TextEdit only; the rest by hand).** For each app in Part 3: plain, multiline, emoji/combining, `{cursor}`, form focus return. Fill compatibility.md's Observed columns. Priority: Safari address bar + textarea, Chrome, Slack, VS Code, Terminal, iTerm2, a JetBrains IDE, Microsoft Remote Desktop / UTM / Parallels, Word.

**D. System and lifecycle.**

| # | Test | Pass criterion |
|---|---|---|
| D1 | Sleep with a half-typed shortcut, wake, finish it | No expansion; expansion works afterwards (tap alive) |
| D2 | Lock and unlock the screen with a half-typed shortcut | No expansion |
| D3 | Real logout/login with start at login on, and off | Agent running, or not running, as configured |
| D4 | Fast user switching to a second account with Keyloom installed | Each user's agent expands only in its own session |
| D5 | Revoke Input Monitoring while running; revoke PostEvent while running | App shows the state; no tight re-enable loop (check CPU); no stray typing |
| D6 | Secure Input: password field; Terminal Secure Keyboard Entry on | No expansion; menu/status explains why |
| D7 | `kill -SEGV` the agent 5 times | Restarted 4 times, then stays stopped with the crash-loop status; `keyloom agent start` clears it |
| D8 | 30-minute idle run | 0 wakeups, flat footprint |

**E. Other systems.** Repeat B2, C (TextEdit + one browser), D1, D3 and the 14 → 15 style upgrade on macOS 14, 15 and 26, on another 27.x, and on an Intel Mac with the universal build. Record the PostEvent pane name and the prompt behaviour per version.
