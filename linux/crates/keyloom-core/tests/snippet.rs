//! Port of SnippetTests.swift and ShortcutIndexTests.swift.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::Instant;

use keyloom_core::model::iso8601;
use keyloom_core::*;
use keyloom_core::{rules, unicode_chunks};

const IMM: Trigger = Trigger::Immediate;
const DEL: Trigger = Trigger::Delimiter;

fn typed(s: &str) -> TypingBuffer {
    let mut b = TypingBuffer::new(66);
    for c in keyloom_core::text::characters(s) {
        b.append(c);
    }
    b
}

fn m(shortcut: &str, expansion: &str, delete_count: usize, trailing: &str) -> Match {
    Match {
        shortcut: shortcut.into(),
        expansion: expansion.into(),
        delete_count,
        trailing: trailing.into(),
        is_template: false,
    }
}

#[test]
fn delimiter_trigger_needs_delimiter_and_boundary() {
    let idx = ShortcutIndex::new([Entry::new("brb", "be right back", DEL)]);
    assert_eq!(idx.find_match(&typed("brb")), None);
    assert_eq!(
        idx.find_match(&typed("ok brb ")),
        Some(m("brb", "be right back", 4, " "))
    );
    assert_eq!(idx.find_match(&typed("brb,")).unwrap().trailing, ",");
    assert_eq!(idx.find_match(&typed("xbrb ")), None);
    assert_eq!(idx.find_match(&typed("brbx ")), None);
}

#[test]
fn immediate_wins_over_delimiter_on_same_keystroke() {
    let idx = ShortcutIndex::new([Entry::new("x.", "imm", IMM), Entry::new("x", "del", DEL)]);
    assert_eq!(idx.find_match(&typed("x.")).unwrap().expansion, "imm");
}

#[test]
fn multiline_and_emoji_bodies_are_kept_verbatim() {
    let body = "Line 1\nLine 2\n\tindented 👩🏽‍💻";
    let idx = ShortcutIndex::from_pairs([(";sig", body)]);
    assert_eq!(idx.find_match(&typed(";sig")).unwrap().expansion, body);
    assert_eq!(unicode_chunks(body, 20).concat(), body);
}

#[test]
fn duplicate_index_entries_are_rejected_deterministically() {
    let idx = ShortcutIndex::new([
        Entry::new("/a", "first", IMM),
        Entry::new("/a", "second", DEL),
    ]);
    assert_eq!(idx.count(), 1);
    assert_eq!(idx.rejected, vec!["/a"]);
    assert_eq!(idx.find_match(&typed("/a")).unwrap().expansion, "first");
}

#[test]
fn validation_limits() {
    let ok = Snippet::new("n", "/ok", "c");
    rules::validate(&ok).unwrap();
    let mut s = ok.clone();
    s.content = String::new();
    assert!(rules::validate(&s).is_err());
    s = ok.clone();
    s.content = "x".repeat(rules::MAX_CONTENT_LENGTH + 1);
    assert_eq!(
        rules::validate(&s).unwrap_err().0,
        "content is longer than 20000 characters"
    );
    s = ok.clone();
    s.shortcut = "has space".into();
    assert_eq!(
        rules::validate(&s).unwrap_err().0,
        "shortcut contains whitespace or control characters"
    );
    s = ok.clone();
    s.name = "  ".into();
    assert_eq!(rules::validate(&s).unwrap_err().0, "name is empty");
    s = ok.clone();
    s.content = "é".repeat(rules::MAX_CONTENT_LENGTH); // limit counts characters, not bytes
    rules::validate(&s).unwrap();
    s = ok.clone();
    s.revision = 0;
    assert_eq!(rules::validate(&s).unwrap_err().0, "revision must be ≥ 1");
}

#[test]
fn conflict_detection() {
    let c = rules::conflicts(
        &[("/email", IMM), ("/e", IMM), ("mail", IMM), ("/em", DEL)],
        None,
    );
    assert!(c.iter().any(|c| c.shortcut == "/e" && c.other == "/email"));
    assert!(!c.iter().any(|c| c.shortcut == "mail"));
    assert!(!c.iter().any(|c| c.shortcut == "/em"));
    let d = rules::conflicts(&[("brb", DEL), ("rb", IMM), ("b", DEL)], None);
    assert_eq!(
        d.iter().map(|c| c.shortcut.as_str()).collect::<Vec<_>>(),
        ["rb"]
    );
    assert_eq!(d[0].other, "brb");
    assert_eq!(
        d[0].to_string(),
        "rb conflicts with brb: rb expands while typing brb, so brb can never be typed"
    );
    let dup = rules::conflicts(&[("/a", IMM), ("/a", DEL)], None);
    assert_eq!(
        dup.iter().map(|c| c.reason.as_str()).collect::<Vec<_>>(),
        ["duplicate shortcut"]
    );
    let focus: HashSet<String> = ["/x".to_string()].into();
    assert!(
        rules::conflicts(&[("/email", IMM), ("/e", IMM), ("/x", IMM)], Some(&focus)).is_empty()
    );
}

