//! XKB keymaps (xkbcommon): key code → character for the agent's matching (the Linux counterpart of
//! `UCKeyTranslate`), and character → key strokes for typing through the virtual keyboard, including dead-key
//! sequences (`é` = `dead_acute`, `e` on many layouts) resolved with the user's locale compose table.
//!
//! Key codes are evdev codes everywhere in this API; XKB key codes are evdev + 8.

use crate::keys::{KEY_ENTER, KEY_TAB};
use crate::layout::Rmlvo;
use keyloom_core::KeyEffect;
use keyloom_ipc::inputd::{KeyValue, Step};
use std::collections::{BTreeSet, HashMap};
use std::ffi::OsString;
use std::io;
use xkbcommon::xkb::{self, Keysym, compose};

const EVDEV_OFFSET: u32 = 8;

/// A compiled keymap plus the compose table of the user's locale (None when the locale has none).
pub struct Keymap {
    keymap: xkb::Keymap,
    compose: Option<compose::Table>,
}

/// The locale whose compose table applies: `LC_ALL`, `LC_CTYPE`, `LANG`, else `C`.
pub fn compose_locale() -> OsString {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .find_map(|k| std::env::var_os(k).filter(|v| !v.is_empty()))
        .unwrap_or_else(|| "C".into())
}

impl Keymap {
    /// Compiles `rmlvo` (environment defaults are ignored: detection already chose) with the compose table of `locale`.
    pub fn new(rmlvo: &Rmlvo, locale: &std::ffi::OsStr) -> io::Result<Self> {
        let ctx = xkb::Context::new(xkb::CONTEXT_NO_ENVIRONMENT_NAMES);
        let keymap = xkb::Keymap::new_from_names(
            &ctx,
            &rmlvo.rules,
            &rmlvo.model,
            &rmlvo.layout,
            &rmlvo.variant,
            Some(rmlvo.options.clone()),
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "XKB can't compile layout '{}' variant '{}' options '{}'",
                    rmlvo.layout, rmlvo.variant, rmlvo.options
                ),
            )
        })?;
        let compose = compose::Table::new_from_locale(&ctx, locale, compose::COMPILE_NO_FLAGS).ok();
        Ok(Keymap { keymap, compose })
    }

    pub fn num_layouts(&self) -> u32 {
        self.keymap.num_layouts()
    }

    pub fn translator(&self) -> Translator {
        // Core modifier names: xkeyboard-config maps Alt to Mod1, NumLock to Mod2, Super to Mod4 and LevelThree (AltGr)
        // to Mod5 on every layout, and libxkbcommon < 1.8 can't query virtual modifiers in a state.
        let index = |name: &str| self.keymap.mod_get_index(name);
        let mods = [
            (xkb::MOD_NAME_SHIFT, KeyEffect::MASK_SHIFT),
            (xkb::MOD_NAME_CAPS, KeyEffect::MASK_CAPS_LOCK),
            (xkb::MOD_NAME_CTRL, KeyEffect::MASK_CONTROL),
            (xkb::MOD_NAME_ALT, KeyEffect::MASK_ALT),
            (xkb::MOD_NAME_NUM, KeyEffect::MASK_NUM_LOCK),
            (xkb::MOD_NAME_LOGO, KeyEffect::MASK_SUPER),
            (xkb::MOD_NAME_ISO_LEVEL3_SHIFT, KeyEffect::MASK_ALTGR),
        ]
        .into_iter()
        .map(|(name, bit)| (index(name), bit))
        .filter(|(i, _)| *i != xkb::MOD_INVALID)
        .collect();
        // Probed on a fresh state: a lock key changes the locked modifiers too and isn't released before typing.
        let (min, max) = (
            self.keymap.min_keycode().raw(),
            self.keymap.max_keycode().raw(),
        );
        let modifier_keys = (min.max(EVDEV_OFFSET)..=max.min(EVDEV_OFFSET + u16::MAX as u32))
            .filter(|&k| {
                let mut probe = xkb::State::new(&self.keymap);
                probe.update_key(xkb::Keycode::new(k), xkb::KeyDirection::Down);
                probe.serialize_mods(xkb::STATE_MODS_DEPRESSED) != 0
                    && probe.serialize_mods(xkb::STATE_MODS_LOCKED) == 0
            })
            .map(|k| (k - EVDEV_OFFSET) as u16)
            .collect();
        Translator {
            mods,
            modifier_keys,
            held: BTreeSet::new(),
            state: xkb::State::new(&self.keymap),
            compose: self
                .compose
                .as_ref()
                .map(|t| compose::State::new(t, compose::STATE_NO_FLAGS)),
        }
    }

    /// Characters → strokes for layout (group) `layout`.
    pub fn reverse(&self, layout: u32) -> ReverseMap {
        ReverseMap::build(self, layout)
    }
}

