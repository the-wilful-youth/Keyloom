//! Port of macos/Tests/KeyloomTemplatesTests/TemplateWorkflowTests.swift: forms, conditionals, calculations,
//! iteration, examples (docs/user-guide/templates.md, docs/user-guide/workflows.md).

mod common;

use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::time::Instant;

use common::*;
use keyloom_templates::*;

fn run_v(source: &str, values: &[(&str, TemplateFieldValue)]) -> String {
    run_with(source, &with_values(values))
}

fn preview(source: &str, values: &[(&str, TemplateFieldValue)]) -> String {
    let tpl = TemplateCompiler::compile(source).unwrap();
    TemplateEngine::evaluate(
        &tpl,
        None,
        &with_values(values),
        MissingFieldBehavior::Placeholder,
    )
    .unwrap()
    .text
}

fn err_v(source: &str, values: &[(&str, TemplateFieldValue)]) -> Option<String> {
    eval_error(source, &with_values(values))
}

fn names(fields: &[TemplateField]) -> Vec<String> {
    fields.iter().map(|f| f.name.clone()).collect()
}

fn field(name: &str, kind: FieldKind) -> TemplateField {
    TemplateField::new(name, kind)
}

// MARK: field grammar

#[test]
fn field_kinds_attributes_and_order() {
    let tpl = TemplateCompiler::compile(concat!(
        "{field:name|Guest|label=Your name|placeholder=Jane|help=As on your ID}{textarea:message|required}",
        "{number:quantity|1}{select:priority|Normal|Urgent|default=Urgent}{radio:department|Sales|Support}",
        "{checkbox:followup|default=true}{multiselect:services|Email|Phone|Chat|default=Email|default=Chat}",
        "{datefield:appointment|default=2026-02-01}{timefield:meeting|if={value:followup}|requiredif={eq:{value:priority}|Urgent}}",
        "{field:name}{value:quantity}"
    ))
    .unwrap();
    assert!(tpl.is_interactive());
    assert_eq!(
        names(&tpl.fields),
        [
            "name",
            "message",
            "quantity",
            "priority",
            "department",
            "followup",
            "services",
            "appointment",
            "meeting"
        ]
    );
    use FieldKind::*;
    assert_eq!(
        tpl.fields.iter().map(|f| f.kind).collect::<Vec<_>>(),
        [
            Text,
            Multiline,
            Number,
            Select,
            Radio,
            Checkbox,
            Multiselect,
            Date,
            Time
        ]
    );
    let expected = TemplateField {
        label: Some("Your name".into()),
        placeholder: Some("Jane".into()),
        help: Some("As on your ID".into()),
        default_value: Some(t("Guest")),
        ..field("name", Text)
    };
    assert_eq!(tpl.fields[0], expected);
    assert!(tpl.fields[1].required && tpl.fields[2].default_value == Some(t("1")));
    assert!(
        tpl.fields[3].options == ["Normal", "Urgent"]
            && tpl.fields[3].default_value == Some(t("Urgent"))
    );
    assert_eq!(
        tpl.fields[5].default_value,
        Some(TemplateFieldValue::Bool(true))
    );
    assert_eq!(tpl.fields[6].default_value, Some(list(&["Email", "Chat"])));
    assert_eq!(
        tpl.fields[8].visible_if.as_deref(),
        Some("{value:followup}")
    );
    assert_eq!(
        tpl.fields[8].required_if.as_deref(),
        Some("{eq:{value:priority}|Urgent}")
    );
    assert!(
        !TemplateCompiler::compile("{date} {var:x|y}")
            .unwrap()
            .is_interactive()
    );

    // Serde round trip (IPC payloads), in Swift Codable's JSON shape.
    let data = serde_json::to_string(&tpl.fields).unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<TemplateField>>(&data).unwrap(),
        tpl.fields
    );
    let json: serde_json::Value = serde_json::from_str(&data).unwrap();
    assert_eq!(
        json[0]["defaultValue"],
        serde_json::json!({"text": {"_0": "Guest"}})
    );
    assert_eq!(
        json[5]["defaultValue"],
        serde_json::json!({"bool": {"_0": true}})
    );
    assert_eq!(json[8]["visibleIf"], "{value:followup}");
    assert_eq!(json[1]["kind"], "multiline");
    assert!(json[1].get("label").is_none());
}

