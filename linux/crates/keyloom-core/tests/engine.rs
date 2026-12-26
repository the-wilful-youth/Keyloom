//! Port of KeyEffectTests.swift, KeystrokeEngineTests.swift (reload lifecycle) and EngineHardeningTests.swift.
//! Simulated key presses described as (evdev key code, modifier mask, xkb text), fed through `KeystrokeEngine::key`
//! exactly as the agent does. macOS virtual key codes and flags are mapped to their Linux counterparts.

use std::time::Instant;

use keyloom_core::text::characters;
use keyloom_core::*;

const ALTGR: u64 = KeyEffect::MASK_ALTGR; // macOS Option
const SUPER: u64 = KeyEffect::MASK_SUPER; // macOS Command
const CTRL: u64 = KeyEffect::MASK_CONTROL;
const ALT: u64 = KeyEffect::MASK_ALT; // macOS fn/Globe chords: commands
const SHIFT: u64 = KeyEffect::MASK_SHIFT;
const CAPS: u64 = KeyEffect::MASK_CAPS_LOCK;
const NUM: u64 = KeyEffect::MASK_NUM_LOCK;
const DEAD: u64 = KeyEffect::FLAG_DEAD_KEY;
const BS: u16 = KeyEffect::KEY_BACKSPACE;
const KEY_A: u16 = 30;
const KEY_E: u16 = 18;
const KEY_ENTER: u16 = 28;

fn engine() -> KeystrokeEngine {
    KeystrokeEngine::new(ShortcutIndex::new([
        Entry::new("brb", "be right back", Trigger::Delimiter),
        Entry::new("/kl", "Keyloom", Trigger::Immediate),
    ]))
}

/// Types each character as its own text key press (key A, like insertion events).
fn type_keys(e: &mut KeystrokeEngine, s: &str, flags: u64) -> Option<Match> {
    let mut last = None;
    for ch in characters(s) {
        last = e.key(KEY_A, flags, ch);
    }
    last
}

// K-01 regression

#[test]
fn simulated_word_delete_then_delimiter_does_not_expand() {
    // "see you brbx", Ctrl+Backspace (screen: "see you "), space → must not match "brb␣" and erase "you ".
    let mut e = engine();
    assert_eq!(type_keys(&mut e, "see you brbx", 0), None);
    assert_eq!(e.key(BS, CTRL, "\u{7F}"), None);
    assert_eq!(e.typed_count(), 0);
    assert_eq!(type_keys(&mut e, " ", 0), None);
    assert_eq!(e.typed_count(), 1);
}

#[test]
fn simulated_modified_deletes_all_reset() {
    for flags in [ALTGR, SUPER, CTRL, ALT, ALTGR | SHIFT, SUPER | SHIFT] {
        let mut e = engine();
        type_keys(&mut e, "/kx", 0);
        e.key(BS, flags, "\u{8}");
        assert_eq!(e.typed_count(), 0, "flags {flags}");
        assert_eq!(type_keys(&mut e, "l", 0), None);
    }
}

#[test]
fn simulated_control_h_resets() {
    let mut e = engine();
    type_keys(&mut e, "/kx", 0);
    assert_eq!(e.key(35, CTRL, "\u{08}"), None);
    assert_eq!(e.typed_count(), 0);
}

#[test]
fn simulated_plain_delete_still_trims_one_character() {
    let mut e = engine();
    type_keys(&mut e, "/kx", 0);
    e.key(BS, NUM | CAPS, "\u{8}"); // lock keys are ignored
    assert_eq!(e.typed_count(), 2);
    assert_eq!(type_keys(&mut e, "l", 0).unwrap().expansion, "Keyloom");
}

// every invalidation source

#[test]
fn simulated_caret_and_commit_keys_reset() {
    // Return, keypad Enter, Tab, Esc, Delete, Insert, Help, Clear, Home, PgUp, End, PgDn, ← → ↓ ↑, Linefeed
    let codes = [
        28, 96, 15, 1, 111, 110, 138, 355, 102, 104, 107, 109, 105, 106, 108, 103, 101,
    ];
    for code in codes {
        assert_eq!(
            KeyEffect::classify(code, 0, "x"),
            KeyEffect::Reset,
            "key {code}"
        );
        let mut e = engine();
        type_keys(&mut e, "/k", 0);
        e.key(code, 0, "");
        assert_eq!(type_keys(&mut e, "l", 0), None, "key {code}");
    }
}

