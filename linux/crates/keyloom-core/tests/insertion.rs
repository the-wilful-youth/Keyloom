//! Port of InsertionSafetyTests.swift and InsertionPlanTests.swift. (`frontWindowOwnerLookupCost` measures a macOS
//! window-server call; the Linux focus providers live in keyloom-agent and are measured there.)

use std::cell::Cell;
use std::collections::HashSet;

use keyloom_core::text::count;
use keyloom_core::{rules, *};

fn matched() -> InsertionContext {
    InsertionContext::new(7, Some(100), Some("{counter:n}"))
}

#[test]
fn unchanged_context_is_accepted() {
    assert_eq!(matched().rejection(&matched(), false, false), None);
}

#[test]
fn each_change_rejects_insertion() {
    let check = |now: InsertionContext, paused: bool, secure: bool| {
        matched().rejection(&now, paused, secure)
    };
    assert_eq!(check(matched(), true, false), Some(Rejection::Paused));
    assert_eq!(check(matched(), false, true), Some(Rejection::SecureInput));
    assert_eq!(
        check(
            InsertionContext::new(8, Some(100), Some("{counter:n}")),
            false,
            false
        ),
        Some(Rejection::TypingContinued)
    );
    assert_eq!(
        check(
            InsertionContext::new(7, Some(200), Some("{counter:n}")),
            false,
            false
        ),
        Some(Rejection::FocusChanged)
    );
    assert_eq!(
        check(
            InsertionContext::new(7, None, Some("{counter:n}")),
            false,
            false
        ),
        Some(Rejection::FocusChanged)
    );
    assert_eq!(
        check(
            InsertionContext::new(7, Some(100), Some("edited")),
            false,
            false
        ),
        Some(Rejection::SnippetChanged)
    );
    assert_eq!(
        check(InsertionContext::new(7, Some(100), None), false, false),
        Some(Rejection::SnippetChanged)
    );
    assert_eq!(Rejection::TypingContinued.as_str(), "typingContinued");
}

#[test]
fn unknown_front_app_at_match_falls_back_to_typing_generation() {
    let unknown = InsertionContext::new(7, None, Some("x"));
    assert_eq!(
        unknown.rejection(&InsertionContext::new(7, Some(42), Some("x")), false, false),
        None
    );
    assert_eq!(
        unknown.rejection(&InsertionContext::new(9, Some(42), Some("x")), false, false),
        Some(Rejection::TypingContinued)
    );
}

#[test]
fn index_body_lookup_sees_reloads() {
    let idx = ShortcutIndex::new([
        Entry::new("/a", "A", Trigger::Immediate),
        Entry::new("brb", "be right back", Trigger::Delimiter),
    ]);
    assert_eq!(idx.body("/a"), Some("A"));
    assert_eq!(idx.body("brb"), Some("be right back"));
    assert_eq!(idx.body("/missing"), None);
}

#[test]
fn exclusions_resolve_once_per_target_change() {
    let calls = Cell::new(0);
    let resolve = |pid: i64| {
        calls.set(calls.get() + 1);
        Some(
            if pid == 1 {
                "com.example.secret"
            } else {
                "com.example.other"
            }
            .to_string(),
        )
    };
    let mut ex = AppExclusions::default();
    assert!(!ex.is_excluded(1, resolve));
    assert_eq!(calls.get(), 1);

    ex.set_excluded_ids(HashSet::from(["com.example.secret".to_string()]));
    assert!(ex.is_excluded(1, resolve));
    assert!(ex.is_excluded(1, resolve));
    assert_eq!(calls.get(), 2);
    assert!(!ex.is_excluded(2, resolve));
    assert!(ex.is_excluded(1, resolve));
    assert_eq!(calls.get(), 4);

    ex.set_excluded_ids(HashSet::from(["com.example.other".to_string()]));
    assert!(!ex.is_excluded(1, resolve));
    assert_eq!(calls.get(), 5);
    assert!(!ex.is_excluded(3, |_| None));
}

#[test]
fn keyloom_app_is_always_excluded() {
    let mut ex = AppExclusions::default();
    assert!(ex.is_excluded(7, |_| Some(paths::APP_ID.into())));
    assert!(ex.is_excluded(9, |_| Some("keyloom-app".into())));
    ex.set_excluded_ids(HashSet::from(["com.example.secret".to_string()]));
    assert!(ex.is_excluded(7, |_| Some(paths::APP_ID.into())));
    assert!(!ex.is_excluded(8, |_| Some("keyloom-agent".into())));
}

#[test]
fn focus_check_armed_only_when_key_target_owns_front_window() {
    assert_eq!(InsertionContext::focus_pid(100, Some(100)), Some(100));
    assert_eq!(InsertionContext::focus_pid(100, Some(200)), None);
    assert_eq!(InsertionContext::focus_pid(0, Some(100)), None);
    assert_eq!(InsertionContext::focus_pid(100, None), None);
}

