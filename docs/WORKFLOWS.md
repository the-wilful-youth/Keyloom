# Workflows: forms, conditionals, calculations and iteration

A **workflow** is a template that asks for input before it expands. It uses the Phase 5 functions of the template language; the full rules (grammar, coercion, limits) are in [TEMPLATE_LANGUAGE.md](TEMPLATE_LANGUAGE.md). This page is the practical reference.

## How a workflow runs

1. The template is compiled when saved. Field definitions, attribute values, conditions and their dependencies are checked then, so typos, conflicting duplicate fields and circular conditions are save-time errors.
2. `CompiledTemplate.fields` lists the form fields (first appearance order, one per name); `isInteractive` is true when there is at least one.
3. A form shows `TemplateEngine.visibleFields(template, values:)` and re-computes it as the user types. `validateFields(values, for:)` returns field name → problem for visible fields.
4. Evaluation receives the values in `TemplateContext.fieldValues`. Real evaluation validates first and fails, typing nothing, on any problem. Previews pass `missingFields: .placeholder` to show `‹label›` for empty fields.

How the agent asks for input and receives it (IPC, the form window) is described with the agent and app; the template engine only defines the fields and evaluates the result.

## Forms

```
{field:name|Guest|label=Your name|placeholder=Jane|help=As it should appear}
{textarea:message|required}
{number:quantity|1|label=Quantity}
{select:priority|Normal|Urgent|default=Normal}
{radio:department|Sales|Support}
{checkbox:followup|label=Offer a follow-up call}
{multiselect:services|Email|Phone|Chat|default=Email}
{datefield:appointment|required}   {timefield:meeting}
{value:name}
```

- Positional arguments: the default value (text-like kinds) or the options (select, radio, multiselect).
- Attributes: `label=`, `placeholder=`, `help=`, `default=`, `required`, `if=CONDITION`, `requiredif=CONDITION`, in any order.
- A field inserts its value where it appears; the same name elsewhere shares the value. `{value:name}` repeats it without declaring.
- Hidden fields (`if=` false) contribute an empty value.
- Values: dates `YYYY-MM-DD`, times `HH:MM` (24-hour), numbers with `.` as decimal point and no grouping, checkboxes `yes`/`no` when inserted.

## Conditionals

```
{if:{checkbox:urgent}|URGENT: |}{field:subject}
{if:{eq:{value:plan}|Pro}|Thanks for being a Pro customer.|Upgrade any time.}
{if:{and:{gt:{value:total}|100}|{not:{value:coupon}}}|Free shipping applies.|}
```

`if`, `eq`, `neq`, `gt`, `gte`, `lt`, `lte`, `contains`, `startswith`, `endswith`, `empty`, `and`, `or`, `not`. Branches not taken are never evaluated: a `{counter}` or `{clipboard}` in them is not touched.

## Calculations

```
Total: {round:{mul:{value:qty}|{value:price}}|2}
Per person: {round:{div:{value:total}|{value:people}}|2}
```

`add`, `sub`, `mul`, `div`, `round` (0–10 places, half away from zero), `min`, `max`, `num`. Decimal arithmetic: `{add:0.1|0.2}` is `0.3`. A non-number operand or division by zero stops the expansion with a message naming the problem.

## Iteration

```
{each:{multiselect:services|Email|Phone|Chat}|- {item}|
}
{each:{textarea:steps|label=Steps (one per line)}|1. {item}|
}
```

`{each:LIST|BODY|SEPARATOR}` repeats BODY for each list item or non-blank line, at most 100 items. `{item}` is the current item.

## Limits

| Limit | Value |
|---|---|
| Items per `each` | 100 |
| Options per select / radio / multiselect | 100 |
| Expressions evaluated (all loops and branches taken) | 10,000 |
| Output | 20,000 characters and 40,000 UTF-16 units |
| Each field value, clipboard text, variable value | within the output limits |
| Evaluation time | 250 ms |
| `round` places | 0–10 |

## Examples

`TemplateExamples.all` ships these workflows (title, suggested shortcut, category, source). Each one compiles and is evaluated with sample values by the unit tests (`examplesCompileAndEvaluate`).

### Email reply

Category: Email · suggested shortcut `;reply`

Text fields with a default, a checkbox that adds a sentence, a select with a default closing, and a cursor position.

```
Hi {field:name|there|label=First name},

Thanks for your message about {field:topic|label=Topic|placeholder=your order|required}.{if:{checkbox:attached|label=Attachment included}|
I've attached the file you asked for.|}

{cursor}

{select:closing|Best regards|Kind regards|Thanks|label=Closing|default=Best regards}
```

### Extension request to a professor

Category: Academic · suggested shortcut `;extension`