/// What a key press produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyOutput {
    /// The keysym after modifiers (e.g. `BackSpace`, `Left`, `dead_acute`, `a`).
    pub keysym: u32,
    /// The text it types after composition: empty for non-character keys, for a dead key waiting for its base
    /// character, and for a cancelled composition.
    pub text: String,
    /// `KeyEffect::MASK_*` bits of the modifiers in effect for this press (before the key itself acts), by XKB
    /// modifier, so remapped modifiers (`caps:ctrl_modifier`, AltGr vs. a plain right Alt) report their real role.
    pub mask: u64,
    /// A dead key or Compose sequence is in progress after this press (`KeyEffect::FLAG_DEAD_KEY`). False once it
    /// composes or is cancelled (a cancelled sequence types nothing, so the press resets the buffer).
    pub composing: bool,
}

/// Tracks modifiers, lock keys and layout switches from the key events themselves, like a compositor does.
pub struct Translator {
    state: xkb::State,
    compose: Option<compose::State>,
    /// (XKB modifier index, `KeyEffect` mask bit) for the modifiers this keymap defines.
    mods: Vec<(xkb::ModIndex, u64)>,
    /// Keys that set a modifier while held (Shift, Ctrl, Alt, AltGr, Super, or whatever the options map to them; not
    /// lock keys), evdev codes.
    modifier_keys: BTreeSet<u16>,
    /// Those of them held down now.
    held: BTreeSet<u16>,
}

impl Translator {
    /// Feeds one evdev key event. Returns output for presses and repeats, None for releases.
    pub fn feed(&mut self, code: u16, value: KeyValue) -> Option<KeyOutput> {
        let kc = xkb::Keycode::new(code as u32 + EVDEV_OFFSET);
        let out = (value != KeyValue::Up).then(|| {
            let sym = self.state.key_get_one_sym(kc);
            let mut text = self.state.key_get_utf8(kc);
            let mask = self.mask();
            let Some(c) = self.compose.as_mut() else {
                // No compose table for this locale: a dead key still starts a sequence the focused app composes.
                return KeyOutput {
                    keysym: sym.raw(),
                    text,
                    mask,
                    composing: is_dead(sym.raw()),
                };
            };
            // Modifier keysyms are ignored by the compose state: Shift for a capital continues the sequence.
            if c.feed(sym) == compose::FeedResult::Accepted {
                match c.status() {
                    compose::Status::Composing => text.clear(),
                    compose::Status::Composed => {
                        text = c.utf8().unwrap_or_default();
                        c.reset();
                    }
                    compose::Status::Cancelled => {
                        text.clear();
                        c.reset();
                    }
                    compose::Status::Nothing => {}
                }
            }
            KeyOutput {
                keysym: sym.raw(),
                text,
                mask,
                composing: c.status() == compose::Status::Composing,
            }
        });
        match value {
            KeyValue::Down => {
                self.state.update_key(kc, xkb::KeyDirection::Down);
                if self.modifier_keys.contains(&code) {
                    self.held.insert(code);
                }
            }
            KeyValue::Up => {
                self.state.update_key(kc, xkb::KeyDirection::Up);
                self.held.remove(&code);
            }
            KeyValue::Repeat => {}
        }
        out
    }

