//! Port of IsolationPolicyTests.swift, StartHistoryTests.swift and TerminalSafetyTests.swift (macOS bundle ids
//! replaced by Linux app ids).

use keyloom_core::isolation::{self, SyncKeyStoreKind};
use keyloom_core::{AgentStatus, start_history, terminal};

const ACTIONS: [&str; 7] = [
    "status",
    "start",
    "stop",
    "restart",
    "enable",
    "disable",
    "uninstall",
];
const NONE: &[&str] = &[];

#[test]
fn isolated_allows_only_status_and_stop() {
    for a in ACTIONS {
        assert_eq!(
            isolation::allows_agent_command(a, true),
            ["status", "stop"].contains(&a),
            "{a}"
        );
    }
}

#[test]
fn not_isolated_allows_everything() {
    for a in ACTIONS.iter().chain(&["bogus", ""]) {
        assert!(isolation::allows_agent_command(a, false));
    }
}

#[test]
fn isolated_refuses_unknown_actions() {
    for a in ["bogus", "", "STATUS", "status ", "stop\n"] {
        assert!(!isolation::allows_agent_command(a, true), "{a:?}");
    }
}

#[test]
fn isolated_never_uses_the_secret_service() {
    assert_eq!(
        isolation::sync_key_store(false, true),
        SyncKeyStoreKind::Memory
    );
    assert_eq!(
        isolation::sync_key_store(true, true),
        SyncKeyStoreKind::File
    );
    assert_eq!(
        isolation::sync_key_store(true, false),
        SyncKeyStoreKind::File
    );
    assert_eq!(
        isolation::sync_key_store(false, false),
        SyncKeyStoreKind::SecretService
    );
}

#[test]
fn login_start_is_skipped_only_when_isolated() {
    assert!(!isolation::allows_login_start(true));
    assert!(isolation::allows_login_start(false));
}

#[test]
fn crash_loop_is_detected_only_for_rapid_repeated_starts() {
    let mut h = vec![];
    for i in 0..4 {
        let (n, lp) = start_history::record(&h, 1000.0 + f64::from(i) * 10.0);
        assert!(!lp);
        h = n;
    }
    let (h, lp) = start_history::record(&h, 1040.0);
    assert!(lp);
    assert_eq!(h.len(), start_history::LIMIT);
}

#[test]
fn spread_out_starts_and_clock_jumps_are_not_a_loop() {
    let mut h = vec![];
    for i in 0..20 {
        let (n, lp) = start_history::record(&h, f64::from(i) * 200.0);
        assert!(!lp);
        h = n;
    }
    assert_eq!(h.len(), 1);
    let (h, lp) = start_history::record(&[5000.0, 5001.0, 5002.0, 5003.0], 100.0);
    assert!(!lp && h == [100.0]);
}

#[test]
fn history_round_trips_and_ignores_garbage() {
    let text = start_history::format(&[1.5, 2.25]);
    assert_eq!(text, "1.500\n2.250\n");
    assert_eq!(
        start_history::parse(&(text + "junk\n\n3")),
        [1.5, 2.25, 3.0]
    );
}

#[test]
fn multi_line_is_refused_in_terminals() {
    for id in [
        "org.gnome.Terminal",
        "org.kde.konsole",
        "kitty",
        "com.mitchellh.ghostty",
        "org.gnome.Console",
        "Alacritty",
    ] {
        assert!(terminal::blocks("line 1\nline 2", Some(id), NONE), "{id}");
        assert!(terminal::blocks("ls\r", Some(id), NONE));
        assert!(terminal::blocks("a\r\nb", Some(id), NONE));
        assert!(terminal::blocks("single line\n", Some(id), NONE));
    }
}

#[test]
fn single_line_still_expands_in_terminals() {
    assert!(!terminal::blocks(
        "git status --short",
        Some("org.gnome.Terminal"),
        NONE
    ));
    assert!(!terminal::blocks(
        "café ☕️ 👩🏽‍💻\tend",
        Some("org.gnome.Terminal"),
        NONE
    ));
    assert!(!terminal::blocks(
        "para\u{2029}graph",
        Some("org.gnome.Terminal"),
        NONE
    ));
}

#[test]
fn control_characters_are_refused_in_terminals() {
    for c in [
        "\u{0F}", "\u{04}", "\u{03}", "\u{1B}[A", "\u{0B}", "\u{0C}", "\u{00}",
    ] {
        let t = format!("rm -rf build{c}");
        assert!(terminal::blocks(&t, Some("org.gnome.Terminal"), NONE));
        assert!(!terminal::blocks(&t, Some("org.gnome.TextEditor"), NONE));
    }
    assert!(!terminal::blocks(
        "a\tb\u{7F}\u{85}",
        Some("org.gnome.Terminal"),
        NONE
    ));
}

#[test]
fn other_apps_are_unaffected() {
    assert!(!terminal::blocks(
        "line 1\nline 2",
        Some("org.gnome.TextEditor"),
        NONE
    ));
    assert!(!terminal::blocks("line 1\nline 2", Some("code"), NONE));
    assert!(!terminal::blocks("line 1\nline 2", None, NONE));
}

#[test]
fn status_flag_round_trips() {
    let s = AgentStatus {
        pid: 7,
        running: true,
        multiline_blocked: true,
        ..Default::default()
    };
    assert_eq!(s.state() & 0xFFFF_FFFF, 1 | 64);
    assert!(AgentStatus::from_state(s.state()).multiline_blocked);
    let t = AgentStatus {
        pid: 7,
        running: true,
        secure_input_active: true,
        ..Default::default()
    };
    assert!(!AgentStatus::from_state(t.state()).multiline_blocked);
}

#[test]
fn opted_in_apps_are_treated_as_terminals() {
    let multi = "echo a\necho b";
    assert!(!terminal::blocks(multi, Some("code"), NONE));
    assert!(terminal::blocks(multi, Some("code"), &["code"]));
    assert!(!terminal::blocks("echo a", Some("code"), &["code"]));
    assert!(terminal::blocks(multi, Some("org.gnome.Terminal"), NONE));
}

#[test]
fn terminal_app_ids_match_ignoring_case_and_whitespace() {
    let multi = "echo a\necho b";
    assert!(terminal::blocks(multi, Some("Code"), &[" code\n"]));
    assert!(terminal::blocks(multi, Some("ORG.GNOME.TERMINAL"), NONE));
    assert!(terminal::blocks(multi, Some("XTerm"), NONE)); // X11 WM_CLASS class
    assert!(!terminal::blocks("echo a", Some("code"), &["Code"]));
    assert!(!terminal::blocks(multi, Some("code-insiders"), &["code"]));
    assert!(!terminal::blocks(multi, Some(""), &[""]));
    assert!(!terminal::blocks(multi, None, &["org.gnome.Terminal"]));
}
