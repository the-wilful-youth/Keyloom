//! Port of AppSupportTests.swift and AgentStateFileTests.swift (temporary directories only). LifecycleTests.swift
//! checks macOS launchd plists and bundle scripts; the Linux units are tested with the packaging.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use keyloom_core::filter::{self, ExpansionPreview};
use keyloom_core::{AgentStateFile, AgentStatus, Paths, Snippet, Trigger};

fn snip(shortcut: &str, content: &str, trigger: Trigger, folder: Option<&str>) -> Snippet {
    let mut s = Snippet::new("n", shortcut, content);
    s.trigger = trigger;
    s.folder = folder.map(Into::into);
    s
}

#[test]
fn filter_matches_all_terms_across_fields_ignoring_case_and_diacritics() {
    let mut s = snip(
        ";sig",
        "Kind regards,\nAnu",
        Trigger::Immediate,
        Some("Work"),
    );
    s.name = "Email signature".into();
    s.description = Some("Café footer".into());
    assert!(filter::matches(&s, ""));
    assert!(filter::matches(&s, "REGARDS"));
    assert!(filter::matches(&s, "cafe"));
    assert!(filter::matches(&s, "CAFÉ"));
    assert!(filter::matches(&s, "work sig"));
    assert!(!filter::matches(&s, "work invoice"));
}

#[test]
fn filter_folds_like_localized_standard_contains() {
    let s = snip(
        ";a",
        "Café Straße, ﬁnal ΣΟΦΟΣ Ｆｕｌｌ",
        Trigger::Immediate,
        None,
    );
    for q in [
        "strasse",
        "STRASSE",
        "straẞe",
        "cafe",
        "final",
        "FINAL",
        "σοφος",
        "σοφοσ",
        "full",
        "e\u{301}",
    ] {
        assert!(filter::matches(&s, q), "{q}");
    }
    let t = snip(";b", "strasse", Trigger::Immediate, None);
    assert!(filter::matches(&t, "Straße"));
    assert!(!filter::matches(&t, "strase"));
}

#[test]
fn folders_are_counted_and_sorted() {
    let f = filter::folders(&[
        snip("/a", "x", Trigger::Immediate, Some("work")),
        snip("/b", "x", Trigger::Immediate, Some("Personal")),
        snip("/c", "x", Trigger::Immediate, Some("work")),
        snip("/d", "x", Trigger::Immediate, None),
        snip("/e", "x", Trigger::Immediate, Some("")),
    ]);
    assert_eq!(
        f,
        vec![("Personal".to_string(), 1), ("work".to_string(), 2)]
    );
    let names = |v: Vec<(String, usize)>| v.into_iter().map(|x| x.0).collect::<Vec<_>>();
    let g = filter::folders(
        &["Item 10", "item 2", "Élan", "apple"]
            .map(|n| snip("/x", "x", Trigger::Immediate, Some(n))),
    );
    assert_eq!(names(g), ["apple", "Élan", "item 2", "Item 10"]); // Finder-like: numeric, case and accent folded
}

#[test]
fn preview_uses_the_agents_matcher_and_chunking() {
    let imm = ExpansionPreview::new(
        &snip("/kl", "Keyloom expanded this ✓", Trigger::Immediate, None),
        " ",
    )
    .unwrap();
    assert!(
        imm.typed == "/kl"
            && imm.backspaces == 3
            && imm.inserted == "Keyloom expanded this ✓"
            && imm.text_events == 2
    );
    let del = ExpansionPreview::new(&snip("brb", "be right back", Trigger::Delimiter, None), " ")
        .unwrap();
    assert!(del.typed == "brb " && del.backspaces == 4 && del.inserted == "be right back ");
    assert_eq!(
        ExpansionPreview::new(&snip("a b", "x", Trigger::Immediate, None), " "),
        None
    );
}

#[test]
fn agent_status_round_trips_through_state() {
    let s = AgentStatus {
        pid: 4242,
        running: true,
        paused: true,
        post_event_denied: true,
        ..Default::default()
    };
    assert_eq!(AgentStatus::from_state(s.state()), s);
    assert_eq!(AgentStatus::from_state(0), AgentStatus::default());
    assert!(
        AgentStatus::from_state(
            AgentStatus {
                pid: 7,
                crash_loop: true,
                ..Default::default()
            }
            .state()
        )
        .crash_loop
    );
    assert_eq!(
        AgentStatus::from_state(
            AgentStatus {
                pid: -1,
                ..Default::default()
            }
            .state()
        )
        .pid,
        -1
    );
}

#[test]
fn agent_status_file_round_trips_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::from_env(|k| (k == "KEYLOOM_HOME").then(|| dir.path().to_path_buf()));
    fs::create_dir_all(&paths.runtime).unwrap();
    let f = paths.agent_state();
    assert_eq!(AgentStatus::load(&f), None);
    let s = AgentStatus {
        pid: 12,
        running: true,
        multiline_blocked: true,
        ..Default::default()
    };
    assert!(s.publish(&f));
    assert_eq!(AgentStatus::load(&f), Some(s));
    let json = String::from_utf8(AgentStateFile::read(&f).unwrap()).unwrap();
    assert!(
        json.contains("\"multilineBlocked\":true") && json.contains("\"pid\":12"),
        "{json}"
    );
    fs::write(&f, br#"{"pid":3,"running":true}"#).unwrap(); // older or partial writers: missing fields default
    assert_eq!(
        AgentStatus::load(&f),
        Some(AgentStatus {
            pid: 3,
            running: true,
            ..Default::default()
        })
    );
    fs::write(&f, b"{").unwrap();
    assert_eq!(AgentStatus::load(&f), None);
}

// AgentStateFileTests.swift (S-09)

fn mode(p: &std::path::Path) -> u32 {
    fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[test]
fn state_file_round_trip_is_owner_only() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("agent-starts");
    assert!(!AgentStateFile::exists(&f));
    assert!(AgentStateFile::write(&f, b"1.000\n"));
    assert_eq!(AgentStateFile::read(&f).as_deref(), Some(&b"1.000\n"[..]));
    assert_eq!(mode(&f), 0o600);
    assert!(AgentStateFile::write(&f, b"2"));
    assert_eq!(AgentStateFile::read(&f).as_deref(), Some(&b"2"[..]));
    AgentStateFile::remove(&f);
    assert!(!AgentStateFile::exists(&f));
}

#[test]
fn existing_loose_file_is_tightened_to_0600() {
    let dir = tempfile::tempdir().unwrap();
    let f = dir.path().join("agent-paused");
    fs::write(&f, b"").unwrap();
    fs::set_permissions(&f, fs::Permissions::from_mode(0o644)).unwrap();
    assert!(AgentStateFile::write(&f, b""));
    assert_eq!(mode(&f), 0o600);
}

#[test]
fn symlinks_and_oversized_files_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("target");
    fs::write(&target, b"x").unwrap();
    let link = dir.path().join("agent-paused");
    symlink(&target, &link).unwrap();
    assert_eq!(AgentStateFile::read(&link), None);
    assert!(!AgentStateFile::exists(&link));
    assert!(!AgentStateFile::write(&link, b"y"));
    assert_eq!(fs::read(&target).unwrap(), b"x");
    AgentStateFile::remove(&link);
    assert!(target.exists());

    let big = dir.path().join("agent-starts");
    fs::write(&big, vec![0x31; AgentStateFile::MAX_BYTES as usize + 1]).unwrap();
    assert_eq!(AgentStateFile::read(&big), None);
    assert!(!AgentStateFile::write(dir.path(), b"x")); // a directory is not a regular file
}