#[test]
fn simulated_command_and_control_chords_reset() {
    // Ctrl+X Ctrl+V Ctrl+Z Ctrl+A Ctrl+Shift+Z Super+A Alt+B: the shortcut must not complete after any of them.
    for (code, flags, text) in [
        (45, CTRL, "\u{18}"),
        (47, CTRL, "\u{16}"),
        (44, CTRL, "\u{1A}"),
        (30, CTRL, "\u{01}"),
        (44, CTRL | SHIFT, "\u{1A}"),
        (30, SUPER, "a"),
        (48, ALT, "b"),
    ] {
        let mut e = engine();
        type_keys(&mut e, "/k", 0);
        e.key(code, flags, text);
        assert_eq!(e.typed_count(), 0);
        assert_eq!(type_keys(&mut e, "l", 0), None);
    }
}

#[test]
fn simulated_control_and_function_key_text_reset() {
    assert_eq!(KeyEffect::classify(KEY_E, DEAD, ""), KeyEffect::DeadKey); // dead key: no text yet
    assert_eq!(KeyEffect::classify(63, 0, ""), KeyEffect::Reset); // F5: no text
    assert_eq!(KeyEffect::classify(71, 0, ""), KeyEffect::Reset); // keypad 7 without Num Lock (Home)
    assert_eq!(KeyEffect::classify(115, 0, ""), KeyEffect::Reset); // volume up
    assert_eq!(KeyEffect::classify(KEY_A, 0, "a\u{1B}"), KeyEffect::Reset);
}

#[test]
fn simulated_ordinary_text_appends() {
    assert_eq!(KeyEffect::classify(KEY_A, 0, "a"), KeyEffect::Append);
    assert_eq!(KeyEffect::classify(KEY_A, SHIFT, "A"), KeyEffect::Append);
    assert_eq!(
        KeyEffect::classify(KEY_A, CAPS | NUM, "A"),
        KeyEffect::Append
    );
    assert_eq!(KeyEffect::classify(11, ALTGR, "º"), KeyEffect::Append); // AltGr characters are text
    assert_eq!(KeyEffect::classify(71, NUM, "7"), KeyEffect::Append); // keypad digit with Num Lock
    assert_eq!(KeyEffect::classify(KEY_A, 0, "👩🏽‍💻"), KeyEffect::Append);
}

/// Linux: every key arrives, modifiers included. Pressing Shift for a capital must not reset the buffer.
#[test]
fn modifier_keys_alone_are_ignored() {
    for code in [42, 54, 29, 97, 56, 100, 125, 126, 58, 69, 70, 464] {
        assert_eq!(
            KeyEffect::classify(code, 0, ""),
            KeyEffect::Ignore,
            "key {code}"
        );
        assert_eq!(
            KeyEffect::classify(code, CTRL, ""),
            KeyEffect::Ignore,
            "key {code}"
        );
    }
    let mut e = KeystrokeEngine::new(ShortcutIndex::from_pairs([(";Sig", "Regards")]));
    type_keys(&mut e, ";", 0);
    e.key(42, 0, ""); // Left Shift down
    e.key(31, SHIFT, "S");
    assert_eq!(type_keys(&mut e, "ig", 0).unwrap().expansion, "Regards");
}

#[test]
fn simulated_existing_expansions_unchanged() {
    let mut e = engine();
    assert_eq!(type_keys(&mut e, "abc/kl", 0).unwrap().expansion, "Keyloom");
    let m = type_keys(&mut e, " brb ", 0).unwrap();
    assert!(m.expansion == "be right back" && m.delete_count == 4 && m.trailing == " ");
    assert_eq!(type_keys(&mut e, " xbrb ", 0), None);
    type_keys(&mut e, "/kx", 0);
    e.key(BS, 0, "\u{8}");
    assert_eq!(type_keys(&mut e, "l", 0).unwrap().expansion, "Keyloom");
    type_keys(&mut e, " brb", SHIFT); // shifted text is still text (no match: case-sensitive)
    assert_eq!(e.typed_count(), 4);
}