#[test]
fn field_definition_errors() {
    assert!(has(compile_error("{field:1x}"), "field name"));
    assert!(has(
        compile_error("{field:a|lable=Name}"),
        "unknown field attribute"
    ));
    assert!(has(compile_error("{field:a|label=x|label=y}"), "twice"));
    assert!(has(compile_error("{field:a|label={var:x}}"), "plain text"));
    assert!(has(compile_error("{field:a|x|y}"), "optional default"));
    assert!(has(compile_error("{field:a|x|default=y}"), "two default"));
    assert!(has(compile_error("{select:a}"), "at least one option"));
    assert!(has(compile_error("{select:a|x|x}"), "twice"));
    assert!(has(
        compile_error("{select:a|x|default=y}"),
        "isn't one of the options"
    ));
    assert!(has(compile_error("{number:a|ten}"), "isn't a number"));
    assert!(has(
        compile_error("{datefield:a|default=2026-02-30}"),
        "YYYY-MM-DD"
    ));
    assert!(has(compile_error("{timefield:a|default=24:00}"), "HH:MM"));
    assert!(has(compile_error("{checkbox:a|x}"), "no options"));
    assert!(has(
        compile_error("{checkbox:a|default=maybe}"),
        "true or false"
    ));
    assert!(has(compile_error("{field:a|required=yes}"), "no value"));
    assert!(has(compile_error("{field:a|if=}"), "needs a condition"));
    assert!(has(compile_error("{value:nope}"), "no field named"));
    assert!(has(
        compile_error("{field:a|if={counter:x}}"),
        "field conditions"
    ));
    assert!(has(
        compile_error("{field:a|if={clipboard}}"),
        "field conditions"
    ));
    assert!(has(compile_error("{item}"), "inside the body of {each}"));
    assert!(has(compile_error("{each:{item}|x}"), "inside the body"));
    assert!(has(compile_error("{round:1|11}"), "0 to 10"));
    assert!(has(compile_error("{if:x}"), "2–3"));
}

#[test]
fn repeated_fields_share_one_value_and_conflicts_fail() {
    assert_eq!(
        run_v(
            "{field:n} and {field:n|label=Name} = {value:n}",
            &[("n", t("Ann"))]
        ),
        "Ann and Ann = Ann"
    );
    let tpl = TemplateCompiler::compile("{field:n}{field:n|label=Name|Guest}").unwrap();
    let expected = TemplateField {
        label: Some("Name".into()),
        default_value: Some(t("Guest")),
        ..field("n", FieldKind::Text)
    };
    assert_eq!(tpl.fields, [expected]);
    assert!(has(compile_error("{field:n}{number:n}"), "different kinds"));
    assert!(has(
        compile_error("{select:p|A|B}{select:p|A|C}"),
        "different options"
    ));
    assert!(has(
        compile_error("{field:n|label=A}{field:n|label=B}"),
        "different label"
    ));
}

#[test]
fn circular_conditions_are_compile_errors() {
    assert!(has(
        compile_error("{field:a|if={value:a}}"),
        "circular field conditions: a → a"
    ));
    assert!(has(
        compile_error(
            "{field:a|if={value:b}}{field:b|requiredif={value:c}}{field:c|if={not:{value:a}}}"
        ),
        "a → b → c → a"
    ));
    assert_eq!(
        compile_error("{field:a|if={value:b}}{field:b}{field:c|if={and:{value:a}|{value:b}}}"),
        None
    ); // a DAG is fine
}

