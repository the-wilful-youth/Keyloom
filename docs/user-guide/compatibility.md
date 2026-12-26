# Compatibility

**Results below are for beta.2 (build 22), on one Mac.** The [automated compatibility harness](../development/compat-harness.md) ran TextEdit, Xcode, Safari, Chrome, VS Code, Microsoft Word and Terminal on build 22 ([VALIDATION_BACKLOG.md](../VALIDATION_BACKLOG.md) V-01 to V-04; [beta.2 release notes](../releases/1.0.0-beta.2.md#what-was-verified)). Pages was checked by eye; chat and mail apps were never driven. Every other entry is **untested**: its "expected" columns are hypotheses based on how the agent inserts text (synthetic CGEvent keystrokes: backspaces to erase the shortcut, Unicode text in chunks of up to 20 UTF-16 units, ← presses for `{cursor}`) and on known behaviour of app categories, not results.

**No release since beta.2 has a recorded app compatibility run: 1.0.0 (build 25) through 1.3.0 (build 30) are unit-tested only for the app matrix below.** 1.0.0 carries the changes of the never-published beta.3 draft (build 23), whose 2026-12-15 session ran the harness in TextEdit, Chrome, VS Code and Terminal only ([beta.3 draft notes](../releases/1.0.0-beta.3.md#what-was-verified)); its changes to matching, insertion error handling and terminal safety (control-character refusal, editor opt-in) are otherwise covered by unit tests only ([1.0.0 notes](../releases/1.0.0.md#what-was-verified)). Reports from other Macs and apps are welcome (see [troubleshooting.md](troubleshooting.md#reporting-a-problem)).

## macOS and hardware

| Platform | Status |
|---|---|
| macOS 27.3 (build 26C5056a), Apple M1 (MacBookAir10,1) | **verified** on beta.2 (build 22) for the items in the [release notes](../releases/1.0.0-beta.2.md#what-was-verified) (evidence: [benchmarks.md](../development/benchmarks.md), [testing.md](../development/testing.md#validation-status)); build 23 partly runtime-tested; build 25 not yet runtime-tested |
| macOS 27.2.1 (build 26B131), Apple Silicon | **reported working** by an external tester (install, permissions, upgrade); not independently verified |
| macOS 14.0 or later (other versions, including 14, 15 and 26) | expected, **untested**; 14.0 is the deployment minimum (`LSMinimumSystemVersion`, `Package.swift`). Testing on 14, 15 and 26 is required before 1.0.0 |
| Other Apple Silicon Macs | expected, **untested** |
| Intel | **untested**: a universal build compiles; app and agent never ran on Intel hardware ([release-process.md](../development/release-process.md#packaging)) |

## Apps (expected behaviour; untested unless the Status column says otherwise)

| App | Plain (expected) | Multiline (expected) | Emoji / combining (expected) | `{cursor}` (expected) | Forms focus return (expected) | Hypothesis / risk | Status | Observed | App version | macOS |
|---|---|---|---|---|---|---|---|---|---|---|
| TextEdit | works | works | works | works | expected | reference app for benchmarks | **tested** (harness, build 22; earlier RC builds 4 and 9) | harness: plain, multi-line, Unicode, template, `{cursor}`, rapid typing, ⌥⌫/⌘⌫, 2k and 20k characters: PASS. Earlier: plain 1,000/1,000 ([benchmarks.md](../development/benchmarks.md)); clipboard incl. `é✓日本` prefix, forms with default values + Return and focus return, app exclusion: PASS. Escape and typed form values not run | not recorded | 27.3 (26C5056a) |
| Xcode | works | auto-indent may add indentation | works | works | expected | – | **tested** (harness, build 22) | plain, multi-line, Unicode, template, `{cursor}`, rapid typing, ⌥⌫/⌘⌫, 2k and 20k characters: PASS; one ⌥⌫ one-off on build 22 (V-02) | not recorded | 27.3 (26C5056a) |
| Pages | works | works | works | works | expected | text can't be read back automatically | checked by eye (beta.2) | not automated (V-25) | not recorded | 27.3 (26C5056a) |
| Notes | works | works | works | works | expected | – | untested |  |  |  |
| Mail (compose) | works | works | works | works | expected | subject field: Return may move focus | untested |  |  |  |
| Safari (textarea / input) | works | textarea yes; input fields drop newlines | works | works | expected | web rich editors may reformat | **tested** (harness, build 22) | plain, multi-line, Unicode, template, `{cursor}`, rapid typing, ⌥⌫/⌘⌫, 2k and 20k characters: PASS; 20k characters took about 33 s | not recorded | 27.3 (26C5056a) |
| Chrome | works | as Safari | works | works | expected | – | **tested** (harness, build 22) | plain, multi-line, Unicode, template, `{cursor}`, rapid typing, ⌥⌫/⌘⌫, 2k and 20k characters: PASS; 20k characters took about 90 s | not recorded | 27.3 (26C5056a) |
| Firefox | works | as Safari | works | works | expected | – | untested |  |  |  |
| Microsoft Word / Outlook | works | Return may start new paragraphs or lists (autoformat) | works | expected | expected | autocorrect may alter text | Word **tested** (harness, build 22); Outlook untested | Word: plain, multi-line, Unicode, template, `{cursor}`, rapid typing, ⌥⌫/⌘⌫, 2k and 20k characters: PASS | not recorded | 27.3 (26C5056a) |
| Excel (cell edit) | likely | Return leaves the cell | works | uncertain | uncertain | Return commits the cell | untested |  |  |  |
| VS Code (Electron) | works | auto-indent may add indentation | works | works | expected | auto-closing brackets may duplicate `}` `)` | **tested** (harness, build 22) | plain, multi-line, Unicode, template, `{cursor}`, rapid typing, ⌥⌫/⌘⌫, 2k and 20k characters: PASS; 20k characters took about 90 s; rare wrong erase when typing at 12 ms per key right after a shortcut (2/26, V-03) | not recorded | 27.3 (26C5056a) |
| Terminal | works | **refused** (Keyloom never types line breaks into terminals) | uncertain | ← moves within the line only | expected | Secure Keyboard Entry blocks expansion (by design) | **tested** (harness, build 22) | single-line cases PASS; multi-line refused with 0 lines submitted to zsh (V-04); zsh can't draw ZWJ emoji (characters arrive). Control-character refusal (build 23) not runtime-tested (V-31) | not recorded | 27.3 (26C5056a) |
| Slack / Discord (Electron) | works | **Return sends the message** | works | uncertain | expected | – | untested |  |  |  |
| SwiftUI text fields | works | depends on the field | works | works | expected | – | untested |  |  |  |
| Password fields | **never expands** | – | – | – | – | Secure Input; by design | partly tested (beta.2) | Secure Input notice appears and clears (Safari, V-06); no expansion in Apple Passwords ([beta.2 notes](../releases/1.0.0-beta.2.md#what-was-verified)) | not recorded | 27.3 (26C5056a) |
| Input methods (Japanese, Chinese, Korean, Vietnamese) | **paused while active** | – | – | – | – | IME guard; layout vs input mode classification | untested |  |  |  |

## Keyboard layouts

| Layout | Expected | Status | Observed | macOS |
|---|---|---|---|---|
| US, UK | shortcuts match the typed characters | US only, TextEdit, Phase 0 (old build); UK untested |  |  |
| German, French (AZERTY), others | match the characters the layout produces (e.g. `/` = ⇧7 on German) | untested |  |  |
| Dead keys (⌥e e, US International) | composition resets matching conservatively; shortcuts containing composed characters may not match | untested |  |  |

## Known general limits

- The shortcut is typed into the app before Keyloom erases it, so it may flash briefly (listen-only tap, [architecture.md](../development/architecture.md) ADR-2).
- Multiline text is typed with Return key events: chat apps and terminals act on them. Use single-line snippets there or exclude the app. A clipboard-paste strategy for these apps is not implemented.
- **Terminals:** Keyloom refuses multi-line snippets in known terminal apps, and any text containing a control character other than Tab (such as ⌃O, ⌃D or Esc from a clipboard or form value), since shells act on those.
- **Terminals inside editors:** a terminal inside an editor (VS Code, JetBrains IDEs) can't be told apart from the editor, so Keyloom doesn't block it. If you run commands there, opt the editor in:

  ```sh
  defaults write com.keyloom.agent AdditionalTerminalBundleIDs -array-add com.microsoft.VSCode
  ```

  Then restart the agent. The bundle ID matches ignoring case and surrounding spaces. This blocks multi-line snippets in all of that editor, including its editor panes. Undo it with `defaults delete com.keyloom.agent AdditionalTerminalBundleIDs`.
- `{cursor}` assumes ← moves one character; long distances are slow.
- Apps that use their own text engines may reorder or autocorrect typed text.

## Other text expanders

Running two expanders at once (Text Blaze, Espanso, TextExpander, macOS Text Replacements) can make both react to the same shortcut. Use different shortcuts or turn one off. Importing from them: [migration.md](migration.md).
