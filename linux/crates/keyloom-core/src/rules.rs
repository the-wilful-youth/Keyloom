//! Snippet rules: limits, validation and shortcut conflicts. Port of `SnippetRules` in
//! `macos/Sources/KeyloomCore/Snippet.swift`; same limits, messages and edge cases.
//!
//! Strings compare by their bytes here, while Swift compares canonically (precomposed `é` equals `e` + U+0301). Both
//! forms are rare in shortcuts and the Linux keyboard path produces precomposed text, so this only matters for
//! hand-written databases.

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::index::ShortcutIndex;
use crate::model::{Snippet, Trigger, ValidationError};
use crate::text;

pub const MAX_CONTENT_LENGTH: usize = 20_000;
pub const MAX_NAME_LENGTH: usize = 200;
pub const MAX_FOLDER_LENGTH: usize = 200;
pub const MAX_DESCRIPTION_LENGTH: usize = 1_000;
/// Second caps in UTF-16 units next to the character caps: one grapheme cluster can hold any number of combining
/// scalars, so a character count alone bounds neither memory nor typed key events (security review S-02).
pub const MAX_CONTENT_UTF16: usize = 80_000;
pub const MAX_NAME_UTF16: usize = 800;
pub const MAX_FOLDER_UTF16: usize = 800;
pub const MAX_DESCRIPTION_UTF16: usize = 4_000;

/// None if `text` fits both caps (UTF-16 checked first: it bounds the cost of counting characters).
pub fn length_problem(what: &str, text: &str, characters: usize, utf16: usize) -> Option<String> {
    if text::utf16_count(text) > utf16 {
        return Some(format!("{what} is longer than {utf16} UTF-16 code units"));
    }
    if text::count(text) > characters {
        return Some(format!("{what} is longer than {characters} characters"));
    }
    None
}

/// None if the shortcut is usable.
pub fn shortcut_problem(s: &str) -> Option<String> {
    if s.is_empty() {
        return Some("shortcut is empty".into());
    }
    let max = ShortcutIndex::MAX_SHORTCUT_LENGTH;
    if text::count(s) > max {
        return Some(format!("shortcut is longer than {max} characters"));
    }
    // Whitespace/control characters can't be matched reliably (Return/Tab reset the buffer; space is a delimiter).
    if s.chars().any(|c| c.is_whitespace() || text::is_control(c)) {
        return Some("shortcut contains whitespace or control characters".into());
    }
    None
}

/// None if the folder name is usable (after trimming). Uniqueness (case-insensitive) is enforced by the store.
pub fn folder_name_problem(name: &str) -> Option<String> {
    let t = name.trim();
    if t.is_empty() {
        return Some("folder name is empty".into());
    }
    if let Some(p) = length_problem("folder name", t, MAX_FOLDER_LENGTH, MAX_FOLDER_UTF16) {
        return Some(p);
    }
    if t.chars().any(text::is_control) {
        return Some("folder name contains control characters".into());
    }
    None
}

/// `c` is one character (grapheme cluster): whitespace other than a newline, or punctuation.
pub fn is_delimiter(c: &str) -> bool {
    (text::is_whitespace(c) && !text::is_newline(c)) || text::is_punctuation(c)
}

pub fn validate(s: &Snippet) -> Result<(), ValidationError> {
    let check = |p: Option<String>| p.map_or(Ok(()), |p| Err(ValidationError(p)));
    check(shortcut_problem(&s.shortcut))?;
    if s.content.is_empty() {
        return Err(ValidationError("content is empty".into()));
    }
    check(length_problem(
        "content",
        &s.content,
        MAX_CONTENT_LENGTH,
        MAX_CONTENT_UTF16,
    ))?;
    check(length_problem(
        "name",
        &s.name,
        MAX_NAME_LENGTH,
        MAX_NAME_UTF16,
    ))?;
    if s.name.trim().is_empty() {
        return Err(ValidationError("name is empty".into()));
    }
    if let Some(f) = &s.folder {
        check(length_problem(
            "folder",
            f,
            MAX_FOLDER_LENGTH,
            MAX_FOLDER_UTF16,
        ))?;
    }
    if let Some(d) = &s.description {
        check(length_problem(
            "description",
            d,
            MAX_DESCRIPTION_LENGTH,
            MAX_DESCRIPTION_UTF16,
        ))?;
    }
    if s.revision < 1 {
        return Err(ValidationError("revision must be ≥ 1".into()));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Conflict {
    pub shortcut: String,
    pub other: String,
    pub reason: String,
}

impl Conflict {
    fn duplicate(s: &str) -> Self {
        Conflict {
            shortcut: s.into(),
            other: s.into(),
            reason: "duplicate shortcut".into(),
        }
    }

    fn fires(a: &str, b: &str) -> Self {
        Conflict {
            shortcut: a.into(),
            other: b.into(),
            reason: format!("{a} expands while typing {b}, so {b} can never be typed"),
        }
    }
}

impl fmt::Display for Conflict {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} conflicts with {}: {}",
            self.shortcut, self.other, self.reason
        )
    }
}