#[test]
fn condition_sources_round_trip_escapes() {
    let tpl =
        TemplateCompiler::compile(r"{select:s|a\|b|c|default=c}{field:x|if={eq:{value:s}|a\|b}}")
            .unwrap();
    assert_eq!(
        tpl.fields[1].visible_if.as_deref(),
        Some(r"{eq:{value:s}|a\|b}")
    );
    assert_eq!(
        names(&TemplateEngine::visible_fields(
            &tpl,
            &values_map(&[("s", t("a|b"))])
        )),
        ["s", "x"]
    );
    assert_eq!(
        names(&TemplateEngine::visible_fields(&tpl, &HashMap::new())),
        ["s"]
    );
}

// MARK: validation, visibility, preview

#[test]
fn validate_fields_applies_visibility_requirements_and_formats() {
    let tpl = TemplateCompiler::compile(concat!(
        "{field:name|required}{number:qty}{select:p|Low|High}{multiselect:m|A|B}{checkbox:agree|required}",
        "{datefield:d}{timefield:tm}{field:why|if={eq:{value:p}|High}|required}{field:extra|requiredif={gt:{value:qty}|10}}"
    ))
    .unwrap();
    let bad = values_map(&[
        ("qty", t("1,5")),
        ("p", t("Mid")),
        ("m", list(&["A", "Z"])),
        ("agree", TemplateFieldValue::Bool(false)),
        ("d", t("2026-13-01")),
        ("tm", t("9:30")),
    ]);
    let errors = TemplateEngine::validate_fields(&bad, &tpl);
    let e = |k: &str| errors.get(k).cloned();
    assert_eq!(e("name").as_deref(), Some("a value is required"));
    assert!(has(e("qty"), "isn't a number"));
    assert!(has(e("p"), "options") && has(e("m"), "“Z”"));
    assert_eq!(e("agree").as_deref(), Some("must be checked"));
    assert!(has(e("d"), "YYYY-MM-DD") && has(e("tm"), "HH:MM"));
    assert!(e("why").is_none() && e("extra").is_none()); // hidden / not required
    let wrong_type = values_map(&[("name", TemplateFieldValue::Bool(true))]);
    assert_eq!(
        TemplateEngine::validate_fields(&wrong_type, &tpl)["name"],
        "expected text"
    );

    let mut good = values_map(&[
        ("name", t("A")),
        ("qty", t("12")),
        ("p", t("High")),
        ("m", list(&["B"])),
        ("agree", TemplateFieldValue::Bool(true)),
        ("d", t("2028-02-29")),
        ("tm", t("23:59")),
    ]);
    let e2 = TemplateEngine::validate_fields(&good, &tpl);
    assert_eq!(
        e2.keys().cloned().collect::<HashSet<_>>(),
        HashSet::from(["why".to_string(), "extra".to_string()])
    );
    assert!(names(&TemplateEngine::visible_fields(&tpl, &good)).contains(&"why".to_string()));
    assert!(
        !names(&TemplateEngine::visible_fields(&tpl, &HashMap::new())).contains(&"why".to_string())
    );
    good.insert("why".into(), t("x"));
    good.insert("extra".into(), t("y"));
    assert!(TemplateEngine::validate_fields(&good, &tpl).is_empty());
}

#[test]
fn evaluation_requires_valid_fields_and_hides_hidden_ones() {
    assert!(has(
        err_v("Hi {field:name|required|label=Name}", &[]),
        "field “Name”: a value is required"
    ));
    assert_eq!(run_v("Hi {field:name}!", &[]), "Hi !"); // optional, no default: empty
    assert_eq!(run_v("Hi {field:name|Guest}!", &[]), "Hi Guest!"); // default
    assert_eq!(
        run_v("Hi {field:name|Guest}!", &[("name", t(""))]),
        "Hi Guest!"
    ); // empty falls back to the default
    assert_eq!(run_v("{checkbox:c}/{multiselect:m|A|B}", &[]), "no/");
    assert_eq!(
        run_v(
            "{checkbox:c}/{multiselect:m|A|B}",
            &[
                ("c", TemplateFieldValue::Bool(true)),
                ("m", list(&["A", "B"]))
            ]
        ),
        "yes/A, B"
    );
    // A hidden field's value is not used even if submitted.
    assert_eq!(
        run_v(
            "{checkbox:c}{field:x|if={value:c}}[{value:x}]",
            &[("x", t("secret"))]
        ),
        "no[]"
    );
}