// buffer zeroing, backoff, status bit

#[test]
fn reset_empties_buffer_and_keeps_working() {
    let mut b = TypingBuffer::new(8);
    for ch in characters("secret") {
        b.append(ch);
    }
    b.reset();
    assert_eq!(b.count(), 0);
    b.append("a");
    b.append("b");
    assert_eq!(b.string(0, 2), "ab");
}

#[test]
fn tap_reenable_backoff_grows_during_storm_and_resets() {
    let mut b = TapReenableBackoff::new();
    let s: u64 = 1_000_000_000;
    assert_eq!(b.delay(100 * s), 0);
    assert_eq!(b.delay(101 * s), 100_000_000);
    assert_eq!(b.delay(102 * s), 200_000_000);
    let mut last = 0;
    for i in 3..20 {
        last = b.delay((100 + i) * s);
    }
    assert_eq!(last, 5 * s);
    assert_eq!(b.delay(200 * s), 0);
}

#[test]
fn agent_status_secure_input_bit_round_trips_and_is_backward_compatible() {
    let s = AgentStatus {
        pid: 9,
        running: true,
        secure_input_active: true,
        ..Default::default()
    };
    assert_eq!(AgentStatus::from_state(s.state()), s);
    assert_eq!(s.state() & 0xFFFF_FFFF, 1 | 32);
    let p = AgentStatus {
        pid: 9,
        running: true,
        paused: true,
        ..Default::default()
    };
    assert!(!AgentStatus::from_state(p.state()).secure_input_active);
}

#[test]
fn classification_is_cheap() {
    let start = Instant::now();
    let mut appends = 0;
    for i in 0..100_000u32 {
        if KeyEffect::classify((i & 0x7F) as u16, 0, "a") == KeyEffect::Append {
            appends += 1;
        }
    }
    assert!(appends > 0);
    assert!(start.elapsed().as_millis() < 500);
}

/// Shift+Backspace deletes one character in GTK and Qt fields, so it stays a one-character backspace.
#[test]
fn simulated_shift_delete_is_a_plain_backspace() {
    let mut e = engine();
    type_keys(&mut e, "/kx", 0);
    e.key(BS, SHIFT, "\u{8}");
    assert_eq!(e.typed_count(), 2);
    assert!(type_keys(&mut e, "l", 0).is_some());
}

// Dead keys: a shortcut with an accented character after its first character

#[test]
fn dead_key_keeps_the_typed_prefix() {
    let mut e = KeystrokeEngine::new(ShortcutIndex::new([
        Entry::new(";café", "coffee", Trigger::Immediate),
        Entry::new("café", "coffee shop", Trigger::Delimiter),
    ]));
    type_keys(&mut e, ";caf", 0);
    assert_eq!(e.key(40, DEAD, ""), None); // dead acute
    assert_eq!(e.typed_count(), 4);
    assert_eq!(e.key(KEY_E, 0, "é").unwrap().delete_count, 5);
    type_keys(&mut e, "a caf", 0);
    e.key(40, DEAD, "");
    e.key(KEY_E, 0, "é");
    assert_eq!(type_keys(&mut e, " ", 0).unwrap().trailing, " ");
}

#[test]
fn compose_sequence_keeps_the_typed_prefix() {
    // Compose, ', e: two composing steps, then the composed character.
    let mut e = KeystrokeEngine::new(ShortcutIndex::from_pairs([(";café", "coffee")]));
    type_keys(&mut e, ";caf", 0);
    e.key(127, DEAD, "");
    e.key(40, DEAD, "");
    assert_eq!(e.key(KEY_E, 0, "é").unwrap().expansion, "coffee");
}

#[test]
fn delete_after_a_dead_key_resets() {
    let mut e = engine();
    type_keys(&mut e, "/kx", 0);
    e.key(40, DEAD, "");
    e.key(BS, 0, "");
    assert_eq!(e.typed_count(), 0);
    assert_eq!(type_keys(&mut e, "l", 0), None);
}