/// Duplicate shortcuts, and immediate shortcuts that fire in the middle of typing another shortcut (making it
/// untypable). Only conflicts involving a shortcut in `focus` are reported (None = all). Duplicates come first.
/// Cost: O(Σ len²) set lookups, at most 2,080 per shortcut.
pub fn conflicts<S: AsRef<str>>(
    entries: &[(S, Trigger)],
    focus: Option<&HashSet<String>>,
) -> Vec<Conflict> {
    let focused = |s: &str| focus.is_none_or(|f| f.contains(s));
    let mut result = Vec::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut order: Vec<&str> = Vec::new(); // distinct shortcuts in first-seen order (Swift iterates a Set)
    for (s, _) in entries {
        let s = s.as_ref();
        if seen.insert(s) {
            order.push(s);
        } else if focused(s) {
            result.push(Conflict::duplicate(s));
        }
    }
    let with = |t: Trigger| -> HashSet<&str> {
        entries
            .iter()
            .filter(|e| e.1 == t)
            .map(|e| e.0.as_ref())
            .collect()
    };
    let immediates = with(Trigger::Immediate);
    let delimited = with(Trigger::Delimiter);
    if immediates.is_empty() {
        return result;
    }
    for b in order {
        let chars = text::characters(b);
        // An immediate shortcut ending before b's last character fires before b is complete. If b waits for a
        // delimiter, an immediate suffix of b also fires first (immediate wins on the same keystroke).
        let last_end = if delimited.contains(b) {
            chars.len()
        } else {
            chars.len() - 1
        };
        for start in 0..chars.len() {
            for end in (start + 1)..(last_end + 1) {
                if start == 0 && end == chars.len() {
                    continue;
                }
                let a = chars[start..end].concat();
                if immediates.contains(a.as_str()) && (focused(&a) || focused(b)) {
                    result.push(Conflict::fires(&a, b));
                }
            }
        }
    }
    result
}

/// Shortcut multiplicities of a library, built once per load so conflicts for one edited shortcut need no
/// per-keystroke copy of every other shortcut. Counts (not sets): the edited snippet's stored entry is excluded.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShortcutTable {
    /// Every shortcut, with how many entries use it.
    pub counts: HashMap<String, usize>,
    /// How many of those entries are immediate (the rest wait for a delimiter).
    pub immediate: HashMap<String, usize>,
}

impl ShortcutTable {
    pub fn new<S: Into<String>>(entries: impl IntoIterator<Item = (S, Trigger)>) -> Self {
        let mut t = ShortcutTable::default();
        for (s, trigger) in entries {
            let s = s.into();
            if trigger == Trigger::Immediate {
                *t.immediate.entry(s.clone()).or_default() += 1;
            }
            *t.counts.entry(s).or_default() += 1;
        }
        t
    }

    pub fn from_snippets(snippets: &[Snippet]) -> Self {
        Self::new(snippets.iter().map(|s| (s.shortcut.as_str(), s.trigger)))
    }
}

/// The conflicts `conflicts(others + [(shortcut, trigger)], focus: [shortcut])` reports (same set; duplicates first),
/// where `others` is `table` minus `excluding` (the edited snippet's stored entry, if any).
pub fn conflicts_for(
    shortcut: &str,
    trigger: Trigger,
    table: &ShortcutTable,
    excluding: Option<(&str, Trigger)>,
) -> Vec<Conflict> {
    let count = |x: &str| -> usize {
        let base = table.counts.get(x).copied().unwrap_or(0);
        (base + usize::from(x == shortcut))
            .saturating_sub(usize::from(excluding.is_some_and(|e| e.0 == x)))
    };
    let immediate_count = |x: &str| -> usize {
        let base = table.immediate.get(x).copied().unwrap_or(0);
        let add = usize::from(x == shortcut && trigger == Trigger::Immediate);
        let sub = usize::from(excluding.is_some_and(|e| e.0 == x && e.1 == Trigger::Immediate));
        (base + add).saturating_sub(sub)
    };
    let is_immediate = |x: &str| immediate_count(x) > 0;
    let is_delimited = |x: &str| count(x) > immediate_count(x);

    let mut result: Vec<Conflict> = (1..count(shortcut).max(1))
        .map(|_| Conflict::duplicate(shortcut))
        .collect();
    // Immediate shortcuts inside the focused one.
    let own = text::characters(shortcut);
    let own_last_end = if is_delimited(shortcut) {
        own.len()
    } else {
        own.len().saturating_sub(1)
    };
    for start in 0..own.len() {
        for end in (start + 1)..(own_last_end + 1).max(start + 1) {
            if start == 0 && end == own.len() {
                continue;
            }
            let a = own[start..end].concat();
            if is_immediate(&a) {
                result.push(Conflict::fires(&a, shortcut));
            }
        }
    }
    // The focused shortcut inside every other one, compared character by character.
    if !is_immediate(shortcut) || own.is_empty() {
        return result;
    }
    for b in table.counts.keys() {
        if b == shortcut || count(b) == 0 {
            continue;
        }
        let chars = text::characters(b);
        let last_end = if is_delimited(b) {
            chars.len()
        } else {
            chars.len() - 1
        };
        if last_end < own.len() {
            continue;
        }
        for start in 0..=(last_end - own.len()) {
            if !(start == 0 && own.len() == chars.len())
                && chars[start..start + own.len()] == own[..]
            {
                result.push(Conflict::fires(shortcut, b));
            }
        }
    }
    result
}
