//! The agent's per-keystroke state and the checks around an insertion: port of
//! `macos/Sources/KeyloomCore/KeystrokeEngine.swift`. Toolkit-free: it takes evdev key codes, a modifier mask and the
//! text xkbcommon produced for the key, exactly as the macOS engine takes a virtual key code, CGEventFlags and the
//! event's Unicode string.

use std::collections::{HashMap, HashSet};

use crate::index::{Match, ShortcutIndex, TypingBuffer};
use crate::paths::APP_ID;
use crate::text;

/// The current snippet index and the characters typed since the last reset.
///
/// `install` swaps the index and keeps the typed characters, so a reload never loses a half-typed shortcut, and it
/// never expands anything by itself: matching happens only in `type_text`, against whatever index is current when that
/// keystroke arrives. Not thread-safe; the agent uses it from one thread.
#[derive(Debug)]
pub struct KeystrokeEngine {
    index: ShortcutIndex,
    /// Sized for the longest possible shortcut + delimiter + boundary character, so an index swap that changes the
    /// longest shortcut never has to resize or truncate it.
    buffer: TypingBuffer,
    last_target: Option<i64>,
    /// A dead key was pressed and its accent is still pending in the field: the next text key completes it.
    dead_key_pending: bool,
}

impl Default for KeystrokeEngine {
    fn default() -> Self {
        Self::new(ShortcutIndex::default())
    }
}

impl KeystrokeEngine {
    pub fn new(index: ShortcutIndex) -> Self {
        KeystrokeEngine {
            index,
            buffer: TypingBuffer::new(ShortcutIndex::MAX_SHORTCUT_LENGTH + 2),
            last_target: None,
            dead_key_pending: false,
        }
    }

    pub fn index(&self) -> &ShortcutIndex {
        &self.index
    }

    /// Replaces the snippet index; typed characters are kept and nothing is matched until the next keystroke.
    pub fn install(&mut self, new: ShortcutIndex) {
        self.index = new;
    }

    /// Caret moved, focus changed, a command chord…: what was typed no longer precedes the caret.
    pub fn reset(&mut self) {
        self.buffer.reset();
        self.dead_key_pending = false;
    }

    pub fn backspace(&mut self) {
        self.buffer.delete_last();
    }

    /// One user key press (or autorepeat): classifies it (`KeyEffect::classify`) and applies the effect. `text` is what
    /// the keymap produced for it. Returns the match it completes, if any.
    pub fn key(&mut self, code: u16, flags: u64, text: &str) -> Option<Match> {
        match KeyEffect::classify(code, flags, text) {
            KeyEffect::Ignore => None,
            KeyEffect::Reset => {
                self.reset();
                None
            }
            KeyEffect::DeadKey => {
                self.dead_key_pending = true; // typed nothing yet; the composed text arrives with the next key
                None
            }
            // Delete right after a dead key cancels the pending accent in most apps, not the character before it; how
            // many characters it removes varies, so start over.
            KeyEffect::Backspace => {
                if self.dead_key_pending {
                    self.reset()
                } else {
                    self.backspace()
                }
                None
            }
            KeyEffect::Append => {
                self.dead_key_pending = false;
                self.type_text(text)
            }
        }
    }

    /// Keystrokes going to a different process than the previous keystroke mean focus moved: reset.
    pub fn target(&mut self, pid: i64) {
        if Some(pid) != self.last_target {
            self.reset();
            self.last_target = Some(pid);
        }
    }

    /// Appends typed text and returns the match it completes, if any (the buffer is then cleared).
    pub fn type_text(&mut self, text: &str) -> Option<Match> {
        for ch in text::characters(text) {
            self.buffer.append(ch);
        }
        let hit = self.index.find_match(&self.buffer)?;
        self.buffer.reset();
        Some(hit)
    }

    pub fn typed_count(&self) -> usize {
        self.buffer.count()
    }
}

