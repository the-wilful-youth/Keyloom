//! Port of macos/Tests/KeyloomTemplatesTests/TemplateFuzzTests.swift: resource limits under adversarial input, and a
//! deterministic fuzzer. Default runs are short; `KEYLOOM_FUZZ=100000 cargo test -p keyloom-templates --release
//! --test fuzz fuzz_templates -- --nocapture` runs the full campaign (`KEYLOOM_FUZZ_SEED=<n>` changes the seed).

mod common;

use std::cell::Cell;
use std::collections::HashMap;
use std::time::Instant;

use chrono::{TimeZone, Utc};
use common::*;
use keyloom_templates::*;

fn ctx<'a>() -> TemplateContext<'a> {
    TemplateContext {
        now: Utc.timestamp_opt(1_800_000_000, 0).unwrap(),
        locale: Locale::new("en_US_POSIX"),
        time_zone: Tz::UTC,
        random_index: Box::new(|_| 0),
        ..TemplateContext::default()
    }
}

fn vars<'a>(pairs: &[(&str, String)]) -> TemplateContext<'a> {
    TemplateContext {
        variables: pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
        ..ctx()
    }
}

fn evaluate(source: &str, c: &TemplateContext<'_>) -> Option<String> {
    eval_error(source, c)
}

/// Debug builds are several times slower than Swift's release-mode test runs; time bounds scale accordingly.
fn slack() -> f64 {
    if cfg!(debug_assertions) { 5.0 } else { 1.0 }
}

// MARK: every limit, at and over the edge

#[test]
fn source_limits_count_characters_and_utf16() {
    assert_eq!(
        compile_error(&"a".repeat(TemplateLimits::SOURCE_LENGTH)),
        None
    );
    assert!(has(
        compile_error(&"a".repeat(TemplateLimits::SOURCE_LENGTH + 1)),
        "longer"
    ));
    let zalgo = "e".to_string() + &"\u{301}".repeat(TemplateLimits::SOURCE_UTF16); // 1 character, 40,001 UTF-16 units
    assert!(has(compile_error(&zalgo), "longer"));
}

#[test]
fn output_limits_count_characters_and_utf16() {
    let big = "x".repeat(15_000);
    assert!(has(
        evaluate("{var:a}{var:a}", &vars(&[("a", big)])),
        "longer"
    ));
    let marks = "e".to_string() + &"\u{301}".repeat(25_000); // 1 character, 25,001 units
    assert!(has(
        evaluate("{var:a}{var:a}", &vars(&[("a", marks.clone())])),
        "longer"
    ));
    let doubled = marks.clone() + &marks;
    let clip = TemplateContext {
        clipboard: Box::new(|| Some(doubled.clone())),
        ..ctx()
    };
    assert!(has(evaluate("{clipboard}", &clip), "clipboard"));
    let field = TemplateCompiler::compile("{field:a}").unwrap();
    assert!(
        !TemplateEngine::validate_fields(&values_map(&[("a", t(&doubled))]), &field).is_empty()
    );
}

#[test]
fn structural_limits() {
    let random = |n: usize| format!("{{random:{}}}", vec!["a"; n].join("|"));
    assert!(compile_error(&random(TemplateLimits::RANDOM_CHOICES + 1)).is_some());
    assert_eq!(compile_error(&random(TemplateLimits::RANDOM_CHOICES)), None);
    let options: Vec<String> = (0..=TemplateLimits::FIELD_OPTIONS)
        .map(|i| format!("o{i}"))
        .collect();
    assert!(compile_error(&format!("{{select:s|{}}}", options.join("|"))).is_some());
    assert_eq!(
        compile_error(&format!(
            "{{select:s|{}}}",
            options[..options.len() - 1].join("|")
        )),
        None
    );
    let items = (0..=TemplateLimits::EACH_ITEMS)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(has(
        evaluate("{each:{var:l}|{item}}", &vars(&[("l", items)])),
        "limit"
    ));
    // Chained field conditions: a → b → … deeper than the limit is a compile error.
    let n = TemplateLimits::FIELD_CONDITION_DEPTH + 1;
    let chain: String = (0..n)
        .map(|i| {
            if i + 1 < n {
                format!("{{field:f{i}|if={{value:f{}}}}}", i + 1)
            } else {
                format!("{{field:f{i}}}")
            }
        })
        .collect();
    assert!(has(compile_error(&chain), "chained"));
    let ok_chain: String = (0..n - 1)
        .map(|i| {
            if i + 2 < n {
                format!("{{field:f{i}|if={{value:f{}}}}}", i + 1)
            } else {
                format!("{{field:f{i}}}")
            }
        })
        .collect();
    assert_eq!(compile_error(&ok_chain), None);
}

