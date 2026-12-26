//! How an expansion reaches the focused app (port of `Insertion.swift`): erase the shortcut with BackSpace, type the
//! text as key strokes through keyloom-inputd's virtual keyboard, then press Left for `{cursor}`. Characters the layout
//! can't produce, and long text in terminals, take the paste path (DESIGN.md "Typing"); without a clipboard tool,
//! unmappable characters use GTK/IBus Unicode entry (Ctrl+Shift+U, hex, Space).
//!
//! Every step is planned before the first is sent: if the text can't be typed at all, nothing is erased.

use keyloom_core::{InsertionPlan, text};
use keyloom_input::keys::{
    KEY_BACKSPACE, KEY_LEFT, KEY_LEFTCTRL, KEY_LEFTSHIFT, KEY_SPACE, KEY_U, KEY_V,
};
use keyloom_ipc::inputd::{MAX_TYPE_STEPS, Step};

use crate::keyboard::{Keyboard, is_modifier_code};

/// Terminals get text longer than this (characters) by paste: typing thousands of keys into a shell is slow and
/// lets readline act on them one by one. Linux-specific; macOS posts Unicode events instead of keys.
pub const TERMINAL_PASTE_THRESHOLD: usize = 64;

/// One thing to do, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Send these steps (at most `MAX_TYPE_STEPS`, cut where no key is held).
    Type(Vec<Step>),
    /// Put `text` on the clipboard and send the paste chord (Ctrl+V, Ctrl+Shift+V in terminals).
    Paste(String),
}

fn press(code: u16) -> [Step; 2] {
    [Step { code, down: true }, Step { code, down: false }]
}

/// Ctrl(+Shift)+V. The `v` key is looked up in the layout (Dvorak, AZERTY…), since apps match the shortcut by keysym.
pub fn paste_chord(keyboard: &mut dyn Keyboard, terminal: bool) -> Vec<Step> {
    let v = keyboard
        .steps("v")
        .ok()
        .and_then(|s| s.into_iter().find(|s| s.down && !is_modifier_code(s.code)))
        .map_or(KEY_V, |s| s.code);
    let mut mods = vec![KEY_LEFTCTRL];
    if terminal {
        mods.push(KEY_LEFTSHIFT);
    }
    let mut out: Vec<Step> = mods.iter().map(|&code| Step { code, down: true }).collect();
    out.extend(press(v));
    out.extend(mods.iter().rev().map(|&code| Step { code, down: false }));
    out
}

/// Ctrl+Shift+U, the code point in hex, Space: GTK and IBus Unicode entry. None if the layout can't type the digits.
fn unicode_entry(keyboard: &mut dyn Keyboard, c: char) -> Option<Vec<Step>> {
    let hex = keyboard.steps(&format!("{:x}", c as u32)).ok()?;
    let mut out = vec![
        Step {
            code: KEY_LEFTCTRL,
            down: true,
        },
        Step {
            code: KEY_LEFTSHIFT,
            down: true,
        },
    ];
    out.extend(press(KEY_U));
    out.push(Step {
        code: KEY_LEFTSHIFT,
        down: false,
    });
    out.push(Step {
        code: KEY_LEFTCTRL,
        down: false,
    });
    out.extend(hex);
    out.extend(press(KEY_SPACE));
    Some(out)
}

/// Why nothing could be planned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Untypeable;

