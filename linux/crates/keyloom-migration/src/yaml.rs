//! A strictly bounded subset of YAML (port of `YAMLSubset.swift`): block mappings and sequences, plain/single/
//! double-quoted scalars, literal (`|`) and folded (`>`) block scalars with chomping, one-line flow sequences of
//! scalars, and comments. Everything else (anchors, aliases, tags, flow mappings, multi-line plain or quoted scalars,
//! multiple documents) is rejected with the line number, so nothing is ever guessed. Scalars stay strings.
//!
//! Lines are split at LF with a trailing CR removed (CR LF files work), and indentation and columns count Unicode
//! scalars; Swift counts grapheme clusters, which differs only when a combining mark follows a space or quote.

use crate::{ImportError, is_space};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub const MAX_DEPTH: usize = 32;
pub const MAX_LINE_LENGTH: usize = 100_000;
pub const MAX_NODES: usize = 2_000_000;

#[derive(Debug, Clone)]
pub(crate) enum Value {
    Null,
    Scalar(String),
    List(Vec<Node>),
    Map(Vec<(String, Node)>),
}

/// A parsed node with the 0-based line range it came from (for warnings that quote the original source).
#[derive(Debug, Clone)]
pub(crate) struct Node {
    pub value: Value,
    pub lines: Range<usize>,
}