    /// `KeyEffect::MASK_*` bits of the modifiers in effect now (depressed, latched and locked).
    pub fn mask(&self) -> u64 {
        self.mods
            .iter()
            .filter(|(i, _)| {
                self.state
                    .mod_index_is_active(*i, xkb::STATE_MODS_EFFECTIVE)
            })
            .fold(0, |m, (_, bit)| m | bit)
    }

    /// Modifier keys the user is holding now (evdev codes, ascending), to release before typing.
    pub fn held_modifiers(&self) -> Vec<u16> {
        self.held.iter().copied().collect()
    }

    /// The active layout (group) index, e.g. after a `grp:alt_shift_toggle` switch.
    pub fn layout(&self) -> u32 {
        self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE)
    }

    /// Forgets held keys and pending compositions (keyboard unplugged, session switched). Locks and the layout survive.
    pub fn reset(&mut self) {
        let locked = self.state.serialize_mods(xkb::STATE_MODS_LOCKED);
        let group = self.state.serialize_layout(xkb::STATE_LAYOUT_LOCKED);
        self.state = xkb::State::new(&self.state.get_keymap());
        self.state.update_mask(0, 0, locked, 0, 0, group);
        self.held.clear();
        if let Some(c) = self.compose.as_mut() {
            c.reset();
        }
    }
}

/// One key press: hold `mods` (evdev codes, in order), press and release `code`, release `mods`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stroke {
    pub code: u16,
    pub mods: Vec<u16>,
}

/// Characters a layout can type, each as one stroke or a dead-key sequence.
#[derive(Debug, Clone, Default)]
pub struct ReverseMap {
    map: HashMap<char, Vec<Stroke>>,
}

/// Keypad keysyms (`KP_Multiply`, …): terminals in application-keypad mode treat them as keys, not text.
fn is_keypad(sym: u32) -> bool {
    (0xff80..=0xffbd).contains(&sym)
}

/// The XKB name of a keysym (`p`, `P`, `F12`, `space`); GTK accelerators name their key the same way.
pub fn keysym_name(sym: u32) -> String {
    xkb::keysym_get_name(Keysym::new(sym))
}

fn is_dead(sym: u32) -> bool {
    (0xfe50..=0xfe93).contains(&sym)
}

