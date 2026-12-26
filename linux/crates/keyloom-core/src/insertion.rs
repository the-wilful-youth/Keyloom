//! The keystrokes one expansion types, as plain data, so the typing strategy is testable. Port of
//! `macos/Sources/KeyloomCore/InsertionPlan.swift`.

use crate::index::unicode_chunks;
use crate::text;

/// Erase `backspaces` characters, type `chunks`, then press Left `cursor_left` times.
/// Newlines stay inside the chunks as "\n" text; the agent decides how each character is typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InsertionPlan {
    pub backspaces: usize,
    /// Each at most `MAX_CHUNK_UTF16` units, never splitting a grapheme cluster (so never a surrogate pair); a single
    /// cluster longer than that is its own chunk.
    pub chunks: Vec<String>,
    pub cursor_left: usize,
}

impl InsertionPlan {
    /// Conservative chunk size, as on macOS.
    pub const MAX_CHUNK_UTF16: usize = 20;

    /// Negative counts become 0, and the caret never moves left past the inserted text.
    pub fn new(deleting: i64, text: &str, cursor_left: i64) -> Self {
        let max_left = text::count(text);
        InsertionPlan {
            backspaces: usize::try_from(deleting).unwrap_or(0),
            chunks: unicode_chunks(text, Self::MAX_CHUNK_UTF16),
            cursor_left: usize::try_from(cursor_left).unwrap_or(0).min(max_left),
        }
    }

    /// Synthetic key events: a press and a release per step.
    pub fn event_count(&self) -> usize {
        2 * (self.backspaces + self.chunks.len() + self.cursor_left)
    }
}
