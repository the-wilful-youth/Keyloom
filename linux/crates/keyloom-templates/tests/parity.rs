//! Port of macos/Tests/KeyloomTemplatesTests/TemplateParityTests.swift: date shifts (C6), {repeat} (C3), {format} (C4),
//! {error} (C2), {note} (C1).

mod common;

use common::*;
use keyloom_templates::*;

fn run_in(
    source: &str,
    locale: &str,
    fields: &[(&str, TemplateFieldValue)],
) -> Result<String, TemplateError> {
    let ctx = TemplateContext {
        locale: Locale::new(locale),
        field_values: values_map(fields),
        ..context()
    };
    eval(source, &ctx).map(|o| o.text)
}

fn run(source: &str) -> String {
    run_in(source, "en_US", &[]).unwrap_or_else(|e| panic!("{source}: {e}"))
}

fn run_fields(source: &str, fields: &[(&str, TemplateFieldValue)]) -> String {
    run_in(source, "en_US", fields).unwrap()
}

fn failure(source: &str, fields: &[(&str, TemplateFieldValue)]) -> Option<String> {
    run_in(source, "en_US", fields).err().map(|e| e.message)
}

#[test]
fn date_shifts_to_period_bounds_and_weekdays() {
    let f = "yyyy-MM-dd HH:mm:ss";
    assert_eq!(run(&format!("{{date:{f}|<M}}")), "2026-01-01 00:00:00");
    assert_eq!(run(&format!("{{date:{f}|>M}}")), "2026-01-31 23:59:59");
    assert_eq!(run(&format!("{{date:{f}|+1M<M}}")), "2026-02-01 00:00:00"); // Jan 31 + 1M = Feb 28, then its start
    assert_eq!(run(&format!("{{date:{f}|<w}}")), "2026-01-25 00:00:00"); // en_US weeks start on Sunday
    assert_eq!(run(&format!("{{date:{f}|>y}}")), "2026-12-31 23:59:59");
    assert_eq!(run(&format!("{{date:{f}|>mon}}")), "2026-02-02 10:15:00"); // next Monday keeps the time of day
    assert_eq!(run(&format!("{{date:{f}|<mon}}")), "2026-01-26 10:15:00");
    assert_eq!(run(&format!("{{date:{f}|>sat}}")), "2026-02-07 10:15:00"); // strictly after today (a Saturday)
    // Strictly before today too (macOS 1.2.1 gives 2026-01-25, a Foundation rounding bug on the Mac side).
    assert_eq!(run(&format!("{{date:{f}|<sat}}")), "2026-01-24 10:15:00");
    assert_eq!(run(&format!("{{date:{f}|>MON}}")), "2026-02-02 10:15:00"); // weekday names ignore case
    assert_eq!(run("{date:<M}"), "Jan 1, 2026"); // single-offset shorthand
    assert_eq!(run(&format!("{{date:{f}|+7d}}")), "2026-02-07 10:15:00"); // existing offsets unchanged
    assert!(has(failure("{date:x|<q}", &[]), "isn't a date offset"));
    assert!(has(failure("{date:x|>mo}", &[]), "isn't a date offset"));
}

#[test]
fn date_shifts_follow_the_locales_week_and_hours() {
    let f = "yyyy-MM-dd HH:mm:ss";
    // Monday-first locales.
    assert_eq!(
        run_in(&format!("{{date:{f}|<w}}"), "de_DE", &[]).unwrap(),
        "2026-01-26 00:00:00"
    );
    assert_eq!(
        run_in(&format!("{{date:{f}|>w}}"), "de_DE", &[]).unwrap(),
        "2026-02-01 23:59:59"
    );
    assert_eq!(run(&format!("{{date:{f}|>w}}")), "2026-01-31 23:59:59");
    assert_eq!(run(&format!("{{date:{f}|<h}}")), "2026-01-31 10:00:00");
    assert_eq!(run(&format!("{{date:{f}|>h}}")), "2026-01-31 10:59:59");
    assert_eq!(run(&format!("{{date:{f}|<d}}")), "2026-01-31 00:00:00");
    assert_eq!(run(&format!("{{date:{f}|-1w}}")), "2026-01-24 10:15:00");
    assert_eq!(run(&format!("{{date:{f}|+1y}}")), "2027-01-31 10:15:00");
    assert!(has(failure("{date:x|+999999y}", &[]), "out of range"));
}

