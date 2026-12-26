//! The snippet rules the store enforces come from `keyloom_core::rules` and template names from
//! `keyloom_templates::TemplateNames`; this module adds the Swift string helpers the store uses.

#[cfg(test)]
pub(crate) use keyloom_core::model::Trigger;
pub(crate) use keyloom_core::rules::{
    MAX_CONTENT_LENGTH, MAX_CONTENT_UTF16, MAX_NAME_LENGTH, conflicts, folder_name_problem,
    length_problem, validate,
};
use unicode_segmentation::UnicodeSegmentation;

/// Swift `String.count`.
pub(crate) fn char_count(s: &str) -> usize {
    keyloom_core::text::count(s)
}

/// Swift `String.prefix(n)` (grapheme clusters).
pub(crate) fn prefix(s: &str, n: usize) -> String {
    s.graphemes(true).take(n).collect()
}

/// Swift `trimmingCharacters(in: .whitespacesAndNewlines)`: Unicode Z* plus U+0009–U+000D and U+0085, which is the
/// White_Space set `str::trim` uses.
pub(crate) fn trim(s: &str) -> &str {
    s.trim()
}

/// Variable and counter names: a letter, then up to 63 letters, digits, `_`, `-` or `.` (ASCII only).
pub fn is_valid_template_name(name: &str) -> bool {
    keyloom_templates::TemplateNames::is_valid(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(s: &str, t: Trigger) -> (String, Trigger) {
        (s.to_string(), t)
    }

    #[test]
    fn conflicts_find_duplicates_and_unreachable_shortcuts() {
        let c = conflicts(
            &[e("/email", Trigger::Immediate), e("/e", Trigger::Immediate)],
            None,
        );
        assert_eq!(c.len(), 1);
        assert_eq!(
            c[0].to_string(),
            "/e conflicts with /email: /e expands while typing /email, so /email can never be typed"
        );
        assert!(
            conflicts(
                &[e("/email", Trigger::Immediate), e("/e", Trigger::Delimiter)],
                None
            )
            .is_empty()
        );
        assert!(
            conflicts(
                &[
                    e("/email", Trigger::Immediate),
                    e("mail", Trigger::Immediate)
                ],
                None
            )
            .is_empty()
        );
        let d = conflicts(
            &[e("x", Trigger::Delimiter), e("x", Trigger::Delimiter)],
            None,
        );
        assert_eq!(d[0].reason, "duplicate shortcut");
    }

    #[test]
    fn template_names() {
        assert!(is_valid_template_name("first_name") && is_valid_template_name("a.b-c"));
        assert!(
            !is_valid_template_name("1bad")
                && !is_valid_template_name("bad name")
                && !is_valid_template_name("")
        );
        assert!(!is_valid_template_name("é") && !is_valid_template_name(&"a".repeat(65)));
    }
}