impl ReverseMap {
    fn build(km: &Keymap, layout: u32) -> Self {
        let keymap = &km.keymap;
        let (min, max) = (keymap.min_keycode().raw(), keymap.max_keycode().raw());
        let codes = || {
            (min..=max).filter(|&k| {
                k >= EVDEV_OFFSET && k - EVDEV_OFFSET <= crate::keys::MAX_TYPED_CODE as u32
            })
        };
        // A key whose level-1 keysym is `sym`, preferring `prefer` (the usual physical key).
        let mod_key = |sym: u32, prefer: u32| -> Option<u32> {
            let has = |k: u32| {
                keymap
                    .key_get_syms_by_level(xkb::Keycode::new(k), layout, 0)
                    .iter()
                    .any(|s| s.raw() == sym)
            };
            if has(prefer) {
                Some(prefer)
            } else {
                codes().find(|&k| has(k))
            }
        };
        let shift = mod_key(0xffe1, 50); // Shift_L on LFSH
        let level3 = mod_key(0xfe03, 108); // ISO_Level3_Shift on RALT
        let level5 = mod_key(0xfe11, 92); // ISO_Level5_Shift
        let modifier_keys: Vec<u32> = [shift, level3, level5].into_iter().flatten().collect();
        let mut combos: Vec<Vec<u32>> = vec![vec![]];
        for k in &modifier_keys {
            let more: Vec<Vec<u32>> = combos
                .iter()
                .map(|c| [c.clone(), vec![*k]].concat())
                .collect();
            combos.extend(more);
        }
        combos.sort_by_key(Vec::len);

        let mut map: HashMap<char, Vec<Stroke>> = HashMap::new();
        map.insert(
            '\n',
            vec![Stroke {
                code: KEY_ENTER,
                mods: vec![],
            }],
        );
        map.insert(
            '\r',
            vec![Stroke {
                code: KEY_ENTER,
                mods: vec![],
            }],
        );
        map.insert(
            '\t',
            vec![Stroke {
                code: KEY_TAB,
                mods: vec![],
            }],
        );
        // Direct characters in discovery order (deterministic dead-key resolution below), and dead keys.
        let mut direct: Vec<(Keysym, Stroke)> = Vec::new();
        let mut dead: Vec<(Keysym, Stroke)> = Vec::new();
        for combo in &combos {
            let mut probe = xkb::State::new(keymap);
            for &k in combo {
                probe.update_key(xkb::Keycode::new(k), xkb::KeyDirection::Down);
            }
            let mods = probe.serialize_mods(xkb::STATE_MODS_DEPRESSED);
            let mut state = xkb::State::new(keymap);
            state.update_mask(mods, 0, 0, 0, 0, layout);
            for k in codes().filter(|k| !modifier_keys.contains(k)) {
                let sym = state.key_get_one_sym(xkb::Keycode::new(k));
                let raw = sym.raw();
                if raw == 0 || is_keypad(raw) {
                    continue;
                }
                let stroke = Stroke {
                    code: (k - EVDEV_OFFSET) as u16,
                    mods: combo.iter().map(|m| (m - EVDEV_OFFSET) as u16).collect(),
                };
                if is_dead(raw) {
                    if !dead.iter().any(|(s, _)| *s == sym) {
                        dead.push((sym, stroke));
                    }
                    continue;
                }
                let Some(c) = char::from_u32(xkb::keysym_to_utf32(sym))
                    .filter(|c| *c != '\0' && !c.is_control())
                else {
                    continue;
                };
                if let std::collections::hash_map::Entry::Vacant(e) = map.entry(c) {
                    e.insert(vec![stroke.clone()]);
                    direct.push((sym, stroke));
                }
            }
        }
        if let Some(table) = &km.compose {
            for (dsym, dstroke) in &dead {
                for (bsym, bstroke) in &direct {
                    let mut c = compose::State::new(table, compose::STATE_NO_FLAGS);
                    c.feed(*dsym);
                    c.feed(*bsym);
                    if c.status() != compose::Status::Composed {
                        continue;
                    }
                    let text = c.utf8().unwrap_or_default();
                    let mut chars = text.chars();
                    if let (Some(ch), None) = (chars.next(), chars.next()) {
                        map.entry(ch)
                            .or_insert_with(|| vec![dstroke.clone(), bstroke.clone()]);
                    }
                }
            }
        }
        ReverseMap { map }
    }

    pub fn strokes(&self, c: char) -> Option<&[Stroke]> {
        self.map.get(&c).map(Vec::as_slice)
    }

    pub fn can_type(&self, text: &str) -> bool {
        text.chars().all(|c| self.map.contains_key(&c))
    }