#[test]
fn expression_and_time_limits_hold_on_real_clock() {
    // 100 × 100 nested each = 10,000+ expressions: the expression cap stops it, quickly.
    let items = (0..100)
        .map(|i| i.to_string())
        .collect::<Vec<_>>()
        .join("\n");
    let tpl = TemplateCompiler::compile("{each:{var:l}|{each:{var:l}|{upper:{item}}}}").unwrap();
    let c = vars(&[("l", items)]);
    let start = Instant::now();
    let error = TemplateEngine::evaluate(&tpl, None, &c, MissingFieldBehavior::Fail).err();
    assert!(error.is_some());
    assert!(start.elapsed().as_secs_f64() < 1.0 * slack());
    // Heaviest per-expression work within the caps: case mapping of a 20,000-character value, many times.
    let heavy =
        TemplateCompiler::compile(&"{if:{contains:{upper:{var:v}}|Q}|x}".repeat(400)).unwrap();
    let c = vars(&[("v", "ab".repeat(10_000))]);
    let start = Instant::now();
    let _ = TemplateEngine::evaluate(&heavy, None, &c, MissingFieldBehavior::Fail);
    // The deadline is checked every 32 expressions.
    assert!(start.elapsed().as_secs_f64() < TemplateLimits::EVALUATION_SECONDS + 0.75 * slack());
}

#[test]
fn snippet_depth_limit() {
    let mut sources: HashMap<String, TemplateSnippetSource> = HashMap::new();
    for i in 0..20 {
        let tpl = TemplateCompiler::compile(&format!("{{snippet:/d{}}}", i + 1)).unwrap();
        sources.insert(
            format!("/d{i}"),
            TemplateSnippetSource::Template(tpl.into()),
        );
    }
    sources.insert("/d20".into(), TemplateSnippetSource::Plain("end".into()));
    let c = TemplateContext {
        snippet: Box::new(|s| sources.get(s).cloned()),
        ..ctx()
    };
    let deep = TemplateEngine::evaluate(
        &TemplateCompiler::compile("{snippet:/d0}").unwrap(),
        Some("/top"),
        &c,
        MissingFieldBehavior::Fail,
    )
    .unwrap_err();
    assert!(deep.message.contains(&format!(
        "nested more than {}",
        TemplateLimits::SNIPPET_DEPTH
    )));
}

// MARK: fuzzer

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn int(&mut self, n: usize) -> usize {
        if n == 0 {
            0
        } else {
            (self.next() % n as u64) as usize
        }
    }
    fn chance(&mut self, p: f64) -> bool {
        (self.next() % 10_000) as f64 / 10_000.0 < p
    }
    fn pick<T: Clone>(&mut self, a: &[T]) -> T {
        a[self.int(a.len())].clone()
    }
}

const ATOMS: [&str; 30] = [
    "a",
    "x",
    "1",
    "2.5",
    "-3",
    "",
    " ",
    "/a",
    "/b",
    "/loop",
    "n",
    "f",
    "g",
    "yyyy-MM-dd",
    "+1d",
    "UTC",
    "required",
    "label=L",
    "if={value:f}",
    "default=1",
    "o1",
    "o2",
    "true",
    "\n",
    "é",
    "\u{301}",
    "👩🏽‍💻",
    "\\{",
    "\\|",
    "\\\\",
];

const CORPUS: [&str; 11] = [
    "Hi {var:name|there}",
    "{date:yyyy-MM-dd|+1d|UTC} {time}",
    "{each:{value:l}|- {item}|\n}{multiselect:l|a|b|c}",
    "{field:f|label=Name|required}{select:s|a|b|if={eq:{value:f}|x}}{value:s}",
    "{if:{gt:{number:n}|10}|big|small}",
    "{round:{div:{add:1|2}|3}|2}",
    "{snippet:/a}{clipboard:fallback}{counter:inv|5}{cursor}",
    "{random:a|b|{upper:c}}",
    "{checkbox:c|label=OK}{if:{value:c}|yes}",
    "{datefield:d|2026-01-01}{timefield:t}",
    "{textarea:m}{trim:{lower:{value:m}}}",
];