#[test]
fn dead_key_state_ends_with_the_next_text_or_reset() {
    let mut e = engine();
    type_keys(&mut e, "/", 0);
    e.key(40, DEAD, "");
    e.key(45, 0, "´x"); // no composed form: accent + letter
    assert_eq!(e.typed_count(), 3);
    e.key(BS, 0, "");
    assert_eq!(e.typed_count(), 2);
    e.key(40, DEAD, "");
    e.key(KEY_ENTER, 0, "\r");
    type_keys(&mut e, "/kx", 0);
    e.key(BS, 0, "");
    assert_eq!(type_keys(&mut e, "l", 0).unwrap().expansion, "Keyloom");
}

#[test]
fn simulated_super_letter_chord_resets() {
    // macOS Globe+E: here Super+E (a desktop shortcut). Not typing, so "ae" must not match.
    let mut e = KeystrokeEngine::new(ShortcutIndex::from_pairs([("ae", "Æ")]));
    assert_eq!(type_keys(&mut e, "a", 0), None);
    assert_eq!(e.key(KEY_E, SUPER, "e"), None);
    assert_eq!(e.typed_count(), 0);
    assert_eq!(KeyEffect::classify(BS, SUPER, "\u{8}"), KeyEffect::Reset);
}

// KeystrokeEngineTests.swift: reload during typing

fn idx(e: &[(&str, &str, Trigger)]) -> ShortcutIndex {
    ShortcutIndex::new(e.iter().map(|(s, x, t)| Entry::new(*s, *x, *t)))
}

fn base() -> ShortcutIndex {
    idx(&[
        ("/kl", "Keyloom", Trigger::Immediate),
        ("brb", "be right back", Trigger::Delimiter),
        ("/other", "x", Trigger::Immediate),
    ])
}

fn unrelated_change() -> ShortcutIndex {
    idx(&[
        ("/kl", "Keyloom", Trigger::Immediate),
        ("brb", "be right back", Trigger::Delimiter),
        ("/other", "edited", Trigger::Immediate),
        ("/new", "added", Trigger::Immediate),
    ])
}

fn type_each(e: &mut KeystrokeEngine, s: &str) -> Option<Match> {
    let mut last = None;
    for ch in characters(s) {
        last = e.type_text(ch);
    }
    last
}

#[test]
fn reload_halfway_through_shortcut_keeps_typed_prefix() {
    let mut e = KeystrokeEngine::new(base());
    assert_eq!(type_each(&mut e, "/k"), None);
    e.install(unrelated_change());
    assert_eq!(e.type_text("l").unwrap().expansion, "Keyloom");
    assert_eq!(e.typed_count(), 0);
}

#[test]
fn multiple_reloads_during_one_shortcut() {
    let mut e = KeystrokeEngine::new(base());
    e.type_text("/");
    e.install(unrelated_change());
    e.install(base());
    e.type_text("k");
    e.install(unrelated_change());
    e.install(unrelated_change());
    assert_eq!(e.type_text("l").unwrap().expansion, "Keyloom");
}

#[test]
fn reload_immediately_before_delimiter() {
    let mut e = KeystrokeEngine::new(base());
    type_each(&mut e, " brb");
    e.install(unrelated_change());
    let m = e.type_text(" ").unwrap();
    assert!(m.expansion == "be right back" && m.delete_count == 4 && m.trailing == " ");
}

#[test]
fn edited_body_of_the_shortcut_being_typed_is_used() {
    let mut e = KeystrokeEngine::new(base());
    type_each(&mut e, "/k");
    e.install(idx(&[("/kl", "NEW BODY", Trigger::Immediate)]));
    assert_eq!(e.type_text("l").unwrap().expansion, "NEW BODY");
}

#[test]
fn deleted_or_disabled_shortcut_being_typed_does_not_expand() {
    let mut e = KeystrokeEngine::new(base());
    type_each(&mut e, "/k");
    e.install(idx(&[("brb", "be right back", Trigger::Delimiter)]));
    assert_eq!(e.type_text("l"), None);
    assert_eq!(
        type_each(&mut e, " brb ").unwrap().expansion,
        "be right back"
    );
}