#[test]
fn placeholder_preview_renders_missing_values() {
    let src = "Dear {field:prof|label=Professor|required}, {number:days|label=Days} day{if:{neq:{value:days}|1}|s|}: {mul:{value:days}|2} {field:x|Guest}";
    assert_eq!(
        preview(src, &[]),
        "Dear ‹Professor›, ‹Days› days: ‹Days› Guest"
    );
    assert_eq!(
        preview(src, &[("prof", t("Rao")), ("days", t("1"))]),
        "Dear Rao, 1 day: 2 Guest"
    );
    assert!(eval(src, &context()).is_err()); // real evaluation: missing required value
    assert_eq!(preview("{each:{multiselect:m|A}|<{item}>}", &[]), "");
    assert_eq!(preview("{gt:{number:n}|1}", &[]), "no");
}

// MARK: conditionals

#[test]
fn conditionals_and_coercion() {
    assert_eq!(
        run("{if:x|yes|no}{if:|yes|no}{if: |yes|no}{if:x|only}"),
        "yesnonoonly"
    );
    assert_eq!(
        run("{eq:1.0|1}{eq:a|A}{neq:a|b}{eq:{checkbox:c}|no}"),
        "yesnoyesyes"
    );
    assert_eq!(run("{gt:10|9}{gte:2|2.0}{lt:-1|0}{lte:3|2}"), "yesyesyesno");
    assert!(has(eval_error("{gt:abc|1}", &context()), "isn't a number"));
    assert_eq!(
        run_v(
            "{contains:hello|ell}{contains:{multiselect:m|Email|Phone}|Email}{contains:x|}",
            &[("m", list(&["Email"]))]
        ),
        "yesyesyes"
    );
    assert_eq!(
        run_v(
            "{contains:{multiselect:m|Email|Phone}|Mail}",
            &[("m", list(&["Email"]))]
        ),
        "no"
    ); // membership
    assert_eq!(
        run("{startswith:Keyloom|Key}{endswith:Keyloom|loom}{endswith:a|b}"),
        "yesyesno"
    );
    assert_eq!(
        run("{empty:}{empty:  }{empty:x}{empty:{num:0}}"),
        "yesyesnono"
    );
    assert_eq!(
        run("{and:a|b}{and:a|}{or:|b}{or:|}{not:}{not:x}"),
        "yesnoyesnoyesno"
    );
    assert_eq!(
        run("{if:{num:0}|t|f}{if:0|t|f}{if:{checkbox:c}|t|f}"),
        "ftf"
    ); // number 0 false; text "0" true
    // Swift compares strings by canonical equivalence.
    assert_eq!(
        run("{eq:\u{E9}|e\u{301}}{startswith:cafe\u{301}|cafe}"),
        "yesno"
    );
}

#[test]
fn conditionals_are_lazy() {
    let (counter_calls, clipboard_calls) = (Cell::new(0), Cell::new(0));
    let ctx = TemplateContext {
        counter: Box::new(|_| {
            counter_calls.set(counter_calls.get() + 1);
            Ok(1)
        }),
        clipboard: Box::new(|| {
            clipboard_calls.set(clipboard_calls.get() + 1);
            Some("clip".to_string())
        }),
        ..context()
    };
    let e = |s: &str| run_with(s, &ctx);
    assert_eq!(e("{if:|{counter:a}{clipboard}|else}"), "else");
    assert_eq!(e("{if:x|then|{counter:a}{clipboard}}"), "then");
    assert_eq!(e("{and:|{counter:a}}{or:x|{clipboard}}"), "noyes");
    assert_eq!(e("{each:{multiselect:m|A}|{counter:a}|{clipboard}}"), ""); // zero items: body and separator unused
    assert_eq!(e("{if:{eq:a|b}|{snippet:/missing}|ok}"), "ok"); // an inactive missing snippet doesn't fail
    assert!(counter_calls.get() == 0 && clipboard_calls.get() == 0);
    assert!(e("{if:x|{counter:a}}") == "1" && counter_calls.get() == 1);
}

