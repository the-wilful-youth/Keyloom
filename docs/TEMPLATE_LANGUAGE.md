# Keyloom template language (v1)

A snippet is either **plain text** (the default) or a **template**. Plain-text snippets are typed exactly as written: braces mean nothing, and they never touch the template engine. Templates are parsed and checked when saved, compiled once when the agent loads them, and evaluated only when their shortcut is typed.

## Evaluating the proposed syntax

The proposal (`{date}`, `{date:yyyy-MM-dd}`, `{var:name:Guest}`, `{random:Hello,Hi,Hey}`, `{upper:hello}`, `{snippet:/signature}`, …) is a good base: short, readable, one expression per brace pair. Four changes make it unambiguous and extensible:

| Problem in the proposal | Resolution |
|---|---|
| `:` is both the name separator and part of arguments (`{date:HH:mm}`, `{var:name:Guest}`) | Only the **first** `:` separates the function name. Arguments are separated by `\|`, so `:` and `,` inside arguments are ordinary text: `{time:HH:mm}`, `{var:name\|Guest}` |
| `,` separates random choices but is common in text | `{random:Hello\|Hi\|Hey}`, with the same separator everywhere |
| `{date:+7d}` vs `{date:yyyy-MM-dd}`: format or offset? | Fixed positions: `{date:FORMAT\|OFFSET\|TIMEZONE}`. A single argument that looks like an offset (`+7d`) is accepted as a shorthand for `{date:\|+7d}` |
| No way to write a literal brace, or to nest | Backslash escapes, and arguments may contain nested expressions: `{upper:{var:name}}` |

The same shape covers Phase 5 without new syntax, for example `{if:{var:plan}|Pro text|Free text}` and `{field:Customer name|Guest}`.

## Grammar

```
template  = { text | escape | call }
call      = "{" name [ ":" argument { "|" argument } ] "}"
name      = lowercase-letter { lowercase-letter | digit | "_" }
argument  = { argtext | escape | call }          (may be empty)
escape    = "\" ( "{" | "}" | "|" | "\" )
text      = any character except "{", "}" and an escaping "\"
argtext   = any character except "{", "}", "|" and an escaping "\"
```

