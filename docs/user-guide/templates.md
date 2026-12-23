# Template language

A snippet is either **plain text** (the default) or a **template**. Plain-text snippets are typed exactly as written: braces mean nothing, and they never touch the template engine. Templates are parsed and checked when saved, compiled once when the agent loads them, and evaluated only when their shortcut is typed.

## Evaluating the proposed syntax

The proposal (`{date}`, `{date:yyyy-MM-dd}`, `{var:name:Guest}`, `{random:Hello,Hi,Hey}`, `{upper:hello}`, `{snippet:/signature}`, …) is a good base: short, readable, one expression per brace pair. Four changes make it unambiguous and extensible:

| Problem in the proposal | Resolution |
|---|---|
| `:` is both the name separator and part of arguments (`{date:HH:mm}`, `{var:name:Guest}`) | Only the **first** `:` separates the function name. Arguments are separated by `\|`, so `:` and `,` inside arguments are ordinary text: `{time:HH:mm}`, `{var:name\|Guest}` |
| `,` separates random choices but is common in text | `{random:Hello\|Hi\|Hey}`, with the same separator everywhere |
| `{date:+7d}` vs `{date:yyyy-MM-dd}`: format or offset? | Fixed positions: `{date:FORMAT\|OFFSET\|TIMEZONE}`. A single argument that looks like an offset (`+7d`) is accepted as a shorthand for `{date:\|+7d}` |
| No way to write a literal brace, or to nest | Backslash escapes, and arguments may contain nested expressions: `{upper:{var:name}}` |