// MARK: calculations

#[test]
fn decimal_arithmetic() {
    assert_eq!(run("{add:0.1|0.2}"), "0.3"); // decimal, not binary floating point
    assert_eq!(run("{add:1|2|3.5}{sub:1|3}{mul:2|0.5|3}"), "6.5-23");
    assert_eq!(run("{div:1|8}"), "0.125");
    assert_eq!(run("{min:3|-1|2}{max:3|-1|2}{num: 42 }"), "-1342");
    assert_eq!(
        run("{round:2.675|2}{round:-2.5}{round:2.5|2}{round:10|1}"),
        "2.68-32.5010.0"
    );
    assert_eq!(run("{round:{div:10|3}|4}"), "3.3333");
    assert_eq!(
        run_v(
            "{mul:{number:q}|{number:p}}",
            &[("q", t("3")), ("p", t("19.99"))]
        ),
        "59.97"
    );
    assert!(has(eval_error("{div:1|0}", &context()), "division by zero"));
    assert!(has(
        eval_error("{div:1|0.000}", &context()),
        "division by zero"
    ));
    assert!(has(
        eval_error("{add:1|1,000}", &context()),
        "“1,000” isn't a number"
    ));
    assert!(has(eval_error("{num:}", &context()), "isn't a number"));
    assert!(has(
        eval_error("{add:{checkbox:c}|1}", &context()),
        "“no” isn't a number"
    ));
    assert!(has(eval_error("{mul:1e5|2}", &context()), "isn't a number")); // no exponent notation
    let huge = "9".repeat(38);
    assert!(has(
        eval_error(
            &format!("{{mul:{huge}|{huge}|{huge}|{huge}|{huge}}}"),
            &context()
        ),
        "out of range"
    ));
}

// MARK: iteration

#[test]
fn each_iterates_lists_and_lines_within_bounds() {
    assert_eq!(
        run_v(
            "{each:{multiselect:s|Email|Phone|Chat}|- {item}|\n}",
            &[("s", list(&["Email", "Chat"]))]
        ),
        "- Email\n- Chat"
    );
    assert_eq!(
        run_v(
            "{each:{textarea:t}|[{upper:{item}}]}",
            &[("t", t("a\n\n  \nb\r\nc"))]
        ),
        "[A][B][C]"
    );
    assert_eq!(
        run_v(
            "{each:{multiselect:s|A|B}|{each:{multiselect:s|A|B}|{item}}/}",
            &[("s", list(&["A", "B"]))]
        ),
        "AB/AB/"
    );
    assert!(has(
        eval_error("{each:{num:3}|x}", &context()),
        "needs a list"
    ));
    let options: Vec<String> = (1..=100).map(|i| format!("o{i}")).collect();
    let src = format!("{{each:{{multiselect:s|{}}}|{{item}},}}", options.join("|"));
    let opts: Vec<&str> = options.iter().map(String::as_str).collect();
    assert_eq!(
        chars(&run_v(&src, &[("s", list(&opts))])),
        options.iter().map(|o| o.len() + 1).sum::<usize>()
    );
    let lines = (1..=101)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(has(
        err_v("{each:{textarea:t}|x}", &[("t", t(&lines))]),
        "limit is 100"
    ));
    // Nested iteration is bounded by the expression limit.
    let hundred = (1..=100)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        err_v(
            "{each:{textarea:t}|{each:{value:t}|{each:{value:t}|{item}}}}",
            &[("t", t(&hundred))]
        )
        .is_some()
    );
}

// MARK: examples

