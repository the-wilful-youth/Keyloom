//! Swift `String`/`Character` semantics (DESIGN.md "Swift → Rust string semantics"). A Swift `Character` is an extended
//! grapheme cluster, here a `&str` holding one; its properties (`isWhitespace`, `isPunctuation`, …) are those of its
//! first scalar, as in the Swift standard library.

use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};
use unicode_segmentation::UnicodeSegmentation;

/// Swift `Array(string)`: the grapheme clusters.
pub fn characters(s: &str) -> Vec<&str> {
    s.graphemes(true).collect()
}

/// Swift `String.count`.
pub fn count(s: &str) -> usize {
    s.graphemes(true).count()
}

/// Swift `String.utf16.count`.
pub fn utf16_count(s: &str) -> usize {
    s.encode_utf16().count()
}

fn first(c: &str) -> Option<char> {
    c.chars().next()
}

/// `Character.isWhitespace` (Unicode White_Space, newlines included).
pub fn is_whitespace(c: &str) -> bool {
    first(c).is_some_and(char::is_whitespace)
}

/// `Character.isNewline`: LF, VT, FF, CR, NEL, LS, PS (CR LF is one character starting with CR).
pub fn is_newline(c: &str) -> bool {
    matches!(
        first(c),
        Some('\u{A}'..='\u{D}' | '\u{85}' | '\u{2028}' | '\u{2029}')
    )
}

/// `Character.isPunctuation`: general category P*.
pub fn is_punctuation(c: &str) -> bool {
    first(c).is_some_and(|c| c.general_category_group() == GeneralCategoryGroup::Punctuation)
}

/// `Character.isLetter` (Alphabetic).
pub fn is_letter(c: &str) -> bool {
    first(c).is_some_and(char::is_alphabetic)
}

/// `Character.isNumber` (a numeric type: Nd, Nl, No).
pub fn is_number(c: &str) -> bool {
    first(c).is_some_and(char::is_numeric)
}

/// General category Cc.
pub fn is_control(c: char) -> bool {
    c.is_control()
}