- A backslash escapes only `{`, `}`, `|` and `\`. Anywhere else it is literal, so `C:\Users` needs no escaping.
- A `|` outside braces is literal text. A lone `}` is an error ("escape it as `\}`").
- Whitespace is significant everywhere except that none is allowed between `{` and the name: `{ date}` is an error.
- Function names are lowercase ASCII. Unknown names are errors, so a typo is caught when saving, not when typing.

## Functions

| Function | Arguments | Result |
|---|---|---|
| `{date}` | `FORMAT \| OFFSET \| TIMEZONE`, all optional | Today, medium date style in the user's locale. `FORMAT`: an ICU pattern (`yyyy-MM-dd`, `EEEE d MMMM`) or `iso` (ISO 8601). `OFFSET`: e.g. `+7d`, `-1M`, `+1y-2d`, `+90m`. `TIMEZONE`: an IANA identifier (`UTC`, `Asia/Kolkata`) |
| `{time}` | same as `date` | Now, short time style. `{time:HH:mm}` |
| `{clipboard}` | `FALLBACK` (optional) | Plain text on the clipboard. Without text: the fallback if given, otherwise the expansion fails and nothing is typed |
| `{cursor}` | – | Where the caret ends up after expansion. At most once, and only at the top level (not inside another function's argument) |
| `{var:NAME}` | `NAME \| DEFAULT` | A named variable (Settings → Templates). Missing and no default: the expansion fails |
| `{uuid}` | – | A new random UUID (uppercase, `8-4-4-4-12`) |
| `{random:A\|B\|C}` | 1–100 choices | One choice, uniformly at random |
| `{upper:TEXT}` `{lower:TEXT}` `{title:TEXT}` `{trim:TEXT}` | one argument | Case conversion (user's locale), title case, trimming of surrounding whitespace and newlines |
| `{snippet:SHORTCUT}` | a literal shortcut | Another snippet's text; templates are evaluated. Disabled snippets may be referenced (handy for parts that shouldn't expand on their own); deleted or missing ones fail |
| `{counter:NAME}` | `NAME \| WIDTH` (optional) | Increments a persistent counter and inserts the new value (first use: 1). `WIDTH` zero-pads: `{counter:invoice\|5}` → `00042` |

Offset units: `y` years, `M` months, `w` weeks, `d` days, `h` hours, `m` minutes. Months and years follow the calendar: Jan 31 + 1M = Feb 28/29.

**Literal arguments.** These must be plain text, without nested expressions, so they can be checked when saving:
- `date` and `time`: format, offset and time zone;
- `var` and `counter`: name and width;
- `snippet`: the shortcut.

Variable and counter names: a letter, then up to 63 letters, digits, `_`, `-` or `.`.

## Examples

```
Hi {var:first_name|there},

Thanks for your order on {date:EEEE, d MMMM}. It ships by {date:d MMM|+3d}.
Reference: INV-{date:yyyy}-{counter:invoice|4}

{cursor}

{snippet:/sig}
```

```
{upper:{var:company}} — {time:HH:mm|+0d|UTC} UTC
Price: \{see table\} | pipes and C:\paths stay as written
```

## Evaluation rules

- **All or nothing.** Every function is evaluated first. Only if everything succeeds does the agent erase the shortcut and type the result. Any failure (missing variable, empty clipboard without fallback, missing snippet, cycle, limit, database error) leaves the typed shortcut untouched and logs the reason, never the content.
- **Context safety.** Evaluation runs off the keystroke callback. If another key is typed, the mouse is clicked or expansion is paused before it finishes, the result is dropped and nothing is erased.
- **Counters** are reserved inside a database transaction that commits only when the whole template has evaluated. A failed evaluation consumes no number. If insertion is then abandoned for the context reason above, the number stays used: a gap, never a duplicate. Concurrent expansions are serialised by SQLite (`BEGIN IMMEDIATE`), so two expansions never get the same value. Counters survive restarts and can be viewed, set or reset in Settings.
- **Clipboard** is read only when the template being evaluated contains `{clipboard}`, once per expansion, as plain text. It is never monitored, stored or logged.
- **Cursor.** After typing, the agent presses ← once per character after the cursor marker. Characters are grapheme clusters, so an emoji or a letter with combining accents counts as one, and a newline counts as one. A trailing delimiter (for delimiter-triggered snippets) is included in the count.
- **Nested snippets** are evaluated with the same context (one clipboard read, one counter transaction). Cycles (`/a` → `/b` → `/a`) and depth > 8 fail.
- **Determinism.** Clock, locale, time zone, clipboard, random choice, UUIDs and counters are injected. Tests and the editor preview use fixed or mock values.

## Limits

| Limit | Value | When it's checked |
|---|---|---|
| Template source | 20,000 characters (the snippet content limit) | save |
| Expression nesting depth | 16 | save |
| Nested snippet depth | 8 | evaluation |
| Evaluated expressions (including nested snippets) | 10,000 | evaluation |
| Output | 20,000 characters | evaluation |
| Evaluation time | 250 ms (checked during evaluation; counter database waits are capped at 200 ms) | evaluation |
| `random` choices | 1–100 | save |
| `counter` width | 1–18 | save |

## Security boundaries

The engine is a fixed set of pure Swift functions:
- no code evaluation, scripting runtime, shell, file or network access, and no environment variables;
- a template can read only the clock, the clipboard (when it asks), the user's variables, other snippets and its counters;
- it can write only counters.

Templates come from the user's own database. Imported archives go through the same compile-and-validate step before anything is stored.

## Reserved for later phases

Phase 5 extends this grammar without breaking it, by adding functions such as `field` (form input), `if`/`choose` (conditionals) and `repeat`. Names not in the table above are rejected today, so new functions can't silently change existing snippets.
