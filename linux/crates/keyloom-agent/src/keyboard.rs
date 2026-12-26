//! Key events → (text, modifier mask) for `KeystrokeEngine::key`, and text → key steps for typing: the Linux
//! counterpart of the tap callback's `keyboardGetUnicodeString` + `CGEventFlags`, and of the Unicode payload of posted
//! events. The real implementation is xkbcommon with the user's layout ([`XkbKeyboard`]); tests use a fake.

use keyloom_input::keys::{
    KEY_LEFTALT, KEY_LEFTCTRL, KEY_LEFTMETA, KEY_LEFTSHIFT, KEY_RIGHTALT, KEY_RIGHTCTRL,
    KEY_RIGHTMETA, KEY_RIGHTSHIFT,
};
use keyloom_ipc::inputd::{KeyValue, Step};

/// What one key press produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyPress {
    pub text: String,
    /// `KeyEffect::MASK_*` bits plus `KeyEffect::FLAG_DEAD_KEY`.
    pub flags: u64,
    /// The keysym's name after modifiers (`p`, `P`, `F12`), matched against the pause accelerator.
    pub key: String,
}

/// Not `Send`: xkbcommon's handles aren't; the agent's state lives on one thread.
pub trait Keyboard {
    /// One evdev key event; Some for presses and repeats, None for releases.
    fn feed(&mut self, code: u16, value: KeyValue) -> Option<KeyPress>;
    /// Forgets held keys and pending compositions (device change, session switch, reconnect).
    fn reset(&mut self);
    /// Steps that type `text` on the active layout, or the first character it can't produce.
    fn steps(&mut self, text: &str) -> Result<Vec<Step>, char>;
    /// Modifier keys the user is holding now (evdev codes), released before typing.
    fn held_modifiers(&self) -> Vec<u16>;
    /// Layout name for the status (`us`, `de(nodeadkeys)`).
    fn layout_name(&self) -> String;
}

/// Shift, Ctrl, Alt, AltGr and Super by their usual physical keys: recognises the modifier steps of a typed sequence.
pub fn is_modifier_code(code: u16) -> bool {
    matches!(
        code,
        KEY_LEFTSHIFT
            | KEY_RIGHTSHIFT
            | KEY_LEFTCTRL
            | KEY_RIGHTCTRL
            | KEY_LEFTALT
            | KEY_RIGHTALT
            | KEY_LEFTMETA
            | KEY_RIGHTMETA
    )
}

#[cfg(target_os = "linux")]
pub use xkb::XkbKeyboard;

#[cfg(target_os = "linux")]
mod xkb {
    use super::*;
    use keyloom_core::KeyEffect;
    use keyloom_input::keymap::{Keymap, ReverseMap, Translator};
    use std::collections::HashMap;

    /// xkbcommon with the user's layout: the Translator tracks modifiers, locks and layout switches from the events.
    pub struct XkbKeyboard {
        keymap: Keymap,
        translator: Translator,
        reverse: HashMap<u32, ReverseMap>,
        name: String,
    }

    impl XkbKeyboard {
        pub fn new(keymap: Keymap, name: String) -> Self {
            XkbKeyboard {
                translator: keymap.translator(),
                keymap,
                reverse: HashMap::new(),
                name,
            }
        }

        fn reverse(&mut self) -> &ReverseMap {
            let group = self.translator.layout();
            let keymap = &self.keymap;
            self.reverse
                .entry(group)
                .or_insert_with(|| keymap.reverse(group))
        }
    }

    impl Keyboard for XkbKeyboard {
        fn feed(&mut self, code: u16, value: KeyValue) -> Option<KeyPress> {
            let out = self.translator.feed(code, value)?;
            let dead = if out.composing {
                KeyEffect::FLAG_DEAD_KEY
            } else {
                0
            };
            Some(KeyPress {
                text: out.text,
                flags: out.mask | dead,
                key: keyloom_input::keymap::keysym_name(out.keysym),
            })
        }

        fn reset(&mut self) {
            self.translator.reset();
        }

        fn steps(&mut self, text: &str) -> Result<Vec<Step>, char> {
            self.reverse().steps(text)
        }

        fn held_modifiers(&self) -> Vec<u16> {
            self.translator.held_modifiers()
        }

        fn layout_name(&self) -> String {
            self.name.clone()
        }
    }
}

/// A US-QWERTY stand-in for tests (and the agent's logic on macOS, where XKB doesn't exist).
#[cfg(test)]
pub mod fake {
    use super::*;
    use keyloom_core::KeyEffect;
    use std::collections::BTreeSet;

