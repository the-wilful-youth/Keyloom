//! Syntax tree, compiled template, limits, errors and names (port of `TemplateAST.swift`).

use std::collections::HashSet;
use std::fmt;

use crate::fields::TemplateField;
use crate::text::char_count;

/// Syntax tree of a template (docs/user-guide/templates.md). Immutable; built once per snippet by `TemplateCompiler`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateNode {
    Text(String),
    Call(TemplateCall),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateCall {
    pub name: String,
    /// Each argument is a sequence of nodes (text and nested calls). `{f}` has none; `{f:}` has one empty argument.
    pub arguments: Vec<Vec<TemplateNode>>,
    /// Character (grapheme) offset of the opening brace, for error messages.
    pub position: usize,
}

impl TemplateCall {
    /// The argument as plain text, if it contains no nested calls.
    pub(crate) fn literal(&self, i: usize) -> Option<String> {
        self.arguments.get(i).and_then(|a| literal(a))
    }
}

/// The nodes as plain text, if there are no calls.
pub(crate) fn literal(nodes: &[TemplateNode]) -> Option<String> {
    let mut s = String::new();
    for node in nodes {
        match node {
            TemplateNode::Text(t) => s.push_str(t),
            TemplateNode::Call(_) => return None,
        }
    }
    Some(s)
}

/// A validated template plus what it needs at evaluation time, so the agent can prepare only that.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompiledTemplate {
    pub source: String,
    pub nodes: Vec<TemplateNode>,
    /// Shortcuts referenced with `{snippet:…}` directly by this template.
    pub snippet_references: HashSet<String>,
    pub uses_clipboard: bool,
    pub uses_counters: bool,
    pub has_cursor: bool,
    /// Form fields, in order of first definition, one per name (repeated definitions are merged).
    pub fields: Vec<TemplateField>,
    /// `{note:…}` texts, shown in the form panel above the fields; never typed.
    pub notes: Vec<String>,
}

impl CompiledTemplate {
    /// True when evaluating needs form input.
    pub fn is_interactive(&self) -> bool {
        !self.fields.is_empty()
    }
}

/// Resource limits (docs/user-guide/templates.md, "Limits").
pub struct TemplateLimits;

impl TemplateLimits {
    pub const SOURCE_LENGTH: usize = 20_000;
    pub const NESTING_DEPTH: usize = 16;
    pub const SNIPPET_DEPTH: usize = 8;
    pub const EVALUATED_EXPRESSIONS: usize = 10_000;
    pub const OUTPUT_LENGTH: usize = 20_000;
    /// Second cap in UTF-16 units: one grapheme cluster can carry thousands of combining marks (S-02).
    pub const SOURCE_UTF16: usize = 40_000;
    pub const OUTPUT_UTF16: usize = 40_000;
    pub const EVALUATION_SECONDS: f64 = 0.25;
    pub const RANDOM_CHOICES: usize = 100;
    pub const COUNTER_WIDTH: usize = 18;
    pub const NAME_LENGTH: usize = 64;
    /// Items one `{each}` may iterate over.
    pub const EACH_ITEMS: usize = 100;
    /// Options of one select, radio or multiselect field.
    pub const FIELD_OPTIONS: usize = 100;
    /// Fields in one chain of `if=` / `requiredif=` dependencies (a → b → c is 3).
    pub const FIELD_CONDITION_DEPTH: usize = 32;
    /// Decimal places accepted by `{round}`.
    pub const ROUND_PLACES: usize = 10;
}

/// A structured error: message plus the character offset it refers to (None for evaluation-time errors without one).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateError {
    pub message: String,
    pub position: Option<usize>,
}

impl TemplateError {
    pub fn new(message: impl Into<String>) -> Self {
        TemplateError {
            message: message.into(),
            position: None,
        }
    }

    pub fn at(message: impl Into<String>, position: Option<usize>) -> Self {
        TemplateError {
            message: message.into(),
            position,
        }
    }

    /// "line 2, column 5: message" for a source text.
    pub fn located(&self, source: &str) -> String {
        let Some(position) = self.position else {
            return self.message.clone();
        };
        let (mut line, mut column) = (1, 1);
        for (i, ch) in crate::text::graphemes(source).enumerate() {
            if i == position {
                break;
            }
            if ch == "\n" {
                line += 1;
                column = 1;
            } else {
                column += 1;
            }
        }
        format!("line {line}, column {column}: {}", self.message)
    }
}

impl fmt::Display for TemplateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TemplateError {}

/// Variable and counter names: a letter, then up to 63 letters, digits, `_`, `-` or `.`.
pub struct TemplateNames;

impl TemplateNames {
    pub fn is_valid(name: &str) -> bool {
        let Some(first) = name.chars().next() else {
            return false;
        };
        if char_count(name) > TemplateLimits::NAME_LENGTH || !first.is_ascii_alphabetic() {
            return false;
        }
        name.chars()
            .all(|c| c.is_ascii_alphanumeric() || "_-.".contains(c))
    }
}