impl Node {
    pub fn line(&self) -> usize {
        self.lines.start + 1
    }
    pub fn string(&self) -> Option<&str> {
        match &self.value {
            Value::Scalar(s) => Some(s),
            _ => None,
        }
    }
    pub fn list(&self) -> Option<&[Node]> {
        match &self.value {
            Value::List(l) => Some(l),
            _ => None,
        }
    }
    pub fn map(&self) -> Option<&[(String, Node)]> {
        match &self.value {
            Value::Map(m) => Some(m),
            _ => None,
        }
    }
    pub fn get(&self, key: &str) -> Option<&Node> {
        self.map()?.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

pub(crate) struct YamlSubset {
    original: Vec<String>,
    lines: Vec<String>,
    i: usize,
    nodes: usize,
}

fn indent(l: &str) -> usize {
    l.chars().take_while(|c| *c == ' ').count()
}

fn content(l: &str) -> &str {
    l.trim_start_matches(' ')
}

fn is_item(c: &str) -> bool {
    c == "-" || c.starts_with("- ")
}

/// `s` without its first `n` characters.
fn drop_chars(s: &str, n: usize) -> &str {
    s.char_indices().nth(n).map_or("", |(i, _)| &s[i..])
}

impl YamlSubset {
    pub fn parse(text: &str) -> Result<(Node, Vec<String>), ImportError> {
        let mut p = Self::new(text)?;
        let root = p.parse_block(0, 0)?;
        if let Some(j) = p.next_significant() {
            return Err(ImportError::at("unexpected content", j + 1));
        }
        Ok((root, p.original))
    }

    fn new(text: &str) -> Result<Self, ImportError> {
        let mut ls: Vec<String> = text
            .split('\n')
            .map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
            .collect();
        for (n, l) in ls.iter().enumerate() {
            // Characters ≤ scalars ≤ bytes: count graphemes only when the cheaper bounds don't settle it.
            if l.len() > MAX_LINE_LENGTH
                && l.chars().count() > MAX_LINE_LENGTH
                && l.graphemes(true).count() > MAX_LINE_LENGTH
            {
                return Err(ImportError::at(
                    format!("line is longer than {MAX_LINE_LENGTH} characters"),
                    n + 1,
                ));
            }
        }
        if ls.first().is_some_and(|l| l == "---") {
            ls[0].clear();
        }
        Ok(YamlSubset {
            original: ls.clone(),
            lines: ls,
            i: 0,
            nodes: 0,
        })
    }

    /// Skips blank and comment-only lines; returns the index of the next meaningful line.
    fn next_significant(&mut self) -> Option<usize> {
        while self.i < self.lines.len() {
            let c = content(&self.lines[self.i]);
            if c.is_empty() || c.starts_with('#') {
                self.i += 1;
                continue;
            }
            return Some(self.i);
        }
        None
    }

    fn node(&mut self, value: Value, start: usize) -> Result<Node, ImportError> {
        self.nodes += 1;
        if self.nodes > MAX_NODES {
            return Err(ImportError::new(format!(
                "more than {MAX_NODES} YAML values"
            )));
        }
        Ok(Node {
            value,
            lines: start..(start + 1).max(self.i),
        })
    }

    fn check(&self, j: usize) -> Result<(), ImportError> {
        let c = content(&self.lines[j]);
        if c.starts_with('\t') {
            return Err(ImportError::at(
                "tabs can't be used for indentation in YAML",
                j + 1,
            ));
        }
        if c.starts_with("---") || c.starts_with("...") {
            return Err(ImportError::at(
                "multiple YAML documents aren't supported",
                j + 1,
            ));
        }
        if c.starts_with('%') || c.starts_with("? ") {
            return Err(ImportError::at(
                "YAML directives and complex keys aren't supported",
                j + 1,
            ));
        }
        Ok(())
    }

    fn significant_indent(&mut self) -> Option<(usize, usize)> {
        self.next_significant().map(|j| (j, indent(&self.lines[j])))
    }

    // blocks

    fn parse_block(&mut self, min_indent: usize, depth: usize) -> Result<Node, ImportError> {
        if depth > MAX_DEPTH {
            return Err(ImportError::at(
                format!("nesting is deeper than {MAX_DEPTH} levels"),
                self.i + 1,
            ));
        }
        let Some((j, n)) = self.significant_indent().filter(|(_, n)| *n >= min_indent) else {
            return self.node(Value::Null, self.i);
        };
        self.check(j)?;
        if is_item(content(&self.lines[j])) {
            self.parse_list(n, depth)
        } else {
            self.parse_map(n, depth)
        }
    }

    fn parse_list(&mut self, n: usize, depth: usize) -> Result<Node, ImportError> {
        let start = self.i;
        let mut items = Vec::new();
        while let Some((j, _)) = self
            .significant_indent()
            .filter(|(j, ind)| *ind == n && is_item(content(&self.lines[*j])))
        {
            self.check(j)?;
            let line = self.lines[j].clone();
            let after_dash = drop_chars(&line, n + 1);
            let rest = strip_comment(after_dash.trim_start_matches(' '));
            let column = n + 1 + indent(after_dash);
            let nested = is_item(&rest) || split_key(&rest).is_some();
            let mut item = if rest.is_empty() {
                self.i = j + 1;
                self.parse_block(n + 1, depth + 1)?
            } else if nested {
                // `- key: v` / `- - x`: blank out the dash so the rest is a block at its own column.
                self.lines[j] = " ".repeat(column) + drop_chars(&line, column);
                self.parse_block(column, depth + 1)?
            } else {
                self.i = j + 1;
                self.parse_inline(&rest, n, j, depth + 1)?
            };
            item.lines = j..(j + 1).max(self.i);
            items.push(item);
        }
        if let Some((k, _)) = self.significant_indent().filter(|(_, ind)| *ind > n) {
            return Err(ImportError::at("unexpected indentation", k + 1));
        }
        self.node(Value::List(items), start)
    }

    fn parse_map(&mut self, n: usize, depth: usize) -> Result<Node, ImportError> {
        let start = self.i;
        let mut entries: Vec<(String, Node)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        while let Some((j, _)) = self
            .significant_indent()
            .filter(|(j, ind)| *ind == n && !is_item(content(&self.lines[*j])))
        {
            self.check(j)?;
            let c = strip_comment(content(&self.lines[j]));
            let Some((key, rest)) = split_key(&c) else {
                return Err(ImportError::at(
                    "expected “key: value” (multi-line plain values aren't supported)",
                    j + 1,
                ));
            };
            if !seen.insert(key.clone()) {
                return Err(ImportError::at(format!("duplicate key “{key}”"), j + 1));
            }
            self.i = j + 1;
            let value = if rest.is_empty() {
                match self.significant_indent() {
                    Some((_, ind)) if ind > n => self.parse_block(n + 1, depth + 1)?,
                    Some((k, ind)) if ind == n && is_item(content(&self.lines[k])) => {
                        self.parse_list(n, depth + 1)?
                    }
                    _ => self.node(Value::Null, j)?,
                }
            } else {
                self.parse_inline(&rest, n, j, depth + 1)?
            };
            entries.push((key, value));
        }
        if let Some((k, _)) = self.significant_indent().filter(|(_, ind)| *ind > n) {
            return Err(ImportError::at(
                "unexpected indentation (multi-line plain values aren't supported; use | or quotes)",
                k + 1,
            ));
        }
        self.node(Value::Map(entries), start)
    }

    // inline values

    fn parse_inline(
        &mut self,
        v: &str,
        n: usize,
        j: usize,
        depth: usize,
    ) -> Result<Node, ImportError> {
        if depth > MAX_DEPTH {
            return Err(ImportError::at(
                format!("nesting is deeper than {MAX_DEPTH} levels"),
                j + 1,
            ));
        }
        let first = v.chars().next().unwrap_or(' ');
        match first {
            '|' | '>' => {
                let s = self.block_scalar(v, n, j)?;
                self.node(Value::Scalar(s), j)
            }
            '"' | '\'' => {
                let (s, end) = quoted(v, j)?;
                if !v[end..].chars().all(|c| c == ' ') {
                    return Err(ImportError::at(
                        "unexpected text after a quoted value",
                        j + 1,
                    ));
                }
                self.node(Value::Scalar(s), j)
            }
            '[' => {
                if !v.ends_with(']') || v.len() < 2 {
                    return Err(ImportError::at("flow sequences must be on one line", j + 1));
                }
                let items = flow_items(&v[1..v.len() - 1], j)?;
                let nodes = items
                    .into_iter()
                    .map(|s| self.node(Value::Scalar(s), j))
                    .collect::<Result<Vec<_>, _>>()?;
                self.node(Value::List(nodes), j)
            }
            '{' => Err(ImportError::at(
                "flow mappings ({…}) aren't supported; quote the value if it is text",
                j + 1,
            )),
            '&' | '*' | '!' => Err(ImportError::at(
                "YAML anchors, aliases and tags aren't supported",
                j + 1,
            )),
            '%' | '@' | '`' => Err(ImportError::at(
                format!("a plain value can't start with “{first}”; quote it"),
                j + 1,
            )),
            _ => self.node(Value::Scalar(v.to_string()), j),
        }
    }

    fn block_scalar(&mut self, header: &str, n: usize, j: usize) -> Result<String, ImportError> {
        let folded = header.starts_with('>');
        let chomp = &header[1..];
        if !matches!(chomp, "" | "-" | "+") {
            return Err(ImportError::at(
                format!(
                    "block scalar indicator “{header}” isn't supported (use |, |-, |+, >, >- or >+)"
                ),
                j + 1,
            ));
        }
        let mut raw: Vec<String> = Vec::new();
        let mut block_indent: Option<usize> = None;
        while self.i < self.lines.len() {
            let l = &self.lines[self.i];
            if l.chars().all(|c| c == ' ' || c == '\t') {
                raw.push(String::new());
                self.i += 1;
                continue;
            }
            let ind = indent(l);
            let bi = match block_indent {
                Some(b) => b,
                None if ind <= n => break,
                None => *block_indent.insert(ind),
            };
            if ind < bi {
                break;
            }
            raw.push(drop_chars(l, bi).to_string());
            self.i += 1;
        }
        let mut trailing = 0;
        while raw.last().is_some_and(String::is_empty) {
            raw.pop();
            trailing += 1;
        }
        let mut out = String::new();
        if folded {
            let (mut prev_normal, mut breaks, mut started) = (false, 0, false);
            for l in &raw {
                if l.is_empty() {
                    breaks += 1;
                    continue;
                }
                let normal = !l.starts_with(' ') && !l.starts_with('\t');
                if started {
                    if breaks > 0 {
                        out += &"\n".repeat(if prev_normal && normal {
                            breaks
                        } else {
                            breaks + 1
                        });
                    } else {
                        out += if prev_normal && normal { " " } else { "\n" };
                    }
                } else {
                    out += &"\n".repeat(breaks);
                }
                out += l;
                prev_normal = normal;
                breaks = 0;
                started = true;
            }
        } else {
            out = raw.join("\n");
        }
        if raw.is_empty() {
            return Ok(if chomp == "+" {
                "\n".repeat(trailing)
            } else {
                String::new()
            });
        }
        Ok(match chomp {
            "-" => out,
            "+" => out + &"\n".repeat(trailing + 1),
            _ => out + "\n",
        })
    }
}

// lexical helpers

/// Removes a trailing comment: `#` at the start or after whitespace, outside quotes. Quotes count only where a value
/// starts.
pub(crate) fn strip_comment(s: &str) -> String {
    let mut out = String::new();
    let mut quote: Option<char> = None;
    let mut prev = ' ';
    let mut last_non_space: Option<char> = None;
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if let Some(q) = quote {
            out.push(c);
            if q == '"' && c == '\\' {
                if let Some(n) = it.next() {
                    out.push(n);
                }
                continue;
            }
            if c == q {
                quote = None;
            }
        } else if c == '#' && (prev == ' ' || prev == '\t') {
            break;
        } else {
            if (c == '"' || c == '\'') && last_non_space.is_none_or(|l| ":-[,".contains(l)) {
                quote = Some(c);
            }
            out.push(c);
        }
        prev = c;
        if c != ' ' {
            last_non_space = Some(c);
        }
    }
    let trimmed = out.trim_end_matches([' ', '\t']).len();
    out.truncate(trimmed);
    out
}

/// `key: rest` → (key, rest), or None if the text isn't a mapping entry.
pub(crate) fn split_key(s: &str) -> Option<(String, String)> {
    let key: String;
    let mut after: &str;
    if s.starts_with('"') || s.starts_with('\'') {
        let (k, end) = quoted(s, 0).ok()?;
        key = k;
        after = s[end..].trim_start_matches(' ');
        after = after.strip_prefix(':')?;
    } else {
        let mut idx = 0;
        loop {
            let colon = idx + s[idx..].find(':')?;
            let next = colon + 1;
            if next == s.len() || s.as_bytes()[next] == b' ' {
                key = s[..colon].trim_matches(is_space).to_string();
                after = &s[next..];
                break;
            }
            idx = next;
        }
        if key.is_empty() || key.starts_with('[') || key.starts_with('{') {
            return None;
        }
    }
    if !(after.is_empty() || after.starts_with(' ')) {
        return None;
    }
    Some((key, after.trim_matches(is_space).to_string()))
}

/// A quoted scalar starting at the beginning of `s`; returns the value and the byte index after the closing quote.
pub(crate) fn quoted(s: &str, j: usize) -> Result<(String, usize), ImportError> {
    let mut chars = s.char_indices().peekable();
    let (_, q) = chars.next().expect("quoted value starts with a quote");
    let mut out = String::new();
    while let Some((i, c)) = chars.next() {
        if c == q {
            if q == '\'' && chars.peek().is_some_and(|(_, n)| *n == '\'') {
                out.push('\'');
                chars.next();
                continue;
            }
            return Ok((out, i + 1));
        }
        if q != '"' || c != '\\' {
            out.push(c);
            continue;
        }
        let Some((ei, e)) = chars.next() else { break };
        match e {
            '\\' | '"' | '/' | ' ' => out.push(e),
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '0' => out.push('\0'),
            'a' => out.push('\u{07}'),
            'b' => out.push('\u{08}'),
            'e' => out.push('\u{1B}'),
            'f' => out.push('\u{0C}'),
            'v' => out.push('\u{0B}'),
            'x' | 'u' | 'U' => {
                let len = match e {
                    'x' => 2,
                    'u' => 4,
                    _ => 8,
                };
                let start = ei + 1;
                let digits: String = s[start..].chars().take(len).collect();
                let scalar = (digits.chars().count() == len)
                    .then(|| u32::from_str_radix(&digits, 16).ok())
                    .flatten()
                    .and_then(char::from_u32)
                    .ok_or_else(|| ImportError::at(format!("invalid \\{e} escape"), j + 1))?;
                out.push(scalar);
                for _ in 0..len {
                    chars.next();
                }
            }
            _ => {
                return Err(ImportError::at(
                    format!("unsupported escape \\{e} in a double-quoted value"),
                    j + 1,
                ));
            }
        }
    }
    Err(ImportError::at(
        "unterminated quoted value (multi-line quoted values aren't supported; use |)",
        j + 1,
    ))
}

pub(crate) fn flow_items(s: &str, j: usize) -> Result<Vec<String>, ImportError> {
    let mut items = Vec::new();
    let mut rest = s.trim_start_matches(' ');
    while !rest.is_empty() {
        let item;
        if rest.starts_with('"') || rest.starts_with('\'') {
            let (v, end) = quoted(rest, j)?;
            item = v;
            rest = rest[end..].trim_start_matches(' ');
            if !(rest.is_empty() || rest.starts_with(',')) {
                return Err(ImportError::at("expected “,” in a flow sequence", j + 1));
            }
        } else {
            let end = rest.find(',').unwrap_or(rest.len());
            item = rest[..end].trim_matches(is_space).to_string();
            if item.contains(['[', ']', '{', '}']) {
                return Err(ImportError::at(
                    "nested flow collections aren't supported",
                    j + 1,
                ));
            }
            rest = &rest[end..];
        }
        items.push(item);
        if let Some(r) = rest.strip_prefix(',') {
            rest = r.trim_start_matches(' ');
        }
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_block_scalar_chomping() {
        let (root, _) = YamlSubset::parse(
            "a: |-\n  x\n\nb: |+\n  y\n\nc: >\n  p\n  q\n\n  r\n  s\nd: 'it''s'\ne: it's # c\n",
        )
        .unwrap();
        assert_eq!(root.get("a").and_then(Node::string), Some("x"));
        assert_eq!(root.get("b").and_then(Node::string), Some("y\n\n"));
        assert_eq!(root.get("c").and_then(Node::string), Some("p q\nr s\n"));
        assert_eq!(root.get("d").and_then(Node::string), Some("it's"));
        assert_eq!(root.get("e").and_then(Node::string), Some("it's"));
    }

    #[test]
    fn crlf_lines_and_escapes() {
        let (root, lines) = YamlSubset::parse(
            "matches:\r\n  - trigger: \"\\u00e9\\x41\\U0001F600\"\r\n    replace: [a, 'b,c']\r\n",
        )
        .unwrap();
        let m = &root.get("matches").unwrap().list().unwrap()[0];
        assert_eq!(m.get("trigger").and_then(Node::string), Some("éA😀"));
        let r: Vec<_> = m
            .get("replace")
            .unwrap()
            .list()
            .unwrap()
            .iter()
            .filter_map(Node::string)
            .collect();
        assert_eq!(r, ["a", "b,c"]);
        assert_eq!(lines[1], "  - trigger: \"\\u00e9\\x41\\U0001F600\"");
        assert_eq!(m.lines, 1..4); // trailing blank lines belong to the last item, as in Swift
        assert!(YamlSubset::parse("a: \"\\uD800\"").is_err());
        assert!(YamlSubset::parse("a: \"\\q\"").is_err());
    }
}