/// What one key press does to the typing buffer. The buffer must only ever hold text that still precedes the caret, so
/// any key whose effect on the field can't be modelled exactly resets it: a reset only loses a pending match, a wrong
/// trim makes a later match erase text the user didn't type as the shortcut (K-01: a word delete is not a character).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyEffect {
    Append,
    Backspace,
    Reset,
    /// A dead key or a Compose step: no text yet. The buffer is kept, so a shortcut with an accented character after its
    /// first character still matches when the composed character arrives with the next key.
    DeadKey,
    /// Linux only: a modifier or lock key on its own. macOS reports those as flagsChanged, never as keyDown, so they
    /// never reached the Swift classifier; here every key arrives, and Shift for a capital must not reset.
    Ignore,
}

impl KeyEffect {
    // Modifier mask, X11 core modifier bits (the agent fills it from xkbcommon by modifier *name*, so layouts that
    // move modifiers around still map correctly). Caps Lock and Num Lock are ignored.
    pub const MASK_SHIFT: u64 = 0x1;
    pub const MASK_CAPS_LOCK: u64 = 0x2;
    pub const MASK_CONTROL: u64 = 0x4;
    /// Alt (Mod1). Unlike macOS Option, Alt chords are commands on Linux (menus, readline word motions).
    pub const MASK_ALT: u64 = 0x8;
    pub const MASK_NUM_LOCK: u64 = 0x10;
    /// Super / Logo (Mod4): the macOS ⌘ equivalent.
    pub const MASK_SUPER: u64 = 0x40;
    /// AltGr / ISO_Level3 (Mod5): third-level characters, the macOS Option equivalent (text, except with Backspace).
    pub const MASK_ALTGR: u64 = 0x80;
    /// Keyloom flag, not a modifier: xkbcommon reported a dead keysym or the Compose state is composing.
    pub const FLAG_DEAD_KEY: u64 = 1 << 32;

    /// evdev `KEY_BACKSPACE`.
    pub const KEY_BACKSPACE: u16 = 14;

    /// Keys that move the caret, commit, or delete forward: Return, keypad Enter, Tab, Escape, Delete, Insert, Help,
    /// Clear, Home, End, Page Up/Down, the arrows and Linefeed (evdev codes).
    fn is_reset_key(code: u16) -> bool {
        matches!(
            code,
            28 | 96
                | 15
                | 1
                | 111
                | 110
                | 138
                | 355
                | 102
                | 107
                | 104
                | 109
                | 103
                | 105
                | 106
                | 108
                | 101
        )
    }

    /// Shift, Ctrl, Alt, AltGr, Super, Caps/Num/Scroll Lock and Fn pressed on their own.
    fn is_modifier_key(code: u16) -> bool {
        matches!(
            code,
            42 | 54 | 29 | 97 | 56 | 100 | 125 | 126 | 58 | 69 | 70 | 464
        )
    }

    /// Ctrl, Alt and Super chords are commands (cut, paste, undo, select all, Ctrl+Backspace, emacs and readline keys).
    /// AltGr is text on many layouts, except with Backspace. Keys that produce no text and aren't dead keys (F-keys,
    /// keypad navigation, media keys) reset: their effect on the field is unknown.
    pub fn classify(code: u16, flags: u64, text: &str) -> KeyEffect {
        if Self::is_modifier_key(code) {
            return KeyEffect::Ignore;
        }
        if flags & (Self::MASK_CONTROL | Self::MASK_ALT | Self::MASK_SUPER) != 0 {
            return KeyEffect::Reset;
        }
        if code == Self::KEY_BACKSPACE {
            // Shift+Backspace deletes one character in GTK and Qt text fields.
            return if flags & Self::MASK_ALTGR == 0 {
                KeyEffect::Backspace
            } else {
                KeyEffect::Reset
            };
        }
        if Self::is_reset_key(code) {
            return KeyEffect::Reset;
        }
        if flags & Self::FLAG_DEAD_KEY != 0 {
            return KeyEffect::DeadKey;
        }
        if text.is_empty() || text.chars().any(|c| (c as u32) < 0x20 || c == '\u{7F}') {
            return KeyEffect::Reset;
        }
        KeyEffect::Append
    }
}

