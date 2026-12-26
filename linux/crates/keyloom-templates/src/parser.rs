//! Recursive-descent parser and editor highlighting spans (port of `TemplateParser.swift`).

use crate::ast::{TemplateCall, TemplateError, TemplateLimits, TemplateNode};
use crate::text::{char_count, graphemes, utf16_len};

/// Recursive-descent parser (no regular expressions), with escapes and nesting. It reads Unicode scalars, so a brace,
/// pipe or backslash followed by a combining mark or emoji modifier (one grapheme) is still syntax; error positions
/// are character (grapheme) offsets, as `TemplateError::located` counts them.
pub(crate) struct TemplateParser {
    chars: Vec<char>,
    /// Character offset of each scalar.
    positions: Vec<usize>,
    i: usize,
}

const ESCAPABLE: [char; 4] = ['{', '}', '|', '\\'];

impl TemplateParser {
    fn new(source: &str) -> Self {
        let (mut chars, mut positions) = (Vec::new(), Vec::new());
        for (n, g) in graphemes(source).enumerate() {
            for c in g.chars() {
                chars.push(c);
                positions.push(n);
            }
        }
        TemplateParser {
            chars,
            positions,
            i: 0,
        }
    }

    pub(crate) fn parse(source: &str) -> Result<Vec<TemplateNode>, TemplateError> {
        if utf16_len(source) > TemplateLimits::SOURCE_UTF16
            || char_count(source) > TemplateLimits::SOURCE_LENGTH
        {
            return Err(TemplateError::new(format!(
                "the template is longer than {} characters",
                TemplateLimits::SOURCE_LENGTH
            )));
        }
        TemplateParser::new(source).sequence(false, 0)
    }

    fn sequence(
        &mut self,
        in_argument: bool,
        depth: usize,
    ) -> Result<Vec<TemplateNode>, TemplateError> {
        let mut nodes = Vec::new();
        let mut text = String::new();
        let flush = |text: &mut String, nodes: &mut Vec<TemplateNode>| {
            if !text.is_empty() {
                nodes.push(TemplateNode::Text(std::mem::take(text)));
            }
        };
        while self.i < self.chars.len() {
            let c = self.chars[self.i];
            if c == '\\'
                && self.i + 1 < self.chars.len()
                && ESCAPABLE.contains(&self.chars[self.i + 1])
            {
                text.push(self.chars[self.i + 1]);
                self.i += 2;
                continue;
            }
            if c == '{' {
                flush(&mut text, &mut nodes);
                nodes.push(TemplateNode::Call(self.call(depth + 1)?));
                continue;
            }
            if c == '}' {
                if in_argument {
                    break;
                }
                return Err(TemplateError::at(
                    "unmatched “}”; write \\} for a literal brace",
                    Some(self.positions[self.i]),
                ));
            }
            if c == '|' && in_argument {
                break;
            }
            text.push(c);
            self.i += 1;
        }
        flush(&mut text, &mut nodes);
        Ok(nodes)
    }

    fn call(&mut self, depth: usize) -> Result<TemplateCall, TemplateError> {
        let position = self.positions[self.i];
        if depth > TemplateLimits::NESTING_DEPTH {
            return Err(TemplateError::at(
                format!(
                    "expressions are nested more than {} levels deep",
                    TemplateLimits::NESTING_DEPTH
                ),
                Some(position),
            ));
        }
        self.i += 1; // "{"
        let mut name = String::new();
        while self.i < self.chars.len() {
            let a = self.chars[self.i];
            if a.is_ascii_lowercase() || (!name.is_empty() && (a.is_ascii_digit() || a == '_')) {
                name.push(a);
                self.i += 1;
            } else {
                break;
            }
        }
        if name.is_empty() {
            return Err(TemplateError::at(
                "expected a function name after “{”; write \\{ for a literal brace",
                Some(position),
            ));
        }
        let mut arguments = Vec::new();
        if self.i < self.chars.len() && self.chars[self.i] == ':' {
            self.i += 1;
            loop {
                arguments.push(self.sequence(true, depth)?);
                if self.i < self.chars.len() && self.chars[self.i] == '|' {
                    self.i += 1;
                    continue;
                }
                break;
            }
        }
        if self.i >= self.chars.len() {
            return Err(TemplateError::at(
                format!("“{{{name}” is never closed with “}}”"),
                Some(position),
            ));
        }
        if self.chars[self.i] != '}' {
            return Err(TemplateError::at(
                format!(
                    "unexpected “{}” after “{{{name}”; expected “:” or “}}”",
                    self.chars[self.i]
                ),
                Some(self.positions[self.i]),
            ));
        }
        self.i += 1;
        Ok(TemplateCall {
            name,
            arguments,
            position,
        })
    }
}

/// Lightweight highlighting spans for the editor, in UTF-16 offsets (as on macOS; GTK text iterators count
/// characters, so the app converts). Tolerates invalid input.
pub struct TemplateSyntax;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Brace,
    Name,
    Separator,
    Escape,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub location: usize,
    pub length: usize,
    pub kind: SpanKind,
}

impl Span {
    pub fn new(location: usize, length: usize, kind: SpanKind) -> Self {
        Span {
            location,
            length,
            kind,
        }
    }
}

impl TemplateSyntax {
    pub fn spans(source: &str) -> Vec<Span> {
        let mut spans = Vec::new();
        let mut depth = 0usize;
        let mut offset = 0usize; // UTF-16
        let chars: Vec<char> = source.chars().collect(); // scalars, like the parser
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            let len = c.len_utf16();
            if c == '\\' && i + 1 < chars.len() && ESCAPABLE.contains(&chars[i + 1]) {
                let l = len + chars[i + 1].len_utf16();
                spans.push(Span::new(offset, l, SpanKind::Escape));
                offset += l;
                i += 2;
                continue;
            }
            if c == '{' {
                depth += 1;
                spans.push(Span::new(offset, len, SpanKind::Brace));
                offset += len;
                i += 1;
                let name_start = offset;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    offset += 1;
                    i += 1;
                }
                if offset > name_start {
                    spans.push(Span::new(name_start, offset - name_start, SpanKind::Name));
                }
                if i < chars.len() && chars[i] == ':' {
                    spans.push(Span::new(offset, 1, SpanKind::Separator));
                    offset += 1;
                    i += 1;
                }
                continue;
            }
            if c == '}' && depth > 0 {
                depth -= 1;
                spans.push(Span::new(offset, len, SpanKind::Brace));
            } else if c == '|' && depth > 0 {
                spans.push(Span::new(offset, len, SpanKind::Separator));
            }
            offset += len;
            i += 1;
        }
        spans
    }
}