#[test]
fn archive_round_trip_and_lenient_decode() {
    let mut s = Snippet::new("Sig", ";sig", "a\nb ☕️");
    s.folder = Some("Work".into());
    s.trigger = DEL;
    let back = SnippetArchive::decode(&SnippetArchive::new(vec![s.clone()]).encode())
        .unwrap()
        .snippets[0]
        .clone();
    assert!(
        back.id == s.id
            && back.content == s.content
            && back.trigger == DEL
            && back.folder.as_deref() == Some("Work")
    );
    let minimal = SnippetArchive::decode(
        br#"{"format":"keyloom","version":1,"snippets":[{"shortcut":"/m","content":"x"}]}"#,
    )
    .unwrap();
    assert!(
        minimal.snippets[0].name == "/m"
            && minimal.snippets[0].enabled
            && minimal.snippets[0].revision == 1
    );
    assert!(SnippetArchive::decode(br#"{"format":"other","version":1,"snippets":[]}"#).is_err());
    assert!(SnippetArchive::decode(br#"{"format":"keyloom","version":99,"snippets":[]}"#).is_err());
    assert!(SnippetArchive::decode(b"not json").is_err());
}

#[test]
fn archive_v2_carries_variables_counters_and_metadata_and_still_reads_v1() {
    let mut a = SnippetArchive::new(vec![Snippet::new("A", "/a", "x")]);
    a.folders = Some(vec!["Work".into()]);
    a.variables = Some(BTreeMap::from([("name".to_string(), "Anu".to_string())]));
    a.counters = Some(BTreeMap::from([("invoice".to_string(), 7)]));
    let meta = ArchiveMetadata {
        exported_at: Some(iso8601::parse("2023-11-14T22:13:20Z").unwrap()),
        generator: Some("Keyloom".into()),
        selective: Some(true),
    };
    a.metadata = Some(meta.clone());
    assert!(a.version == 2 && SnippetArchive::CURRENT_VERSION == 2);
    let back = SnippetArchive::decode(&a.encode()).unwrap();
    assert_eq!(back.variables, a.variables);
    assert_eq!(back.counters, a.counters);
    assert_eq!(back.folders, a.folders);
    assert_eq!(back.metadata, Some(meta));
    let v1 = SnippetArchive::decode(
        br#"{"format":"keyloom","version":1,"snippets":[{"shortcut":"/m","content":"x"}],"folders":["F"]}"#,
    )
    .unwrap();
    assert!(
        v1.version == 1 && v1.variables.is_none() && v1.counters.is_none() && v1.metadata.is_none()
    );
    assert_eq!(v1.folders, Some(vec!["F".to_string()]));
    assert!(SnippetArchive::new(vec![]).variables.is_none());
    assert!(SnippetArchive::decode(br#"{"format":"keyloom","version":3,"snippets":[]}"#).is_err());
    assert!(SnippetArchive::decode(br#"{"format":"keyloom","version":0,"snippets":[]}"#).is_err());
}

#[test]
fn validation_caps_utf16_units_as_well_as_characters() {
    let flood = format!("a{}", "\u{0301}".repeat(rules::MAX_CONTENT_UTF16)); // one grapheme cluster
    assert_eq!(
        rules::validate(&Snippet::new("n", "/z", flood))
            .unwrap_err()
            .0,
        "content is longer than 80000 UTF-16 code units"
    );
    let name = format!("n{}", "\u{0301}".repeat(rules::MAX_NAME_UTF16));
    assert!(rules::validate(&Snippet::new(name, "/z", "x")).is_err());
    assert!(
        rules::folder_name_problem(&format!("f{}", "\u{0301}".repeat(rules::MAX_FOLDER_UTF16)))
            .is_some()
    );
    assert!(
        rules::validate(&Snippet::new(
            "n",
            "/z",
            "é".repeat(rules::MAX_CONTENT_LENGTH)
        ))
        .is_ok()
    );
}

#[test]
fn folder_name_and_shortcut_problems() {
    assert_eq!(
        rules::folder_name_problem("  ").as_deref(),
        Some("folder name is empty")
    );
    assert_eq!(rules::folder_name_problem(" Work ").as_deref(), None);
    assert_eq!(
        rules::folder_name_problem("a\u{7}b").as_deref(),
        Some("folder name contains control characters")
    );
    assert_eq!(
        rules::shortcut_problem("").as_deref(),
        Some("shortcut is empty")
    );
    assert_eq!(
        rules::shortcut_problem(&"a".repeat(65)).as_deref(),
        Some("shortcut is longer than 64 characters")
    );
    assert_eq!(rules::shortcut_problem(&"👩🏽‍💻".repeat(64)), None); // characters, not scalars
    assert!(rules::shortcut_problem("a\u{A0}b").is_some()); // no-break space is whitespace
    assert!(
        rules::is_delimiter(" ")
            && rules::is_delimiter(",")
            && rules::is_delimiter("¿")
            && rules::is_delimiter("\t")
    );
    assert!(!rules::is_delimiter("\n") && !rules::is_delimiter("a") && !rules::is_delimiter("+"));
}

// ShortcutIndexTests.swift

fn typed_cap(s: &str, capacity: usize) -> TypingBuffer {
    let mut b = TypingBuffer::new(capacity);
    for c in keyloom_core::text::characters(s) {
        b.append(c);
    }
    b
}

#[test]
fn matches_suffix() {
    let idx = ShortcutIndex::from_pairs([("/sig", "Regards")]);
    assert_eq!(
        idx.find_match(&typed_cap("hello /sig", 64))
            .unwrap()
            .expansion,
        "Regards"
    );
    assert_eq!(idx.find_match(&typed_cap("hello /si", 64)), None);
}

#[test]
fn longest_shortcut_wins() {
    let idx = ShortcutIndex::from_pairs([("/e", "short"), ("/email", "long")]);
    assert_eq!(
        idx.find_match(&typed_cap("x/email", 64)).unwrap().shortcut,
        "/email"
    );
}

#[test]
fn backspace_edits_buffer() {
    let idx = ShortcutIndex::from_pairs([("/sig", "Regards")]);
    let mut b = typed_cap("/six", 64);
    b.delete_last();
    b.append("g");
    assert!(idx.find_match(&b).is_some());
}

#[test]
fn buffer_is_bounded() {
    let mut b = TypingBuffer::new(4);
    for c in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        b.append(c);
    }
    assert_eq!(b.count(), 4);
    assert!(
        ShortcutIndex::from_pairs([("efgh", "ok")])
            .find_match(&b)
            .is_some()
    );
    assert_eq!(
        TypingBuffer::new(10_000).capacity(),
        ShortcutIndex::MAX_SHORTCUT_LENGTH + 2
    );
    assert_eq!(TypingBuffer::new(0).capacity(), 1);
}

#[test]
fn rejects_invalid_shortcuts() {
    let long = "a".repeat(65);
    let idx = ShortcutIndex::from_pairs([
        ("", "x"),
        ("a\nb", "x"),
        ("a b", "x"),
        (long.as_str(), "x"),
        ("/ok", "y"),
    ]);
    assert_eq!(idx.count(), 1);
    assert_eq!(idx.rejected.len(), 4);
}

#[test]
fn rejects_empty_and_overlong_bodies() {
    let long = "a".repeat(rules::MAX_CONTENT_LENGTH + 1);
    let marks = format!("e{}", "\u{301}".repeat(rules::MAX_CONTENT_UTF16));
    let max = "a".repeat(rules::MAX_CONTENT_LENGTH);
    let idx = ShortcutIndex::from_pairs([
        ("/empty", ""),
        ("/long", &long),
        ("/marks", &marks),
        ("/max", &max),
    ]);
    assert_eq!(idx.count(), 1);
    assert_eq!(
        idx.rejected
            .iter()
            .map(String::as_str)
            .collect::<HashSet<_>>(),
        HashSet::from(["/empty", "/long", "/marks"])
    );
    assert_eq!(
        idx.find_match(&typed_cap("/max", 64)).unwrap().shortcut,
        "/max"
    );
    assert_eq!(idx.find_match(&typed_cap("/long", 64)), None);
}

#[test]
fn unicode_shortcuts_and_bodies() {
    let idx = ShortcutIndex::from_pairs([(";café", "☕️ 👩‍💻")]);
    assert_eq!(
        idx.find_match(&typed_cap("x;café", 64)).unwrap().expansion,
        "☕️ 👩‍💻"
    );
}

#[test]
fn chunks_never_split_graphemes() {
    let text = format!("{}abc", "👩‍👩‍👧‍👦".repeat(5)); // family emoji = 11 UTF-16 units
    let chunks = unicode_chunks(&text, 20);
    assert_eq!(chunks.concat(), text);
    assert!(
        chunks
            .iter()
            .all(|c| c.encode_utf16().count() <= 20 || keyloom_core::text::count(c) == 1)
    );
}

#[test]
fn matching_scales_to_100k_snippets() {
    let map: HashMap<String, String> = (0..100_000)
        .map(|i| (format!("/s{i}"), format!("body {i}")))
        .collect();
    let idx = ShortcutIndex::from_pairs(map);
    let buf = typed_cap("hello /s99999", 64);
    let runs = 10_000;
    let start = Instant::now();
    for _ in 0..runs {
        std::hint::black_box(idx.find_match(&buf));
    }
    let per = start.elapsed() / runs;
    assert_eq!(idx.find_match(&buf).unwrap().expansion, "body 99999");
    assert!(per.as_micros() < 100, "{per:?} per match"); // generous CI bound (debug build)
}