/// Reconnect delay after the input source drops (macOS: the system disabled the event tap; Linux: the inputd
/// connection closed): immediate the first time, then doubling from 100 ms up to 5 s while drops keep coming less
/// than 10 s apart, so a drop storm can't spin the agent (K-29).
#[derive(Debug, Clone, Default)]
pub struct TapReenableBackoff {
    streak: u32,
    last: Option<u64>,
}

impl TapReenableBackoff {
    pub fn new() -> Self {
        Self::default()
    }

    /// Delay in nanoseconds before re-enabling, for a drop at monotonic time `now` (ns).
    pub fn delay(&mut self, now: u64) -> u64 {
        self.streak = match self.last {
            Some(last) if now.wrapping_sub(last) < 10_000_000_000 => (self.streak + 1).min(7),
            _ => 0,
        };
        self.last = Some(now);
        if self.streak == 0 {
            0
        } else {
            5_000_000_000u64.min(100_000_000u64 << (self.streak - 1))
        }
    }
}

/// What a template match looked like, captured when it matched. The result is inserted only if the same snapshot,
/// taken again right before typing, still agrees (see `rejection`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertionContext {
    /// The agent's typing generation: bumped by every keystroke, click and context reset.
    pub typing_generation: u64,
    /// Owner of the focused window. None = unknown: focus is then guarded by `typing_generation` alone.
    pub front_pid: Option<i32>,
    /// Body of the matched snippet in the current index; None if a reload removed it.
    pub body: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rejection {
    Paused,
    /// macOS Secure Input. Linux has no equivalent (DESIGN.md); kept so the decision logic and IPC stay identical.
    SecureInput,
    TypingContinued,
    FocusChanged,
    SnippetChanged,
}

impl Rejection {
    /// The Swift raw value, as logged and sent over IPC.
    pub fn as_str(self) -> &'static str {
        match self {
            Rejection::Paused => "paused",
            Rejection::SecureInput => "secureInput",
            Rejection::TypingContinued => "typingContinued",
            Rejection::FocusChanged => "focusChanged",
            Rejection::SnippetChanged => "snippetChanged",
        }
    }
}

impl InsertionContext {
    pub fn new(typing_generation: u64, front_pid: Option<i32>, body: Option<&str>) -> Self {
        InsertionContext {
            typing_generation,
            front_pid,
            body: body.map(str::to_owned),
        }
    }

    /// The pid the focus check is armed with: the matched key's target process, if it also owns the focused window.
    /// Otherwise None: unknown, typing generation only.
    pub fn focus_pid(key_target: i64, front_owner: Option<i32>) -> Option<i32> {
        front_owner.filter(|&o| key_target != 0 && i64::from(o) == key_target)
    }

    /// Why a result captured as `self` must not be inserted into `now`, or None if it may. A focused app known at match
    /// time but unknown now counts as changed: erasing nothing is the safe default.
    pub fn rejection(
        &self,
        now: &InsertionContext,
        paused: bool,
        secure_input: bool,
    ) -> Option<Rejection> {
        if paused {
            return Some(Rejection::Paused);
        }
        if secure_input {
            return Some(Rejection::SecureInput);
        }
        if now.typing_generation != self.typing_generation {
            return Some(Rejection::TypingContinued);
        }
        if self.front_pid.is_some() && now.front_pid != self.front_pid {
            return Some(Rejection::FocusChanged);
        }
        if now.body != self.body {
            return Some(Rejection::SnippetChanged);
        }
        None
    }
}

