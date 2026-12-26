# Text Blaze gap analysis (2026-12-22)

Source: Text Blaze's official pages only (blaze.today `/commands/`, `/connected/`, `/guides/`, `/formulas/`, `/plans/`, `/faq/`, `/mac/faq/`), read on 2026-12-22. Keyloom side: [templates.md](../user-guide/templates.md) and the code. **Built (2026-12-22, unreleased):** C1 `{note}`, C2 `{error}`, C3 `{repeat}`, C4 `{format}`, C6 date shifts, C13 File → Print Shortcut List…. The rest is not decided.

Scope rules that decide feasibility: macOS only, no account, no network except update checks, no browser DOM access (Keyloom types into any app through the agent).

## 1. Commands Keyloom already covers

| Text Blaze | Keyloom | Difference |
|---|---|---|
| `{formtext}` | `{field:NAME}` | — |
| `{formparagraph}` | `{textarea:NAME}` | — |
| `{formmenu}` (single / `multiple`) | `{select}`, `{radio}`, `{multiselect}` | No `itemformatter`; no auto-generated if/else from options |
| `{formdate}` | `{datefield}`, `{timefield}` | No `start`/`end` range, no custom display format |
| `{formtoggle}` (yes/no output) | `{checkbox:NAME}` | The block form (`…{endformtoggle}` hides a section) is done with `{if:{value:x}\|…}` |
| `{if}` / `{elseif}` / `{else}` | `{if:COND\|THEN\|ELSE}` + `eq`, `gt`, `contains`, `and`, … | No `elseif` (nest `if`) |
| `{=}` formulas | `add`, `sub`, `mul`, `div`, `min`, `max`, `round`, `num` | No general expression language, number `format` (`$,.2f`), variables assigned in the template, regex, list or JSON functions |
| `{repeat}` over a list | `{each:LIST\|BODY\|SEP}` | No count form (`{repeat: 3}`), no `locals` |
| `{import}` | `{snippet:SHORTCUT}` | Same-named form fields across nested snippets: not checked |
| `{clipboard}`, `{cursor}` | same names | — |
| `{time}` with `shift` | `{date}`/`{time}` with `FORMAT\|OFFSET\|TZ` | ICU instead of Moment tokens; no period start/end (`<M`), next weekday (`>MON`) or `locale` |
| Required fields | `required`, `requiredif`, `if=` on fields | No custom error message |
| — | `{counter}`, `{var}`, `{uuid}`, `{random}`, `{upper}`/`{lower}`/`{title}`/`{trim}` | Keyloom-only |

## 2. Missing, feasible offline on macOS (candidates)

Sizes are rough: S under a day, M a few days, L a project. "Engine" means the agent changes, which needs a rebuild, re-granting permissions and the manual permission session.

| # | Feature | Text Blaze | Size | Notes |
|---|---|---|---|---|
| C1 | Note shown in the form, not typed | `{note}` | S | Template + form panel only |
| C2 | Custom validation message that blocks insert | `{error}` | S–M | Extends `required`/`requiredif` |
| C3 | Count form of repeat | `{repeat: N}` | S | Extend `each` |
| C4 | Number formatting | `{=x; format=$,.2f}` | S–M | Locale-aware, `round` already exists |
| C5 | Regex extract/test (e.g. from the clipboard) | `extractregex`, `testregex` | M | Needs a time/size budget (ReDoS) like the existing limits |
| C6 | Date shifts to period start/end and weekdays | `shift` `<M`, `>MON`; `locale` | S–M | Templates only |
| C7 | Template variables assigned inline | `{x=10}` | M | Grammar change; keep evaluation pure |
| C8 | Snippet search popup on a hotkey | Text Blaze Assistant | M–L | App panel + insertion through the agent; global hotkey |
| C9 | Press keys / pause during insertion (Tab between web form fields, Enter) | `{key}`, `{wait}` | M, engine | Works in Text Blaze's desktop apps too; Secure Input and excluded apps must still win |
| C10 | Typing timeout (forget a half-typed shortcut after a pause) | Typing timeout setting | S, engine | |
| C11 | Per-folder default trigger | Per-folder trigger type | S–M | Schema change (folder column) + sync record |
| C12 | Case-sensitive / case-matching shortcuts | `{snippet: trigger}` | M, engine | Matching rules + conflict table |
| C13 | Printable shortcut list (PDF) | Print list of shortcuts | S | App only |
| C14 | Personal usage stats (counts, time saved) | Analytics (personal) | M, engine | Local counters only; would add stored usage history, a privacy-doc change |
| C15 | Rich text, links, tables, images in snippets | Pro features | L, engine | Storage format, editor, and pasting instead of typing; its own project |
| C16 | Text Blaze importer | Import/Export | M | Done in 1.2.1: JSON export (version 7), plain text; dynamic commands imported as literal text ([migration.md](../user-guide/migration.md#text-blaze)) |

## 3. Not applicable or against Keyloom's design

| Text Blaze | Why not |
|---|---|
| `{site}`, `{click}`, selector picker, Chrome omnibox, incognito | Read or click inside web pages: browser-extension features. Text Blaze's own Mac app doesn't support `{site}` |
| `{urlload}`, `{urlsend}`, `{image}` from URL, `{dbselect}`/`{dbinsert}`/`{dbupdate}`/`{dbdelete}`, Data Blaze | Network calls from snippets; Keyloom goes online only for update checks |
| `{button}`, `{run}` code blocks | Possible offline, but a general scripting language in snippets; out of proportion unless C7 proves insufficient |
| Account sync | Replaced by end-to-end encrypted folder sync (iCloud Drive / Google Drive buttons, 2026-12-22) |
| Folder sharing, organizations, teams, `{user}`, change history, comments, SSO/SCIM, audit logs, org analytics | Need a server and accounts |
| AI Write, MCP server, AI Blaze | Cloud AI services |
| Command packs / Marketplace | Third-party code distribution |

## Not verified

Text Blaze's import/export file formats (behind its login), its change-history details, the individual function names in its formula reference, and the Data Blaze and AI Blaze docs, which weren't read in full.
