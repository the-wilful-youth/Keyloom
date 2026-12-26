//! Port of macos/Tests/KeyloomTemplatesTests/TemplateEngineTests.swift.

mod common;

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::Arc;

use common::*;
use keyloom_templates::*;

// MARK: parsing and escaping

#[test]
fn parses_text_calls_arguments_and_nesting() {
    let t = TemplateCompiler::compile("Hi {upper:{var:name|guest}}!").unwrap();
    assert_eq!(t.nodes.len(), 3);
    let TemplateNode::Call(upper) = &t.nodes[1] else {
        panic!("shape")
    };
    let TemplateNode::Call(v) = &upper.arguments[0][0] else {
        panic!("shape")
    };
    assert!(upper.name == "upper" && v.name == "var" && v.arguments.len() == 2);
    assert_eq!(run("Hi {upper:{var:name|guest}}!"), "Hi GUEST!");
}

#[test]
fn escapes_and_literal_characters() {
    assert_eq!(
        run(r"\{literal\} a\|b \\ C:\Users | 100%"),
        r"{literal} a|b \ C:\Users | 100%"
    );
    assert_eq!(run(r"{upper:a\|b\}c}"), "A|B}C");
    assert_eq!(run("{time:HH:mm}"), "10:15"); // ":" inside arguments is text
    assert_eq!(run("{random:a, b|c}"), "a, b"); // "," too
}

#[test]
fn syntax_errors_are_positioned_and_helpful() {
    assert!(has(compile_error("a } b"), "unmatched"));
    assert!(compile_error("{date").is_some());
    assert!(has(compile_error("{ date}"), "function name"));
    assert!(has(compile_error("{Date}"), "function name"));
    assert!(has(compile_error("{nope}"), "unknown function"));
    assert!(has(compile_error("{uuid:x}"), "no arguments"));
    assert!(has(compile_error("{upper}"), "exactly 1"));
    assert!(has(compile_error("{var:{uuid}}"), "plain text"));
    assert!(has(compile_error("{var:1abc}"), "variable name"));
    assert!(has(compile_error("{counter:n|0}"), "width"));
    assert!(has(compile_error("{snippet:a b}"), "whitespace"));
    assert!(has(compile_error("{date:yyyy|+7x}"), "offset"));
    assert!(has(compile_error("{date:yyyy||Mars/Base}"), "time zone"));
    let e = TemplateCompiler::compile("ok\n  {bad}").unwrap_err();
    assert!(e.located("ok\n  {bad}").starts_with("line 2, column 3"));
}

#[test]
fn cursor_rules_are_checked_at_compile_time() {
    assert!(has(compile_error("{cursor}{cursor}"), "only once"));
    assert!(has(
        compile_error("{upper:{cursor}}"),
        "inside another function"
    ));
}

#[test]
fn nesting_and_source_limits() {
    let deep = "{upper:".repeat(17) + "x" + &"}".repeat(17);
    assert!(has(compile_error(&deep), "nested"));
    let ok = "{upper:".repeat(16) + "x" + &"}".repeat(16);
    assert_eq!(compile_error(&ok), None);
    assert!(has(
        compile_error(&"a".repeat(TemplateLimits::SOURCE_LENGTH + 1)),
        "longer"
    ));
}

#[test]
fn metadata_describes_what_evaluation_needs() {
    let t = TemplateCompiler::compile("{snippet:/sig}{clipboard:x}{counter:inv}{cursor}").unwrap();
    assert!(t.snippet_references.len() == 1 && t.snippet_references.contains("/sig"));
    assert!(t.uses_clipboard && t.uses_counters && t.has_cursor);
    let plain = TemplateCompiler::compile("just text {date}").unwrap();
    assert!(
        !plain.uses_clipboard
            && !plain.uses_counters
            && !plain.has_cursor
            && plain.snippet_references.is_empty()
    );
}

// MARK: dates and time zones

#[test]
fn date_formats_offsets_and_time_zones() {
    assert_eq!(run("{date:yyyy-MM-dd}"), "2026-01-31");
    assert_eq!(run("{date:+7d}"), "Feb 7, 2026"); // shorthand: default format + offset
    assert_eq!(run("{date:yyyy-MM-dd|+1M}"), "2026-02-28"); // calendar month, clamped
    assert_eq!(run("{date:yyyy-MM-dd|+1y-2d}"), "2027-01-29");
    assert_eq!(run("{time:HH:mm|+90m}"), "11:45");
    assert_eq!(run("{time:HH:mm||Asia/Kolkata}"), "15:45"); // explicit zone
    assert_eq!(run("{date:iso}"), "2026-01-31");
    assert_eq!(run("{time:iso}"), "2026-01-31T10:15:00Z");
    let kiritimati = TemplateContext {
        time_zone: tz("Pacific/Kiritimati"),
        ..context()
    };
    assert_eq!(run_with("{date:yyyy-MM-dd|+0d}", &kiritimati), "2026-02-01");
    assert_eq!(run("{date}"), "Jan 31, 2026");
}