/// Guard against keys typed within milliseconds after a match that the agent hasn't seen yet (V-03): compares how many
/// key presses the input layer counted since the match with how many the agent has processed. Until it has caught up
/// the agent waits briefly; if it never does, the expansion is dropped instead of risking a wrong erase. On Linux the
/// "HID" count is inputd's forwarded-key counter and the "tap" count the agent's processed-key counter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PendingKeys {
    /// Input-layer key-press counter at match time (wraps).
    pub hid_key_downs: u32,
    /// Key presses the agent had processed at match time, its own included.
    pub tap_key_downs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    CaughtUp,
    Wait,
    GiveUp,
}

impl PendingKeys {
    pub const MAX_WAITS: usize = 5;
    pub const WAIT_MILLISECONDS: u64 = 4;

    pub fn new(hid_key_downs: u32, tap_key_downs: u64) -> Self {
        PendingKeys {
            hid_key_downs,
            tap_key_downs,
        }
    }

    pub fn verdict(&self, hid_now: u32, tap_now: u64, waits: usize) -> Verdict {
        let pressed = u64::from(hid_now.wrapping_sub(self.hid_key_downs));
        if pressed <= tap_now.wrapping_sub(self.tap_key_downs) {
            return Verdict::CaughtUp; // synthetic keys only make the processed count higher
        }
        if waits < Self::MAX_WAITS {
            Verdict::Wait
        } else {
            Verdict::GiveUp
        }
    }
}

/// Per-application exclusions, consulted on every keystroke. The pid → app id lookup runs only when the target process
/// changes, so a keystroke usually costs one pid comparison. App ids are Wayland `app_id` / X11 `WM_CLASS` values.
/// (The macOS `appBundlePath(forExecutable:)` helper has no Linux counterpart: app identity comes from the focus
/// provider, not from the executable path.)
#[derive(Debug, Clone, Default)]
pub struct AppExclusions {
    excluded_ids: HashSet<String>,
    last_pid: Option<i64>,
    last_excluded: bool,
}

impl AppExclusions {
    /// Always excluded: a shortcut typed into Keyloom's own editor or form would otherwise expand there (D-IPC-9).
    /// The application id is the Wayland app_id; `keyloom-app` covers an X11 WM_CLASS taken from the binary name.
    pub const KEYLOOM_APPS: [&'static str; 2] = [APP_ID, "keyloom-app"];

    pub fn new(excluded_ids: HashSet<String>) -> Self {
        AppExclusions {
            excluded_ids,
            ..Self::default()
        }
    }

    /// The user's list (Settings → Exclusions); Keyloom itself is excluded on top of it.
    pub fn excluded_ids(&self) -> &HashSet<String> {
        &self.excluded_ids
    }

    pub fn set_excluded_ids(&mut self, ids: HashSet<String>) {
        self.excluded_ids = ids;
        self.last_pid = None;
    }

    /// shortcut: one-entry cache; a pid reused by a new process while it keeps focus keeps the old answer until focus moves.
    pub fn is_excluded(&mut self, pid: i64, resolve: impl FnOnce(i64) -> Option<String>) -> bool {
        if Some(pid) == self.last_pid {
            return self.last_excluded;
        }
        self.last_pid = Some(pid);
        self.last_excluded = resolve(pid).is_some_and(|id| {
            Self::KEYLOOM_APPS.contains(&id.as_str()) || self.excluded_ids.contains(&id)
        });
        self.last_excluded
    }
}

/// Which target processes' input invalidates a form result: the open form's target, plus targets of submitted forms
/// still evaluating or waiting for focus (pid → count). Times: monotonic ns.
#[derive(Debug, Clone, Default)]
pub struct FormInputTargets {
    open_target: i64,
    open_expires_at: u64,
    submitted: HashMap<i64, usize>,
}

impl FormInputTargets {
    pub fn new() -> Self {
        Self::default()
    }

    /// Target of the open form, 0 when none.
    pub fn open_target(&self) -> i64 {
        self.open_target
    }

