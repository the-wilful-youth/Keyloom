//! Port of macos/Tests/KeyloomMigrationTests/ImportFuzzTests.swift: malformed, truncated and oversized imports for
//! every adapter. Each case must either fail with ImportError (nothing in the plan) or yield only snippets that pass
//! the snippet rules and template compilation, in bounded time. `KEYLOOM_FUZZ_IMPORT=<n>` raises the per-adapter
//! mutation count (default 300).

use keyloom_core::rules;
use keyloom_migration::*;
use keyloom_templates::TemplateCompiler;
use std::time::Instant;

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
}

fn plist_bytes(entries: &[(&str, &str)], binary: bool) -> Vec<u8> {
    let array = plist::Value::Array(
        entries
            .iter()
            .map(|(k, v)| {
                plist::Value::Dictionary(
                    [
                        ("shortcut".to_string(), plist::Value::String(k.to_string())),
                        ("phrase".to_string(), plist::Value::String(v.to_string())),
                    ]
                    .into_iter()
                    .collect(),
                )
            })
            .collect(),
    );
    let mut out = Vec::new();
    if binary {
        array.to_writer_binary(&mut out)
    } else {
        array.to_writer_xml(&mut out)
    }
    .unwrap();
    out
}

fn seeds() -> Vec<(ImportFormat, Vec<u8>)> {
    let csv = "shortcut,content,name,folder,template\r\n/a,\"Hello, \"\"x\"\"\r\nline\",A,Work,no\r\n/t,{upper:{var:n|x}},T,,yes\r\n";
    let yaml = r#"global_vars:
  - name: g
    type: echo
    params:
      echo: hi
matches:
  - trigger: ":a"
    replace: "Hello {{g}}"
  - triggers: [":b", ":c"]
    replace: |
      multi
      line
    word: true
  - trigger: ":f"
    form: "Hi [[name]]"
    form_fields:
      name:
        default: x"#;
    let json = r#"{"format":"keyloom","version":2,"folders":["F"],"snippets":[{"shortcut":"/j","content":"{date}","isTemplate":true,"folder":"F"}],"variables":{"n":"1"},"counters":{"c":3}}"#;
    vec![
        (ImportFormat::Csv, csv.as_bytes().to_vec()),
        (ImportFormat::Tsv, csv.replace(',', "\t").into_bytes()),
        (ImportFormat::Espanso, yaml.as_bytes().to_vec()),
        (
            ImportFormat::Macos,
            plist_bytes(&[("omw", "On my way!"), ("x1", "y")], false),
        ),
        (
            ImportFormat::Macos,
            plist_bytes(&[("omw", "On my way!")], true),
        ),
        (ImportFormat::Keyloom, json.as_bytes().to_vec()),
    ]
}

fn mutate(d: &[u8], r: &mut Rng) -> Vec<u8> {
    let mut b = d.to_vec();
    let mut interesting: Vec<u8> = b"\",\t\n\r{}[]:|-#'\\<>/ ".to_vec();
    interesting.extend([0, 0xFF, 0xC3, 0xA9, 0xCC, 0x81]);
    for _ in 0..(1 + r.int(8)) {
        let i = r.int(b.len() + 1);
        match r.int(6) {
            0 => b.insert(i, interesting[r.int(interesting.len())]),
            1 => {
                if i < b.len() {
                    b.remove(i);
                }
            }
            2 => {
                if i < b.len() {
                    b[i] ^= 1 << r.int(8);
                }
            }
            3 => b.truncate(i),
            4 => {
                let j = b.len().min(i + r.int(64));
                let copy = b[i..j].to_vec();
                b.splice(i..i, copy);
            }
            _ => {
                if i < b.len() {
                    b[i] = interesting[r.int(interesting.len())];
                }
            }
        }
    }
    b
}

/// The adapter's contract: an error, or a plan in which every snippet is valid.
fn check(data: &[u8], format: ImportFormat) {
    let start = Instant::now();
    if let Ok(plan) = Importer::plan(data, format) {
        for s in &plan.snippets {
            assert!(
                rules::validate(s).is_ok(),
                "invalid snippet in plan: {}",
                s.shortcut
            );
            if s.is_template {
                assert!(TemplateCompiler::compile(&s.content).is_ok());
            }
        }
        assert!(plan.snippets.len() <= ImportLimits::MAX_RECORDS);
    }
    let secs = start.elapsed().as_secs_f64();
    assert!(secs < 5.0, "{format} case took {secs} s");
}