// MARK: variables, transformations, random, uuid, Unicode

#[test]
fn variables_defaults_and_missing() {
    let ctx = TemplateContext {
        variables: HashMap::from([("name".to_string(), "Anu".to_string())]),
        ..context()
    };
    assert_eq!(run_with("{var:name}", &ctx), "Anu");
    assert_eq!(run("{var:name|Guest}"), "Guest");
    assert_eq!(run("{var:name|}"), "");
    assert!(eval("{var:name}", &context()).is_err());
}

#[test]
fn transformations_random_and_uuid() {
    assert_eq!(run("{upper:straße}"), "STRASSE");
    assert_eq!(run("{title:hello wORLD}"), "Hello World");
    assert_eq!(run("{trim:  x \n}"), "x");
    let ctx = TemplateContext {
        random_index: Box::new(|_| 2),
        ..context()
    };
    assert_eq!(run_with("{random:a|b|c}", &ctx), "c");
    assert_eq!(run("{uuid}"), "00000000-0000-4000-8000-000000000001");
}

#[test]
fn unicode_and_cursor_count_grapheme_clusters() {
    let out = eval("👩🏽‍💻 café{cursor}é\n☕️!", &context()).unwrap();
    assert_eq!(out.text, "👩🏽‍💻 caféé\n☕️!");
    assert_eq!(out.cursor_from_end, Some(4)); // "é", "\n", "☕️", "!": not UTF-16 or byte counts
    assert_eq!(eval("no cursor", &context()).unwrap().cursor_from_end, None);
    assert_eq!(
        eval("{cursor}abc", &context()).unwrap().cursor_from_end,
        Some(3)
    );
}

#[test]
fn cursor_counts_characters_of_the_joined_text() {
    // 🇮 and 🇳 come from different pieces but join into one flag: the cursor is one character (the "!") from the end.
    let flag = eval("{if:1|🇮}🇳{cursor}!", &context()).unwrap();
    assert!(flag.text == "🇮🇳!" && flag.cursor_from_end == Some(1));
    assert_eq!(
        eval("ab{cursor}c{upper:d}", &context())
            .unwrap()
            .cursor_from_end,
        Some(2)
    );
}

#[test]
fn syntax_followed_by_a_combining_mark_or_modifier_is_still_syntax() {
    let ctx = with_values(&[("f", t("A")), ("a", t("A")), ("x", t("क"))]);
    assert_eq!(run_with("{field:f}🏽 done", &ctx), "A🏽 done");
    assert_eq!(run_with("{field:a}\u{301}x", &ctx), "A\u{301}x");
    assert_eq!(run_with("{field:x}ा", &ctx), "का");
    // Positions stay character offsets: "a\u{301}" is one character, so the stray brace is character 1.
    assert_eq!(
        TemplateCompiler::compile("a\u{301}}\u{301}").unwrap_err(),
        TemplateError::at("unmatched “}”; write \\} for a literal brace", Some(1))
    );
    // Escapes too, and condition sources re-escape them so they parse back the same.
    assert_eq!(run("\\}\u{301}"), "}\u{301}");
    let tpl = TemplateCompiler::compile("{field:a|if={eq:{value:b}|\\}\u{301}}}{field:b}").unwrap();
    let names = |v: &[(&str, TemplateFieldValue)]| -> Vec<String> {
        TemplateEngine::visible_fields(&tpl, &values_map(v))
            .into_iter()
            .map(|f| f.name)
            .collect()
    };
    assert_eq!(names(&[("b", t("}\u{301}"))]), ["a", "b"]);
    assert_eq!(names(&[("b", t("}"))]), ["b"]);
}

// MARK: clipboard

