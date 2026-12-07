# Feature gap matrix

Status: research snapshot, 2026-12-07, against Keyloom 1.0.0-beta.1. Evidence and sources: [COMPETITIVE_ANALYSIS.md](COMPETITIVE_ANALYSIS.md#sources).

Legend: ✓ supported · ◐ partial · ✗ absent · ? unknown/unverified. Keyloom cells are verified in code or user docs; competitor cells come from fetched official pages, except TextExpander (site blocked: cells from search snippets, unverified). Keyboard Maestro cells for variables, conditionals, calculations and loops rely on its general automation actions, not a fetched page. ? means not confirmed, not absent.

Columns: **KL** Keyloom · **TB** Text Blaze · **Esp** Espanso · **TE** TextExpander · **Ray** Raycast · **Alf** Alfred · **Typ** Typinator · **aT** aText · **RT** Rocket Typist · **KM** Keyboard Maestro.

## 1. Matrix

### Product model

| Feature | KL | TB | Esp | TE | Ray | Alf | Typ | aT | RT | KM |
|---|---|---|---|---|---|---|---|---|---|---|
| Free, no feature tiers | ✓ | ✗ | ✓ | ✗ | ◐ | ✗ | ✗ | ✗ | ◐ | ✗ |
| Open source | ✓ | ✗ | ✓ | ✗ | ✗ | ✗ | ✗ | ✗ | ✗ | ✗ |
| Works without account | ✓ | ✗ | ✓ | ? | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Fully offline core | ✓ | ? | ✓ | ? | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Native macOS app | ✓ | ◐ | ◐ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Windows / Linux / iOS | ✗ | ✓ | ✓ | ✓ | ◐ | ✗ | ✓ | ◐ | ◐ | ✗ |

### Triggers and matching

| Feature | KL | TB | Esp | TE | Ray | Alf | Typ | aT | RT | KM |
|---|---|---|---|---|---|---|---|---|---|---|
| Immediate trigger | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Delimiter/word trigger | ✓ | ? | ✓ | ? | ✓ | ? | ? | ? | ? | ? |
| Discard delimiter option | ✗ | ? | ? | ? | ✓ | ? | ? | ? | ? | ? |
| Multiple triggers per snippet | ✗ | ? | ✓ | ? | ✗ | ? | ? | ? | ? | ✓ |
| Case-insensitive matching | ✗ | ? | ? | ? | ? | ? | ? | ? | ? | ✓ |
| Case propagation | ✗ | ? | ✓ | ? | ? | ? | ? | ◐ | ? | ✓ |
| Regex triggers | ✗ | ✗ | ✓ | ? | ✗ | ✗ | ✓ | ? | ? | ✓ |
| Collection prefix/suffix | ✗ | ? | ✗ | ? | ✗ | ✓ | ? | ? | ? | ✗ |
| Undo expansion (Backspace) | ✗ | ? | ✓ | ? | ? | ? | ? | ? | ? | ✗ |
| Global app exclusions | ✓ | ? | ✓ | ? | ✓ | ✓ | ? | ? | ? | ? |
| App-specific snippets | ✗ | ◐ (`site`, extension only) | ✓ | ? | ✗ | ✗ | ? | ? | ? | ✓ |
| Secure Input respected | ✓ | ? | ✓ | ✓ | ✓ | ✓ | ? | ? | ? | ? |

### Dynamic content

| Feature | KL | TB | Esp | TE | Ray | Alf | Typ | aT | RT | KM |
|---|---|---|---|---|---|---|---|---|---|---|
| Date/time, format | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| Date offsets | ✓ | ? | ✓ | ✓ | ✓ | ✓ | ? | ? | ? | ? |
| Time zone | ✓ | ? | ✓ | ? | ✗ | ? | ? | ? | ? | ? |
| Explicit locale parameter | ✗ | ? | ✓ | ? | ✓ | ? | ? | ? | ? | ? |
| Clipboard | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ? | ✓ | ✓ |
| Clipboard history offset | ✗ | ✗ | ✗ | ? | ✓ | ? | ? | ? | ? | ✓ |
| Cursor placement | ✓ | ✓ | ✓ | ✓ | ✓ | ? | ✓ | ? | ? | ? |
| Nested snippets | ✓ | ✓ | ✓ | ✓ | ◐ (1 level) | ? | ✓ | ? | ? | ◐ |
| User variables | ✓ | ? | ✓ (`echo`) | ? | ✗ | ✗ | ? | ? | ◐ | ✓ |
| Counters | ✓ | ? | ✗ | ? | ✗ | ✗ | ? | ? | ? | ✓ |
| Random choice / UUID | ✓ | ? | ✓ / ? | ? | ◐ (UUID) | ? | ? | ? | ? | ✓ |
| Case / trim transforms | ✓ | ? | ◐ | ? | ✓ | ? | ? | ? | ? | ✓ |
| URL/JSON encoding transforms | ✗ | ? | ✗ | ? | ✓ | ? | ? | ? | ? | ✓ |
| Fill-in forms | ✓ | ✓ | ✓ | ✓ | ◐ (≤3 args) | ✗ | ✓ | ✓ | ? | ✓ |
| Conditionals | ✓ | ✓ | ✗ | ◐ (optional sections) | ✗ | ✗ | ? | ? | ? | ✓ |
| Calculations | ✓ | ✓ | ✗ | ? | ✓ | ✗ | ✓ | ? | ? | ✓ |
| Loops / repeat | ✓ | ✓ | ✗ | ✗ | ✗ | ✗ | ? | ? | ? | ✓ |
| Selected-text placeholder | ✗ | ? | ✗ | ? | ◐ (AI only) | ? | ? | ? | ? | ✓ |
| Shell / script execution | ✗ by design | ◐ (`run`, sandboxed) | ✓ | ✓ | ✗ | ✗ | ✓ | ✓ | ✓ (JS) | ✓ |
| Key presses / clicks | ✗ | ✓ | ? | ? | ✗ | ✗ | ? | ✓ | ? | ✓ |

### Content, UI, data

| Feature | KL | TB | Esp | TE | Ray | Alf | Typ | aT | RT | KM |
|---|---|---|---|---|---|---|---|---|---|---|
| Rich text | ✗ | ? | ✓ | ✓ | ✗ | ✓ | ? | ✓ | ✓ | ✓ |
| Images | ✗ | ? | ✓ | ? | ✗ | ? | ✓ | ✓ | ✓ | ✓ |
| Search-and-insert panel (hotkey) | ✗ | ? | ✓ | ✓ | ✓ | ✓ | ✓ | ? | ? | ◐ |
| Fuzzy search | ◐ (multi-term substring) | ? | ? | ? | ? | ? | ◐ | ? | ? | ? |
| Tags / folders | ◐ (folders) | ✓ | ◐ (files) | ✓ | ✓ (tags) | ✓ | ✓ | ✓ | ✓ | ✓ |
| Pin / favourites | ✗ | ? | ✗ | ? | ✓ | ? | ? | ? | ? | ✓ |
| Recently used / usage stats | ✗ | ? | ✗ | ? | ? | ? | ? | ? | ? | ? |
| Template preview | ✓ | ✓ | ✗ | ? | ? | ? | ? | ? | ? | ? |
| Syntax highlighting / validation on save | ✓ / ✓ | ? | ✗ / ◐ | ? | ? | ? | ? | ? | ? | ? |
| Template autocomplete | ◐ (Insert menu) | ? | ✗ | ? | ? | ? | ? | ? | ? | ? |
| Version history | ✗ | ? | ✗ (git by user) | ? | ? | ? | ? | ? | ? | ? |
| Typo correction sets | ✗ | ✗ | ◐ (Hub) | ? | ✗ | ✗ | ✓ | ✓ | ✗ | ✗ |
| Sharing / teams | ✗ | ✓ | ◐ (Hub/files) | ✓ | ✓ (Pro) | ◐ (export) | ✓ | ✓ | ✓ | ✗ |
| Sync | ✓ (E2E, folder) | ✓ (cloud) | ◐ (files) | ✓ (cloud) | ✓ (Pro cloud) | ✓ (prefs) | ✓ (folder) | ✓ (folder) | ✓ (iCloud) | ✓ |
| Import from others | ◐ (Espanso, macOS, CSV) | ? | ✗ | ? | ✓ (6 sources) | ? | ✓ (aText, TE) | ? | ✓ (TE, CSV, plist, TypeIt4Me) | ✗ |
| Export | ✓ (JSON, CSV) | ? | ✓ (files) | ? | ✓ | ✓ | ? | ? | ? | ✓ |
| CLI | ✓ | ✗ | ✓ | ✗ | ✗ | ✗ | ✗ | ✗ | ✗ | ✓ (osascript) |
| AI features | ✗ | ✓ | ✗ | ✓ | ✓ (Pro) | ✗ | ✓ (prompts) | ✗ | ✓ | ✗ |

## 2. Phase 5 checklist against Keyloom (verified)

| Item | Status | Evidence |
|---|---|---|
| Dynamic templates | **Exists** | `TemplateParser/Compiler/Evaluator.swift` |
| Date/time | **Exists** (format, offset, time zone; locale = system only) | `date`/`time` in evaluator |
| Variables | **Exists** (sensitive + synced flags) | `{var}`, Settings → Templates |
| Nested snippets | **Exists** (depth 8, cycle detection) | `{snippet}` |
| Forms | **Exists** (9 kinds) | `TemplateFields.swift` `Kind` |
| Conditionals | **Exists** | `if`, `eq`, `and`, `contains`, … |
| Calculations | **Exists** (Decimal) | `add`…`round`, `num` |
| Counters | **Exists** (transactional) | `{counter}` |
| Random values | **Exists** | `{random}`, `{uuid}` |
| Clipboard | **Exists** (plain text, read on use) | `{clipboard}` |
| Cursor positioning | **Exists** (one marker) | `{cursor}` |
| Text transformations | **Partial**: upper/lower/title/trim; no sentence case, slug, URL/JSON encode, replace, substring | evaluator `case` list |
| App-specific snippets | **Missing** (global exclusions only) | `AppExclusions` only |
| Trigger modes | **Partial**: immediate, delimiter (keeps delimiter); no discard, no "within words" toggle, no regex | `Trigger` enum |
| Case sensitivity | **Partial**: matching is always case-sensitive; no insensitive option, no case propagation | usage.md; Espanso import drops `propagate_case` |
| Fuzzy search | **Partial**: multi-term `localizedStandardContains` (case/diacritic-insensitive substring), no ranking or typo tolerance | `SnippetFilter.swift:11` |
| Favourites | **Missing** | no model field |
| Recently used | **Missing** | no usage tracking |
| Template preview | **Exists** (sample or live values, counters untouched) | usage.md |
| Syntax highlighting | **Exists** | usage.md (editor colours syntax) |
| Autocomplete | **Partial**: Insert menu, no inline completion | usage.md |
| Template validation | **Exists** (save-time compile, line/column errors, `keyloom template check`) | templates.md, CLI |
| Version history | **Missing** (backup/restore only) | — |
| Import compatibility | **Partial**: Keyloom JSON, CSV/TSV, Espanso subset, macOS plist; no TextExpander, aText, Alfred, Raycast, Typinator; Text Blaze refused | `ImportFormat` |

## 3. Gap evaluation

Scales: value / complexity / maintenance = low · medium · high. "Perf" is impact on the agent's hot path or idle budget. Recommendation: **1.0** (before stable 1.0.0) · **later** · **never**.

| Gap | User value | Complexity | Perf | Security | Maintenance | Compatibility | Philosophy | Rec. |
|---|---|---|---|---|---|---|---|---|
| **Search-and-insert panel** (global hotkey, type to filter, Return inserts; works for forms) | high: non-technical users forget shortcuts; every major competitor has one | medium (panel in app, reuse IPC + CGEvent insertion; architecture already reserves it, §4) | none in agent; app panel only when invoked | hotkey registration needs no new permission (Carbon `RegisterEventHotKey`); must return focus safely as forms already do | medium | panel must restore focus to the previous app (same logic as forms) | yes (keyboard-first) | **1.0** |
| **Secure Input / status visibility** (menu bar shows "blocked by Secure Input in App X") | high: #1 "it stopped working" cause across Espanso, TextExpander | low (`IsSecureEventInputEnabled`; owning PID via `ioreg` is undocumented, so show state only if PID unreliable) | negligible (poll only while menu open) | none | low | API stable | yes | **1.0** |
| **Case propagation** (`;sig` → text, `;Sig` → Text, `;SIG` → TEXT) per snippet | medium; also makes Espanso/KM imports faithful | low (matcher compares case-folded, transform output) | negligible | none | low | changes match semantics only when opted in | yes | **1.0** |
| **Case-insensitive matching option** | medium | low (index on folded key; conflict rules must fold too) | negligible | none | low | conflict detection must re-check existing library | yes | **1.0** (with case propagation; one change) |
| **Undo expansion with Backspace right after** | high: recovers from accidental expansion | medium (remember last insertion length + shortcut; only valid if no other input since, reuse typing-generation guard) | negligible | stores the shortcut and inserted length only (not text) for one keystroke window | low | apps that auto-format may make the erase count wrong; restrict to plain inserts | yes | **1.0** |
| **App-specific snippets** (snippet/folder "only in" bundle IDs) | medium-high (e.g. Slack vs Mail signatures) | medium (schema field, index filter by front app, UI, sync/import/export fields) | one bundle-ID lookup per match, already done for exclusions | none | medium | schema migration + archive format bump; Espanso `filter_*` import could map | yes | **1.0** if archive/sync format is to be frozen at 1.0, else **later** |
| **Delimiter options** (discard delimiter; "expand within words") | medium | low | none | none | low | none | yes | **1.0** |
| **Import: TextExpander, aText, Alfred, Raycast JSON** | high for switchers (Raycast imports 6 sources) | medium per format; formats must be verified against real exports (Text Blaze rule) | none | parsers on untrusted files: reuse existing limits and all-or-nothing pipeline | medium (formats drift) | Raycast JSON (`name`, `text`, `keyword`) is documented; others need samples | yes | **1.0**: Raycast JSON; **later**: others once real samples exist |
| **Export to Espanso YAML / macOS plist** | medium (no lock-in, trust signal) | low | none | none | low | lossy for templates: export plain text or refuse templates | yes | **later** |
| **Text transforms** (sentence case, replace, URL-encode, JSON-escape, substring) | medium | low each (pure functions) | none | none (pure) | low | adds names; grammar unchanged | yes | **later** (add 2–3 cheap ones if time) |
| **Explicit date locale** (`{date:FORMAT\|OFFSET\|TZ\|LOCALE}`) | low-medium (bilingual users) | low | none | none | low | 4th positional argument, backward compatible | yes | **later** |
| **Formatting `datefield` values** | medium (forms insert `YYYY-MM-DD` today) | low | none | none | low | new function, e.g. `{format:{value:d}\|d MMM}` | yes | **later** |
| **Favourites / pinned** | medium (only useful once a search panel exists) | low | none | none | low | schema field, sync field | yes | **later** (with search panel) |
| **Recently used / usage counts** | medium | low | one DB write per expansion: must be async and batched, off the hot path | reveals usage patterns; store counts only, local, never synced, deletable, off by default or clearly disclosed | low | none | partial (privacy trade-off) | **later**, opt-in |
| **Fuzzy, ranked search** | medium | low-medium (simple subsequence scoring) | none (app-side) | none | low | none | yes | **later** (with search panel) |
| **Multiple triggers per snippet** | low-medium | medium (index, conflicts, UI, sync, CSV column) | none | none | medium | archive format change | yes | **later** |
| **Version history** (per-snippet previous versions) | medium (undo bad edits) | medium (history table, retention, sync interplay) | none | history retains deleted text: must honour "Delete" and "Delete All Local Data" | medium | DB migration | yes | **later** |
| **Inline template autocomplete** | low-medium (Insert menu exists) | medium (custom text view) | none | none | medium | none | yes | **later** |
| **Rich text and images** | high for email/support users | high: requires paste insertion (clipboard save/restore) or AX, both deliberately not built | paste is faster for long text | clipboard save/restore can leak to clipboard managers; must restore reliably and mark transient (`org.nspasteboard.TransientType`) | high (app-specific quirks) | many apps ignore or mangle pasteboard types | partial | **later** (post-1.0 design + threat-model update) |
| **Typo-correction packs** | medium | low as optional importable packs (data, not code) | larger index; measure | none | low | none | yes | **later** |
| **Shared/team libraries** (read-only shared folder, separate key) | medium for small teams | high (multi-key sync, permissions) | none in agent | key distribution, revocation | high | sync format | partial | **later** |
| **Regex triggers** | low-medium (power users) | medium; must use a bounded matcher to avoid catastrophic backtracking on every keystroke | risk to p95 budget | ReDoS on the hot path | medium | Espanso/Typinator import fidelity | partial | **later**, only with a linear-time engine and limits |
| **Selected-text placeholder** | medium | high (AX read or simulated ⌘C) | ⌘C simulation adds latency | reads arbitrary app content; ⌘C clobbers clipboard | high | per-app | partial | **later**, AX-only and opt-in, or never |
| **Clipboard history** (`{clipboard offset=N}`) | low | medium | continuous pasteboard polling breaks the 0-wakeup budget | requires monitoring and storing the clipboard (passwords, tokens) | medium | — | no | **never** |
| **Shell / script / JS execution** | high for power users | low to add, high to secure | unbounded | arbitrary code from shared/imported snippets; breaks "no code evaluation" guarantee | high | — | no | **never** |
| **Web automation (clicks, key presses)** | low for target users | high | — | acts on user's behalf in other apps | high | — | no | **never** |
| **Network AI (snippet generation, rewriting)** | varies | medium | network latency | sends user text to third parties | high (APIs churn) | — | no | **never by default**; see below |
| **Cloud account sync / vendor server** | — | high | — | central data store | high (running a service) | — | no | **never** |
| **Windows/Linux/iOS** | high for multi-platform users | very high | — | — | very high | — | partial (native macOS focus) | **never** in this codebase (interop via export/import instead) |

## 4. Recommended before stable 1.0.0 (ranked)

1. Search-and-insert panel with global hotkey.
2. Secure Input / blocked-state visibility in the menu bar.
3. Undo last expansion with Backspace.
4. Case propagation + optional case-insensitive matching (one change).
5. App-specific snippets (or freeze the archive format with room for it).
6. Delimiter options: discard delimiter, expand within words.
7. Raycast JSON import (documented format); request real TextExpander/aText samples.
8. Warn once when another known text expander is running (double-expansion complaint).
9. Run the app compatibility matrix (Electron, browsers, Office, Terminal) before claiming stability; consider a per-app insertion delay if failures appear.
10. Two or three cheap pure transforms (sentence case, replace, URL-encode) and `datefield` formatting.

Items 8–10 are small; items 1, 3 and 5 are the ones that change daily use most. If schedule is tight, 1–4 matter most; 5 can follow in 1.x provided the archive/sync formats can be extended without breaking older clients.

## 5. Features to avoid

- **Arbitrary script, shell, AppleScript or JavaScript execution.** Every power competitor has it (Espanso, Typinator, aText, Rocket Typist, KM). It turns a shared or imported snippet into code execution, and voids Keyloom's strongest guarantee ([templates security boundaries](user-guide/templates.md#security-boundaries)).
- **Clipboard monitoring or history.** Requires watching and storing everything copied, and breaks the idle-wakeup budget.
- **Cloud-only or account-required features**, including a Keyloom server for sync, sharing or licensing.
- **AI that needs network by default.** If ever added: off by default, on-device only (e.g. Apple's on-device models, where the OS provides them), never sending typed text, and absent from the agent.
- **Keystroke analytics, "snippet suggestions" based on what you type.** Requires retaining typed text beyond the 66-character buffer.
- **Web-page automation** (clicks, DOM reads) and **marketplace/hub servers**. Shareable packs as plain import files are fine.
- **Telemetry**, even "anonymous".

## 6. Where Keyloom can do it better or more privately

- **Search panel without new permissions:** a hotkey panel in the app reuses the agent's existing insertion permission; no Accessibility read of other apps, no clipboard use.
- **Undo without logging:** keep only "N characters inserted, shortcut S" for one keystroke, discarded on any other input; no text retained.
- **Usage stats that stay local:** counts only, never synced, excluded from exports by default, wiped by Delete All Local Data, and off unless the user turns favourites/recents on.
- **Rich text, later, done carefully:** if paste insertion is ever added, mark the pasteboard item transient/concealed so clipboard managers skip it, restore the previous clipboard, and fall back to keystrokes when restoration can't be guaranteed.
- **Team sharing without a server:** a read-only shared folder with its own key, building on the existing E2E folder sync, instead of a vendor cloud.
- **AI without the network:** if demand is real, offer on-device rewriting as an explicit action in the app (never in the agent), with the same "nothing leaves the Mac" rule.
- **Safer imports than anyone:** keep the all-or-nothing, never-execute pipeline; when importing Espanso `shell`/`script` or TextExpander scripts, keep importing them as inert text with a warning, as today.
- **Honest compatibility data:** publish the tested-apps matrix; competitors rarely document where keystroke injection fails.
