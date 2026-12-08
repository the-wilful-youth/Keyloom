# Platform and application compatibility matrix (beta.2)

**Status (2026-12-08):** measured by the automated [compatibility harness](development/compat-harness.md) on release-signed **1.0.0-beta.2 build 18** (app CDHash `d25ad768…`). Every cell below is an observed result: the harness typed real key events and read the text back from the app. Machine: Apple M1 (MacBookAir10,1), macOS 27.3 (26C5056a), US layout. Final run: `~/KeyloomTest/compat/1.0.0-beta.218-20261208-215539/` (`matrix.md`, `cases.md` with expected vs actual).

## Applications (automated, build 18)

✓ = verified; ✗ = failed; – = not run (reason in Notes). Rapid = 5 shortcuts in a row at 40 ms per key; Stress = the same at 12 ms per key, while insertions are still in flight.

| App | Version | Framework | Read via | Delim | Plain | Multi | Uni | Tpl | Cur | Rapid | Stress | ⌥⌫ (K-01) | ⌘⌫ | Notes |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| TextEdit | 1.21 | AppKit NSTextView | AX | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | |
| Xcode | 27.2 | native code editor | AX | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | |
| Safari | 27.3 | WebKit (`<textarea>`) | AX | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | |
| Google Chrome | 158.0.8127.108 | Chromium (`<textarea>`) | AX | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | cursor failed once in the first run (see below) |
| Visual Studio Code | 1.148.0 | Electron editor | AX | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | stress failed once in the first run (see below) |
| Microsoft Word | 16.119 | Microsoft Office | AX | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | |
| Terminal | 2.15 | terminal + zsh line editor | AX | ✓ | ✓ | ✓ | ✗* | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | each inserted newline **submits the line** (see below) |
| Pages | 14.5 | iWork | – | – | – | – | – | – | – | – | – | – | – | text not readable (no AX text, no clipboard copy); maintainer's visual check after one run: "all correct" |
| Antigravity IDE | 2.9.0 | Electron editor | – | – | – | – | – | – | – | – | – | – | – | not run: first-run screen in the isolated profile |
| Discord, Teams | 0.0.408, 26304 | Electron chat | – | – | – | – | – | – | – | – | – | – | – | never driven: a newline could send a message |
| Mail, Notes | 16.0, 4.13 | native | – | – | – | – | – | – | – | – | – | – | – | never driven: they sync to the account |
| JetBrains, Slack, remote desktop | – | – | – | – | – | – | – | – | – | – | – | – | – | not installed |

\* **Terminal Unicode:** zsh's line editor displayed each zero-width joiner as `<200d>`, so 👩🏽‍💻 appeared as `👩🏽<200d>💻`. That zsh printed the exact code point shows the character arrived intact; zsh's line editor just can't draw ZWJ sequences. Everything else in the string, including the decomposed é and the flag, was exact.

**Findings:**
- **Terminal newlines (E17, confirmed):** a multiline snippet inserted at a shell prompt submits each line, as if Return were pressed after each. In an interactive shell every line runs as a command. Don't use multiline snippets at a shell prompt. This is documented, not fixed, in beta.2.
- **Typing during insertion (V-03, intermittent):** in the first run, VS Code's 12 ms/key stress case produced `;Keyloom plain OKeyloom…`. The next `;` reached the editor before the agent's backspaces. That run used an earlier harness version (flag-only modifiers); the stress case passed in the next three VS Code runs and in every other app (TextEdit and Xcode "failed" it once only because of a since-fixed harness artifact: a leftover `</b>`). At human speed (the 40 ms rapid case), no run failed.
- **Chrome cursor (intermittent):** in the first run, `;kcur` then `X` gave `<b></b>X` in Chrome, so the agent's ← presses had no effect once. It passed in the next three Chrome runs.
- **Exclusions and Secure Input** (manual, build 17): Stickies and Passwords blocked, TextEdit expands. The Secure Input notice appears and clears, confirmed from the agent's status flag.

## macOS versions and hardware

| Configuration | Status |
|---|---|
| macOS 27.3 (26C5056a), Apple M1 | beta.1/build 15 verified; **beta.2 build 18: 7 apps automated (above)**, upgrade, onboarding, restore |
| macOS 27.2.1 (26B131), Mac16,12 | reported working for beta.1 (external tester); beta.2 untested |
| macOS 14–26, other 27.x | theoretically supported (deployment target 14.0); untested |
| Intel | universal build compiles; never run; untested |

## Re-running

`Scripts/compat-run.sh` repeats all of the above in about 10 minutes, hands off. See [compat-harness.md](development/compat-harness.md). The manual-only checks that remain are exclusions, Secure Input, permission onboarding, Focus switching with a form open, address bars and long bodies (`;klong`/`;kmax` with `Scripts/compat-check.sh --verify-long`).