    /// Key steps typing `text`, or the first character the layout can't produce.
    pub fn steps(&self, text: &str) -> Result<Vec<Step>, char> {
        let mut out = Vec::new();
        for c in text.chars() {
            for s in self.strokes(c).ok_or(c)? {
                out.extend(s.mods.iter().map(|&code| Step { code, down: true }));
                out.push(Step {
                    code: s.code,
                    down: true,
                });
                out.push(Step {
                    code: s.code,
                    down: false,
                });
                out.extend(s.mods.iter().rev().map(|&code| Step { code, down: false }));
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::*;

    fn keymap(layout: &str, variant: &str) -> Keymap {
        let r = Rmlvo {
            layout: layout.into(),
            variant: variant.into(),
            ..Rmlvo::default()
        };
        Keymap::new(&r, "en_US.UTF-8".as_ref()).expect("xkb-data is installed")
    }

    fn type_codes(t: &mut Translator, presses: &[u16]) -> String {
        let mut s = String::new();
        for &code in presses {
            if let Some(o) = t.feed(code, KeyValue::Down) {
                s += &o.text;
            }
            t.feed(code, KeyValue::Up);
        }
        s
    }

    const KEY_A: u16 = 30;
    const KEY_E: u16 = 18;
    const KEY_Q: u16 = 16;
    const KEY_Y: u16 = 21;
    const KEY_Z: u16 = 44;
    const KEY_1: u16 = 2;
    const KEY_EQUAL: u16 = 13;

    #[test]
    fn us_translation_tracks_shift_and_caps_lock() {
        let km = keymap("us", "");
        let mut t = km.translator();
        assert_eq!(type_codes(&mut t, &[KEY_A, KEY_1]), "a1");
        t.feed(KEY_LEFTSHIFT, KeyValue::Down);
        assert_eq!(type_codes(&mut t, &[KEY_A, KEY_1]), "A!");
        t.feed(KEY_LEFTSHIFT, KeyValue::Up);
        type_codes(&mut t, &[58]); // Caps Lock
        assert_eq!(type_codes(&mut t, &[KEY_A]), "A");
        // Repeats produce text but don't change state; releases produce nothing.
        assert_eq!(t.feed(KEY_A, KeyValue::Repeat).unwrap().text, "A");
        assert_eq!(t.feed(KEY_A, KeyValue::Up), None);
        let bs = t.feed(KEY_BACKSPACE, KeyValue::Down).unwrap();
        assert_eq!(bs.keysym, 0xff08);
        // Reset forgets held keys but keeps Caps Lock.
        t.feed(KEY_LEFTSHIFT, KeyValue::Down);
        t.reset();
        assert_eq!(type_codes(&mut t, &[KEY_A]), "A");
    }

    #[test]
    fn layouts_change_the_translation() {
        let mut de = keymap("de", "").translator();
        assert_eq!(type_codes(&mut de, &[KEY_Y, KEY_Z]), "zy");
        let mut fr = keymap("fr", "").translator();
        assert_eq!(type_codes(&mut fr, &[KEY_Q, KEY_A, KEY_1]), "aq&");
    }

    #[test]
    fn dead_keys_compose() {
        let km = keymap("de", "");
        let mut t = km.translator();
        // de: ´ (dead_acute) is on the = key; dead_acute + e = é.
        let dead = t.feed(KEY_EQUAL, KeyValue::Down).unwrap();
        assert_eq!(dead.text, "");
        t.feed(KEY_EQUAL, KeyValue::Up);
        assert_eq!(type_codes(&mut t, &[KEY_E]), "é");
        // nodeadkeys: the same key types ´ directly.
        let mut nd = keymap("de", "nodeadkeys").translator();
        assert_eq!(type_codes(&mut nd, &[KEY_EQUAL]), "´");
    }

    fn press(t: &mut Translator, code: u16) -> KeyOutput {
        let o = t.feed(code, KeyValue::Down).unwrap();
        t.feed(code, KeyValue::Up);
        o
    }

    #[test]
    fn mask_reports_xkb_modifier_roles_and_held_keys() {
        let km = keymap("us", "");
        let mut t = km.translator();
        assert_eq!(press(&mut t, KEY_A).mask, 0);
        // Releasing one Shift while holding the other keeps Shift.
        t.feed(KEY_LEFTSHIFT, KeyValue::Down);
        t.feed(KEY_RIGHTSHIFT, KeyValue::Down);
        t.feed(KEY_LEFTSHIFT, KeyValue::Up);
        assert_eq!(press(&mut t, KEY_A).mask, KeyEffect::MASK_SHIFT);
        assert_eq!(t.held_modifiers(), [KEY_RIGHTSHIFT]);
        t.feed(KEY_RIGHTSHIFT, KeyValue::Up);
        // The modifier key's own press reports the state before it.
        assert_eq!(t.feed(KEY_LEFTCTRL, KeyValue::Down).unwrap().mask, 0);
        t.feed(KEY_LEFTMETA, KeyValue::Down);
        assert_eq!(
            press(&mut t, KEY_A).mask,
            KeyEffect::MASK_CONTROL | KeyEffect::MASK_SUPER
        );
        assert_eq!(t.held_modifiers(), [KEY_LEFTCTRL, KEY_LEFTMETA]);
        t.feed(KEY_LEFTCTRL, KeyValue::Up);
        t.feed(KEY_LEFTMETA, KeyValue::Up);
        // Right Alt is a plain Alt on us.
        t.feed(KEY_RIGHTALT, KeyValue::Down);
        assert_eq!(press(&mut t, KEY_A).mask, KeyEffect::MASK_ALT);
        t.feed(KEY_RIGHTALT, KeyValue::Up);
        // Caps Lock is a lock, not a held modifier.
        press(&mut t, 58);
        assert_eq!(t.held_modifiers(), Vec::<u16>::new());
        assert_eq!(press(&mut t, KEY_A).mask, KeyEffect::MASK_CAPS_LOCK);
        t.reset();
        assert_eq!(t.mask(), KeyEffect::MASK_CAPS_LOCK);

        // de: Right Alt is AltGr (ISO_Level3_Shift → Mod5).
        let de = keymap("de", "");
        let mut t = de.translator();
        t.feed(KEY_RIGHTALT, KeyValue::Down);
        let at = press(&mut t, KEY_Q);
        assert_eq!((at.text.as_str(), at.mask), ("@", KeyEffect::MASK_ALTGR));
        assert_eq!(t.held_modifiers(), [KEY_RIGHTALT]);
        t.reset();
        assert_eq!(t.held_modifiers(), Vec::<u16>::new());

        // Remapped modifiers report their role, not the physical key's: Caps Lock as Ctrl.
        let r = Rmlvo {
            layout: "us".into(),
            options: "caps:ctrl_modifier".into(),
            ..Rmlvo::default()
        };
        let km = Keymap::new(&r, "C".as_ref()).unwrap();
        let mut t = km.translator();
        t.feed(58, KeyValue::Down);
        assert_eq!(press(&mut t, KEY_A).mask, KeyEffect::MASK_CONTROL);
        assert_eq!(t.held_modifiers(), [58]);
        t.feed(58, KeyValue::Up);
        assert_eq!(t.mask(), 0);
    }

    #[test]
    fn compose_status_is_reported() {
        let km = keymap("de", "");
        let mut t = km.translator();
        assert!(!press(&mut t, KEY_E).composing);
        // dead_acute, Shift (continues), E → É.
        assert!(press(&mut t, KEY_EQUAL).composing);
        let shift = t.feed(KEY_LEFTSHIFT, KeyValue::Down).unwrap();
        assert!(shift.composing);
        let e = press(&mut t, KEY_E);
        t.feed(KEY_LEFTSHIFT, KeyValue::Up);
        assert_eq!((e.text.as_str(), e.composing), ("É", false));
        // dead_acute + q doesn't combine: cancelled, no text, no longer composing.
        assert!(press(&mut t, KEY_EQUAL).composing);
        let q = press(&mut t, KEY_Q);
        assert_eq!((q.text.as_str(), q.composing), ("", false));
        assert_eq!(press(&mut t, KEY_Q).text, "q");
        // Reset forgets a pending sequence.
        press(&mut t, KEY_EQUAL);
        t.reset();
        assert_eq!(press(&mut t, KEY_E).text, "e");
    }

    #[test]
    fn layout_switch_option_is_tracked() {
        let r = Rmlvo {
            layout: "us,ru".into(),
            options: "grp:alt_shift_toggle".into(),
            ..Rmlvo::default()
        };
        let km = Keymap::new(&r, "C".as_ref()).unwrap();
        assert_eq!(km.num_layouts(), 2);
        let mut t = km.translator();
        assert_eq!(t.layout(), 0);
        t.feed(KEY_LEFTALT, KeyValue::Down);
        t.feed(KEY_LEFTSHIFT, KeyValue::Down);
        t.feed(KEY_LEFTSHIFT, KeyValue::Up);
        t.feed(KEY_LEFTALT, KeyValue::Up);
        assert_eq!(t.layout(), 1);
        assert_eq!(type_codes(&mut t, &[KEY_A]), "ф");
    }

    #[test]
    fn reverse_map_uses_levels_with_the_fewest_modifiers() {
        let km = keymap("us", "");
        let r = km.reverse(0);
        assert_eq!(
            r.strokes('a').unwrap(),
            [Stroke {
                code: KEY_A,
                mods: vec![]
            }]
        );
        assert_eq!(
            r.strokes('A').unwrap(),
            [Stroke {
                code: KEY_A,
                mods: vec![KEY_LEFTSHIFT]
            }]
        );
        assert_eq!(
            r.strokes('!').unwrap(),
            [Stroke {
                code: KEY_1,
                mods: vec![KEY_LEFTSHIFT]
            }]
        );
        // '*' comes from Shift+8, not the keypad.
        assert_eq!(
            r.strokes('*').unwrap(),
            [Stroke {
                code: 9,
                mods: vec![KEY_LEFTSHIFT]
            }]
        );
        assert_eq!(r.strokes(' ').unwrap()[0].code, KEY_SPACE);
        assert_eq!(r.strokes('\n').unwrap()[0].code, KEY_ENTER);
        assert_eq!(r.strokes('\t').unwrap()[0].code, KEY_TAB);
        assert!(r.strokes('é').is_none());
        assert!(r.strokes('\u{1b}').is_none());
        assert!(!r.can_type("café"));
        assert_eq!(r.steps("hé"), Err('é'));
        assert_eq!(
            r.steps("aB").unwrap(),
            [
                Step {
                    code: KEY_A,
                    down: true
                },
                Step {
                    code: KEY_A,
                    down: false
                },
                Step {
                    code: KEY_LEFTSHIFT,
                    down: true
                },
                Step {
                    code: 48,
                    down: true
                },
                Step {
                    code: 48,
                    down: false
                },
                Step {
                    code: KEY_LEFTSHIFT,
                    down: false
                },
            ]
        );
    }

    #[test]
    fn reverse_map_level3_and_dead_keys() {
        let km = keymap("de", "");
        let r = km.reverse(0);
        // AltGr+Q = @ on German keyboards; AltGr is the right Alt key.
        assert_eq!(
            r.strokes('@').unwrap(),
            [Stroke {
                code: KEY_Q,
                mods: vec![KEY_RIGHTALT]
            }]
        );
        assert_eq!(r.strokes('z').unwrap()[0].code, KEY_Y);
        assert_eq!(
            r.strokes('ß').unwrap(),
            [Stroke {
                code: 12,
                mods: vec![]
            }]
        );
        // é = dead_acute (the = key), then e.
        assert_eq!(
            r.strokes('é').unwrap(),
            [
                Stroke {
                    code: KEY_EQUAL,
                    mods: vec![]
                },
                Stroke {
                    code: KEY_E,
                    mods: vec![]
                }
            ]
        );
        // ê = dead_circumflex (^ key, code 41), then e.
        assert_eq!(r.strokes('ê').unwrap()[0].code, 41);
        // The translator turns the typed steps back into the same text.
        let text = "Grüße, café ê @ ~";
        let steps = r.steps(text).unwrap();
        let mut t = km.translator();
        let mut out = String::new();
        for s in steps {
            let v = if s.down { KeyValue::Down } else { KeyValue::Up };
            if let Some(o) = t.feed(s.code, v) {
                out += &o.text;
            }
        }
        assert_eq!(out, text);
    }

    #[test]
    fn round_trip_on_several_layouts() {
        for (layout, variant, text) in [
            ("us", "", "Hello, World! 123 #$%^&*()_+{}|:\"<>?~`"),
            ("fr", "", "Bonjour à tous, ça va ? é è ù"),
            ("gb", "", "£5 @home \"quoted\""),
            ("us", "intl", "naïve résumé"),
            ("ru", "", "Привет, мир"),
        ] {
            let km = keymap(layout, variant);
            let steps = km
                .reverse(0)
                .steps(text)
                .unwrap_or_else(|c| panic!("{layout}: can't type {c:?}"));
            let mut t = km.translator();
            let mut out = String::new();
            for s in steps {
                let v = if s.down { KeyValue::Down } else { KeyValue::Up };
                if let Some(o) = t.feed(s.code, v) {
                    out += &o.text;
                }
            }
            assert_eq!(out, text, "{layout}({variant})");
        }
    }

    #[test]
    fn unknown_layouts_are_an_error() {
        let r = Rmlvo {
            layout: "no-such-layout".into(),
            ..Rmlvo::default()
        };
        let e = Keymap::new(&r, "C".as_ref()).err().unwrap();
        assert!(e.to_string().contains("no-such-layout"));
    }
}
