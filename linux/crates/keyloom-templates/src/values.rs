//! Typed expression values and locale-independent number parsing (port of `TemplateValues.swift`).

use crate::ast::{TemplateCall, TemplateError};
use crate::decimal::Decimal;
use crate::fields::TemplateFieldValue;
use crate::text::{char_count, is_whitespace_no_newline, trim_whitespace_and_newlines};

/// Internal typed value of an expression (docs/user-guide/templates.md, "Values and coercion").
/// Every expression produces one; output is always its text form.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Value {
    Text(String),
    /// `places` is set by `round` so `{round:2.5|2}` prints `2.50`; other arithmetic clears it.
    Number(Decimal, Option<i32>),
    Bool(bool),
    List(Vec<String>),
    /// A field without a value in placeholder (preview) mode. Renders as `‹label›`, acts like empty text in
    /// conditions and propagates through arithmetic.
    Missing(String),
}

impl From<&TemplateFieldValue> for Value {
    fn from(value: &TemplateFieldValue) -> Self {
        match value {
            TemplateFieldValue::Text(s) => Value::Text(s.clone()),
            TemplateFieldValue::List(l) => Value::List(l.clone()),
            TemplateFieldValue::Bool(b) => Value::Bool(*b),
        }
    }
}

impl Value {
    /// The text that is inserted.
    pub(crate) fn text(&self) -> String {
        match self {
            Value::Text(s) => s.clone(),
            Value::Number(d, places) => TemplateNumber::format(*d, *places),
            Value::Bool(b) => if *b { "yes" } else { "no" }.to_string(),
            Value::List(l) => l.join(", "),
            Value::Missing(label) => format!("‹{label}›"),
        }
    }

    /// The text seen by comparisons and string tests: a missing value is empty text.
    pub(crate) fn operand(&self) -> String {
        match self {
            Value::Missing(_) => String::new(),
            _ => self.text(),
        }
    }

    pub(crate) fn is_missing(&self) -> bool {
        matches!(self, Value::Missing(_))
    }

    /// Text and lists are empty when they have no content (whitespace-only text counts as empty). Numbers and
    /// booleans are never empty.
    pub(crate) fn is_empty(&self) -> bool {
        match self {
            Value::Text(s) => trim_whitespace_and_newlines(s).is_empty(),
            Value::List(l) => l.is_empty(),
            Value::Missing(_) => true,
            Value::Number(..) | Value::Bool(_) => false,
        }
    }

    pub(crate) fn is_truthy(&self) -> bool {
        match self {
            Value::Number(d, _) => !d.is_zero(),
            Value::Bool(b) => *b,
            _ => !self.is_empty(),
        }
    }

    /// Numbers, and text that is a valid number. Booleans and lists are never numbers.
    pub(crate) fn number(&self) -> Option<Decimal> {
        match self {
            Value::Number(d, _) => Some(*d),
            Value::Text(s) => TemplateNumber::parse(s),
            _ => None,
        }
    }
}

/// Decimal parsing and formatting, independent of the user's locale: `.` is the decimal point, no grouping.
pub(crate) struct TemplateNumber;

impl TemplateNumber {
    /// `[+|-] digits [. digits]` (or `.5`), surrounding spaces allowed, at most 38 digits. Anything else is None.
    pub(crate) fn parse(raw: &str) -> Option<Decimal> {
        let s = raw.trim_matches(is_whitespace_no_newline);
        if s.is_empty() || char_count(s) > 40 {
            return None;
        }
        let (mut digits, mut dots) = (0, 0);
        for (i, c) in s.chars().enumerate() {
            if c == '+' || c == '-' {
                if i != 0 {
                    return None;
                }
            } else if c == '.' {
                dots += 1;
                if dots != 1 {
                    return None;
                }
            } else if c.is_ascii_digit() {
                digits += 1;
            } else {
                return None;
            }
        }
        if digits == 0 || digits > 38 {
            return None;
        }
        Decimal::parse(s)
    }

    pub(crate) fn format(d: Decimal, places: Option<i32>) -> String {
        let mut s = d.to_string();
        let Some(places) = places.filter(|&p| p > 0) else {
            return s;
        };
        let places = places as usize;
        if let Some(dot) = s.find('.') {
            let fraction = s.len() - dot - 1;
            if fraction < places {
                s.push_str(&"0".repeat(places - fraction));
            }
        } else {
            s.push('.');
            s.push_str(&"0".repeat(places));
        }
        s
    }

    /// Decimal arithmetic yields None on overflow; turn that into an evaluation error.
    pub(crate) fn checked(
        d: Option<Decimal>,
        call: &TemplateCall,
    ) -> Result<Decimal, TemplateError> {
        d.ok_or_else(|| {
            TemplateError::at(
                format!("{{{}}}: the result is out of range", call.name),
                Some(call.position),
            )
        })
    }
}