#[test]
fn fuzz_import_adapters() {
    let n: usize = std::env::var("KEYLOOM_FUZZ_IMPORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(300);
    let mut r = Rng(0x494D_504F_5254);
    for (format, seed) in seeds() {
        for cut in (0..=seed.len()).step_by((seed.len() / 64).max(1)) {
            check(&seed[..cut], format);
        }
        let mut current = seed.clone();
        for i in 0..n {
            current = if i % 20 == 0 {
                seed.clone()
            } else {
                mutate(&current, &mut r)
            };
            check(&current, format);
        }
    }
}

#[test]
fn huge_and_degenerate_imports_are_bounded() {
    let deep = 100_000;
    // Nesting past the parsers' limits: errors, never a stack overflow.
    let plist = format!(
        "<plist version=\"1.0\">{}{}</plist>",
        "<array>".repeat(deep),
        "</array>".repeat(deep)
    );
    check(plist.as_bytes(), ImportFormat::Macos);
    let json = format!(
        "{{\"format\":\"keyloom\",\"version\":1,\"x\":{}{},\"snippets\":[]}}",
        "[".repeat(deep),
        "]".repeat(deep)
    );
    check(json.as_bytes(), ImportFormat::Keyloom);
    let yaml_deep = "matches:\n".to_string()
        + &(0..200)
            .map(|n| format!("{}k{n}:", "  ".repeat(n + 1)))
            .collect::<Vec<_>>()
            .join("\n");
    assert!(Importer::plan(yaml_deep.as_bytes(), ImportFormat::Espanso).is_err());
    let flow_deep = format!(
        "matches:\n  - trigger: x\n    replace: {}x\n",
        "- ".repeat(5_000)
    );
    check(flow_deep.as_bytes(), ImportFormat::Espanso);
    // Width and length limits.
    let wide = format!("shortcut,content,{}\n", vec!["c"; 300].join(","));
    assert!(Importer::plan(wide.as_bytes(), ImportFormat::Csv).is_err());
    let long = format!(
        "matches:\n  - trigger: \"{}\"\n",
        "x".repeat(ImportLimits::MAX_LINE_LENGTH + 1)
    );
    assert!(Importer::plan(long.as_bytes(), ImportFormat::Espanso).is_err());
    // One grapheme of 300,000 combining marks in a CSV field: bounded, and the snippet limit (UTF-16) rejects it.
    let marks = format!("e{}", "\u{0301}".repeat(300_000));
    let p = Importer::plan(
        format!("shortcut,content\n/z,{marks}\n").as_bytes(),
        ImportFormat::Csv,
    )
    .unwrap();
    assert!(p.snippets.is_empty() && p.rejected_count() == 1);
    // Many records: 100,001 rows is over the limit.
    let many = format!(
        "shortcut,content\n{}",
        "/a,b\n".repeat(ImportLimits::MAX_RECORDS + 1)
    );
    assert!(Importer::plan(many.as_bytes(), ImportFormat::Csv).is_err());
    // Invalid encodings.
    assert!(Importer::plan(&[0x73, 0x68, 0xFF, 0xFE, 0x0A], ImportFormat::Csv).is_err());
    assert!(Importer::plan(&[0xFF, 0xFE, 0x00, 0xD8], ImportFormat::Tsv).is_err());
}

#[test]
fn invalid_records_are_never_half_imported() {
    // A plan never contains a record that failed validation; the CLI refuses the whole import while any were skipped.
    let csv = "shortcut,content,template\n/ok,fine,no\n/bad,{nope},yes\n,empty shortcut,no\n";
    let p = Importer::plan(csv.as_bytes(), ImportFormat::Csv).unwrap();
    assert!(p.snippets.iter().map(|s| s.shortcut.as_str()).eq(["/ok"]) && p.rejected_count() == 2);
}