Required fields, a date, a radio choice whose “Other” reveals and requires a details field (`if=` + `requiredif=`), a number with a plural suffix (`{neq:{value:days}|1}`), and `{value:student}` to repeat a field.

```
Dear {field:professor|label=Professor|placeholder=Prof. Sharma|required},

I am {field:student|label=Your name|required}, a student in {field:course|label=Course|placeholder=CS 301|required}. I am writing to ask for an extension for {field:assignment|label=Assignment|required}, currently due on {datefield:due|label=Current due date|required}.

The reason is: {radio:reason|Medical|Family emergency|Overlapping deadlines|Other|label=Reason|required}{if:{eq:{value:reason}|Other}| ({field:details|label=Details|if={eq:{value:reason}|Other}|requiredif={eq:{value:reason}|Other}})|}. I would be grateful for {number:days|3|label=Days requested|required} more day{if:{neq:{value:days}|1}|s|}{if:{checkbox:evidence|label=I can provide documentation}|, and I can provide supporting documentation|}.

Thank you for your time and consideration.

Sincerely,
{value:student}
```

### Customer support reply

Category: Support · suggested shortcut `;support`

Nested conditionals on a status select; the hours and “what we need” fields are shown only for the status that uses them.

```
Hi {field:customer|there|label=Customer name},

Thank you for contacting us about ticket #{field:ticket|label=Ticket number|required}.
{if:{eq:{select:status|Resolved|Investigating|Needs info|label=Status|required}|Resolved}|Good news: the issue is now resolved.|{if:{eq:{value:status}|Investigating}|Our team is investigating and will update you within {number:hours|24|label=Update within (hours)|if={eq:{value:status}|Investigating}} hours.|Could you send us {field:needed|label=What we need|placeholder=a screenshot of the error|if={eq:{value:status}|Needs info}|requiredif={eq:{value:status}|Needs info}}?}}{if:{checkbox:survey|label=Ask for feedback}|

We'd love to hear how we did: just reply to this email.|}

Best,
{cursor}
```

### Meeting notes

Category: Work · suggested shortcut `;notes`

Iteration over textarea lines (`each`) for attendees and action items, a multiselect, and a follow-up date that appears only when the checkbox is ticked.

```
# {field:title|label=Meeting|required}
{datefield:date|label=Date|required} {timefield:start|label=Start time}

Attendees:
{each:{textarea:attendees|label=Attendees (one per line)|required}|- {item}|
}

Topics: {multiselect:topics|Roadmap|Budget|Hiring|Risks|label=Topics covered}

Action items:
{each:{textarea:actions|label=Action items (one per line)}|- [ ] {item}|
}{if:{checkbox:followup|label=Schedule a follow-up}|

Next meeting: {datefield:next|label=Next meeting|if={value:followup}|requiredif={value:followup}}|}
```

### Bug report

Category: Engineering · suggested shortcut `;bug`

A required multiselect, numbered steps from textarea lines, and an escalation paragraph for High or Critical severity (`or` + `eq`).

```
**Summary:** {field:summary|label=Summary|required}
**Severity:** {select:severity|Low|Medium|High|Critical|label=Severity|default=Medium}
**Platforms:** {multiselect:platforms|macOS|iOS|Web|Windows|label=Affected platforms|required}

**Steps to reproduce:**
{each:{textarea:steps|label=Steps (one per line)|required}|1. {item}|
}

**Expected:** {textarea:expected|label=Expected result}
**Actual:** {textarea:actual|label=Actual result}{if:{or:{eq:{value:severity}|High}|{eq:{value:severity}|Critical}}|

**Escalation:** please triage within one business day.|}

Reported {date:yyyy-MM-dd}
```

### Invoice line

Category: Finance · suggested shortcut `;line`

Decimal arithmetic: quantity × price rounded to 2 places, with optional tax computed from a percentage. Sample: 3 × 19.99 = 59.97 + 18% tax = 70.76.

```
{field:item|label=Item|required}: {number:qty|1|label=Quantity|required} × {number:price|label=Unit price|required} = {round:{mul:{value:qty}|{value:price}}|2}{if:{checkbox:tax|label=Add tax}| + {number:rate|18|label=Tax rate (%)|if={value:tax}}% tax = {round:{mul:{value:qty}|{value:price}|{add:1|{div:{value:rate}|100}}}|2}|}
```

## Known limitations

- `datefield` values are inserted as `YYYY-MM-DD`; there is no function to re-format them yet.
- Fields inside nested snippets are not added to the outer form; define them in the main template too.
- An option or default can't start with `word=` or be exactly `required` (they would read as attributes).
- `each` has no item index; number lists with Markdown `1.` lines instead.