/// The actions for erasing `deleting` characters, inserting `text` and moving the caret `cursor_left` characters back.
/// `held` modifiers are released first, so they don't turn the typed keys into chords. `paste` = a clipboard tool exists.
pub fn plan(
    keyboard: &mut dyn Keyboard,
    deleting: usize,
    text: &str,
    cursor_left: usize,
    held: &[u16],
    terminal: bool,
    paste: bool,
) -> Result<Vec<Action>, Untypeable> {
    let plan = InsertionPlan::new(deleting as i64, text, cursor_left as i64);
    let mut before: Vec<Step> = held
        .iter()
        .map(|&code| Step { code, down: false })
        .collect();
    for _ in 0..plan.backspaces {
        before.extend(press(KEY_BACKSPACE));
    }
    let mut after = Vec::new();
    for _ in 0..plan.cursor_left {
        after.extend(press(KEY_LEFT));
    }
    // A CRLF is one grapheme (one line break, as macOS inserts it): one Enter, which keeps `cursor_left` exact.
    let body: String = plan.chunks.concat().replace("\r\n", "\n");
    let pasted = |before: Vec<Step>, after: Vec<Step>| {
        let mut out = vec![Action::Type(before), Action::Paste(body.clone())];
        if !after.is_empty() {
            out.push(Action::Type(after));
        }
        out
    };
    if paste && terminal && text::count(&body) > TERMINAL_PASTE_THRESHOLD {
        return Ok(pasted(before, after));
    }
    let typed = match keyboard.steps(&body) {
        Ok(steps) => steps,
        Err(_) if paste => return Ok(pasted(before, after)),
        Err(_) => {
            let mut steps = Vec::new();
            for c in body.chars() {
                let mut buf = [0u8; 4];
                match keyboard.steps(c.encode_utf8(&mut buf)) {
                    Ok(s) => steps.extend(s),
                    Err(_) => steps.extend(unicode_entry(keyboard, c).ok_or(Untypeable)?),
                }
            }
            steps
        }
    };
    let mut all = before;
    all.extend(typed);
    all.extend(after);
    Ok(split(all).into_iter().map(Action::Type).collect())
}

/// Cuts `steps` into requests of at most [`MAX_TYPE_STEPS`], only where no key is held: inputd releases whatever a
/// request left down, which would drop a Shift in the middle of a stroke.
pub fn split(steps: Vec<Step>) -> Vec<Vec<Step>> {
    split_at_most(steps, MAX_TYPE_STEPS)
}