#[test]
fn clipboard_is_read_only_when_used_and_at_most_once() {
    let reads = Cell::new(0);
    let ctx = TemplateContext {
        clipboard: Box::new(|| {
            reads.set(reads.get() + 1);
            Some("copied".to_string())
        }),
        ..context()
    };
    assert!(run_with("no clipboard here", &ctx) == "no clipboard here" && reads.get() == 0);
    assert!(
        run_with("{clipboard} {upper:{clipboard}}", &ctx) == "copied COPIED" && reads.get() == 1
    );
    assert_eq!(
        run_with(
            "{clipboard:none}",
            &TemplateContext {
                clipboard: Box::new(|| None),
                ..context()
            }
        ),
        "none"
    );
    let empty = TemplateContext {
        clipboard: Box::new(|| Some(String::new())),
        ..context()
    };
    assert!(eval("{clipboard}", &empty).is_err());
}

// MARK: nested snippets

fn snippet_context<'a>(
    sources: &'a RefCell<HashMap<String, TemplateSnippetSource>>,
) -> TemplateContext<'a> {
    TemplateContext {
        snippet: Box::new(move |s| sources.borrow().get(s).cloned()),
        ..context()
    }
}

fn template(source: &str) -> TemplateSnippetSource {
    TemplateSnippetSource::Template(Arc::new(TemplateCompiler::compile(source).unwrap()))
}

#[test]
fn nested_snippets_cycles_depth_and_missing() {
    let sources = RefCell::new(HashMap::from([
        (
            "/plain".to_string(),
            TemplateSnippetSource::Plain("{not a template}".to_string()),
        ),
        ("/sig".to_string(), template("— {var:name|Anu}{cursor}")),
    ]));
    let ctx = snippet_context(&sources);
    assert_eq!(run_with("A {snippet:/plain}", &ctx), "A {not a template}"); // plain bodies are literal
    let out = eval("Hi{snippet:/sig}!", &ctx).unwrap();
    assert!(out.text == "Hi— Anu!" && out.cursor_from_end == Some(1)); // nested cursor at top level
    assert!(eval("{upper:{snippet:/sig}}", &ctx).is_err()); // nested cursor inside an argument
    assert!(eval("{snippet:/missing}", &ctx).is_err());

    sources
        .borrow_mut()
        .insert("/a".to_string(), template("a{snippet:/b}"));
    sources
        .borrow_mut()
        .insert("/b".to_string(), template("b{snippet:/a}"));
    let e = TemplateEngine::evaluate(
        &TemplateCompiler::compile("{snippet:/a}").unwrap(),
        Some("/top"),
        &ctx,
        MissingFieldBehavior::Fail,
    )
    .unwrap_err();
    assert!(
        e.message.contains("circular") && e.message.contains("/a → /b → /a"),
        "{}",
        e.message
    );
    for i in 0..10 {
        sources.borrow_mut().insert(
            format!("/d{i}"),
            template(&format!("{{snippet:/d{}}}", i + 1)),
        );
    }
    sources.borrow_mut().insert(
        "/d10".to_string(),
        TemplateSnippetSource::Plain("end".to_string()),
    );
    assert!(eval("{snippet:/d0}", &ctx).is_err()); // depth > 8
}

#[test]
fn exponential_growth_is_stopped_by_limits() {
    // Each level references the previous one twice: 2^n growth. The output or expression limit must stop it.
    // 1,000 × 2^6 = 64,000 characters within the nesting limit of 8.
    let sources = RefCell::new(HashMap::from([(
        "/x0".to_string(),
        TemplateSnippetSource::Plain("x".repeat(1_000)),
    )]));
    for i in 1..=6 {
        sources.borrow_mut().insert(
            format!("/x{i}"),
            template(&format!("{{snippet:/x{0}}}{{snippet:/x{0}}}", i - 1)),
        );
    }
    let e = eval("{snippet:/x6}", &snippet_context(&sources))
        .expect_err("should have hit the output limit");
    assert!(e.message.contains("longer than") || e.message.contains("expressions"));
}

#[test]
fn evaluation_time_limit() {
    let t = Cell::new(0u64);
    let slow_clock = TemplateContext {
        clock: Box::new(|| {
            t.set(t.get() + 100_000_000);
            t.get()
        }),
        ..context()
    }; // 100 ms per reading (read every 32 expressions)
    assert!(eval(&"{uuid}".repeat(200), &slow_clock).is_err());
}

// MARK: counters and side-effect isolation