#[test]
fn repeat_counts_with_item_numbers() {
    assert_eq!(run("{repeat:3|R{item}|, }"), "R1, R2, R3");
    assert_eq!(run("{repeat:0|x}"), "");
    assert_eq!(
        run_fields("{number:n}{repeat:{value:n}|#{item}|-}", &[("n", t("4"))]),
        "4#1-#2-#3-#4"
    );
    assert!(has(failure("{repeat:1.5|x}", &[]), "whole number"));
    assert!(has(failure("{repeat:101|x}", &[]), "whole number"));
    assert!(has(failure("{repeat:-1|x}", &[]), "whole number"));
    assert!(TemplateCompiler::compile("{repeat:2|{item}}").is_ok());
    assert!(TemplateCompiler::compile("{repeat:2|x}{item}").is_err()); // {item} only inside the body
}

#[test]
fn format_groups_rounds_and_adds_currency() {
    assert_eq!(run("{format:1234567.891|2}"), "1,234,567.89");
    assert_eq!(run("{format:1234.5}"), "1,234.5");
    assert_eq!(run("{format:2.5|0}"), "3"); // half away from zero, like {round}
    assert_eq!(run("{format:-2.5|0}"), "-3");
    assert_eq!(run("{format:9.99||USD}"), "$9.99");
    assert_eq!(run("{format:{mul:3|2.5}|2|usd}"), "$7.50");
    let euro = run_in("{format:1234.5|2|EUR}", "de_DE", &[]).unwrap();
    assert!(euro.contains("1.234,50") && euro.ends_with('€'));
    assert!(has(failure("{format:abc}", &[]), "isn't a number"));
    assert!(has(failure("{format:1|11}", &[]), "places"));
    assert!(has(failure("{format:1|2|XYZ}", &[]), "currency code"));
}

#[test]
fn format_in_more_locales() {
    assert_eq!(
        run_in("{format:1234567.5|2|INR}", "en_IN", &[]).unwrap(),
        "₹12,34,567.50"
    );
    assert_eq!(
        run_in("{format:1234.5|2}", "fr_FR", &[]).unwrap(),
        "1\u{202F}234,50"
    );
    assert_eq!(
        run_in("{format:1234.5||EUR}", "fr_FR", &[]).unwrap(),
        "1\u{202F}234,50\u{A0}€"
    );
    assert_eq!(run("{format:1000||JPY}"), "¥1,000");
    assert_eq!(run("{format:0.000000000049|10}"), "0.0000000000");
    assert_eq!(
        run("{format:12345678901234567890.25}"),
        "12,345,678,901,234,567,890.25"
    );
}

