# Compatibility

**Only TextEdit on one Mac has been tested.** Every other entry is **untested**: its "expected" columns are hypotheses based on how the agent inserts text (synthetic CGEvent keystrokes: backspaces to erase the shortcut, Unicode text in chunks of up to 20 UTF-16 units, ← presses for `{cursor}`) and on known behaviour of app categories, not results. Runtime results go into the **Observed** columns as they come in. Reports from other Macs and apps are welcome (see [troubleshooting.md](troubleshooting.md#reporting-a-problem)).

## macOS and hardware

| Platform | Status |
|---|---|
| macOS 27.3 (build 26C5056a), Apple M1 (MacBookAir10,1) | **verified** for the items in the [release notes](../releases/1.0.0-beta.2.md) (evidence: [benchmarks.md](../development/benchmarks.md), [testing.md](../development/testing.md#validation-status)) |
| macOS 27.2.1 (build 26B131), Apple Silicon | **reported working** by an external tester (install, permissions, upgrade); not independently verified |
| macOS 14.0 or later (other versions, including 14, 15 and 26) | expected, **untested**; 14.0 is the deployment minimum (`LSMinimumSystemVersion`, `Package.swift`) |
| Other Apple Silicon Macs | expected, **untested** |
| Intel | **untested**: a universal build compiles; app and agent never ran on Intel hardware ([release-process.md](../development/release-process.md#packaging)) |

## Apps (expected behaviour; untested unless the Observed column says otherwise)

| App | Plain (expected) | Multiline (expected) | Emoji / combining (expected) | `{cursor}` (expected) | Forms focus return (expected) | Hypothesis / risk | Status | Observed | App version | macOS |
|---|---|---|---|---|---|---|---|---|---|---|
| TextEdit | works | works | works | works | expected | reference app for benchmarks | **tested** (RC builds 4 and 9) | plain 1,000/1,000 ([benchmarks.md](../development/benchmarks.md)); clipboard incl. `é✓日本` prefix, `{cursor}`, forms with default values + Return and focus return, app exclusion: PASS. Multiline not recorded separately; Escape and typed form values not run | not recorded | 27.3 (26C5056a) |
| Notes | works | works | works | works | expected | – | untested |  |  |  |
| Mail (compose) | works | works | works | works | expected | subject field: Return may move focus | untested |  |  |  |
| Safari (textarea / input) | works | textarea yes; input fields drop newlines | works | works | expected | web rich editors may reformat | untested |  |  |  |
| Chrome | works | as Safari | works | works | expected | – | untested |  |  |  |
| Firefox | works | as Safari | works | works | expected | – | untested |  |  |  |
| Microsoft Word / Outlook | works | Return may start new paragraphs or lists (autoformat) | works | expected | expected | autocorrect may alter text | untested |  |  |  |
| Excel (cell edit) | likely | Return leaves the cell | works | uncertain | uncertain | Return commits the cell | untested |  |  |  |
| VS Code (Electron) | works | auto-indent may add indentation | works | works | expected | auto-closing brackets may duplicate `}` `)` | untested |  |  |  |
| Terminal | works | **Return runs the line** | uncertain | ← moves within the line only | expected | Secure Keyboard Entry blocks expansion (by design) | untested |  |  |  |
| Slack / Discord (Electron) | works | **Return sends the message** | works | uncertain | expected | – | untested |  |  |  |
| SwiftUI text fields | works | depends on the field | works | works | expected | – | untested |  |  |  |
| Password fields | **never expands** | – | – | – | – | Secure Input; by design | untested |  |  |  |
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
- `{cursor}` assumes ← moves one character; long distances are slow.
- Apps that use their own text engines may reorder or autocorrect typed text.

## Other text expanders

Running two expanders at once (Text Blaze, Espanso, TextExpander, macOS Text Replacements) can make both react to the same shortcut. Use different shortcuts or turn one off. Importing from them: [migration.md](migration.md).