fn samples() -> HashMap<&'static str, Vec<(&'static str, TemplateFieldValue)>> {
    use TemplateFieldValue::Bool;
    HashMap::from([
        (
            ";reply",
            vec![
                ("name", t("Priya")),
                ("topic", t("the March invoice")),
                ("attached", Bool(true)),
            ],
        ),
        (
            ";extension",
            vec![
                ("professor", t("Prof. Rao")),
                ("student", t("Anurag")),
                ("course", t("CS 301")),
                ("assignment", t("Lab 4")),
                ("due", t("2026-02-10")),
                ("reason", t("Other")),
                ("details", t("a hackathon")),
                ("days", t("2")),
                ("evidence", Bool(true)),
            ],
        ),
        (
            ";support",
            vec![
                ("customer", t("Sam")),
                ("ticket", t("4821")),
                ("status", t("Investigating")),
                ("hours", t("12")),
            ],
        ),
        (
            ";notes",
            vec![
                ("title", t("Sprint review")),
                ("date", t("2026-02-02")),
                ("attendees", t("Asha\nBen")),
                ("topics", list(&["Budget"])),
                ("actions", t("Send recap\nBook room")),
                ("followup", Bool(true)),
                ("next", t("2026-02-09")),
            ],
        ),
        (
            ";bug",
            vec![
                ("summary", t("Crash on save")),
                ("severity", t("Critical")),
                ("platforms", list(&["macOS"])),
                ("steps", t("Open\nSave")),
            ],
        ),
        (
            ";line",
            vec![
                ("item", t("Consulting")),
                ("qty", t("3")),
                ("price", t("19.99")),
                ("tax", Bool(true)),
            ],
        ),
    ])
}

#[test]
fn examples_compile_and_evaluate() {
    let all = TemplateExamples::ALL;
    assert!(all.len() >= 6);
    assert_eq!(
        all.iter().map(|e| e.shortcut).collect::<HashSet<_>>().len(),
        all.len()
    );
    let samples = samples();
    for example in all {
        assert_eq!(
            testing::shortcut_problem(example.shortcut),
            None,
            "{}",
            example.title
        );
        let tpl = TemplateCompiler::compile(example.source).unwrap();
        assert!(tpl.is_interactive(), "{}", example.title);
        let values = samples
            .get(example.shortcut)
            .unwrap_or_else(|| panic!("{} has no sample", example.title));
        assert!(
            TemplateEngine::validate_fields(&values_map(values), &tpl).is_empty(),
            "{}",
            example.title
        );
        let out =
            TemplateEngine::evaluate(&tpl, None, &with_values(values), MissingFieldBehavior::Fail)
                .unwrap()
                .text;
        assert!(
            !out.contains('{') && !out.contains('‹'),
            "{}: {out}",
            example.title
        );
        TemplateEngine::evaluate(&tpl, None, &context(), MissingFieldBehavior::Placeholder)
            .unwrap(); // preview, no input
    }
    let out = |shortcut: &str| {
        let ex = all.iter().find(|e| e.shortcut == shortcut).unwrap();
        run_v(ex.source, &samples[shortcut])
    };
    assert_eq!(
        out(";line"),
        "Consulting: 3 × 19.99 = 59.97 + 18% tax = 70.76"
    );
    assert!(out(";extension").contains(
        "The reason is: Other (a hackathon). I would be grateful for 2 more days, and I can provide"
    ));
    assert!(out(";support").contains("update you within 12 hours."));
    assert!(
        out(";notes").contains("- Asha\n- Ben")
            && out(";notes").contains("Next meeting: 2026-02-09")
    );
    assert!(out(";bug").contains("1. Open\n1. Save") && out(";bug").contains("**Escalation:**"));
}

// MARK: fuzz

/// Deterministic SplitMix64, so failures reproduce.
struct SeededGenerator(u64);

impl SeededGenerator {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + (self.next() % (hi - lo + 1) as u64) as usize
    }
    fn pick<'x>(&mut self, a: &[&'x str]) -> &'x str {
        a[self.range(0, a.len() - 1)]
    }
}

