# Compatibility

**Nothing on this page is validated yet.** Every "expected" entry is a hypothesis based on how the agent inserts text (synthetic CGEvent keystrokes: backspaces to erase the shortcut, Unicode text in chunks of up to 20 UTF-16 units, ← presses for `{cursor}`) and on known behaviour of app categories. The Phase 10 manual session ([MANUAL_SESSION.md](MANUAL_SESSION.md) step 8; full app list in docs/VALIDATION_PLAN.md §2.3) fills the **Observed** columns with what was seen, the app version and the macOS version. Until a row's Observed column is filled, its other columns are expectations, not results.

The only hardware result so far: Phase 0/1 benchmarks typed into **TextEdit** on an Apple M1 with macOS 27.3 (docs/BENCHMARKS.md), on builds older than the current code.

## macOS

| Platform | Status |
|---|---|
| macOS 14+ | minimum supported by the build (`Package.swift`); not validated on 14, 15 or 26 |
| macOS 27.3 | development machine; Phase 0/1 benchmarks ran here on older builds |
| Apple Silicon | development architecture |
| Intel | **not validated**: a universal build compiles; app and agent never ran on Intel hardware (docs/DISTRIBUTION.md) |

## Apps (expected behaviour, all not yet validated)

| App | Plain (expected) | Multiline (expected) | Emoji / combining (expected) | `{cursor}` (expected) | Forms focus return (expected) | Hypothesis / risk | Status | Observed (Phase 10) | App version | macOS |
|---|---|---|---|---|---|---|---|---|---|---|
| TextEdit | works | works | works | works | expected | reference app for benchmarks | not yet validated on current build |  |  |  |
| Notes | works | works | works | works | expected | – | not yet validated |  |  |  |
| Mail (compose) | works | works | works | works | expected | subject field: Return may move focus | not yet validated |  |  |  |
| Safari (textarea / input) | works | textarea yes; input fields drop newlines | works | works | expected | web rich editors may reformat | not yet validated |  |  |  |
| Chrome | works | as Safari | works | works | expected | – | not yet validated |  |  |  |
| Firefox | works | as Safari | works | works | expected | – | not yet validated |  |  |  |
| Microsoft Word / Outlook | works | Return may start new paragraphs or lists (autoformat) | works | expected | expected | autocorrect may alter text | not yet validated |  |  |  |
| Excel (cell edit) | likely | Return leaves the cell | works | uncertain | uncertain | Return commits the cell | not yet validated |  |  |  |
| VS Code (Electron) | works | auto-indent may add indentation | works | works | expected | auto-closing brackets may duplicate `}` `)` | not yet validated |  |  |  |
| Terminal | works | **Return runs the line** | uncertain | ← moves within the line only | expected | Secure Keyboard Entry blocks expansion (by design) | not yet validated |  |  |  |
| Slack / Discord (Electron) | works | **Return sends the message** | works | uncertain | expected | – | not yet validated |  |  |  |
| SwiftUI text fields | works | depends on the field | works | works | expected | – | not yet validated |  |  |  |
| Password fields | **never expands** | – | – | – | – | Secure Input; by design | not yet validated |  |  |  |
| Input methods (Japanese, Chinese, Korean, Vietnamese) | **paused while active** | – | – | – | – | IME guard; layout vs input mode classification | not yet validated |  |  |  |

## Keyboard layouts

| Layout | Expected | Status | Observed (Phase 10) | macOS |
|---|---|---|---|---|
| US, UK | shortcuts match the typed characters | Phase 0 TextEdit only (old build) |  |  |
| German, French (AZERTY), others | match the characters the layout produces (e.g. `/` = ⇧7 on German) | not yet validated |  |  |
| Dead keys (⌥e e, US International) | composition resets matching conservatively; shortcuts containing composed characters may not match | not yet validated |  |  |

## Known general limits

- The shortcut is typed into the app before Keyloom erases it, so it may flash briefly (listen-only tap, ARCHITECTURE.md ADR-2).
- Multiline text is typed with Return key events: chat apps and terminals act on them. Use single-line snippets there or exclude the app. A clipboard-paste strategy for these apps is not implemented.
- `{cursor}` assumes ← moves one character; long distances are slow.
- Apps that use their own text engines may reorder or autocorrect typed text.

## Other text expanders

Running two expanders at once (Text Blaze, Espanso, TextExpander, macOS Text Replacements) can make both react to the same shortcut. Use different shortcuts or turn one off. Importing from them: [MIGRATION.md](MIGRATION.md).
