//! Shortcut lookup and the typing buffer: port of `macos/Sources/KeyloomCore/ShortcutIndex.swift`.

use std::collections::{HashMap, HashSet};

use crate::model::Trigger;
use crate::rules;
use crate::text;

/// Immutable lookup snapshot. Rebuilt and swapped whole when snippets change, so readers never see a half-updated index.
///
/// Strategy: one hash lookup per distinct shortcut length (longest first), only for the lengths of shortcuts that can
/// end in the character just typed, so a keystroke costs a handful of lookups regardless of snippet count.
/// shortcut: bodies are held in memory (no I/O on match); switch to fetch-by-id if large libraries exceed the memory budget.
#[derive(Debug, Clone, Default)]
pub struct ShortcutIndex {
    immediate: HashMap<String, Body>,
    delimited: HashMap<String, Body>,
    immediate_lengths: HashMap<String, Vec<usize>>,
    delimited_lengths: HashMap<String, Vec<usize>>,
    pub longest_shortcut: usize,
    /// Entries dropped because they are invalid or duplicate a previous entry. Storage validates on write, so normally
    /// empty. Bodies are re-checked too: a row that bypassed write validation must not be typed unbounded (S-02) or
    /// erase the shortcut for nothing.
    pub rejected: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub shortcut: String,
    pub expansion: String,
    pub trigger: Trigger,
    /// `expansion` is template source; the agent evaluates it off the keystroke path. Plain entries are typed as is.
    pub is_template: bool,
}