#[test]
fn fuzz_compile_and_evaluate_never_crashes_or_hangs() {
    let mut rng = SeededGenerator(0x5EED_2026);
    let names = [
        "if",
        "eq",
        "neq",
        "gt",
        "lt",
        "contains",
        "empty",
        "and",
        "or",
        "not",
        "add",
        "sub",
        "mul",
        "div",
        "round",
        "min",
        "max",
        "num",
        "each",
        "item",
        "value",
        "field",
        "number",
        "select",
        "checkbox",
        "multiselect",
        "textarea",
        "upper",
        "trim",
        "random",
        "var",
        "clipboard",
        "counter",
        "date",
        "cursor",
        "snippet",
    ];
    let field_names = [
        "value",
        "field",
        "number",
        "select",
        "checkbox",
        "multiselect",
        "textarea",
    ];
    let atoms = [
        "a",
        "b",
        "0",
        "1",
        "2.5",
        "-3",
        "x",
        " ",
        "\n",
        "\\",
        "\\|",
        "\\{",
        "|",
        ":",
        "}",
        "{",
        "=",
        "label=L",
        "required",
        "if=",
        "default=1",
        "é",
        "👩🏽‍💻",
        "1e9",
        "99999999999999999999",
    ];
    fn generate(
        rng: &mut SeededGenerator,
        depth: usize,
        names: &[&str],
        fields: &[&str],
        atoms: &[&str],
    ) -> String {
        let mut s = String::new();
        for _ in 0..rng.range(1, 4) {
            if depth < 6 && rng.range(0, 2) == 0 {
                let name = rng.pick(names);
                let args: Vec<String> = (0..rng.range(0, 3))
                    .map(|i| {
                        if i == 0 && fields.contains(&name) {
                            rng.pick(&["a", "b"]).to_string()
                        } else {
                            generate(rng, depth + 1, names, fields, atoms)
                        }
                    })
                    .collect();
                s += &format!(
                    "{{{name}{}}}",
                    if args.is_empty() {
                        String::new()
                    } else {
                        format!(":{}", args.join("|"))
                    }
                );
            } else {
                s += rng.pick(atoms);
            }
        }
        s
    }
    let seeds: Vec<&str> = TemplateExamples::ALL.iter().map(|e| e.source).collect();
    let values = values_map(&[("a", t("1\n2")), ("b", list(&["x", "y"]))]);
    let ctx = TemplateContext {
        counter: Box::new(|_| Ok(7)),
        clipboard: Box::new(|| Some("clip".to_string())),
        variables: HashMap::from([("a".to_string(), "v".to_string())]),
        field_values: values.clone(),
        ..context()
    };
    let start = Instant::now();
    let mut compiled = 0;
    for i in 0..2_000 {
        let source = if i % 4 == 0 {
            // Mutate an example: delete, duplicate or insert syntax characters.
            let mut chars: Vec<char> = seeds[i / 4 % seeds.len()].chars().collect();
            for _ in 0..rng.range(1, 5) {
                if chars.is_empty() {
                    break;
                }
                let at = rng.range(0, chars.len() - 1);
                match rng.range(0, 2) {
                    0 => {
                        chars.remove(at);
                    }
                    1 => chars.insert(at, chars[at]),
                    _ => chars.insert(
                        at,
                        rng.pick(&["{", "}", "|", "\\", ":"])
                            .chars()
                            .next()
                            .unwrap(),
                    ),
                }
            }
            chars.into_iter().collect()
        } else {
            generate(&mut rng, 0, &names, &field_names, &atoms)
        };
        let Ok(tpl) = TemplateCompiler::compile(&source) else {
            continue;
        };
        compiled += 1;
        for mode in [
            MissingFieldBehavior::Fail,
            MissingFieldBehavior::Placeholder,
        ] {
            let _ = TemplateEngine::evaluate(&tpl, None, &ctx, mode);
        }
        let _ = TemplateEngine::visible_fields(&tpl, &values);
        let _ = TemplateEngine::validate_fields(&values, &tpl);
        let _ = TemplateSyntax::spans(&source);
    }
    assert!(compiled > 200, "{compiled}"); // the generator must reach evaluation, not only syntax errors
    assert!(start.elapsed().as_secs_f64() < 10.0 * debug_factor());
}

