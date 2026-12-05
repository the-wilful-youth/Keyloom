# Security and privacy audit (Phase 10, permission-free part)

Agent S, 2026-12-06, branch `feat/complete-keyloom-v1` (uncommitted working tree). Scope: hostile IPC payloads, template resource limits, malformed imports, log redaction, clipboard privacy, storage permissions, and preparation of the unauthorized-XPC-caller probe. Threat model: `docs/THREAT_MODEL.md`. Earlier source review: `docs/SECURITY_REVIEW.md`.

Everything marked **passed** ran as an automated test on this machine, in a temp directory, with a debug build (`--scratch-path /private/tmp/claude-501/keyloom-build-S`). Nothing touched the real database or Keychain. The agent and app were not launched. **Needs runtime** items are for the maintainer's manual session.

## Results

| # | Check | Result | Evidence (test or script check) |
|---|---|---|---|
| I-1 | `FormRequest.decode`: oversized payload (> 256 KB), encode refuses > 256 KB | passed | `formRequestRoundTripsAndRejectsOversizedPayloads` |
| I-2 | Truncated JSON (every 3rd prefix), 2,000 random blobs, 2,000 bit-flipped requests | passed | `formRequestTruncatedAndGarbageInputFails` |
| I-3 | Wrong types (id as number, fields as array, bad base64, bad dates, missing keys) | passed | `formRequestWrongTypesFail` |
| I-4 | Deeply nested JSON within 256 KB (120,000 arrays; 40,000 objects in an unknown key; nested in a value) | passed: decoder depth limit, no stack overflow | `deeplyNestedJSONIsRejectedWithoutCrashing` |
| I-5 | 10,000 fields in a request: resolve and validate < 2 s | passed | `hugeFieldArraysInARequestStayBounded` |
| I-6 | Field values: wrong shapes, unknown enum cases, oversized blob | passed | `fieldValuePayloadsWithWrongShapesFail` |
| I-7 | Field values over the caps (20,001 chars; 1 grapheme = 50,001 UTF-16 units; 10,000-item list), wrong types: rejected by validation and by evaluation | passed | `oversizedAndMistypedFieldValuesAreRejectedByValidation` |
| I-8 | Unknown field names are ignored, never reach output | passed | `unknownFieldNamesNeverReachOutputOrValidation` |
| I-9 | Tampered field lists: condition cycles terminate | passed | `conditionCyclesInTamperedFieldListsTerminate` |
| I-10 | Side-effect functions in `if=` (`clipboard`, `counter`, `snippet`, `var`, `uuid`, `random`, `date`, `each`, `cursor`) never run | passed | `sideEffectFunctionsInTamperedConditionsNeverRun` |
| I-11 | Unparseable condition sources are false | passed | `unparseableConditionSourcesAreFalse` |
| I-12 | 10,000-field condition chain | **failed → fixed** (S10-01: stack overflow, SIGBUS) | `tenThousandChainedConditionsStayBoundedAndDoNotOverflowTheStack` |
| I-13 | Expensive conditions × 10,000 fields bounded | **failed → fixed** (S10-02: 12.8 s, now < 3 s) | `expensiveConditionsShareOneBudget` |
| I-14 | Oversized values don't feed conditions | **failed → fixed** (S10-03) | `oversizedValuesAreIgnoredByConditions` |
| I-15 | Agent `submitForm`: bounds before decode | passed (code reading): `AppCommandService.submitForm` (KeyloomAgent/main.swift) rejects `values.count > maxPayloadBytes` before the main-thread hop and before `JSONDecoder` | — |
| I-16 | Agent `submitForm`: answered before evaluate | passed (code reading): `pendingForm.claim` runs first, so a duplicate or late submit gets `.unknownRequest`; only `.invalid` reopens; validation runs before evaluation, and evaluation re-validates (`missingFields: .fail`) | — |
| T-1 | Source limit: 20,000 characters and 40,000 UTF-16 units (1 grapheme of 40,001 units refused) | passed | `sourceLimitsCountCharactersAndUTF16` |
| T-2 | Output limit: characters and UTF-16, for variables, clipboard and field values | passed | `outputLimitsCountCharactersAndUTF16` |
| T-3 | Nesting 16, random choices 100, field options 100, `each` items 100, condition chain 32 (new) | passed | `structuralLimits`, `nestingAndSourceLimits` |
| T-4 | Expression cap (100 × 100 nested `each`) and real-clock time limit on heavy case mapping | passed (< 1 s) | `expressionAndTimeLimitsHoldOnRealClock`, `evaluationTimeLimit` |
| T-5 | Snippet depth 8 and cycles | passed | `snippetDepthLimit`, `nestedSnippetsCyclesDepthAndMissing` |
| T-6 | 100,000-template fuzz campaign | passed (see below) | `fuzzTemplates` with `KEYLOOM_FUZZ=100000` |
| M-1 | Mutation fuzz of every adapter (CSV, TSV, Espanso YAML, XML plist, binary plist, Keyloom JSON): error or only valid snippets, < 5 s per case | passed | `fuzzImportAdapters` (default 300 per seed; ran once with 5,000) |
| M-2 | Huge/degenerate inputs: 100,000-deep XML plist and JSON, deep YAML, 300 columns, 100,001-character line, 1 grapheme of 300,000 marks, 100,001 rows, invalid UTF-8/UTF-16 | passed | `hugeAndDegenerateImportsAreBounded` |
| M-3 | Invalid records are never in a plan | passed | `invalidRecordsAreNeverHalfImported` |
| M-4 | Nothing imported on failure: dry-run changes nothing; failed real import (truncated CSV, rejected record, duplicates) leaves the temp DB unchanged | passed | `Scripts/test-cli.sh`: "dry-run changed nothing", "failed import changed nothing", "duplicates import nothing", "invalid record imports nothing" |
| M-5 | macOS Text Replacements real export (macOS 27.3) | passed | `macOSRealExportImportsExactly` and 4 related tests; CLI "real macos export" checks |
| L-1 | Log redaction: every Logger/print/fputs/say call | passed with one finding (S10-04, agent, open) | inventory below |
| C-1 | Agent reads the clipboard only for `{clipboard}` in an active branch, at most once | passed | `clipboardIsReadOnlyWhenUsedAndAtMostOnce`, `conditionalsAreLazy`, I-10 |
| C-2 | Agent clipboard ≤ 1 MiB, never stored or logged | passed (code reading) with residual S10-05 | `readClipboardText` (KeyloomAgent/main.swift) |
| C-3 | App writes the clipboard only on an explicit Copy, with `org.nspasteboard.ConcealedType` | passed (code reading): `copyConcealed` is called only from the "Copy to Clipboard" button (FormWindow) and the recovery-code "Copy" button (SyncSettingsView) | — |
| C-4 | App previews read the real clipboard only after the user turns on "Live" | passed | `templatePreviewHasNoSideEffectsAndSamplesTheClipboard`, `previewContextHasNoSideEffects` |
| P-1 | Database directory 0700, database 0600 | passed | `Scripts/test-cli.sh` "database directory is 0700", "database is 0600" |
| P-2 | Exports, CSV exports, backups, `sync.json` 0600 | passed | `Scripts/test-cli.sh` existing checks |
| P-3 | Symlinked database path refused | passed | `Scripts/test-cli.sh` "symlinked database refused" |
| P-4 | Export onto a symlink replaces the link, never writes through it | passed | `Scripts/test-cli.sh` "export replaced the symlink, didn't follow it" |
| X-1 | Unsigned process can't call the agent's XPC service | **needs runtime** (manual session) | `Scripts/xpc-probe.swift` (prepared, type-checked, not run) |
| X-2 | Unauthenticated connections are rejected before the delegate, so they can't take the 4 connection slots (S-05) | **needs runtime** | run `xpc-probe` 10× in parallel, then confirm Keyloom.app still connects |
| L-2 | Console shows field values, clipboard, variables as `<private>` in the agent's unified log | **needs runtime** | `log stream --predicate 'subsystem == "com.keyloom.agent"'` during a failing template |
| C-5 | Clipboard > 1 MiB → template fallback/failure, agent memory returns to baseline | **needs runtime** | copy a 5 MB text, expand `{clipboard:fallback}` |
| M-6 | Binary plist from a real Finder export | **not testable now** (no real binary export available); synthetic binary plists pass | `macOSRealExportImportsExactly` (binary part) |

