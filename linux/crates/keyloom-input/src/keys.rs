//! evdev key codes the input layer and the agent use by name (`linux/input-event-codes.h`), and the keyboard test.

use keyloom_ipc::inputd::Step;

pub const KEY_ESC: u16 = 1;
pub const KEY_BACKSPACE: u16 = 14;
pub const KEY_TAB: u16 = 15;
pub const KEY_ENTER: u16 = 28;
pub const KEY_LEFTCTRL: u16 = 29;
pub const KEY_LEFTSHIFT: u16 = 42;
pub const KEY_RIGHTSHIFT: u16 = 54;
pub const KEY_LEFTALT: u16 = 56;
pub const KEY_SPACE: u16 = 57;
pub const KEY_RIGHTCTRL: u16 = 97;
pub const KEY_RIGHTALT: u16 = 100;
pub const KEY_LEFT: u16 = 105;
pub const KEY_RIGHT: u16 = 106;
pub const KEY_LEFTMETA: u16 = 125;
pub const KEY_RIGHTMETA: u16 = 126;
pub const KEY_U: u16 = 22;
pub const KEY_V: u16 = 47;

/// KEY_A … KEY_Z (not contiguous: they follow the QWERTY rows).
pub const LETTERS: [u16; 26] = [
    30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45,
    21, 44,
];

/// Highest key code the virtual keyboard declares and types (KEY_ESC…KEY_MICMUTE and the rest of the first page;
/// mouse buttons and joystick codes start at 0x100).
pub const MAX_TYPED_CODE: u16 = 0xff;

/// Name of the uinput device keyloom-inputd types through. Enumeration skips it so typed text never loops back.
pub const VIRTUAL_KEYBOARD_NAME: &str = "Keyloom virtual keyboard";

/// A real keyboard: `EV_KEY` with every letter and Enter, and not our own virtual device.
pub fn is_keyboard(name: Option<&str>, has_key: impl Fn(u16) -> bool) -> bool {
    name != Some(VIRTUAL_KEYBOARD_NAME) && has_key(KEY_ENTER) && LETTERS.iter().all(|&k| has_key(k))
}

/// `/dev/input` entries keyloom reads: `event<N>`.
pub fn is_event_node(file_name: &str) -> bool {
    file_name
        .strip_prefix("event")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// `true` when a device's udev database record (`/run/udev/data/c<major>:<minor>`) assigns it to a seat other than
/// seat0. inputd forwards keys only to seat0's active session, so another seat's keyboard must not be read
/// (multi-seat). No record or no `ID_SEAT` means seat0, as in logind.
pub fn on_other_seat(udev_record: &str) -> bool {
    udev_record
        .lines()
        .filter_map(|l| l.strip_prefix("E:ID_SEAT="))
        .any(|seat| !seat.is_empty() && seat != "seat0")
}

/// Rejects steps the virtual keyboard can't type (codes outside KEY_ESC…0xff).
pub fn validate_steps(steps: &[Step]) -> Result<(), String> {
    match steps
        .iter()
        .find(|s| s.code == 0 || s.code > MAX_TYPED_CODE)
    {
        Some(s) => Err(format!("key code {} is not typeable", s.code)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboards_need_letters_and_enter_and_are_not_our_device() {
        let full = |k: u16| k < 0x100;
        assert!(is_keyboard(Some("AT Translated Set 2 keyboard"), full));
        assert!(is_keyboard(None, full));
        assert!(!is_keyboard(Some(VIRTUAL_KEYBOARD_NAME), full));
        // Power button, media remote: some keys but no letters.
        assert!(!is_keyboard(Some("Power Button"), |k| k == 116));
        assert!(!is_keyboard(Some("Numpad"), |k| k == KEY_ENTER || (71..=83).contains(&k)));
        assert!(!is_keyboard(Some("No enter"), |k| k != KEY_ENTER && k < 0x100));
    }

    #[test]
    fn keyboards_assigned_to_another_seat_are_skipped() {
        assert!(!on_other_seat(""));
        assert!(!on_other_seat("I:1\nG:seat\nE:ID_INPUT_KEYBOARD=1\n"));
        assert!(!on_other_seat("E:ID_SEAT=seat0\n"));
        assert!(!on_other_seat("E:ID_SEAT=\n"));
        assert!(on_other_seat("G:seat\nE:ID_SEAT=seat1\nE:ID_INPUT=1\n"));
        assert!(!on_other_seat("E:ID_SEAT_X=seat1\n"));
    }

    #[test]
    fn letters_are_the_26_distinct_alpha_codes() {
        let mut l = LETTERS.to_vec();
        l.sort();
        l.dedup();
        assert_eq!(l.len(), 26);
        assert_eq!(LETTERS[0], 30); // A
        assert_eq!(LETTERS[25], 44); // Z
    }

    #[test]
    fn event_nodes() {
        assert!(is_event_node("event0"));
        assert!(is_event_node("event17"));
        assert!(!is_event_node("event"));
        assert!(!is_event_node("mouse0"));
        assert!(!is_event_node("by-id"));
        assert!(!is_event_node("event1a"));
    }

    #[test]
    fn only_first_page_codes_are_typeable() {
        assert!(
            validate_steps(&[
                Step {
                    code: 30,
                    down: true
                },
                Step {
                    code: 255,
                    down: false
                }
            ])
            .is_ok()
        );
        assert_eq!(
            validate_steps(&[Step {
                code: 0x110,
                down: true
            }])
            .unwrap_err(),
            "key code 272 is not typeable"
        );
        assert!(
            validate_steps(&[Step {
                code: 0,
                down: true
            }])
            .is_err()
        );
        assert!(validate_steps(&[]).is_ok());
    }
}