    const ROWS: [(u16, char, char); 47] = [
        (2, '1', '!'),
        (3, '2', '@'),
        (4, '3', '#'),
        (5, '4', '$'),
        (6, '5', '%'),
        (7, '6', '^'),
        (8, '7', '&'),
        (9, '8', '*'),
        (10, '9', '('),
        (11, '0', ')'),
        (12, '-', '_'),
        (13, '=', '+'),
        (16, 'q', 'Q'),
        (17, 'w', 'W'),
        (18, 'e', 'E'),
        (19, 'r', 'R'),
        (20, 't', 'T'),
        (21, 'y', 'Y'),
        (22, 'u', 'U'),
        (23, 'i', 'I'),
        (24, 'o', 'O'),
        (25, 'p', 'P'),
        (26, '[', '{'),
        (27, ']', '}'),
        (30, 'a', 'A'),
        (31, 's', 'S'),
        (32, 'd', 'D'),
        (33, 'f', 'F'),
        (34, 'g', 'G'),
        (35, 'h', 'H'),
        (36, 'j', 'J'),
        (37, 'k', 'K'),
        (38, 'l', 'L'),
        (39, ';', ':'),
        (40, '\'', '"'),
        (41, '`', '~'),
        (43, '\\', '|'),
        (44, 'z', 'Z'),
        (45, 'x', 'X'),
        (46, 'c', 'C'),
        (47, 'v', 'V'),
        (48, 'b', 'B'),
        (49, 'n', 'N'),
        (50, 'm', 'M'),
        (51, ',', '<'),
        (52, '.', '>'),
        (53, '/', '?'),
    ];

    /// Code + shift for a character, with Space and Return.
    pub fn stroke(c: char) -> Option<(u16, bool)> {
        match c {
            ' ' => Some((57, false)),
            '\n' => Some((28, false)),
            _ => ROWS.iter().find_map(|&(code, lo, hi)| {
                (c == lo)
                    .then_some((code, false))
                    .or((c == hi).then_some((code, true)))
            }),
        }
    }

    /// The character a key types (for decoding typed steps in tests).
    pub fn char_for(code: u16, shift: bool) -> Option<char> {
        match code {
            57 => Some(' '),
            28 => Some('\n'),
            _ => ROWS
                .iter()
                .find(|r| r.0 == code)
                .map(|r| if shift { r.2 } else { r.1 }),
        }
    }

    /// Key events (down, up) that type `text` by hand, as a user would.
    pub fn presses(text: &str) -> Vec<(u16, KeyValue)> {
        let mut out = Vec::new();
        for c in text.chars() {
            let (code, shift) = stroke(c).expect("typeable");
            if shift {
                out.push((KEY_LEFTSHIFT, KeyValue::Down));
            }
            out.push((code, KeyValue::Down));
            out.push((code, KeyValue::Up));
            if shift {
                out.push((KEY_LEFTSHIFT, KeyValue::Up));
            }
        }
        out
    }

    /// Held modifier keys by physical code (Right Alt is a plain Alt, as on us).
    #[derive(Default)]
    pub struct FakeKeyboard {
        held: BTreeSet<u16>,
    }

    impl FakeKeyboard {
        fn mask(&self) -> u64 {
            self.held.iter().fold(0, |m, &code| {
                m | match code {
                    KEY_LEFTSHIFT | KEY_RIGHTSHIFT => KeyEffect::MASK_SHIFT,
                    KEY_LEFTCTRL | KEY_RIGHTCTRL => KeyEffect::MASK_CONTROL,
                    KEY_LEFTALT | KEY_RIGHTALT => KeyEffect::MASK_ALT,
                    _ => KeyEffect::MASK_SUPER,
                }
            })
        }
    }

    impl Keyboard for FakeKeyboard {
        fn feed(&mut self, code: u16, value: KeyValue) -> Option<KeyPress> {
            if value == KeyValue::Up {
                self.held.remove(&code);
                return None;
            }
            let flags = self.mask();
            if is_modifier_code(code) {
                self.held.insert(code);
            }
            let shift = flags & KeyEffect::MASK_SHIFT != 0;
            let text = match code {
                57 => " ".to_string(),
                28 => "\r".to_string(),
                _ => ROWS
                    .iter()
                    .find(|r| r.0 == code)
                    .map(|r| if shift { r.2 } else { r.1 }.to_string())
                    .unwrap_or_default(),
            };
            let key = match code {
                57 => "space".to_string(),
                28 => "Return".to_string(),
                _ => text.clone(),
            };
            Some(KeyPress { text, flags, key })
        }

        fn reset(&mut self) {
            self.held.clear();
        }