/// Regional variants, with the values Foundation (macOS ICU) gives for the same template, clock and zone.
#[test]
fn regional_locales_match_foundation() {
    let cases: &[(&str, &str, &str)] = &[
        // Separators (es_419 family, Switzerland, Austria, South Africa).
        ("es_MX", "{format:1234567.891|2}", "1,234,567.89"),
        ("es_US", "{format:1234567.891|2}", "1,234,567.89"),
        ("es_419", "{format:1234567.891|2}", "1,234,567.89"),
        ("de_CH", "{format:1234567.891|2}", "1'234'567.89"),
        ("fr_CH", "{format:1234567.891|2}", "1'234'567.89"),
        ("it_CH", "{format:1234567.891|2}", "1'234'567.89"),
        ("it_CH", "{format:1234.5|2}", "1234.50"),
        ("de_AT", "{format:1234567.891|2}", "1\u{A0}234\u{A0}567,89"),
        ("en_ZA", "{format:1234567.891|2}", "1\u{A0}234\u{A0}567,89"),
        // Currency symbols and placement.
        ("es_MX", "{format:1234.5|2|USD}", "USD\u{A0}1,234.50"),
        ("es_MX", "{format:-1234.5|2|EUR}", "-EUR\u{A0}1,234.50"),
        ("es_US", "{format:1234.5|2|USD}", "$1,234.50"),
        ("es_US", "{format:1234.5||JPY}", "¥1,235"),
        ("de_CH", "{format:1234.5|2|USD}", "$\u{A0}1'234.50"),
        ("de_CH", "{format:1234.5|2|EUR}", "EUR\u{A0}1'234.50"),
        ("fr_CH", "{format:1234.5|2|USD}", "$US\u{A0}1'234.50"),
        ("fr_CH", "{format:-1234.5|2|EUR}", "€\u{A0}-1'234.50"),
        ("it_CH", "{format:1234.5|2|USD}", "USD\u{A0}1234.50"),
        ("de_AT", "{format:1234.5|2|USD}", "$\u{A0}1.234,50"),
        ("de_AT", "{format:-1234.5|2|EUR}", "-€\u{A0}1.234,50"),
        ("en_ZA", "{format:1234.5|2|USD}", "US$1\u{A0}234,50"),
        ("en_IN", "{format:1234.5|2|USD}", "$1,234.50"),
        ("en_GB", "{format:1234.5||JPY}", "JP¥1,235"),
        ("en_IN", "{format:1234.5||JPY}", "JP¥1,235"),
        ("en_CA", "{format:1234.5||JPY}", "JP¥1,235"),
        ("en_IE", "{format:1234.5||JPY}", "JP¥1,235"),
        ("en_AU", "{format:1234.5|2|USD}", "USD\u{A0}1,234.50"),
        ("en_AU", "{format:1234.5|2|AUD}", "$1,234.50"),
        // A negative value that rounds to zero keeps its sign.
        ("en_US", "{format:-0.4|0}", "-0"),
        ("en_US", "{format:-0.4|2}", "-0.40"),
        ("en_US", "{format:-0|0}", "0"),
        // Times and dates.
        ("en_IN", "{time}", "10:15\u{202F}AM"),
        ("en_NZ", "{time}", "10:15\u{202F}AM"),
        ("en_SG", "{time}", "10:15\u{202F}AM"),
        ("en_AU", "{time}", "10:15\u{202F}am"),
        ("en_ZA", "{time}", "10:15"),
        ("en_IE", "{time}", "10:15"),
        ("en_IE", "{date:h:mm a}", "10:15 a.m."),
        ("es_MX", "{time}", "10:15\u{202F}am"),
        ("es_US", "{time}", "10:15\u{202F}a.m."),
        ("es_419", "{time}", "10:15\u{202F}a.m."),
        ("es_US", "{date}", "ene 31, 2026"),
        ("pt_PT", "{date}", "31/01/2026"),
        (
            "pt_PT",
            "{date:EEE, EEEEEE, QQQQ}",
            "sábado, sáb., 1.º trimestre",
        ),
        ("pt_PT", "{date:w}", "4"),
        ("pt_BR", "{date:w}", "5"),
        ("en_US", "{date:zzz VV}", "GMT GMT"),
    ];
    for (locale, source, want) in cases {
        assert_eq!(
            run_in(source, locale, &[]).unwrap(),
            *want,
            "{source} in {locale}"
        );
    }
}

#[test]
fn error_stops_the_expansion_with_the_authors_message() {
    let t_ = "{number:qty}{if:{gt:{value:qty}|100}|{error:Order at most 100.}}units";
    assert_eq!(run_fields(t_, &[("qty", t("5"))]), "5units");
    assert_eq!(
        failure(t_, &[("qty", t("150"))]).as_deref(),
        Some("Order at most 100.")
    );
    assert_eq!(
        failure("{error:  }", &[]).as_deref(),
        Some("the snippet stopped with an error")
    );
    assert_eq!(
        failure(
            "{field:who}{error:No access for {value:who}}",
            &[("who", t("Sam"))]
        )
        .as_deref(),
        Some("No access for Sam")
    );
}

#[test]
fn notes_are_collected_and_never_typed() {
    let tpl = TemplateCompiler::compile("{note:Check the name.}Hi {field:name}{note:Be polite.}")
        .unwrap();
    assert_eq!(tpl.notes, ["Check the name.", "Be polite."]);
    assert_eq!(run("{note:Only a note}text"), "text");
    assert!(TemplateCompiler::compile("{note:{clipboard}}").is_err()); // plain text only
}

#[test]
fn locale_dependent_case_and_styles() {
    assert_eq!(
        run_in("{upper:istanbul}", "tr_TR", &[]).unwrap(),
        "İSTANBUL"
    );
    assert_eq!(
        run_in("{date} {time}", "de_DE", &[]).unwrap(),
        "31.01.2026 10:15"
    );
    assert_eq!(
        run_in("{date:EEEE, d MMMM}", "fr_FR", &[]).unwrap(),
        "samedi, 31 janvier"
    );
    assert_eq!(run_in("{time}", "en_US", &[]).unwrap(), "10:15\u{202F}AM");
    // Field conditions are locale-independent.
    let tpl =
        TemplateCompiler::compile("{field:a|if={eq:{upper:{value:b}}|INFO}}{field:b}").unwrap();
    let visible = TemplateEngine::visible_fields(&tpl, &values_map(&[("b", t("info"))]));
    assert_eq!(visible.len(), 2);
}