#[test]
fn pending_form_claim_is_single_use_and_expires() {
    let mut p = PendingForm::<String>::new();
    assert_eq!(p.pending(0), None);
    p.open("a", "job".into(), 100, 50);
    assert_eq!(p.pending(120).map(String::as_str), Some("job"));
    assert_eq!(p.claim("b", 120), None);
    assert_eq!(p.claim("a", 120).as_deref(), Some("job"));
    assert_eq!(p.claim("a", 121), None);
    assert_eq!(p.pending(121), None);
    assert!(!p.cancel("a", 121));
    p.reopen("a");
    assert_eq!(p.pending(122).map(String::as_str), Some("job"));
    assert_eq!(p.claim("a", 150), None);
    assert_eq!(p.pending(150), None);
}

#[test]
fn pending_form_replace_cancel_finish() {
    let mut p = PendingForm::<i32>::new();
    p.open("old", 1, 0, 1_000);
    p.open("new", 2, 10, 1_000);
    assert_eq!(p.claim("old", 20), None);
    assert!(!p.cancel("old", 20));
    assert!(p.cancel("new", 20));
    assert_eq!(p.pending(20), None);

    p.open("x", 3, 0, 1_000);
    let _ = p.claim("x", 1);
    p.open("y", 4, 2, 1_000);
    p.finish("x");
    assert_eq!(p.pending(3), Some(&4));
    p.finish("y");
    assert_eq!(p.pending(3), None);
}

#[test]
fn plain_expansion_checks_front_app_between_match_and_post() {
    let armed = |key_target: i64, front: Option<i32>| {
        InsertionContext::new(
            3,
            InsertionContext::focus_pid(key_target, front),
            Some("be right back"),
        )
    };
    let now = |front: Option<i32>, generation: u64| {
        InsertionContext::new(generation, front, Some("be right back"))
    };
    let known = armed(100, Some(100));
    assert_eq!(known.rejection(&now(Some(100), 3), false, false), None);
    assert_eq!(
        known.rejection(&now(Some(200), 3), false, false),
        Some(Rejection::FocusChanged)
    );
    assert_eq!(
        known.rejection(&now(None, 3), false, false),
        Some(Rejection::FocusChanged)
    );
    let unknown = armed(100, Some(200));
    assert_eq!(unknown.rejection(&now(Some(300), 3), false, false), None);
    assert_eq!(
        unknown.rejection(&now(Some(300), 4), false, false),
        Some(Rejection::TypingContinued)
    );
}

// InsertionPlanTests.swift

#[test]
fn plan_counts_every_step() {
    let plan = InsertionPlan::new(4, "be right back ", 2);
    assert_eq!(plan.backspaces, 4);
    assert_eq!(plan.chunks, ["be right back "]);
    assert_eq!(plan.cursor_left, 2);
    assert_eq!(plan.event_count(), 2 * (4 + 1 + 2));
}

#[test]
fn plan_clamps_counts() {
    let plan = InsertionPlan::new(-3, "ab", 99);
    assert_eq!(plan.backspaces, 0);
    assert_eq!(plan.cursor_left, 2);
    assert_eq!(InsertionPlan::new(1, "ab", -1).cursor_left, 0);
    assert!(InsertionPlan::new(1, "", 0).chunks.is_empty());
}

#[test]
fn plan_never_splits_surrogates_or_clusters() {
    let text = format!("{}😀{}é\u{301}", "a".repeat(19), "👩🏽‍💻".repeat(4));
    let plan = InsertionPlan::new(0, &text, 0);
    assert_eq!(plan.chunks.concat(), text);
    assert!(
        plan.chunks
            .iter()
            .all(|c| c.encode_utf16().count() <= InsertionPlan::MAX_CHUNK_UTF16)
    );
    assert_eq!(plan.chunks[0], "a".repeat(19));
    assert_eq!(
        plan.chunks.iter().map(|c| count(c)).sum::<usize>(),
        count(&text)
    );
}

#[test]
fn plan_sends_oversize_cluster_whole() {
    let zalgo = format!("e{}", "\u{301}".repeat(30));
    let plan = InsertionPlan::new(0, &format!("x{zalgo}"), 0);
    assert_eq!(plan.chunks, vec!["x".to_string(), zalgo]);
}

#[test]
fn plan_keeps_newlines_as_text() {
    let plan = InsertionPlan::new(0, "line 1\nline 2\r\nend", 0);
    assert_eq!(plan.chunks.concat(), "line 1\nline 2\r\nend");
    assert_eq!(plan.chunks.len(), 1);
}

#[test]
fn plan_bounds_longest_body() {
    let body = "abcdefghij".repeat(rules::MAX_CONTENT_LENGTH / 10);
    let plan = InsertionPlan::new(5, &body, 0);
    assert_eq!(plan.chunks.len(), 1_000);
    assert_eq!(plan.event_count(), 2 * (5 + 1_000));
}