/// Debug builds are several times slower than Swift's; time bounds scale accordingly.
fn debug_factor() -> f64 {
    if cfg!(debug_assertions) { 5.0 } else { 1.0 }
}

// MARK: untrusted field lists (IPC)

#[test]
fn field_lists_from_outside_are_handled_safely() {
    // A tampered list with a cycle, a side-effect function and garbage must not hang or crash.
    let fields = [
        TemplateField {
            visible_if: Some("{value:b}".into()),
            ..field("a", FieldKind::Text)
        },
        TemplateField {
            visible_if: Some("{value:a}".into()),
            ..field("b", FieldKind::Text)
        },
        TemplateField {
            visible_if: Some("{counter:x}".into()),
            ..field("c", FieldKind::Text)
        },
        TemplateField {
            required_if: Some("{unclosed".into()),
            ..field("d", FieldKind::Text)
        },
    ];
    let visible =
        TemplateEngine::visible_fields_of(&fields, &values_map(&[("a", t("1")), ("b", t("1"))]));
    assert!(!names(&visible).contains(&"c".to_string()));
    assert!(!TemplateEngine::validate_fields_of(&HashMap::new(), &fields).contains_key("d"));
    // Uncompiled conditions with a wrong arity are rejected, not indexed out of bounds.
    let bad = [TemplateField {
        visible_if: Some("{eq:{value:b}}{sub:1}".into()),
        ..field("a", FieldKind::Text)
    }];
    assert!(TemplateEngine::visible_fields_of(&bad, &HashMap::new()).is_empty());
}

// MARK: S-02: UTF-16 caps beside grapheme-cluster limits

#[test]
fn combining_mark_heavy_text_hits_utf16_caps() {
    // One grapheme cluster: "a" plus 5,000 combining acute accents (5,001 UTF-16 units).
    let heavy = "a".to_string() + &"\u{301}".repeat(5_000);
    assert_eq!(chars(&heavy), 1);
    assert!(has(compile_error(&heavy.repeat(9)), "longer")); // 9 characters, 45,009 units
    assert_eq!(compile_error(&heavy.repeat(7)), None);
    let big = heavy.repeat(9);
    let clip = TemplateContext {
        clipboard: Box::new(|| Some(big.clone())),
        ..context()
    };
    assert!(has(eval_error("{clipboard}", &clip), "clipboard"));
    let var = |v: &str| TemplateContext {
        variables: HashMap::from([("v".to_string(), v.to_string())]),
        ..context()
    };
    assert!(has(eval_error("{var:v}", &var(&big)), "variable"));
    let half = heavy.repeat(5); // 25,005 units each: fine alone
    assert_eq!(eval_error("{var:v}", &var(&half)), None);
    assert!(has(
        eval_error("{var:v}{var:v}", &var(&half)),
        "longer than"
    )); // output cap
    let each = TemplateContext {
        field_values: values_map(&[("m", list(&["A", "B"]))]),
        ..var(&half)
    };
    assert!(has(
        eval_error("{each:{multiselect:m|A|B}|{var:v}}", &each),
        "longer than"
    ));
    let tpl = TemplateCompiler::compile("{field:f}").unwrap();
    assert_eq!(
        TemplateEngine::validate_fields(&values_map(&[("f", t(&big))]), &tpl)["f"],
        "the value is too long"
    );
    assert!(
        TemplateEngine::evaluate(
            &tpl,
            None,
            &with_values(&[("f", t(&big))]),
            MissingFieldBehavior::Fail
        )
        .is_err()
    );
}
