//! Swift string semantics (linux/DESIGN.md, "Swift → Rust string semantics"): `String.count` and `Character` are
//! extended grapheme clusters, `==`, `hasPrefix`, `hasSuffix` and `contains` compare Characters by canonical
//! equivalence.

use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) fn graphemes(s: &str) -> unicode_segmentation::Graphemes<'_> {
    s.graphemes(true)
}

/// Swift `String.count`. ASCII fast path: every byte is a character except CR LF, one cluster.
pub(crate) fn char_count(s: &str) -> usize {
    if s.is_ascii() {
        return s.len() - s.matches("\r\n").count();
    }
    s.graphemes(true).count()
}

/// Swift `String.utf16.count`.
pub(crate) fn utf16_len(s: &str) -> usize {
    if s.is_ascii() {
        return s.len();
    }
    s.chars().map(char::len_utf16).sum()
}

fn nfc_graphemes(s: &str) -> Vec<String> {
    s.graphemes(true).map(|g| g.nfc().collect()).collect()
}

/// Swift `String ==` (canonical equivalence).
pub(crate) fn swift_eq(a: &str, b: &str) -> bool {
    a == b || a.nfc().eq(b.nfc())
}

pub(crate) fn has_prefix(s: &str, prefix: &str) -> bool {
    if prefix.is_empty() {
        return true;
    }
    let (s, p) = (nfc_graphemes(s), nfc_graphemes(prefix));
    s.len() >= p.len() && s[..p.len()] == p[..]
}

pub(crate) fn has_suffix(s: &str, suffix: &str) -> bool {
    if suffix.is_empty() {
        return true;
    }
    let (s, p) = (nfc_graphemes(s), nfc_graphemes(suffix));
    s.len() >= p.len() && s[s.len() - p.len()..] == p[..]
}

/// Character-wise substring search (a match never splits a grapheme cluster).
pub(crate) fn contains(s: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    // ASCII is its own NFC and its only multi-character cluster is CR LF, which a byte match splits only when the
    // needle starts with LF or ends with CR: otherwise byte search is exact (and avoids per-character allocations).
    if s.is_ascii() && needle.is_ascii() && !needle.starts_with('\n') && !needle.ends_with('\r') {
        return s.contains(needle);
    }
    let (s, n) = (nfc_graphemes(s), nfc_graphemes(needle));
    n.len() <= s.len() && s.windows(n.len()).any(|w| w == &n[..])
}

/// `trimmingCharacters(in: .whitespacesAndNewlines)`.
pub(crate) fn trim_whitespace_and_newlines(s: &str) -> &str {
    s.trim_matches(char::is_whitespace)
}

/// `CharacterSet.whitespaces`: space separators (Zs) and tab.
pub(crate) fn is_whitespace_no_newline(c: char) -> bool {
    matches!(
        c,
        '\t' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}' | '\u{202F}' | '\u{205F}' | '\u{3000}'
    )
}

/// Swift `Character.isNewline` for the first scalar of a cluster.
pub(crate) fn is_newline(c: char) -> bool {
    matches!(
        c,
        '\n' | '\u{B}' | '\u{C}' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swift_string_semantics() {
        assert_eq!(char_count("👩🏽‍💻 café"), 6);
        for ascii in ["", "abc", "a\r\nb", "\r\r\n\n", "\n\r", "x\r\n\r\ny\t"] {
            assert_eq!(
                char_count(ascii),
                ascii.graphemes(true).count(),
                "{ascii:?}"
            );
            assert_eq!(utf16_len(ascii), ascii.encode_utf16().count());
        }
        assert_eq!(utf16_len("é👩"), 3);
        assert!(swift_eq("\u{E9}", "e\u{301}"));
        assert!(!has_prefix("cafe\u{301}", "cafe"));
        assert!(has_prefix("Keyloom", "Key"));
        assert!(has_suffix("caf\u{E9}", "e\u{301}"));
        assert!(contains("hello", "ell"));
        assert!(!contains("cafe\u{301}!", "e!"));
        // ASCII fast path, and the CR LF cluster it must not split.
        assert!(contains("ZZZ ZZZ", "Z Z"));
        assert!(!contains("ZZZ", "ZZZZ"));
        assert!(contains("a\r\nb", "a\r\nb"));
        assert!(contains("a\r\nb", "\r\nb"));
        assert!(!contains("a\r\nb", "a\r"));
        assert!(!contains("a\r\nb", "\nb"));
        assert!(contains("a\rb\n", "a\r"));
        assert!(contains("a\n", "\n"));
        assert_eq!(trim_whitespace_and_newlines("  x \n"), "x");
    }
}