/// Grammar-aware: mostly well-formed calls with random names, arities and nesting (sometimes past the limits).
/// `budget` bounds the number of nodes, so wide calls can't explode exponentially.
fn generate(r: &mut Rng) -> String {
    let mut budget = 300i64;
    generate_at(r, 0, &mut budget)
}

fn generate_at(r: &mut Rng, depth: usize, budget: &mut i64) -> String {
    let valid: Vec<&str> = testing::FUNCTION_NAMES.to_vec();
    let mut all = valid.clone();
    all.extend(["nope", "Upper", "x1"]);
    let mut out = String::new();
    for _ in 0..1 + r.int(4) {
        *budget -= 1;
        if *budget <= 0 || depth > 20 || r.chance(0.35) {
            out += r.pick(&ATOMS);
            continue;
        }
        let name = if r.chance(0.05) {
            r.pick(&all)
        } else {
            r.pick(&valid)
        };
        let spec = testing::arity(name);
        let arity = match spec {
            Some((min, max, _)) if !r.chance(0.05) => min + r.int((max - min).min(3) + 1),
            _ => {
                if r.chance(0.5) {
                    r.int(130)
                } else {
                    r.int(4)
                }
            }
        };
        if arity == 0 {
            out += &format!("{{{name}}}");
            continue;
        }
        let mut args = Vec::new();
        for i in 0..arity {
            let literal = spec.is_some_and(|(_, _, lits)| lits.contains(&i)) && !r.chance(0.05);
            if literal {
                let choices: &[&str] = if i == 0 {
                    if name == "snippet" {
                        &["/a", "/b", "/loop", "/zz"]
                    } else {
                        &["a", "n", "f", "g", "l"]
                    }
                } else {
                    &["", "2", "yyyy", "+1d", "label=L", "x"]
                };
                args.push(r.pick(choices).to_string());
            } else if r.chance(0.5) || *budget <= 0 {
                args.push(r.pick(&ATOMS).to_string());
            } else {
                args.push(generate_at(r, depth + 1, budget));
            }
        }
        out += &format!("{{{name}:{}}}", args.join("|"));
    }
    out
}

/// Mutations work on Swift Characters (grapheme clusters).
fn mutate(s: &str, r: &mut Rng) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    let mut chars: Vec<String> = s.graphemes(true).map(str::to_string).collect();
    let syntax: Vec<String> = "{}|\\:=\n".chars().map(String::from).collect();
    let replacement: Vec<String> = "{}|\\:x0é".chars().map(String::from).collect();
    for _ in 0..1 + r.int(6) {
        let i = r.int(chars.len() + 1);
        let insert = |chars: &mut Vec<String>, at: usize, text: &str| {
            let new: Vec<String> = text.graphemes(true).map(str::to_string).collect();
            chars.splice(at..at, new);
        };
        match r.int(7) {
            0 => chars.insert(i, r.pick(&syntax)),
            1 => {
                if i < chars.len() {
                    chars.remove(i);
                }
            }
            2 => {
                if i < chars.len() {
                    chars[i] = r.pick(&replacement);
                }
            }
            3 => insert(&mut chars, i, r.pick(&CORPUS)),
            4 => {
                // duplicate a slice
                let j = chars.len().min(i + r.int(40));
                let slice: Vec<String> = chars[i..j].to_vec();
                chars.splice(i..i, slice);
            }
            5 => insert(&mut chars, i, &"\u{301}".repeat(r.int(2_000))), // S-02 bloat
            _ => insert(&mut chars, i, &"{upper:".repeat(r.int(24))),
        }
    }
    chars.concat()
}

fn random_value(field: &TemplateField, r: &mut Rng) -> TemplateFieldValue {
    match r.int(6) {
        0 => t(r.pick(&ATOMS)),
        1 => {
            let n = r.int(5);
            let items = (0..n)
                .map(|_| {
                    if field.options.is_empty() {
                        r.pick(&ATOMS).to_string()
                    } else {
                        r.pick(&field.options)
                    }
                })
                .collect();
            TemplateFieldValue::List(items)
        }
        2 => TemplateFieldValue::Bool(r.chance(0.5)),
        3 => {
            if field.options.is_empty() {
                t(&r.int(1_000).to_string())
            } else {
                TemplateFieldValue::Text(r.pick(&field.options))
            }
        }
        4 => t(&"y".repeat(if r.chance(0.5) { 20_001 } else { 300 })),
        _ => t(&format!("2026-0{}-1{}", 1 + r.int(9), r.int(10))),
    }
}