    pub fn opened(&mut self, target: i64, expires_at: u64) {
        self.open_target = target;
        self.open_expires_at = expires_at;
    }

    /// The open form was cancelled, or finished with no other form waiting.
    pub fn closed(&mut self) {
        self.open_target = 0;
    }

    pub fn submitted(&mut self, target: i64) {
        *self.submitted.entry(target).or_default() += 1;
    }

    /// A submitted form finished; `form_pending` = another form is still waiting.
    pub fn finished(&mut self, target: i64, form_pending: bool) {
        if let Some(n) = self.submitted.get_mut(&target) {
            if *n > 1 {
                *n -= 1;
            } else {
                self.submitted.remove(&target);
            }
        }
        if !form_pending {
            self.open_target = 0;
        }
    }

    /// Whether a user keystroke or click aimed at `target` (0 = unknown) counts as input to a form's original app.
    /// `now` is read only while a form is open.
    pub fn counts_input(&mut self, target: i64, now: impl FnOnce() -> u64) -> bool {
        if self.open_target != 0 && now() >= self.open_expires_at {
            self.open_target = 0; // expired unanswered: stop tracking its app
        }
        if self.open_target == 0 && self.submitted.is_empty() {
            return false;
        }
        target == 0 || target == self.open_target || self.submitted.contains_key(&target)
    }
}

/// The one interactive-form request the agent keeps waiting for the app. Opening a new request replaces the previous
/// one, whose id then answers as unknown. Times are monotonic nanoseconds, injected for tests.
/// Lifecycle: open → (claim → finish | reopen) | cancel | expire. `claim` marks the request answered before any
/// evaluation, so a duplicate submission of the same id is rejected.
#[derive(Debug, Clone)]
pub struct PendingForm<P> {
    entry: Option<PendingEntry<P>>,
}

#[derive(Debug, Clone)]
struct PendingEntry<P> {
    id: String,
    payload: P,
    expires_at: u64,
    answered: bool,
}

impl<P> Default for PendingForm<P> {
    fn default() -> Self {
        PendingForm { entry: None }
    }
}

impl<P: Clone> PendingForm<P> {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open(&mut self, id: &str, payload: P, now: u64, timeout_ns: u64) {
        self.entry = Some(PendingEntry {
            id: id.to_owned(),
            payload,
            expires_at: now.wrapping_add(timeout_ns),
            answered: false,
        });
    }

    fn live(&self, now: u64) -> Option<&PendingEntry<P>> {
        self.entry
            .as_ref()
            .filter(|e| !e.answered && now < e.expires_at)
    }

    /// The request still waiting for an answer, if any.
    pub fn pending(&self, now: u64) -> Option<&P> {
        self.live(now).map(|e| &e.payload)
    }

    /// Marks `id` answered and returns its payload; None if unknown, expired, replaced or already answered.
    pub fn claim(&mut self, id: &str, now: u64) -> Option<P> {
        let payload = self.live(now).filter(|e| e.id == id)?.payload.clone();
        if let Some(e) = &mut self.entry {
            e.answered = true;
        }
        Some(payload)
    }

    /// Validation failed: the claimed request waits for another submission (its expiry is unchanged).
    pub fn reopen(&mut self, id: &str) {
        if let Some(e) = self.entry.as_mut().filter(|e| e.id == id) {
            e.answered = false;
        }
    }

    /// Done with a claimed request (inserted, failed or context lost).
    pub fn finish(&mut self, id: &str) {
        if self.entry.as_ref().is_some_and(|e| e.id == id) {
            self.entry = None;
        }
    }

    /// Cancels a waiting request; false if `id` isn't the waiting one (unknown, expired or being evaluated).
    pub fn cancel(&mut self, id: &str, now: u64) -> bool {
        if self.live(now).is_none_or(|e| e.id != id) {
            return false;
        }
        self.entry = None;
        true
    }
}