#[test]
fn counters_are_padded_and_failures_propagate() {
    let value = Cell::new(41);
    let ctx = TemplateContext {
        counter: Box::new(|_| {
            value.set(value.get() + 1);
            Ok(value.get())
        }),
        ..context()
    };
    assert_eq!(run_with("INV-{counter:invoice|5}", &ctx), "INV-00042");
    assert!(eval("{counter:x}", &context()).is_err()); // default context: counters unavailable
    let negative = TemplateContext {
        counter: Box::new(|_| Ok(-7)),
        ..context()
    };
    assert_eq!(run_with("{counter:x|3}", &negative), "-007");
}

#[test]
fn failed_evaluation_produces_no_output_and_reports_the_cause() {
    let reserved = RefCell::new(Vec::<String>::new());
    let ctx = TemplateContext {
        counter: Box::new(|name| {
            reserved.borrow_mut().push(name.to_string());
            Ok(reserved.borrow().len() as i64)
        }),
        ..context()
    };
    // The counter is reserved before the missing variable fails: the caller must roll back (the agent does).
    let e = eval("{counter:inv}{var:missing}", &ctx).expect_err("expected failure");
    assert!(e.message.contains("missing"));
    assert_eq!(*reserved.borrow(), ["inv"]);
}

#[test]
fn preview_context_has_no_side_effects() {
    // The preview's counter peeks (no write) and its clipboard is a mock; evaluating twice gives the same result.
    let store = HashMap::from([("inv".to_string(), 7i64)]);
    let preview = TemplateContext {
        counter: Box::new(|name| Ok(store.get(name).copied().unwrap_or(0) + 1)),
        clipboard: Box::new(|| Some("‹clipboard›".to_string())),
        ..context()
    };
    let a = eval("{counter:inv} {clipboard}", &preview).unwrap();
    let b = eval("{counter:inv} {clipboard}", &preview).unwrap();
    assert!(a == b && a.text == "8 ‹clipboard›" && store["inv"] == 7);
}

// MARK: highlighting

#[test]
fn highlight_spans_use_utf16_offsets() {
    let spans = TemplateSyntax::spans("é{date:x|y}\\{");
    assert_eq!(spans.first(), Some(&Span::new(1, 1, SpanKind::Brace)));
    assert!(spans.contains(&Span::new(2, 4, SpanKind::Name)));
    assert!(
        spans
            .iter()
            .any(|s| s.kind == SpanKind::Escape && s.location == 11)
    );
}

#[test]
fn highlight_spans_see_syntax_followed_by_a_combining_mark() {
    // Same scalar-level reading as the parser: the closing brace is highlighted although "}🏽" is one character.
    let spans = TemplateSyntax::spans("{field:f}🏽|\\}\u{301}");
    assert_eq!(
        spans,
        [
            Span::new(0, 1, SpanKind::Brace),
            Span::new(1, 5, SpanKind::Name),
            Span::new(6, 1, SpanKind::Separator),
            Span::new(8, 1, SpanKind::Brace),
            Span::new(12, 2, SpanKind::Escape),
        ]
    );
}

// PERF-9 on macOS caches configured formatters; the Rust formatter has no setup cost to cache, so only the
// observable part carries over: repeated output is stable and another zone gives another result.
#[test]
fn date_formatting_is_stable_and_zone_specific() {
    let first = run("{date:yyyy-MM-dd} {date} {time} {date:iso}");
    assert_eq!(run("{date:yyyy-MM-dd} {date} {time} {date:iso}"), first);
    let paris = run_with(
        "{time}",
        &TemplateContext {
            time_zone: tz("Europe/Paris"),
            ..context()
        },
    );
    assert_ne!(paris, run("{time}"));
}

// MARK: Linux-specific

#[test]
fn default_context_uses_the_environment_safely() {
    let ctx = TemplateContext::default();
    let out = TemplateEngine::evaluate(
        &TemplateCompiler::compile("{date:yyyy} {uuid} {random:a|b}").unwrap(),
        None,
        &ctx,
        MissingFieldBehavior::Fail,
    )
    .unwrap();
    let parts: Vec<&str> = out.text.split(' ').collect();
    assert_eq!(parts.len(), 3);
    assert_eq!(parts[1].len(), 36);
    assert_eq!(parts[1], parts[1].to_uppercase());
    assert!(parts[2] == "a" || parts[2] == "b");
}

#[test]
fn errors_display_their_message() {
    let e = TemplateCompiler::compile("{nope}").unwrap_err();
    assert_eq!(e.to_string(), "unknown function “nope”");
    assert_eq!(e.position, Some(0));
    assert_eq!(
        e.located("{nope}"),
        "line 1, column 1: unknown function “nope”"
    );
}