## Fuzz results (recorded once)

| Campaign | Command | Seed | Cases | Outcome | Duration |
|---|---|---|---|---|---|
| Templates | `KEYLOOM_FUZZ=100000 swift test --scratch-path … --filter fuzzTemplates` | `5423839510520614144` (default) | 100,000: 22,458 compiled (3,146 with forms), 77,542 rejected at compile; 32,584 evaluations ok, 12,332 evaluation errors | no crash, no hang, every output within both caps, slowest case 0.004 s | 31.3 s (debug build, M-series Mac) |
| Imports | `KEYLOOM_FUZZ_IMPORT=5000 swift test --scratch-path … --filter fuzzImportAdapters` | fixed | 6 seed files × (5,000 mutations + ~65 truncations) ≈ 30,400 | no crash, only valid snippets in any plan | 0.97 s |

Generation is grammar-aware (registry names, mostly valid arities, nesting past the limits, a node budget so wide calls can't explode) plus mutation (structural characters, deletions, duplicated slices, combining-mark bloat, `{upper:` nesting runs). Each compiled case is evaluated in fail and preview modes with random field values (some oversized), a 50,000-character clipboard 10 % of the time, oversized variables, and a snippet pool with a self-reference and a 25,000-character expansion. The default `swift test` run uses 1,000 cases (0.3 s).

## Log redaction inventory

Outside `KeyloomAgent` and `KeyloomCLI`, no module logs or prints (no `Logger`, `os_log`, `print`, `fputs` or `NSLog` in App, AppModel, Storage, Sync, Templates, Migration, Core, Service, Update).

| Location | Call | Verdict |
|---|---|---|
| KeyloomAgent/Forms.swift:53, :63 | `log.error("form request too large…")`, `log.info("form request opened")` | ok, constant |
| KeyloomAgent/Forms.swift:107 | `log.error(… error.message, privacy: .private)` | ok, redacted |
| KeyloomAgent/Forms.swift:113, :130 | rejection reason `.public` | ok, enum raw value |
| KeyloomAgent/main.swift:109, :132 | rejection reason `.public` | ok |
| KeyloomAgent/main.swift:116 | `log.error(… error.message, privacy: .private)` | ok |
| **KeyloomAgent/main.swift:117** | `say("template expansion failed: \(error.message)")` → stderr | **S10-04**: messages can quote evaluated values |
| KeyloomAgent/main.swift:206–207, 211, 223, 312–314, 362, 443–448, 458, 479–489, 507–508, 550–561, 579–584 | counts, generation, timings, permission states, DB path, signals | ok (no content) |
| KeyloomAgent/main.swift:336–337, 521–522 | `StoreError` description `.public` / stderr | ok: SQLite messages and paths, no snippet content |
| KeyloomCLI | `print`/`fputs` of snippets, variables, warnings with record source | ok: output of user-requested content. Sensitive variables print as `••••`; recovery code only with `--show-recovery-code`; `RecoveryCodeError` reveals at most one character |

## Findings

| ID | Sev | Finding | Owner | Status |
|---|---|---|---|---|
| S10-01 | P2 | A field list with a long `if=` chain (f0 → f1 → … → f9999) overflowed the stack in `FieldResolver` (SIGBUS in `visibleFields`/`validateFields`). Reachable in the app only from a tampered `FormRequest` (the agent peer is code-signature checked), so a robustness bug, not an exploit. Fix: `TemplateLimits.fieldConditionDepth = 32`; deeper references resolve like a cycle (empty); the compiler rejects chains deeper than 32 | S (Templates) | fixed, regression tested |
| S10-02 | P3 | Field conditions ran with the pure context's frozen clock (no time limit) and a fresh 10,000-expression budget each, so N fields could cost N × 10,000 expressions (12.8 s measured for 10,000 fields). Fix: one expression budget shared by all conditions of a resolution; once spent, remaining conditions are false without parsing. Compiled templates can't reach it (≤ ~2,900 condition calls in 20,000 characters) | S (Templates) | fixed, regression tested |
| S10-03 | P3 | Submitted values were used in conditions before the size check ran. Fix: values over the caps count as empty in conditions; validation still reports them for visible fields | S (Templates) | fixed, regression tested |
| S10-04 | P3 | `KeyloomAgent/main.swift:117` writes the unredacted evaluation error to stderr. Messages can quote evaluated text, e.g. `{add:{clipboard}|1}` → "“‹clipboard text›” isn't a number"; same for variables and field values. The launchd job has no `StandardErrorPath` (stderr → /dev/null), so it shows only when the agent runs from Terminal. Exact fix: `say("template expansion failed")` (the `.private` log line above keeps the detail) | lead (agent, read-only to S) | open |
| S10-05 | P3 | `readClipboardText` checks the 1 MiB cap after `PasteboardCopyItemFlavorData` has copied the whole flavor, so a huge clipboard is briefly held in agent memory (decode stays bounded, nothing is stored). No public Pasteboard Manager call to read the size first was found (not verified exhaustively). Accept and document as residual, or check `PasteboardCopyItemFlavorData` alternatives during the manual session (C-5) | lead (agent) | residual, needs runtime |
| S10-06 | P3 | `keyloom var set NAME VALUE` put secrets (often `--sensitive`) on argv: visible in `ps` and shell history. Fix: `VALUE` `-` reads from stdin (one trailing newline dropped), like `--content -` and `--recovery-code -` | S (CLI) | fixed, CLI check "var set from stdin" |
| S10-07 | Info | macOS import with duplicate shortcuts fails even with `--skip-invalid` (conflicts aren't invalid records); entries are never altered. Documented in docs/MIGRATION.md | S | documented, CLI checked |
| S10-08 | Info | `Evaluator.fieldValue` falls back to `context.fieldValues` for names not defined in the main template (nested snippets), unvalidated except by the output caps. Reachable only by the authenticated app; the user could type the same text. Left unchanged | S (Templates) | accepted |
| S10-09 | Info | `submitPendingForm` (Forms.swift) relies on its caller for the payload bound. Defense in depth: also `guard values.count <= AgentIPC.maxPayloadBytes` there | lead (agent) | suggestion |

## Manual session (maintainer)

1. **X-1**: with the real agent running as the launchd job, `swiftc -O Scripts/xpc-probe.swift -o /tmp/xpc-probe && /tmp/xpc-probe`. Expected: `REJECTED: …` (NSCocoaErrorDomain 4097/4099) and `PASS`, exit 0. `ACCEPTED` (exit 1) is a release blocker.
2. **X-2**: `for i in $(seq 10); do /tmp/xpc-probe & done; wait`, then confirm Keyloom.app's status still updates (slots not exhausted).
3. **L-2**: `log stream --level debug --predicate 'subsystem == "com.keyloom.agent"'`, expand a template that fails on a field/clipboard value; the message must show `<private>`.
4. **C-5**: copy ~5 MB of text, expand `{clipboard:fallback}`: expect `fallback`; agent footprint back to baseline afterwards.
5. **M-6**: if a Finder export ever comes out as a binary plist, import it with `--dry-run` and compare.
