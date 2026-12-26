//! Search and preview helpers shared by the app and the CLI, so the UI holds no matching logic. Port of
//! `SnippetFilter.swift`.

use std::cmp::Ordering;
use std::collections::HashMap;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

use crate::engine::KeystrokeEngine;
use crate::index::{DEFAULT_CHUNK_UTF16, Entry, Match, ShortcutIndex, unicode_chunks};
use crate::model::{Snippet, Trigger};
use crate::rules;

/// Case- and diacritic-insensitive form (Foundation's `localizedStandard…` folding, without locale tailoring):
/// compatibility decomposition (ligatures, width and Greek symbol variants), combining marks dropped, lowercased, then
/// the full case folds that lowercasing misses. NFKD already covers every other multi-character fold (ﬁ, ŉ, ΐ, և).
fn fold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s
        .nfkd()
        .filter(|&c| !is_combining_mark(c))
        .flat_map(char::to_lowercase)
    {
        match c {
            'ß' => out.push_str("ss"), // ẞ lowercases to ß first
            'ς' => out.push('σ'),
            _ => out.push(c),
        }
    }
    out
}

/// Case- and diacritic-insensitive match of every whitespace-separated term against name, shortcut, description,
/// content and folder. An empty query matches everything.
pub fn matches(s: &Snippet, query: &str) -> bool {
    matches_terms(s, &query.split_whitespace().collect::<Vec<_>>())
}

/// `matches` with the query already split, so filtering a whole library splits it once.
pub fn matches_terms(s: &Snippet, terms: &[&str]) -> bool {
    if terms.is_empty() {
        return true;
    }
    let fields = [
        s.name.as_str(),
        s.shortcut.as_str(),
        s.description.as_deref().unwrap_or(""),
        s.content.as_str(),
        s.folder.as_deref().unwrap_or(""),
    ]
    .map(fold);
    terms.iter().all(|t| {
        let t = fold(t);
        fields.iter().any(|f| f.contains(&t))
    })
}

/// Finder-like order (`localizedStandardCompare`): case- and diacritic-insensitive, digit runs compared by value.
pub fn standard_compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (fold(a), fold(b));
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let run = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut s = String::new();
                    while let Some(c) = it.next_if(char::is_ascii_digit) {
                        s.push(c);
                    }
                    s.trim_start_matches('0').to_owned()
                };
                let (m, n) = (run(&mut x), run(&mut y));
                let o = m.len().cmp(&n.len()).then_with(|| m.cmp(&n));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return c.cmp(&d);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Folder names with their snippet counts, sorted Finder-like. Snippets without a folder are not included.
pub fn folders(snippets: &[Snippet]) -> Vec<(String, usize)> {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for f in snippets
        .iter()
        .filter_map(|s| s.folder.as_deref())
        .filter(|f| !f.is_empty())
    {
        *counts.entry(f).or_default() += 1;
    }
    let mut v: Vec<(String, usize)> = counts.into_iter().map(|(k, n)| (k.to_owned(), n)).collect();
    v.sort_by(|a, b| standard_compare(&a.0, &b.0).then_with(|| a.0.cmp(&b.0)));
    v
}

/// What the agent will do for a snippet, computed with the same matcher and chunking the agent uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpansionPreview {
    /// What the user types to trigger it (delimiter snippets: with the example delimiter appended).
    pub typed: String,
    pub backspaces: usize,
    pub inserted: String,
    /// Synthetic text events (each ≤ 20 UTF-16 units) after the backspaces.
    pub text_events: usize,
}

impl ExpansionPreview {
    /// None for an invalid shortcut, empty content, or a snippet the matcher wouldn't expand. `example_delimiter` is
    /// one character, " " by default.
    pub fn new(s: &Snippet, example_delimiter: &str) -> Option<Self> {
        if rules::shortcut_problem(&s.shortcut).is_some() || s.content.is_empty() {
            return None;
        }
        let index =
            ShortcutIndex::new([Entry::new(s.shortcut.clone(), s.content.clone(), s.trigger)]);
        let mut engine = KeystrokeEngine::new(index);
        let mut typed = s.shortcut.clone();
        if s.trigger == Trigger::Delimiter {
            typed.push_str(example_delimiter);
        }
        let _ = engine.type_text(" "); // word boundary before the shortcut
        let mut hit: Option<Match> = None;
        for ch in crate::text::characters(&typed) {
            hit = engine.type_text(ch).or(hit);
        }
        let hit = hit?;
        let inserted = hit.expansion + &hit.trailing;
        Some(ExpansionPreview {
            typed,
            backspaces: hit.delete_count,
            text_events: unicode_chunks(&inserted, DEFAULT_CHUNK_UTF16).len(),
            inserted,
        })
    }
}