The same shape covers Phase 5 without new syntax: forms, conditionals, calculations and iteration are ordinary functions (see [Forms](#forms) and below). Every Phase 4 template means exactly what it meant before.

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

**Shifts** go in the same OFFSET argument and apply left to right:
- `<UNIT` start and `>UNIT` end (last second) of the year, month, week, day or hour (`y M w d h`). Weeks start on the locale's first weekday.
- `>mon` … `>sun` the next such weekday (strictly after today); `<mon` … `<sun` the previous one. The time of day is kept. Names ignore case.
- Examples: `{date:d MMM|+1M<M}` the first of next month; `{date:|>M}` the last day of this month; `{date:EEEE d MMM|>fri}` next Friday.

| Function | Arguments | Result |
|---|---|---|
| `{format:NUMBER\|PLACES\|CURRENCY}` | PLACES 0–10 and an ISO currency code (`USD`, `EUR`, `INR`), both optional literals | The number with grouping in the user's locale: `{format:1234.5\|2}` → `1,234.50`, `{format:{value:price}\|2\|USD}` → `$9.99`. Without PLACES: the currency's own, else as many as needed. Rounds half away from zero, like `{round}` |
| `{error:MESSAGE}` | the message (may contain expressions) | Stops the whole expansion and shows MESSAGE; nothing is typed. Use it inside `{if}` to validate: `{if:{gt:{value:qty}\|100}\|{error:Order at most 100.}}`. In the form panel the message appears on Insert and the form stays open |
| `{note:TEXT}` | plain text | Never typed. In a template with form fields, TEXT is shown above the fields in the form panel; otherwise it is a comment for whoever edits the snippet |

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

## Forms

### Evaluating the proposal

The proposal (`{field:name}`, `{field:name|Guest}`, `{textarea:message}`, `{number:quantity|1}`, `{select:priority|Normal|Urgent}`, `{radio:…}`, `{checkbox:followup}`, `{multiselect:…}`, `{datefield:…}`, `{timefield:…}`, `{value:name}`) fits the existing grammar unchanged and is adopted as is. Refinements:

| Question | Decision |
|---|---|
| How are label, placeholder, help, required and conditions written? | Trailing **attributes**: arguments of the form `key=value`, plus the bare word `required`. Positional arguments keep their meaning (default value, or the options of select/radio/multiselect). Attributes and positional arguments may appear in any order after the name. |
| `{date}` already exists; is `{datefield}` needed? | Yes. `date`/`time` insert the clock; `datefield`/`timefield` ask the user. |
| What does a field insert? | Its value, where it appears. `{value:name}` inserts the same value again without declaring anything. |
| How is a field used only in a condition? | Put the field function inside the condition: `{if:{checkbox:followup|label=Offer a call}|…|}`. |

### Field functions

| Function | Kind (`TemplateField.Kind`) | Positional arguments | Value |
|---|---|---|---|
| `{field:NAME}` | `text` | optional default | text |
| `{textarea:NAME}` | `multiline` | optional default | text (may contain newlines) |
| `{number:NAME}` | `number` | optional default (a number) | text that must be a valid number |
| `{select:NAME\|A\|B…}` | `select` | 1–100 options | one option (text) |
| `{radio:NAME\|A\|B…}` | `radio` | 1–100 options | one option (text) |
| `{checkbox:NAME}` | `checkbox` | none | boolean |
| `{multiselect:NAME\|A\|B…}` | `multiselect` | 1–100 options | list of options |
| `{datefield:NAME}` | `date` | optional default `YYYY-MM-DD` | text `YYYY-MM-DD` |
| `{timefield:NAME}` | `time` | optional default `HH:MM` (24-hour) | text `HH:MM` |
| `{value:NAME}` | – | none | the field's value, typed |

Field names follow the variable-name rule (a letter, then up to 63 letters, digits, `_`, `-`, `.`). Fields and variables are separate namespaces.

### Attributes

| Attribute | Meaning |
|---|---|
| `label=TEXT` | Label shown in the form (and in preview placeholders). Default: the name |
| `placeholder=TEXT` | Hint text inside an empty input |
| `help=TEXT` | Help text under the input |
| `default=VALUE` | Default value; same as the positional default of text-like kinds. Must be valid for the kind: a number, one of the options, `true`/`false` (or `yes`/`no`) for checkboxes, `YYYY-MM-DD`, `HH:MM`. Multiselect may repeat it: `default=Email\|default=Chat` |
| `required` | A value is required (a checkbox must be checked) |
| `if=CONDITION` | The field is shown, and its value used, only while the condition is truthy. A hidden field's value is empty, even if one was submitted |
| `requiredif=CONDITION` | The field is required while the condition is truthy (and the field is visible) |

- `label`, `placeholder`, `help`, `default` and positional arguments must be plain text. `if`/`requiredif` take one expression: `if={eq:{value:priority}|Urgent}`.
- An argument is an attribute when its text starts with lowercase ASCII letters followed by `=`, or is exactly `required`. Unknown keys are errors (`lable=` is caught on save). Consequence: an option or default can't itself start with `word=` or be exactly `required`.
- **Conditions** may use only `{value}`, the conditionals, the calculations, `trim`, `lower` and `upper` (case mapping in conditions is locale-independent). No clipboard, counters, snippets, variables, dates, random values or other fields' definitions: conditions are pure, so a form can re-evaluate them on every keystroke. `TemplateField.visibleIf`/`requiredIf` hold the condition's source text.
- **Repeated fields** with the same name share one value. The kind and options must be identical; other attributes may be given once and omitted elsewhere, but two different values for one attribute are an error. To repeat a select without its options, use `{value:name}`.
- `{value:NAME}` must refer to a field defined somewhere in the same template.
- **Circular conditions** (a field whose `if=` or `requiredif=` depends, directly or through other fields, on itself) are compile errors: `circular field conditions: a → b → a`.

### Values supplied at evaluation

`TemplateContext.fieldValues` maps field names to `TemplateFieldValue` (`.text`, `.list`, `.bool`). The effective value of a visible field is the submitted value unless it is empty (whitespace-only text or an empty list), then the default, then empty (`""`, `false`, `[]`). `false` is a real checkbox value, not empty.

- **Real evaluation** (`missingFields: .fail`, the default) first runs `validateFields`; any problem (missing required value, malformed number, unknown option, bad date/time format, wrong value type, over-long value) fails the expansion: `field “Name”: a value is required`.
- **Preview** (`missingFields: .placeholder`) skips validation and renders a field without value or default as `‹label›`. A placeholder acts like empty text in conditions (so the `else` branch shows), makes `gt`/`gte`/`lt`/`lte` false, and propagates through arithmetic (`{mul:{value:qty}|2}` previews as `‹Quantity›`).
- `TemplateEngine.visibleFields` and `validateFields` also accept a bare `[TemplateField]`, for a form that received the fields without the template (e.g. over IPC). Conditions are re-parsed and run with the same pure-function restriction; a condition that can't be parsed or evaluated counts as false.
- Fields inside **nested snippets** are not part of the outer template's form. Define the field in the main template too; otherwise the nested field fails in real evaluation (`field “x” has no value…`) and previews as a placeholder.

## Values and coercion

Every expression produces a typed value; what is inserted is always its text form.

| Type | Produced by | Text form | Truthy when |
|---|---|---|---|
| text | text, most functions, text/select/date fields | itself | it has non-whitespace content (`"0"`, `"no"`, `"false"` are truthy) |
| number | calculations, `num` | canonical decimal: `.` separator, no grouping, no exponent; `round` keeps its places (`2.50`) | it isn't 0 |
| boolean | conditionals, checkboxes | `yes` / `no` | it is true |
| list | multiselect | items joined with `, ` | it has items |

- An argument that is **exactly one expression** keeps that expression's type: `{each:{value:services}|…}` receives the list. Anything else (text around it, several expressions) is text.
- `if` and `random` return the chosen argument's value unchanged.
- **Numbers in text**: `[+|-]digits[.digits]` (also `.5`), surrounding spaces allowed, at most 38 digits. Not accepted: `1,000`, `1e5`, `٣`, currency symbols. Booleans and lists are never numbers.
- **Equality** (`eq`, `neq`): if both sides are numbers (or number text), they are compared as decimals (`1.0` equals `1`); otherwise their text forms are compared exactly (case-sensitive, Unicode canonical equivalence).
- **Ordering** (`gt`, `gte`, `lt`, `lte`) needs two numbers; anything else is an error.

## Conditionals

| Function | Result |
|---|---|
| `{if:COND\|THEN\|ELSE}` | THEN if COND is truthy, otherwise ELSE (or empty without ELSE) |
| `{eq:A\|B}` `{neq:A\|B}` | equality as above |
| `{gt:A\|B}` `{gte:A\|B}` `{lt:A\|B}` `{lte:A\|B}` | numeric comparison |
| `{contains:A\|B}` | list A has item B (exact); text A contains B (case-sensitive). Empty B: true |
| `{startswith:A\|B}` `{endswith:A\|B}` | text prefix / suffix (case-sensitive) |
| `{empty:A}` | A is whitespace-only text, an empty list or a placeholder. Numbers and booleans are never empty |
| `{and:A\|B…}` `{or:A\|B…}` | 1–100 operands, left to right, short-circuit |
| `{not:A}` | negated truthiness |

**Laziness.** Arguments are evaluated only when needed: `if` evaluates its condition and then one branch; `and`/`or` stop at the first deciding operand. Expressions in branches not taken never run, so they never read the clipboard, reserve a counter, look up a snippet or fail. (The compiled template's `usesClipboard`/`usesCounters` still report every occurrence, taken or not.)

## Calculations

Decimal arithmetic (Foundation `Decimal`, 38 significant digits), independent of locale, so `{add:0.1|0.2}` is exactly `0.3`.

| Function | Result |
|---|---|
| `{add:A\|B…}` `{mul:A\|B…}` | sum / product of 1–100 operands |
| `{sub:A\|B}` `{div:A\|B}` | difference / quotient. Division by zero is an error |
| `{min:A\|B…}` `{max:A\|B…}` | smallest / largest of 1–100 operands |
| `{round:A\|PLACES}` | rounded half away from zero to 0–10 places (literal, default 0), printed with exactly that many places: `{round:2.5\|2}` → `2.50` |
| `{num:A}` | explicit conversion to a number (an error if A isn't one) |

Operands are converted as described above; an operand that isn't a number is an error naming it (`{add}: “1,000” isn't a number`). Results that overflow `Decimal` are errors. Formatting: apply `round` last, since other arithmetic drops its fixed places.

## Iteration

`{each:LIST|BODY|SEPARATOR}` evaluates BODY once per item, with `{item}` bound to the item's text, and joins the results with SEPARATOR (optional; evaluated once, only with two or more items).

- LIST is a list (multiselect) or text, which is split into lines; blank lines are skipped. A placeholder iterates zero times. Numbers and booleans are errors.
- At most **100 items** per `each`; more is an error, not a silent truncation.
- `{item}` refers to the innermost `each` or `repeat`, and is a compile error outside their bodies.
- `{repeat:COUNT|BODY|SEPARATOR}` evaluates BODY COUNT times with `{item}` bound to 1, 2, 3…; COUNT is a whole number from 0 to 100, which may come from a field (`{repeat:{value:rows}|Row {item}|\n}`). An empty field repeats nothing.
- Each iteration counts toward the expression limit (10,000), the output limits and the time limit, so nested loops stay bounded (three nested 100-item loops already exceed the expression limit).

```
Attendees:
{each:{textarea:attendees|label=Attendees (one per line)}|- {item}|
}
```

## Evaluation rules

- **All or nothing.** Every function is evaluated first. Only if everything succeeds does the agent erase the shortcut and type the result. Any failure (missing variable, empty clipboard without fallback, missing snippet, cycle, limit, database error) leaves the typed shortcut untouched and logs the reason, never the content.
- **Context safety.** Evaluation runs off the keystroke callback. If another key is typed, the mouse is clicked or expansion is paused before it finishes, the result is dropped and nothing is erased.
- **Counters** are reserved inside a database transaction that commits only when the whole template has evaluated. A failed evaluation consumes no number. A number is committed before it can reach the user, typed or offered for Copy; if that commit fails, nothing is typed or returned. If insertion is then abandoned for the context reason above, the number stays used: a gap, never a duplicate. Non-interactive templates whose context changed before the commit drop the result unseen and roll back (no gap). Forms commit right after evaluating, before waiting for focus to return, so no write lock is held during that wait: inserted = committed; returned for Copy = committed (a gap if never pasted); failed = rolled back, nothing returned; cancelled, expired or invalid submissions reserve nothing. Concurrent expansions are serialised by SQLite (`BEGIN IMMEDIATE`), so two expansions never get the same value. Counters survive restarts and can be viewed, set or reset in Settings.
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
| Field condition reference depth (`if=`/`requiredif=` chains) | 32 (deeper = compile error; tampered lists treat deeper links as empty) | save + form |
| Evaluated expressions (including nested snippets) | 10,000 | evaluation |
| Template source (UTF-16 units) | 40,000 | save |
| Output | 20,000 characters and 40,000 UTF-16 units | evaluation |
| Clipboard text, variable value, field value | each within the output limits (20,000 characters, 40,000 UTF-16 units) | evaluation / form validation |
| `each` items | 100 | evaluation |
| select / radio / multiselect options | 1–100 | save |
| `round` places | 0–10 | save |
| `and`, `or`, `add`, `mul`, `min`, `max` operands | 1–100 | save |
| Evaluation time | 250 ms (checked during evaluation; counter database waits are capped at 200 ms) | evaluation |
| `random` choices | 1–100 | save |
| `counter` width | 1–18 | save |

Character limits count grapheme clusters. Because one cluster can carry thousands of combining marks, every character limit has a second cap in UTF-16 units (security finding S-02).

## Security boundaries

The engine is a fixed set of pure Swift functions:
- no code evaluation, scripting runtime, shell, file or network access, and no environment variables;
- a template can read only the clock, the clipboard (when it asks), the user's variables, other snippets and its counters;
- it can write only counters;
- form field values are data: they are never parsed as template syntax, and field conditions may call only pure functions.

Templates come from the user's own database. Imported archives go through the same compile-and-validate step before anything is stored.

## Compatibility

Phase 5 added functions only; the grammar, escapes and every Phase 4 function are unchanged. Names not listed in this document are still rejected, so future functions can't silently change existing snippets. Not provided (by design or deferred): formatting of `datefield` values (they insert `YYYY-MM-DD`), an item index in `each`, user-defined functions, unbounded loops. Ready-made workflows are described in [workflows.md](workflows.md).