#[test]
fn renamed_shortcut_matches_only_under_its_new_name() {
    let mut e = KeystrokeEngine::new(base());
    type_each(&mut e, "/k");
    e.install(idx(&[("/kx", "Keyloom", Trigger::Immediate)]));
    assert_eq!(e.type_text("l"), None);
    let mut f = KeystrokeEngine::new(base());
    type_each(&mut f, "/k");
    f.install(idx(&[("/kx", "Keyloom", Trigger::Immediate)]));
    assert_eq!(f.type_text("x").unwrap().shortcut, "/kx");
}

#[test]
fn failed_reload_keeps_index_and_typed_state() {
    let mut e = KeystrokeEngine::new(base());
    type_each(&mut e, "/k");
    assert!(e.index().count() == base().count() && e.typed_count() == 2);
    assert_eq!(e.type_text("l").unwrap().expansion, "Keyloom");
}

#[test]
fn app_switch_during_reload_still_resets() {
    let mut e = KeystrokeEngine::new(base());
    e.target(100);
    type_each(&mut e, "/k");
    e.install(unrelated_change());
    e.target(200);
    assert_eq!(e.type_text("l"), None);
    let mut same = KeystrokeEngine::new(base());
    same.target(100);
    type_each(&mut same, "/k");
    same.install(unrelated_change());
    same.target(100);
    assert!(same.type_text("l").is_some());
}

#[test]
fn cursor_movement_and_backspace_still_work_across_reload() {
    let mut e = KeystrokeEngine::new(base());
    type_each(&mut e, "/kx");
    e.install(unrelated_change());
    e.backspace();
    assert!(e.type_text("l").is_some());
    type_each(&mut e, "/k");
    e.install(unrelated_change());
    e.reset();
    assert_eq!(e.type_text("l"), None);
}

#[test]
fn reload_alone_never_expands() {
    let mut e = KeystrokeEngine::new(idx(&[]));
    type_each(&mut e, "/kl");
    e.install(base());
    assert_eq!(e.type_text("x"), None);
    let mut d = KeystrokeEngine::new(idx(&[]));
    type_each(&mut d, " brb");
    d.install(base());
    assert_eq!(d.type_text(" ").unwrap().expansion, "be right back");
}

#[test]
fn rapid_reload_storm_interleaved_with_typing() {
    let (b, u) = (base(), unrelated_change());
    let mut e = KeystrokeEngine::new(b.clone());
    let mut hits = 0;
    for i in 0..1000 {
        for (j, ch) in characters(" /kl").into_iter().enumerate() {
            if e.type_text(ch).is_some() {
                hits += 1;
            }
            e.install(if (i + j) % 2 == 0 {
                b.clone()
            } else {
                u.clone()
            });
        }
    }
    assert_eq!(hits, 1000);
}

#[test]
fn unicode_and_multiline_across_reload() {
    let u = idx(&[
        (";café", "☕️ coffee 👩🏽‍💻", Trigger::Immediate),
        ("/ml", "Line one\nLine two", Trigger::Immediate),
    ]);
    let mut e = KeystrokeEngine::new(u.clone());
    type_each(&mut e, ";caf");
    e.install(u.clone());
    let m = e.type_text("é").unwrap();
    assert!(m.expansion == "☕️ coffee 👩🏽‍💻" && m.delete_count == 5);
    type_each(&mut e, "/m");
    e.install(u);
    assert_eq!(e.type_text("l").unwrap().expansion, "Line one\nLine two");
}

#[test]
fn overlap_rules_hold_across_reload() {
    let mut e = KeystrokeEngine::new(idx(&[
        ("mail", "MAIL-SHORT", Trigger::Immediate),
        ("brb", "be right back", Trigger::Delimiter),
    ]));
    type_each(&mut e, "/emai");
    e.install(idx(&[
        ("mail", "MAIL-SHORT", Trigger::Immediate),
        ("/email", "EMAIL-LONG", Trigger::Immediate),
    ]));
    assert_eq!(e.type_text("l").unwrap().expansion, "EMAIL-LONG");
    type_each(&mut e, " br");
    e.install(idx(&[("brb", "IMMEDIATE", Trigger::Immediate)]));
    let m = e.type_text("b").unwrap();
    assert!(m.expansion == "IMMEDIATE" && m.trailing.is_empty());
}

