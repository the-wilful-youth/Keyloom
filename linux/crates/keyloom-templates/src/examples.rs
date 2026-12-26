//! Ready-made workflow templates (port of `TemplateExamples.swift`, docs/user-guide/workflows.md). Every example
//! compiles; tests evaluate each one.

/// A ready-made workflow template.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TemplateExample {
    pub title: &'static str,
    /// A suggested shortcut; the user may pick another.
    pub shortcut: &'static str,
    pub category: &'static str,
    pub source: &'static str,
}

pub struct TemplateExamples;

impl TemplateExamples {
    pub const ALL: [TemplateExample; 6] = [
        TemplateExample {
            title: "Email reply",
            shortcut: ";reply",
            category: "Email",
            source: r#"Hi {field:name|there|label=First name},

Thanks for your message about {field:topic|label=Topic|placeholder=your order|required}.{if:{checkbox:attached|label=Attachment included}|
I've attached the file you asked for.|}

{cursor}

{select:closing|Best regards|Kind regards|Thanks|label=Closing|default=Best regards}"#,
        },
        TemplateExample {
            title: "Extension request to a professor",
            shortcut: ";extension",
            category: "Academic",
            source: r#"Dear {field:professor|label=Professor|placeholder=Prof. Sharma|required},

I am {field:student|label=Your name|required}, a student in {field:course|label=Course|placeholder=CS 301|required}. I am writing to ask for an extension for {field:assignment|label=Assignment|required}, currently due on {datefield:due|label=Current due date|required}.

The reason is: {radio:reason|Medical|Family emergency|Overlapping deadlines|Other|label=Reason|required}{if:{eq:{value:reason}|Other}| ({field:details|label=Details|if={eq:{value:reason}|Other}|requiredif={eq:{value:reason}|Other}})|}. I would be grateful for {number:days|3|label=Days requested|required} more day{if:{neq:{value:days}|1}|s|}{if:{checkbox:evidence|label=I can provide documentation}|, and I can provide supporting documentation|}.

Thank you for your time and consideration.

Sincerely,
{value:student}"#,
        },
        TemplateExample {
            title: "Customer support reply",
            shortcut: ";support",
            category: "Support",
            source: r#"Hi {field:customer|there|label=Customer name},

Thank you for contacting us about ticket #{field:ticket|label=Ticket number|required}.
{if:{eq:{select:status|Resolved|Investigating|Needs info|label=Status|required}|Resolved}|Good news: the issue is now resolved.|{if:{eq:{value:status}|Investigating}|Our team is investigating and will update you within {number:hours|24|label=Update within (hours)|if={eq:{value:status}|Investigating}} hours.|Could you send us {field:needed|label=What we need|placeholder=a screenshot of the error|if={eq:{value:status}|Needs info}|requiredif={eq:{value:status}|Needs info}}?}}{if:{checkbox:survey|label=Ask for feedback}|

We'd love to hear how we did: just reply to this email.|}

Best,
{cursor}"#,
        },
        TemplateExample {
            title: "Meeting notes",
            shortcut: ";notes",
            category: "Work",
            source: r#"# {field:title|label=Meeting|required}
{datefield:date|label=Date|required} {timefield:start|label=Start time}

Attendees:
{each:{textarea:attendees|label=Attendees (one per line)|required}|- {item}|
}

Topics: {multiselect:topics|Roadmap|Budget|Hiring|Risks|label=Topics covered}

Action items:
{each:{textarea:actions|label=Action items (one per line)}|- [ ] {item}|
}{if:{checkbox:followup|label=Schedule a follow-up}|

Next meeting: {datefield:next|label=Next meeting|if={value:followup}|requiredif={value:followup}}|}"#,
        },
        TemplateExample {
            title: "Bug report",
            shortcut: ";bug",
            category: "Engineering",
            source: r#"**Summary:** {field:summary|label=Summary|required}
**Severity:** {select:severity|Low|Medium|High|Critical|label=Severity|default=Medium}
**Platforms:** {multiselect:platforms|macOS|iOS|Web|Windows|label=Affected platforms|required}

**Steps to reproduce:**
{each:{textarea:steps|label=Steps (one per line)|required}|1. {item}|
}

**Expected:** {textarea:expected|label=Expected result}
**Actual:** {textarea:actual|label=Actual result}{if:{or:{eq:{value:severity}|High}|{eq:{value:severity}|Critical}}|

**Escalation:** please triage within one business day.|}

Reported {date:yyyy-MM-dd}"#,
        },
        TemplateExample {
            title: "Invoice line",
            shortcut: ";line",
            category: "Finance",
            source: r#"{field:item|label=Item|required}: {number:qty|1|label=Quantity|required} × {number:price|label=Unit price|required} = {round:{mul:{value:qty}|{value:price}}|2}{if:{checkbox:tax|label=Add tax}| + {number:rate|18|label=Tax rate (%)|if={value:tax}}% tax = {round:{mul:{value:qty}|{value:price}|{add:1|{div:{value:rate}|100}}}|2}|}"#,
        },
    ];
}