#[test]
fn fuzz_templates() {
    let total: usize = std::env::var("KEYLOOM_FUZZ")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(1_000);
    let seed: u64 = std::env::var("KEYLOOM_FUZZ_SEED")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(0x4B45_594C_4F4F_4D00);
    let mut r = Rng(seed);
    let mut sources: HashMap<String, TemplateSnippetSource> = HashMap::new();
    sources.insert("/b".into(), TemplateSnippetSource::Plain("b".repeat(5_000)));
    let a =
        TemplateCompiler::compile("{snippet:/b}{snippet:/b}{snippet:/b}{snippet:/b}{snippet:/b}")
            .unwrap();
    sources.insert("/a".into(), TemplateSnippetSource::Template(a.into()));
    let lp = TemplateCompiler::compile("x{snippet:/loop}").unwrap();
    sources.insert("/loop".into(), TemplateSnippetSource::Template(lp.into()));
    let (mut compiled, mut compile_errors, mut evaluated, mut eval_errors, mut interactive) =
        (0, 0, 0, 0, 0);
    let mut slowest = 0.0f64;
    let start = Instant::now();
    for n in 0..total {
        let source = if r.chance(0.6) {
            generate(&mut r)
        } else {
            let base = if r.chance(0.3) {
                generate(&mut r)
            } else {
                r.pick(&CORPUS).to_string()
            };
            mutate(&base, &mut r)
        };
        let case_start = Instant::now();
        let Ok(tpl) = TemplateCompiler::compile(&source) else {
            compile_errors += 1;
            continue;
        };
        compiled += 1;
        assert!(
            chars(&source) <= TemplateLimits::SOURCE_LENGTH
                && utf16(&source) <= TemplateLimits::SOURCE_UTF16
        );
        assert!(
            tpl.fields
                .iter()
                .all(|f| f.options.len() <= TemplateLimits::FIELD_OPTIONS)
        );
        let mut values = HashMap::new();
        for f in &tpl.fields {
            if r.chance(0.8) {
                values.insert(f.name.clone(), random_value(f, &mut r));
            }
        }
        if tpl.is_interactive() {
            interactive += 1;
            let _ = TemplateEngine::visible_fields(&tpl, &values);
            let _ = TemplateEngine::validate_fields(&values, &tpl);
        }
        let counter = Cell::new(0i64);
        let clip = if r.chance(0.1) {
            "c".repeat(50_000)
        } else {
            "clip".to_string()
        };
        let name = "v".repeat(if r.int(3) == 0 { 25_000 } else { 5 });
        let random_seed = r.next();
        let context = TemplateContext {
            variables: HashMap::from([
                ("a".into(), "1".into()),
                ("n".into(), "2".into()),
                ("name".into(), name),
            ]),
            clipboard: Box::new(|| Some(clip.clone())),
            snippet: Box::new(|s| sources.get(s).cloned()),
            counter: Box::new(|_| {
                counter.set(counter.get() + 1);
                Ok(counter.get())
            }),
            field_values: values,
            random_index: Box::new(move |n| (random_seed % n as u64) as usize),
            ..ctx()
        };
        for mode in [
            MissingFieldBehavior::Fail,
            MissingFieldBehavior::Placeholder,
        ] {
            match TemplateEngine::evaluate(&tpl, Some("/top"), &context, mode) {
                Ok(out) => {
                    evaluated += 1;
                    assert!(within_caps(&out.text), "case {n}: output over the caps");
                    if let Some(c) = out.cursor_from_end {
                        assert!(c <= chars(&out.text));
                    }
                }
                Err(_) => eval_errors += 1,
            }
        }
        let elapsed = case_start.elapsed().as_secs_f64();
        slowest = slowest.max(elapsed);
        assert!(
            elapsed < 2.0 * slack(),
            "case {n} took {elapsed} s: {}",
            source.chars().take(200).collect::<String>()
        );
    }
    println!(
        "fuzz_templates: seed {seed}, {total} cases, {compiled} compiled ({interactive} with forms), {compile_errors} rejected at compile, \
         {evaluated} evaluations ok, {eval_errors} evaluation errors, slowest case {slowest:.3} s, total {:.1} s",
        start.elapsed().as_secs_f64()
    );
    assert!(compiled > 0 && compile_errors > 0);
}
