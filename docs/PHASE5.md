# Phase 5 — Interactive forms, workflows and safety follow-ups

Status: **implemented, not runtime validated.** The template engine, the agent side of forms and the CLI additions are implemented with unit tests. The app's form window, the editor's **Try Form** and the examples gallery are implemented too. Nothing was launched, registered or granted. Deferred tests: docs/VALIDATION_BACKLOG.md P5-*.

## What was built

| Area | What | Owner |
|---|---|---|
| Template language | Form fields (`field`, `textarea`, `number`, `select`, `radio`, `checkbox`, `multiselect`, `datefield`, `timefield`, `value`) with `label`, `placeholder`, `help`, `default`, `required`, `if=`, `requiredif=`; conditionals (`if`, comparisons, `and`/`or`/`not`); Decimal calculations (`add` … `round`); bounded `each`; six bundled workflow examples; UTF-16 caps next to character caps (S-02) | A |
| Agent: safety follow-ups | Stale results dropped, focus re-check before and after the counter commit, Secure Input, pause, shutdown and reload during evaluation. Plain snippets re-check the typing generation before inserting (S-04, partly) | C |
| Agent: forms | `PendingForm` state machine (one request, 120 s expiry, single-use claim), LaunchServices open of Keyloom.app, focus wait ≤ 1.5 s with one-shot checks, `formGeneration`, rollback, `contextLost` with the text for an explicit copy | C |
| IPC v2 | `AgentXPCv2`: `protocolVersion`, `pendingForm`, `submitForm`, `cancelForm`; Darwin notification `com.keyloom.agent.form`; payloads ≤ 256 KB | Lead |
| App | `FormSession` / `FormCoordinator` (model, tested), `FormWindow` (view) with live preview, Insert / Cancel and **Copy to Clipboard** on `contextLost`. **Try Form** in the editor (sample input, nothing typed or changed); `ExamplesGallery` adds an example workflow **disabled** with a shortcut of your choice. Form expiry and "Not typed" states | E |
| CLI | `folder`, `move`, `var`, `counter`, `template check`, `exclude`, import formats, archive v2 options, `backup` / `restore` | G |

User-facing reference: docs/WORKFLOWS.md. Grammar and limits: docs/TEMPLATE_LANGUAGE.md.

## Decisions

1. **Forms live in the app; the agent keeps one pending request** (ARCHITECTURE.md ADR-11). The agent has no AppKit, so it can't show UI. One request at a time avoids ambiguity about where the result goes.
2. **The shortcut stays typed while the form is open.** It is erased only when the result is inserted, so cancelling or losing context leaves the document as the user left it.
3. **`formGeneration`, not `typingGeneration`, guards forms.** Every keystroke in the form would bump the normal typing generation. `formGeneration` counts only input aimed at the original app (or an unknown target) plus context resets.
4. **Context lost → explicit copy.** When the original app can't be verified, nothing is typed. The agent returns the text and the app shows a Copy button. The agent never writes the clipboard.
5. **Counter order: evaluate → check → commit → re-check → post** (ADR-12). Gaps are possible, duplicates impossible. Accepted by the lead.
6. **Fields are declared inline** in the template, not in a separate form definition, so one source compiles, validates and previews. Field definitions, conditions and dependencies are checked at save time (circular conditions are compile errors).
7. **Decimal arithmetic**, not floating point: `{add:0.1|0.2}` is `0.3`.

## Limitations

- **Never run with permissions.** The biggest unknown is whether keystrokes and clicks carry a target pid at the session tap (P5-1). If they don't, every form ends in "copy".
- Requests live in agent memory; an agent restart while a form is open loses the request (`unknownRequest`).
- Form keyboard handling, focus return and timing per app are unverified (P5-3, P5-4).
- Fields inside nested snippets aren't added to the outer form; `datefield` values can't be re-formatted; `each` has no index (docs/WORKFLOWS.md "Known limitations").
- Forms are titled by shortcut; titling by snippet name needs a storage addition (requested, optional).

## Tests (automated, by target)

Unit tests: 220 passed (Core 55, Templates 34, Storage 49, Sync 28, Migration 20, AppModel 27, Update 7); CLI checks: 160/160 (lead's report, 2026-12-06). Agent J's own earlier run of `Scripts/test.sh` on the working tree that day passed 215 (AppModel had 22 tests then). Phase 10 re-runs both on the release candidate.

| Target | Relevant tests |
|---|---|
| `KeyloomTemplatesTests` (34 total) | field kinds and attributes, definition errors, shared repeated fields, circular conditions, `validateFields` with visibility and formats, placeholder previews, lazy conditionals, Decimal arithmetic, bounded `each`, `examplesCompileAndEvaluate`, a 2,000-case fuzz test, UTF-16 caps |
| `KeyloomCoreTests` (55 total) | `InsertionContext` acceptance/rejection, unknown front app fallback, `PendingForm` claim/expiry/replace/cancel, exclusions |
| `KeyloomAppModelTests` (27 total) | `formSessionOutcomes`, `formSessionVisibilityValidationAndPreview`, `formRequestsExpireAndAreRejectedWhenMalformed`, `trialFormNeverLeavesTheApp` |
| `Scripts/test-cli.sh` (160 checks) | folders, variables, counters, template check, exclusions, import formats, backup/restore |

## Deferred validation

P5-1 … P5-10 (forms, focus, timing, LaunchServices open, examples, accessibility, workflow editor), plus P4-3 and P4-7 (context safety and counters) on the release candidate.
