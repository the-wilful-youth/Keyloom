//! Port of macos/Tests/KeyloomMigrationTests/ImporterTests.swift.

use keyloom_core::{Snippet, Trigger};
use keyloom_migration::*;
use keyloom_templates::{
    FieldKind, MissingFieldBehavior, TemplateCompiler, TemplateContext, TemplateEngine,
    TemplateFieldValue,
};
use std::collections::HashMap;

fn plan(text: &str, format: ImportFormat) -> Result<ImportPlan, ImportError> {
    Importer::plan(text.as_bytes(), format)
}

fn shortcuts(p: &ImportPlan) -> Vec<&str> {
    p.snippets.iter().map(|s| s.shortcut.as_str()).collect()
}

fn mac_plist(entries: &[&[(&str, plist::Value)]], binary: bool) -> Vec<u8> {
    let array = plist::Value::Array(
        entries
            .iter()
            .map(|e| {
                plist::Value::Dictionary(
                    e.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(),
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

fn s(v: &str) -> plist::Value {
    plist::Value::String(v.into())
}

// CSV / TSV

#[test]
fn csv_quoting_multiline_and_bom() {
    let csv = "\u{FEFF}Shortcut,Content,Name,Folder\r\n/a,\"Hello, \"\"world\"\"\",A,Work\r\n/b,\"line 1\r\nline 2\",,\n/c,plain,,\n";
    let p = plan(csv, ImportFormat::Csv).unwrap();
    assert_eq!(shortcuts(&p), ["/a", "/b", "/c"]);
    assert_eq!(p.snippets[0].content, "Hello, \"world\"");
    assert_eq!(p.snippets[0].folder.as_deref(), Some("Work"));
    assert_eq!(p.snippets[1].content, "line 1\nline 2");
    assert_eq!(p.snippets[1].name, "/b");
    assert_eq!(p.folders, ["Work"]);
    assert!(p.warnings.is_empty());
}

#[test]
fn csv_columns_and_per_record_rejections() {
    let csv = "shortcut,content,trigger,template,enabled,extra\n/t,Hi {var:x|there},delimiter,yes,0,z\n/bad,{nope},,true,,\n/tr,x,sometimes,,,\n/short,x\na b,x,,,,";
    let p = plan(csv, ImportFormat::Csv).unwrap();
    assert_eq!(p.snippets.len(), 1);
    let t = &p.snippets[0];
    assert!(t.is_template && t.trigger == Trigger::Delimiter && !t.enabled);
    assert_eq!(p.rejected_count(), 4);
    assert!(
        p.warnings
            .iter()
            .any(|w| w.message.contains("ignored column(s): extra"))
    );
    let bad = p
        .warnings
        .iter()
        .find(|w| w.message.starts_with("/bad"))
        .unwrap();
    assert!(
        bad.rejected && bad.line == Some(3) && bad.source.as_deref() == Some("/bad,{nope},,true,,")
    );
}

#[test]
fn csv_malformed_input_throws() {
    for bad in [
        "shortcut,content\n/a,\"open",
        "shortcut,content\n/a,b\"c",
        "shortcut,content\n/a,\"x\"y",
        "name,text\nx,y",
        "shortcut,content,shortcut\n",
        "",
    ] {
        assert!(plan(bad, ImportFormat::Csv).is_err(), "{bad:?}");
    }
}

#[test]
fn csv_limits() {
    let big = format!(
        "shortcut,content\n/a,{}",
        "x".repeat(ImportLimits::MAX_FIELD_LENGTH + 1)
    );
    assert!(plan(&big, ImportFormat::Csv).is_err());
    let many = format!(
        "shortcut,content\n{}",
        "a,b\n".repeat(ImportLimits::MAX_RECORDS + 1)
    );
    assert!(plan(&many, ImportFormat::Csv).is_err());
}

#[test]
fn tsv_and_utf16() {
    let tsv = "shortcut\tcontent\n/a\tcomma, kept\n";
    assert_eq!(
        plan(tsv, ImportFormat::Tsv).unwrap().snippets[0].content,
        "comma, kept"
    );
    let mut data = vec![0xFF, 0xFE];
    data.extend(tsv.encode_utf16().flat_map(u16::to_le_bytes));
    assert_eq!(
        Importer::plan(&data, ImportFormat::Tsv).unwrap().snippets[0].shortcut,
        "/a"
    );
    let mut be = vec![0xFE, 0xFF];
    be.extend(tsv.encode_utf16().flat_map(u16::to_be_bytes));
    assert_eq!(
        Importer::plan(&be, ImportFormat::Tsv).unwrap().snippets[0].shortcut,
        "/a"
    );
}

#[test]
fn csv_round_trip() {
    let mut x = Snippet::new("N, \"q\"", "/x", "a\nb");
    x.description = Some("d".into());
    x.folder = Some("F".into());
    x.is_template = true;
    x.trigger = Trigger::Delimiter;
    x.enabled = false;
    let input = vec![x, Snippet::new("y", "/y", "plain")];
    let p = plan(&DelimitedText::encode(&input, ','), ImportFormat::Csv).unwrap();
    let key = |s: &Snippet| {
        [
            s.shortcut.clone(),
            s.content.clone(),
            s.name.clone(),
            s.folder.clone().unwrap_or_default(),
            s.description.clone().unwrap_or_default(),
        ]
    };
    assert_eq!(
        p.snippets.iter().map(key).collect::<Vec<_>>(),
        input.iter().map(key).collect::<Vec<_>>()
    );
    assert_eq!(
        p.snippets.iter().map(|s| s.is_template).collect::<Vec<_>>(),
        [true, false]
    );
    assert_eq!(
        p.snippets.iter().map(|s| s.enabled).collect::<Vec<_>>(),
        [false, true]
    );
    assert_eq!(
        p.snippets.iter().map(|s| s.trigger).collect::<Vec<_>>(),
        [Trigger::Delimiter, Trigger::Immediate]
    );
    // TSV export too.
    let p = plan(&DelimitedText::encode(&input, '\t'), ImportFormat::Tsv).unwrap();
    assert_eq!(p.snippets[0].name, "N, \"q\"");
}

#[test]
fn conflicts_are_warnings_not_rejections() {
    let p = plan("shortcut,content\n/a,x\n/a,y\n", ImportFormat::Csv).unwrap();
    assert_eq!(p.snippets.len(), 2);
    assert!(
        p.warnings
            .iter()
            .any(|w| w.message.contains("duplicate shortcut") && !w.rejected)
    );
}

// Espanso

#[test]
fn espanso_basic_matches() {
    let yaml = r#"# comment
matches:
  - trigger: ":hi"   # trailing comment
    replace: "Hello\tthere"
  - triggers: [":a", ':b']
    replace: |
      line 1
      line 2
    label: Two lines
  - trigger: brb
    word: true
    replace: >-
      be right
      back
"#;
    let p = plan(yaml, ImportFormat::Espanso).unwrap();
    assert_eq!(shortcuts(&p), [":hi", ":a", ":b", "brb"]);
    assert!(p.snippets[0].content == "Hello\tthere" && !p.snippets[0].is_template);
    assert_eq!(p.snippets[1].content, "line 1\nline 2\n");
    assert_eq!(p.snippets[1].name, "Two lines (:a)");
    assert!(
        p.snippets[3].content == "be right back" && p.snippets[3].trigger == Trigger::Delimiter
    );
    assert!(p.warnings.is_empty());
}

#[test]
fn espanso_list_at_key_indent_and_cursor() {
    let yaml = "matches:\n- trigger: \":link\"\n  replace: \"<a href='{x}'>$|$</a>\"\n";
    let p = plan(yaml, ImportFormat::Espanso).unwrap();
    let s = &p.snippets[0];
    assert!(s.is_template && s.content == "<a href='\\{x\\}'>{cursor}</a>");
    let out = TemplateEngine::evaluate(
        &TemplateCompiler::compile(&s.content).unwrap(),
        None,
        &TemplateContext::default(),
        MissingFieldBehavior::Fail,
    )
    .unwrap();
    assert_eq!(out.text, "<a href='{x}'></a>");
    assert_eq!(out.cursor_from_end, Some(4));
}

#[test]
fn espanso_mappable_variables() {
    let yaml = r#"global_vars:
  - name: who
    type: echo
    params:
      echo: "Ann {x} | y"
matches:
  - trigger: ":d"
    replace: "{{ today }} by {{who}}: {{pick}} {{clip}}"
    vars:
      - name: today
        type: date
        params:
          format: "%Y-%m-%d at %H:%M"
          offset: 86400
          tz: UTC
      - name: pick
        type: random
        params:
          choices:
            - "a|b"
            - c
      - name: clip
        type: clipboard
"#;
    let p = plan(yaml, ImportFormat::Espanso).unwrap();
    assert!(p.warnings.is_empty(), "{:?}", p.warnings);
    let s = &p.snippets[0];
    assert!(s.is_template);
    assert_eq!(
        s.content,
        "{date:yyyy-MM-dd' at 'HH:mm|+24h|UTC} by Ann \\{x\\} | y: {random:a\\|b|c} {clipboard}"
    );
    let ctx = TemplateContext {
        now: chrono::DateTime::from_timestamp(0, 0).unwrap(),
        locale: keyloom_templates::Locale::new("en_US_POSIX"),
        time_zone: chrono_tz::UTC,
        clipboard: Box::new(|| Some("C".into())),
        random_index: Box::new(|_| 0),
        ..Default::default()
    };
    let out = TemplateEngine::evaluate(
        &TemplateCompiler::compile(&s.content).unwrap(),
        None,
        &ctx,
        MissingFieldBehavior::Fail,
    )
    .unwrap();
    assert_eq!(out.text, "1970-01-02 at 00:00 by Ann {x} | y: a|b C");
}

#[test]
fn espanso_day_offset_stays_exact_across_daylight_saving() {
    let yaml = "matches:\n  - trigger: \":t\"\n    replace: \"{{t}}\"\n    vars:\n      - name: t\n        type: date\n        params:\n          format: \"%H\"\n          offset: 86400\n          tz: America/New_York\n";
    let p = plan(yaml, ImportFormat::Espanso).unwrap();
    let s = &p.snippets[0];
    assert_eq!(s.content, "{date:HH|+24h|America/New_York}");
    // 2026-03-07 12:00 EST + 86400 s is 13:00 EDT on the 8th (clocks went forward), as Espanso computes it.
    let ctx = TemplateContext {
        now: chrono::DateTime::from_timestamp(1_772_902_800, 0).unwrap(),
        locale: keyloom_templates::Locale::new("en_US_POSIX"),
        ..Default::default()
    };
    let out = TemplateEngine::evaluate(
        &TemplateCompiler::compile(&s.content).unwrap(),
        None,
        &ctx,
        MissingFieldBehavior::Fail,
    )
    .unwrap();
    assert_eq!(out.text, "13");
}

#[test]
fn espanso_unmappable_variables_are_preserved_and_warned() {
    let yaml = r#"matches:
  - trigger: ":ip"
    replace: "IP {{ip}}"
    vars:
      - name: ip
        type: shell
        params:
          cmd: "curl https://example.com"
  - trigger: ":f"
    replace: "Hi {{form1.name}}"
  - trigger: ":e"
    replace: "{{d}}"
    vars:
      - name: d
        type: date
        params:
          format: "%e %Q"
"#;
    let p = plan(yaml, ImportFormat::Espanso).unwrap();
    let contents: Vec<_> = p.snippets.iter().map(|s| s.content.as_str()).collect();
    assert_eq!(contents, ["IP {{ip}}", "Hi {{form1.name}}", "{{d}}"]);
    assert!(p.snippets.iter().all(|s| !s.is_template));
    let w: Vec<_> = p
        .warnings
        .iter()
        .filter(|w| w.message.contains("plain text"))
        .collect();
    assert!(w.len() == 3 && w.iter().all(|w| !w.rejected));
    assert!(
        w[0].source
            .as_deref()
            .unwrap()
            .contains("curl https://example.com")
    );
    assert_eq!(w[0].line, Some(2));
}

#[test]
fn espanso_unsupported_matches_and_keys() {
    let yaml = r#"matches:
  - regex: "(?P<n>\\d+)x"
    replace: "{{n}}"
  - trigger: ":img"
    image_path: "/tmp/x.png"
  - trigger: ":pc"
    replace: hello
    propagate_case: true
imports:
  - other.yml
"#;
    let p = plan(yaml, ImportFormat::Espanso).unwrap();
    assert_eq!(shortcuts(&p), [":pc"]);
    assert_eq!(p.rejected_count(), 2);
    assert!(
        p.warnings
            .iter()
            .any(|w| w.message.contains("propagate_case"))
    );
    assert!(p.warnings.iter().any(|w| w.message.contains("imports")));
}

#[test]
fn yaml_subset_rejects_what_it_does_not_support() {
    for bad in [
        "matches:\n  - trigger: &a x",
        "matches:\n  - trigger: *a",
        "matches: {a: b}",
        "matches:\n\t- trigger: x",
        "matches:\n  - trigger: \"open",
        "matches:\n  - trigger: x\n    replace: a\n      b",
        "a: 1\na: 2",
        "matches:\n  - trigger: x\n---\nmatches: []",
        "matches:\n  - trigger: x\n    replace: |2\n      y",
    ] {
        assert!(plan(bad, ImportFormat::Espanso).is_err(), "{bad:?}");
    }
    let deep = (0..40)
        .map(|n| format!("{}k{n}:", "  ".repeat(n)))
        .collect::<Vec<_>>()
        .join("\n")
        + " x";
    assert!(plan(&deep, ImportFormat::Espanso).is_err());
}

// macOS Text Replacements

#[test]
fn macos_plist() {
    let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
    <dict><key>phrase</key><string>On my way!</string><key>shortcut</key><string>omw</string></dict>
    <dict><key>phrase</key><string>missing shortcut</string></dict>
</array>
</plist>"#;
    assert_eq!(
        ImportFormat::detect(xml.as_bytes(), None).unwrap(),
        ImportFormat::Macos
    );
    let p = plan(xml, ImportFormat::Macos).unwrap();
    assert_eq!(shortcuts(&p), ["omw"]);
    assert!(p.snippets[0].content == "On my way!" && p.snippets[0].trigger == Trigger::Delimiter);
    assert_eq!(p.rejected_count(), 1);
    let binary = mac_plist(&[&[("shortcut", s("x1")), ("phrase", s("y"))]], true);
    assert_eq!(
        ImportFormat::detect(&binary, Some("dat")).unwrap(),
        ImportFormat::Macos
    );
    assert_eq!(
        Importer::plan(&binary, ImportFormat::Macos)
            .unwrap()
            .snippets
            .len(),
        1
    );
    assert!(
        plan(
            "<plist version=\"1.0\"><dict/></plist>",
            ImportFormat::Macos
        )
        .is_err()
    );
}

// Keyloom, Text Blaze, detection

#[test]
fn keyloom_archive_and_detection() {
    let json = r#"{"format":"keyloom","version":1,"folders":["Empty"],"snippets":[{"shortcut":"/j","content":"json","folder":"F"}]}"#;
    assert_eq!(
        ImportFormat::detect(json.as_bytes(), None).unwrap(),
        ImportFormat::Keyloom
    );
    let p = plan(json, ImportFormat::Keyloom).unwrap();
    assert!(shortcuts(&p) == ["/j"] && p.folders == ["Empty", "F"]);
    assert!(plan("nope", ImportFormat::Keyloom).is_err());
    assert_eq!(
        ImportFormat::detect(b"matches:\n", None).unwrap(),
        ImportFormat::Espanso
    );
    assert_eq!(
        ImportFormat::detect(b"", Some("CSV")).unwrap(),
        ImportFormat::Csv
    );
    assert!(ImportFormat::detect(b"hello", Some("txt")).is_err());
}

#[test]
fn keyloom_archive_carries_variables_and_counters() {
    let json = r#"{"format":"keyloom","version":2,"snippets":[],"variables":{"n":"1"},"counters":{"c":3}}"#;
    let p = plan(json, ImportFormat::Keyloom).unwrap();
    assert_eq!(p.variables.get("n").map(String::as_str), Some("1"));
    assert_eq!(p.counters.get("c"), Some(&3));
}

#[test]
fn text_blaze_exports_detect_and_import_plain_text() {
    let json = r#"{
      "version": 7,
      "folders": [
        {
          "name": "Work",
          "info": "",
          "app": "TEXT",
          "snippets": [
            { "name": "Greeting", "shortcut": "/hi", "type": "text", "text": "Hello!", "html": "Hello!" },
            { "name": "Link", "shortcut": "/site", "type": "html", "text": "https://example.com", "html": "<a href=\"https://example.com\">https://example.com</a>" },
            { "name": "", "shortcut": "/emptyname", "type": "text", "text": "ok", "html": "ok" },
            { "name": "Broken", "shortcut": "/bad" }
          ]
        }
      ]
    }"#;
    assert_eq!(
        ImportFormat::detect(json.as_bytes(), Some("json")).unwrap(),
        ImportFormat::Textblaze
    );
    assert_eq!(
        ImportFormat::detect(json.as_bytes(), None).unwrap(),
        ImportFormat::Textblaze
    );
    let p = plan(json, ImportFormat::Textblaze).unwrap();
    assert_eq!(p.folders, ["Work"]);
    assert_eq!(shortcuts(&p), ["/hi", "/site", "/emptyname"]);
    let names: Vec<&str> = p.snippets.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["Greeting", "Link", "/emptyname"]);
    assert!(
        p.snippets
            .iter()
            .all(|s| s.folder.as_deref() == Some("Work"))
    );
    assert_eq!(p.snippets[1].content, "https://example.com");
    assert!(
        p.warnings
            .iter()
            .any(|w| !w.rejected && w.message.contains("HTML formatting stripped"))
    );
    assert_eq!(p.rejected_count(), 1);
    assert!(plan("{}", ImportFormat::Textblaze).is_err());
}

#[test]
fn oversized_data_is_rejected() {
    let data = vec![0u8; ImportLimits::MAX_BYTES as usize + 1];
    assert_eq!(
        Importer::plan(&data, ImportFormat::Csv).unwrap_err(),
        ImportError::new("file is larger than 50 MB")
    );
}

#[test]
fn format_raw_values() {
    for f in ImportFormat::ALL {
        assert_eq!(ImportFormat::from_raw(f.as_str()), Some(f));
    }
    assert_eq!(ImportFormat::from_raw("nope"), None);
}

// Espanso forms

#[test]
fn espanso_forms_map_to_fields() {
    let yaml = r#"matches:
  - trigger: ":greet"
    form: |
      Hey [[name]], {ok}
      [[text]] -- [[name]]
      [[pick]] [[many]]
    form_fields:
      text:
        multiline: true
        default: "Happy birthday"
      pick:
        type: choice
        values:
          - First
          - "a|b"
        default: First
      many:
        type: list
        values: |
          One
          Two
  - trigger: ":sep"
    form: "[[x]]"
    form_fields:
      x:
        type: list
        separator: "-"
        values: [a, b]
  - trigger: ":plain"
    form: "no fields here {x}"
"#;
    let p = plan(yaml, ImportFormat::Espanso).unwrap();
    assert_eq!(shortcuts(&p), [":greet", ":plain"]);
    let s = &p.snippets[0];
    assert!(s.is_template);
    assert_eq!(
        s.content,
        "Hey {field:name}, \\{ok\\}\n{textarea:text|Happy birthday} -- {value:name}\n{select:pick|First|a\\|b|default=First} {multiselect:many|One|Two}\n"
    );
    let t = TemplateCompiler::compile(&s.content).unwrap();
    assert_eq!(
        t.fields.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(),
        ["name", "text", "pick", "many"]
    );
    assert_eq!(
        t.fields.iter().map(|f| f.kind).collect::<Vec<_>>(),
        [
            FieldKind::Text,
            FieldKind::Multiline,
            FieldKind::Select,
            FieldKind::Multiselect
        ]
    );
    let ctx = TemplateContext {
        field_values: HashMap::from([
            ("name".to_string(), TemplateFieldValue::Text("Ann".into())),
            (
                "many".to_string(),
                TemplateFieldValue::List(vec!["One".into(), "Two".into()]),
            ),
        ]),
        ..Default::default()
    };
    let out = TemplateEngine::evaluate(&t, None, &ctx, MissingFieldBehavior::Fail).unwrap();
    assert_eq!(
        out.text,
        "Hey Ann, {ok}\nHappy birthday -- Ann\nFirst One, Two\n"
    );
    assert!(p.snippets[1].content == "no fields here {x}" && !p.snippets[1].is_template);
    assert!(
        p.warnings
            .iter()
            .any(|w| w.rejected && w.message.contains("separator"))
    );
}

// macOS Text Replacements: real export (Phase 10)

/// Byte-for-byte copy of the maintainer's dummy export (macOS 27.3, Finder file "property list.plist", 314 bytes).
const REAL_MACOS_EXPORT: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<array>\n\t<dict>\n\t\t<key>phrase</key>\n\t\t<string>Keyloom test phrase</string>\n\t\t<key>shortcut</key>\n\t\t<string>kltest</string>\n\t</dict>\n</array>\n</plist>\n";

#[test]
fn macos_real_export_imports_exactly() {
    let data = REAL_MACOS_EXPORT.as_bytes();
    assert_eq!(data.len(), 314);
    assert_eq!(
        ImportFormat::detect(data, Some("plist")).unwrap(),
        ImportFormat::Macos
    );
    assert_eq!(
        ImportFormat::detect(data, None).unwrap(),
        ImportFormat::Macos
    );
    let p = Importer::plan(data, ImportFormat::Macos).unwrap();
    assert!(p.warnings.is_empty() && p.snippets.len() == 1);
    let snip = &p.snippets[0];
    assert!(snip.shortcut == "kltest" && snip.name == "kltest");
    assert_eq!(snip.content.as_bytes(), b"Keyloom test phrase");
    assert!(
        snip.trigger == Trigger::Delimiter
            && !snip.is_template
            && snip.enabled
            && snip.folder.is_none()
    );
    // The same entry as a binary plist imports identically.
    let binary = mac_plist(
        &[&[
            ("phrase", s("Keyloom test phrase")),
            ("shortcut", s("kltest")),
        ]],
        true,
    );
    assert_eq!(
        ImportFormat::detect(&binary, Some("plist")).unwrap(),
        ImportFormat::Macos
    );
    let b = Importer::plan(&binary, ImportFormat::Macos).unwrap();
    assert!(
        b.warnings.is_empty()
            && shortcuts(&b) == ["kltest"]
            && b.snippets[0].content == snip.content
    );
}

#[test]
fn macos_malformed_files() {
    let bad = [
        "not a plist at all".to_string(),
        REAL_MACOS_EXPORT[..200].to_string(),
        "<plist version=\"1.0\"><dict><key>phrase</key><string>x</string></dict></plist>"
            .to_string(),
        "<plist version=\"1.0\"><string>x</string></plist>".to_string(),
    ];
    for b in &bad {
        assert!(
            Importer::plan(b.as_bytes(), ImportFormat::Macos).is_err(),
            "{b}"
        );
    }
    let empty = Importer::plan(&mac_plist(&[], false), ImportFormat::Macos).unwrap();
    assert!(empty.snippets.is_empty() && empty.warnings.is_empty());
    let date = plist::Value::Date(std::time::SystemTime::UNIX_EPOCH.into());
    let entries: &[&[(&str, plist::Value)]] = &[
        &[("phrase", s("no shortcut"))],
        &[("shortcut", s("nophrase"))],
        &[
            ("shortcut", plist::Value::Integer(5.into())),
            ("phrase", s("x")),
        ],
        &[
            ("shortcut", s("num")),
            ("phrase", plist::Value::Integer(42.into())),
        ],
        &[("shortcut", s("d")), ("phrase", date)],
        &[("shortcut", s("ok")), ("phrase", s("fine"))],
    ];
    let p = Importer::plan(&mac_plist(entries, false), ImportFormat::Macos).unwrap();
    assert!(shortcuts(&p) == ["ok"] && p.rejected_count() == 5);
}

#[test]
fn macos_duplicates_are_reported_not_merged() {
    let data = mac_plist(
        &[
            &[("shortcut", s("dup")), ("phrase", s("one"))],
            &[("shortcut", s("dup")), ("phrase", s("two"))],
        ],
        false,
    );
    let p = Importer::plan(&data, ImportFormat::Macos).unwrap();
    // Both kept unchanged in the plan; the conflict is a warning and the store's all-or-nothing import refuses it.
    assert_eq!(
        p.snippets
            .iter()
            .map(|s| s.content.as_str())
            .collect::<Vec<_>>(),
        ["one", "two"]
    );
    assert!(
        p.warnings
            .iter()
            .any(|w| w.message.starts_with("conflict:"))
    );
}

#[test]
fn macos_phrases_are_preserved_exactly() {
    let phrases = [
        "Café ☕️ 👩🏽‍💻",
        "e\u{0301}\u{0302} combining",
        "שלום עולם \u{202B}rtl\u{202C}",
        "line 1\nline 2",
        "crlf 1\r\ncrlf 2\r\n",
        "Hi {clipboard} {{name}} \\{x}",
        "  spaced  ",
    ];
    let names: Vec<String> = (0..phrases.len()).map(|i| format!("p{i}")).collect();
    let entries: Vec<Vec<(&str, plist::Value)>> = phrases
        .iter()
        .zip(&names)
        .map(|(p, n)| vec![("shortcut", s(n)), ("phrase", s(p))])
        .collect();
    let refs: Vec<&[(&str, plist::Value)]> = entries.iter().map(Vec::as_slice).collect();
    for binary in [false, true] {
        let p = Importer::plan(&mac_plist(&refs, binary), ImportFormat::Macos).unwrap();
        assert_eq!(p.rejected_count(), 0);
        assert_eq!(
            p.snippets
                .iter()
                .map(|s| s.content.as_bytes())
                .collect::<Vec<_>>(),
            phrases.map(str::as_bytes)
        );
        assert!(p.snippets.iter().all(|s| !s.is_template));
    }
}

#[test]
fn macos_shortcut_with_spaces_is_rejected_with_warning() {
    let data = mac_plist(
        &[
            &[("shortcut", s("on my way")), ("phrase", s("x"))],
            &[("shortcut", s("omw")), ("phrase", s("On my way!"))],
        ],
        false,
    );
    let p = Importer::plan(&data, ImportFormat::Macos).unwrap();
    assert_eq!(shortcuts(&p), ["omw"]);
    let w = p.warnings.iter().find(|w| w.rejected).unwrap();
    assert!(
        w.message.starts_with("on my way") && w.source.as_deref().unwrap().contains("phrase: x")
    );
}

#[test]
fn warning_description() {
    let w = ImportWarning {
        record: Some(2),
        line: Some(5),
        message: "m".into(),
        source: None,
        rejected: true,
    };
    assert_eq!(w.to_string(), "line 5, record 2: skipped: m");
    assert_eq!(ImportWarning::new("x").to_string(), "x");
}