fn split_at_most(steps: Vec<Step>, max: usize) -> Vec<Vec<Step>> {
    let mut out = Vec::new();
    let mut current: Vec<Step> = Vec::new();
    let mut boundary = 0; // length of `current` at its last point with no key down
    let mut down = 0i32;
    for s in steps {
        if current.len() == max {
            let rest = current.split_off(if boundary == 0 { max } else { boundary });
            out.push(std::mem::replace(&mut current, rest));
            boundary = if down == 0 { current.len() } else { 0 };
        }
        current.push(s);
        down += if s.down { 1 } else { -1 };
        if down <= 0 {
            down = 0;
            boundary = current.len();
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keyboard::fake::FakeKeyboard;

    fn s(code: u16, down: bool) -> Step {
        Step { code, down }
    }

    fn typed(actions: &[Action]) -> Vec<Step> {
        actions
            .iter()
            .flat_map(|a| match a {
                Action::Type(s) => s.clone(),
                Action::Paste(_) => vec![],
            })
            .collect()
    }

    #[test]
    fn erase_type_and_move_the_caret() {
        let mut k = FakeKeyboard::default();
        let a = plan(&mut k, 2, "Hi", 1, &[KEY_LEFTSHIFT], false, true).unwrap();
        assert_eq!(
            typed(&a),
            [
                s(KEY_LEFTSHIFT, false),
                s(KEY_BACKSPACE, true),
                s(KEY_BACKSPACE, false),
                s(KEY_BACKSPACE, true),
                s(KEY_BACKSPACE, false),
                s(KEY_LEFTSHIFT, true),
                s(35, true),
                s(35, false),
                s(KEY_LEFTSHIFT, false),
                s(23, true),
                s(23, false),
                s(KEY_LEFT, true),
                s(KEY_LEFT, false),
            ]
        );
        assert_eq!(a.len(), 1);
    }

    #[test]
    fn crlf_is_one_line_break() {
        let mut k = FakeKeyboard::default();
        let a = plan(&mut k, 0, "a\r\nb", 2, &[], false, false).unwrap();
        let mut want = k.steps("a\nb").unwrap();
        want.extend(press(KEY_LEFT));
        want.extend(press(KEY_LEFT));
        assert_eq!(typed(&a), want);
        let a = plan(&mut k, 0, "café\r\n", 0, &[], false, true).unwrap();
        assert!(a.contains(&Action::Paste("café\n".into())));
    }

    #[test]
    fn caret_never_moves_past_the_inserted_text() {
        let mut k = FakeKeyboard::default();
        let a = plan(&mut k, 0, "ab", 9, &[], false, false).unwrap();
        assert_eq!(typed(&a).iter().filter(|s| s.code == KEY_LEFT).count(), 4);
    }

    #[test]
    fn unmappable_characters_are_pasted_when_a_clipboard_exists() {
        let mut k = FakeKeyboard::default();
        let a = plan(&mut k, 1, "café", 2, &[], false, true).unwrap();
        assert_eq!(
            a,
            [
                Action::Type(vec![s(KEY_BACKSPACE, true), s(KEY_BACKSPACE, false)]),
                Action::Paste("café".into()),
                Action::Type(vec![
                    s(KEY_LEFT, true),
                    s(KEY_LEFT, false),
                    s(KEY_LEFT, true),
                    s(KEY_LEFT, false)
                ]),
            ]
        );
    }

    #[test]
    fn without_a_clipboard_unmappable_characters_use_unicode_entry() {
        let mut k = FakeKeyboard::default();
        let a = plan(&mut k, 0, "é", 0, &[], false, false).unwrap();
        let steps = typed(&a);
        assert_eq!(steps[..2], [s(KEY_LEFTCTRL, true), s(KEY_LEFTSHIFT, true)]);
        assert_eq!(steps[2..4], press(KEY_U));
        // e9 then Space
        assert_eq!(steps[6..8], press(18));
        assert_eq!(steps[8..10], press(10));
        assert_eq!(steps[10..], press(KEY_SPACE));
    }

    #[test]
    fn long_terminal_text_is_pasted_with_ctrl_shift_v() {
        let mut k = FakeKeyboard::default();
        let long = "x".repeat(TERMINAL_PASTE_THRESHOLD + 1);
        let a = plan(&mut k, 0, &long, 0, &[], true, true).unwrap();
        assert_eq!(a, [Action::Type(vec![]), Action::Paste(long.clone())]);
        let short = "x".repeat(TERMINAL_PASTE_THRESHOLD);
        assert!(matches!(
            plan(&mut k, 0, &short, 0, &[], true, true).unwrap()[..],
            [Action::Type(_)]
        ));
        // Not in other apps, and not without a clipboard tool.
        assert!(matches!(
            plan(&mut k, 0, &long, 0, &[], false, true).unwrap()[..],
            [Action::Type(_)]
        ));
        assert_eq!(
            paste_chord(&mut k, true),
            [
                s(KEY_LEFTCTRL, true),
                s(KEY_LEFTSHIFT, true),
                s(KEY_V, true),
                s(KEY_V, false),
                s(KEY_LEFTSHIFT, false),
                s(KEY_LEFTCTRL, false)
            ]
        );
        assert_eq!(paste_chord(&mut k, false).len(), 4);
    }

    #[test]
    fn splitting_cuts_only_between_strokes() {
        // Shift, a, a, Shift ×3: 4 steps each with Shift held inside.
        let stroke = [s(42, true), s(30, true), s(30, false), s(42, false)];
        let steps: Vec<Step> = stroke.iter().cycle().take(12).copied().collect();
        let parts = split_at_most(steps.clone(), 6);
        assert_eq!(parts.iter().map(Vec::len).collect::<Vec<_>>(), [4, 4, 4]);
        assert_eq!(parts.concat(), steps);
        for p in &parts {
            assert_eq!(p.iter().filter(|s| s.down).count(), p.len() / 2);
        }
        // Plain presses fill each request.
        let plain: Vec<Step> = press(30).iter().cycle().take(10).copied().collect();
        assert_eq!(
            split_at_most(plain, 4)
                .iter()
                .map(Vec::len)
                .collect::<Vec<_>>(),
            [4, 4, 2]
        );
        // A stroke longer than a request is cut anyway (never an infinite loop).
        let held: Vec<Step> = (0..6).map(|i| s(30 + i, true)).collect();
        assert_eq!(split_at_most(held, 4).concat().len(), 6);
        assert!(split(vec![]).is_empty());
    }

    #[test]
    fn huge_text_fits_in_frames() {
        let mut k = FakeKeyboard::default();
        let text = "Ab".repeat(10_000);
        let a = plan(&mut k, 0, &text, 0, &[], false, false).unwrap();
        assert!(a.len() > 1);
        for action in &a {
            let Action::Type(steps) = action else {
                panic!()
            };
            assert!(steps.len() <= MAX_TYPE_STEPS);
            assert!(!steps.is_empty());
        }
        assert_eq!(typed(&a).len(), 10_000 * 6);
    }
}