impl Entry {
    pub fn new(
        shortcut: impl Into<String>,
        expansion: impl Into<String>,
        trigger: Trigger,
    ) -> Self {
        Entry {
            shortcut: shortcut.into(),
            expansion: expansion.into(),
            trigger,
            is_template: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Match {
    pub shortcut: String,
    pub expansion: String,
    /// Characters to erase before inserting: the shortcut, plus the delimiter for delimiter-triggered snippets.
    pub delete_count: usize,
    /// Re-typed after the expansion (the delimiter that triggered it), empty for immediate snippets.
    pub trailing: String,
    /// The expansion is template source and must be evaluated before anything is erased.
    pub is_template: bool,
}

#[derive(Debug, Clone)]
struct Body {
    text: String,
    is_template: bool,
}

impl ShortcutIndex {
    /// Hard cap on shortcut length (characters).
    pub const MAX_SHORTCUT_LENGTH: usize = 64;

    pub fn new(entries: impl IntoIterator<Item = Entry>) -> Self {
        let (mut imm, mut del) = (HashMap::new(), HashMap::new());
        let mut rejected = Vec::new();
        for e in entries {
            if rules::shortcut_problem(&e.shortcut).is_some()
                || imm.contains_key(&e.shortcut)
                || del.contains_key(&e.shortcut)
                || e.expansion.is_empty()
                || rules::length_problem(
                    "content",
                    &e.expansion,
                    rules::MAX_CONTENT_LENGTH,
                    rules::MAX_CONTENT_UTF16,
                )
                .is_some()
            {
                rejected.push(e.shortcut);
                continue;
            }
            let body = Body {
                text: e.expansion,
                is_template: e.is_template,
            };
            if e.trigger == Trigger::Immediate {
                imm.insert(e.shortcut, body)
            } else {
                del.insert(e.shortcut, body)
            };
        }
        fn lengths_by_last(keys: &HashMap<String, Body>) -> HashMap<String, Vec<usize>> {
            let mut m: HashMap<String, HashSet<usize>> = HashMap::new();
            for k in keys.keys() {
                let chars = text::characters(k);
                if let Some(last) = chars.last() {
                    m.entry((*last).to_owned()).or_default().insert(chars.len());
                }
            }
            m.into_iter()
                .map(|(k, v)| {
                    let mut v: Vec<usize> = v.into_iter().collect();
                    v.sort_unstable_by(|a, b| b.cmp(a));
                    (k, v)
                })
                .collect()
        }
        let longest = imm
            .keys()
            .chain(del.keys())
            .map(|k| text::count(k))
            .max()
            .unwrap_or(0);
        ShortcutIndex {
            immediate_lengths: lengths_by_last(&imm),
            delimited_lengths: lengths_by_last(&del),
            immediate: imm,
            delimited: del,
            longest_shortcut: longest,
            rejected,
        }
    }

    /// Convenience for immediate-only snippets (shortcut → expansion).
    pub fn from_pairs<K: Into<String>, V: Into<String>>(
        pairs: impl IntoIterator<Item = (K, V)>,
    ) -> Self {
        Self::new(
            pairs
                .into_iter()
                .map(|(k, v)| Entry::new(k, v, Trigger::Immediate)),
        )
    }

    pub fn count(&self) -> usize {
        self.immediate.len() + self.delimited.len()
    }

    /// The current body of `shortcut`, None if it isn't in the index. Lets a pending template result check that a
    /// reload didn't edit or remove the snippet it was evaluated from.
    pub fn body(&self, shortcut: &str) -> Option<&str> {
        self.immediate
            .get(shortcut)
            .or_else(|| self.delimited.get(shortcut))
            .map(|b| b.text.as_str())
    }

    /// Buffer capacity that can hold the longest shortcut, its delimiter and the boundary character before it.
    pub fn buffer_capacity(&self) -> usize {
        self.longest_shortcut + 2
    }

    /// Immediate snippets win over delimiter snippets on the same keystroke; within a kind, the longest shortcut wins.
    pub fn find_match(&self, buffer: &TypingBuffer) -> Option<Match> {
        let n = buffer.count();
        let last = buffer.last()?;
        for &length in self
            .immediate_lengths
            .get(last)
            .map_or(&[][..], Vec::as_slice)
        {
            if length > n {
                continue;
            }
            let key = buffer.string(n - length, n);
            if let Some(body) = self.immediate.get(&key) {
                return Some(Match {
                    shortcut: key,
                    expansion: body.text.clone(),
                    delete_count: length,
                    trailing: String::new(),
                    is_template: body.is_template,
                });
            }
        }
        if self.delimited_lengths.is_empty() || n < 2 || !rules::is_delimiter(last) {
            return None;
        }
        let end = buffer.character(n - 2)?;
        for &length in self
            .delimited_lengths
            .get(end)
            .map_or(&[][..], Vec::as_slice)
        {
            if length + 1 > n {
                continue;
            }
            let start = n - 1 - length;
            if start > 0
                && buffer
                    .character(start - 1)
                    .is_some_and(|b| text::is_letter(b) || text::is_number(b))
            {
                continue;
            }
            let key = buffer.string(start, n - 1);
            if let Some(body) = self.delimited.get(&key) {
                return Some(Match {
                    shortcut: key,
                    expansion: body.text.clone(),
                    delete_count: length + 1,
                    trailing: last.to_owned(),
                    is_template: body.is_template,
                });
            }
        }
        None
    }
}

/// Bounded record of the characters typed since the last reset. Never persisted, never logged; characters are
/// overwritten before they are dropped, so they don't linger in freed memory (A-13).
#[derive(Debug)]
pub struct TypingBuffer {
    capacity: usize,
    chars: Vec<String>,
}

fn wipe(s: &mut String) {
    let n = s.len();
    s.clear();
    s.extend(std::iter::repeat_n(' ', n)); // same allocation: capacity ≥ n
    std::hint::black_box(&*s);
}

impl TypingBuffer {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.clamp(1, ShortcutIndex::MAX_SHORTCUT_LENGTH + 2);
        TypingBuffer {
            capacity,
            chars: Vec::with_capacity(capacity + 1),
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn count(&self) -> usize {
        self.chars.len()
    }

    pub fn last(&self) -> Option<&str> {
        self.chars.last().map(String::as_str)
    }

    pub fn character(&self, i: usize) -> Option<&str> {
        self.chars.get(i).map(String::as_str)
    }

    /// Appends one character (grapheme cluster).
    pub fn append(&mut self, c: &str) {
        self.chars.push(c.to_owned());
        if self.chars.len() > self.capacity {
            wipe(&mut self.chars[0]);
            self.chars.remove(0);
        }
    }

    pub fn delete_last(&mut self) {
        if let Some(mut c) = self.chars.pop() {
            wipe(&mut c);
        }
    }

    pub fn reset(&mut self) {
        self.chars.iter_mut().for_each(wipe);
        self.chars.clear();
    }

    pub fn string(&self, start: usize, end: usize) -> String {
        self.chars[start..end].concat()
    }
}

impl Drop for TypingBuffer {
    fn drop(&mut self) {
        self.reset();
    }
}

/// Splits text into pieces of at most `max_utf16` code units without splitting a grapheme cluster. A single cluster
/// over the limit is sent alone rather than split.
pub fn unicode_chunks(text: &str, max_utf16: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut units = 0;
    for ch in text::characters(text) {
        let n = text::utf16_count(ch);
        if units + n > max_utf16 && !current.is_empty() {
            chunks.push(std::mem::take(&mut current));
            units = 0;
        }
        current.push_str(ch);
        units += n;
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

/// The default chunk size (20 UTF-16 units), as `unicodeChunks(_:)` without an argument.
pub const DEFAULT_CHUNK_UTF16: usize = 20;
