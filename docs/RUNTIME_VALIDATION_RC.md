# Runtime expansion validation: RC (Keyloom 1.0.0 build 9)

2026-12-07, 01:31–01:40 IST, macOS 27.3. Installed `/Applications/Keyloom.app` (cert-signed, launchd agent `com.keyloom.agent`). Test database `/private/tmp/keyloom-session/db-b/keyloom.sqlite3` (via `launchctl setenv KEYLOOM_DB`); the real database wasn't touched (mtime still Dec 6 01:59). Typing was done only by KeyloomBench.app (`--iterations 0|30 --template-iterations 0`) into the TextEdit document `Keyloom Test.rtf`, plus the bench's per-case Return, which lands in the Keyloom form panel when one is open (the form's default action is Insert). Each run first checked that TextEdit was frontmost and that `Keyloom Test.rtf` was its only window. Results were read back from the document with AppleScript and with `keyloom counter list`.

Test snippets were remapped onto the bench's fixed shortcuts: `/kl` = `{clipboard}`, `/ml` = `L{cursor}R`, `/kcnt` = form (text `name|Ana`, select `prio` Low/High, `{if:{eq:{value:prio}|High}| URGENT|}`, `{mul:{number:qty|3}|2.5}`, `#{counter:formcnt}`), `/kmlu` = `Q{counter:formcnt} {field:x|…}`.

| Test | Result | Evidence |
|---|---|---|
| Clipboard expression (text) | PASS | clipboard = bench marker; `/kl`, `abc/kl`, `/kx⌫l`, `é✓日本/kl` all expanded to it, with 3 backspaces each; caret-move and agent-marker negatives didn't expand |
| Clipboard empty, no fallback | PASS | `/kl`, `abc/kl` left as typed, 0 agent events |
| Cursor positioning | PASS | `LR` inserted with the caret between L and R: the following Return and all later typing landed before `R` |
| Form: fill (defaults) + submit with Return, focus restoration | PASS | `/kcnt` replaced in TextEdit by `Hi Ana, prio High URGENT, total 7.5 #1.` |
| Conditional, both branches | PASS | default High → ` URGENT`; default Low → `Hi Ana, prio Low, total 7.5 #3.` |
| Calculation | PASS | `3 × 2.5` → `7.5` |
| Rapid consecutive forms (1.8 s apart) | PASS | `#1.` then `Q2 ok`; counters 1, 2, 3, 4 with no duplicates |
| Copy fallback (context change) | PASS (partial) | snippet body edited and reloaded while the `/kmlu` form was open, then submitted: `/kmlu` left typed, nothing inserted, counter committed (4→5), a Keyloom panel (layer 3, 420×339) stayed on screen. The panel's text and its Copy button weren't checked (no Accessibility for the harness) |
| Counter uniqueness after Copy fallback | PASS | the next `/kmlu` gave `Q6` (5 was skipped, never reused) |
| Reload during typing | PASS | about 1,340 reloads (`keyloom reload` every 0.1 s) during the edge cases, 30 `/kl` expansions and one form: 30/30 expanded, 0 unexpected event counts, p50 9.8 ms, p95 13.1 ms; the form still inserted |
| App exclusion | PASS | `exclude add com.apple.TextEdit`: no expansion and 0 agent backspaces in all cases; after `exclude remove` expansion resumed without an agent restart |
| Form cancellation (Escape) | BLOCKED | KeyloomBench can't post Escape, and the harness has no Accessibility (`AXIsProcessTrusted` = false) |
| Typed (non-default) form values | BLOCKED | same reason; only default values and Return were exercised |

No defects found. Side effect: TextEdit autosaved the test text into `Keyloom Test.rtf` (01:37) before it was closed with `saving no`.