        fn steps(&mut self, text: &str) -> Result<Vec<Step>, char> {
            let mut out = Vec::new();
            for c in text.chars() {
                let (code, shift) = stroke(c).ok_or(c)?;
                if shift {
                    out.push(Step {
                        code: KEY_LEFTSHIFT,
                        down: true,
                    });
                }
                out.push(Step { code, down: true });
                out.push(Step { code, down: false });
                if shift {
                    out.push(Step {
                        code: KEY_LEFTSHIFT,
                        down: false,
                    });
                }
            }
            Ok(out)
        }

        fn held_modifiers(&self) -> Vec<u16> {
            self.held.iter().copied().collect()
        }

        fn layout_name(&self) -> String {
            "us".into()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fake_keyboard_round_trips_ascii() {
        let mut k = fake::FakeKeyboard::default();
        let mut typed = String::new();
        for (code, value) in fake::presses("Hello, World!") {
            if let Some(p) = k.feed(code, value) {
                typed.push_str(&p.text);
            }
        }
        assert_eq!(typed, "Hello, World!");
        assert_eq!(k.steps("é"), Err('é'));
    }

    #[cfg(target_os = "linux")]
    mod xkb {
        use super::super::*;
        use keyloom_core::{KeyEffect, KeystrokeEngine};
        use keyloom_input::Rmlvo;
        use keyloom_input::keymap::Keymap;

        fn keyboard(layout: &str) -> XkbKeyboard {
            let r = Rmlvo {
                layout: layout.into(),
                ..Rmlvo::default()
            };
            XkbKeyboard::new(
                Keymap::new(&r, "en_US.UTF-8".as_ref()).unwrap(),
                layout.into(),
            )
        }

        fn press(k: &mut XkbKeyboard, code: u16) -> KeyPress {
            let p = k.feed(code, KeyValue::Down).unwrap();
            k.feed(code, KeyValue::Up);
            p
        }

        #[test]
        fn us_text_and_modifier_mask() {
            let mut k = keyboard("us");
            assert_eq!(
                press(&mut k, 30),
                KeyPress {
                    text: "a".into(),
                    flags: 0,
                    key: "a".into(),
                }
            );
            k.feed(KEY_LEFTSHIFT, KeyValue::Down);
            assert_eq!(press(&mut k, 30).flags, KeyEffect::MASK_SHIFT);
            k.feed(KEY_LEFTSHIFT, KeyValue::Up);
            // Right Alt is a plain Alt on us: a command chord, which resets.
            k.feed(KEY_RIGHTALT, KeyValue::Down);
            let p = press(&mut k, 30);
            assert_eq!(p.flags, KeyEffect::MASK_ALT);
            assert_eq!(KeyEffect::classify(30, p.flags, &p.text), KeyEffect::Reset);
            k.feed(KEY_RIGHTALT, KeyValue::Up);
            assert_eq!(k.held_modifiers(), Vec::<u16>::new());
        }

        #[test]
        fn german_altgr_and_dead_keys() {
            let mut k = keyboard("de");
            // AltGr+q = @: third-level text, appended.
            k.feed(KEY_RIGHTALT, KeyValue::Down);
            let at = press(&mut k, 16);
            k.feed(KEY_RIGHTALT, KeyValue::Up);
            assert_eq!(at.text, "@");
            assert_eq!(at.flags, KeyEffect::MASK_ALTGR);
            assert_eq!(
                KeyEffect::classify(16, at.flags, &at.text),
                KeyEffect::Append
            );
            // ´ then e = é: the dead key keeps the buffer, the composed character completes a shortcut.
            let mut engine =
                KeystrokeEngine::new(keyloom_core::ShortcutIndex::from_pairs([("@é", "x")]));
            assert!(engine.key(16, at.flags, &at.text).is_none());
            let dead = press(&mut k, 13);
            assert_eq!(
                dead.flags & KeyEffect::FLAG_DEAD_KEY,
                KeyEffect::FLAG_DEAD_KEY
            );
            assert!(engine.key(13, dead.flags, &dead.text).is_none());
            let e = press(&mut k, 18);
            assert_eq!(e.text, "é");
            assert_eq!(e.flags, 0);
            assert!(engine.key(18, e.flags, &e.text).is_some());
            // Typing back: é is the dead-key sequence on de.
            let steps = k.steps("é@").unwrap();
            assert_eq!(
                steps[..4],
                [
                    Step {
                        code: 13,
                        down: true
                    },
                    Step {
                        code: 13,
                        down: false
                    },
                    Step {
                        code: 18,
                        down: true
                    },
                    Step {
                        code: 18,
                        down: false
                    },
                ]
            );
            assert_eq!(
                steps[4],
                Step {
                    code: KEY_RIGHTALT,
                    down: true
                }
            );
            assert_eq!(k.layout_name(), "de");
        }
    }
}