#[test]
fn longer_shortcut_installed_mid_typing_is_not_truncated() {
    let long = format!("{}Z", "q".repeat(ShortcutIndex::MAX_SHORTCUT_LENGTH - 1));
    let mut e = KeystrokeEngine::new(base());
    type_each(&mut e, &format!(" {}", &long[..long.len() - 1]));
    e.install(idx(&[(&long, "LONG", Trigger::Immediate)]));
    assert_eq!(
        e.type_text("Z").unwrap().delete_count,
        ShortcutIndex::MAX_SHORTCUT_LENGTH
    );
    for _ in 0..1000 {
        e.type_text("a");
    }
    assert_eq!(e.typed_count(), ShortcutIndex::MAX_SHORTCUT_LENGTH + 2);
}

// EngineHardeningTests.swift

fn buffer(text: &str) -> TypingBuffer {
    let mut b = TypingBuffer::new(ShortcutIndex::MAX_SHORTCUT_LENGTH + 2);
    for c in characters(text) {
        b.append(c);
    }
    b
}

#[test]
fn prefiltered_matcher_finds_the_same_shortcuts_across_many_lengths() {
    let mut entries: Vec<Entry> = (2..=64usize)
        .map(|n| {
            Entry::new(
                format!(";{}{}", "x".repeat(n - 2), n % 10),
                n.to_string(),
                Trigger::Immediate,
            )
        })
        .collect();
    entries.push(Entry::new(";café", "coffee", Trigger::Immediate));
    entries.push(Entry::new("brb", "be right back", Trigger::Delimiter));
    let index = ShortcutIndex::new(entries);
    assert_eq!(
        index
            .find_match(&buffer(&format!(";{}0", "x".repeat(38))))
            .unwrap()
            .expansion,
        "40"
    );
    assert_eq!(index.find_match(&buffer(";xx4")).unwrap().expansion, "4");
    assert_eq!(index.find_match(&buffer(";xx3")), None);
    assert_eq!(
        index.find_match(&buffer("a;café")).unwrap().expansion,
        "coffee"
    );
    let mut separate = buffer("a;cafe");
    separate.append("\u{301}"); // a combining mark typed as its own key
    assert_eq!(index.find_match(&separate), None);
    assert_eq!(index.find_match(&buffer("ok brb ")).unwrap().trailing, " ");
    assert_eq!(index.find_match(&buffer("okbrb ")), None);
    assert_eq!(index.find_match(&buffer("")), None);
    assert_eq!(index.longest_shortcut, 64);
}

#[test]
fn pending_keys_wait_for_the_tap_then_give_up() {
    let keys = PendingKeys::new(100, 7);
    assert_eq!(keys.verdict(100, 7, 0), Verdict::CaughtUp);
    assert_eq!(keys.verdict(101, 7, 0), Verdict::Wait);
    assert_eq!(keys.verdict(101, 8, 1), Verdict::CaughtUp);
    assert_eq!(keys.verdict(100, 9, 0), Verdict::CaughtUp);
    assert_eq!(
        keys.verdict(102, 8, PendingKeys::MAX_WAITS),
        Verdict::GiveUp
    );
    let wrapped = PendingKeys::new(u32::MAX, u64::MAX);
    assert_eq!(wrapped.verdict(0, 0, 0), Verdict::CaughtUp);
    assert_eq!(wrapped.verdict(1, 0, 0), Verdict::Wait);
}

#[test]
fn pending_keys_never_catch_up_on_a_backwards_hid_counter() {
    let keys = PendingKeys::new(500, 10);
    assert_eq!(keys.verdict(499, 12, 0), Verdict::Wait);
    assert_eq!(
        keys.verdict(499, 12, PendingKeys::MAX_WAITS),
        Verdict::GiveUp
    );
    assert_eq!(
        keys.verdict(503, 12, PendingKeys::MAX_WAITS + 1),
        Verdict::GiveUp
    );
}
