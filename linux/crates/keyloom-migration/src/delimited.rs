use crate::{Candidate, ImportError, ImportLimits, ImportWarning};
use keyloom_core::{Snippet, Trigger};
use std::collections::HashMap;
use unicode_segmentation::UnicodeSegmentation;

/// RFC 4180 CSV (and the same rules with a tab for TSV): quoted fields may contain the delimiter, `""` and line breaks.
/// Strict: a quote inside an unquoted field or text after a closing quote is an error, so nothing is guessed.
/// Works on Swift characters (grapheme clusters), so CR LF is one line break and field lengths count characters.
pub struct DelimitedText;

pub(crate) struct Row {
    pub line: usize,
    pub fields: Vec<String>,
    pub raw: String,
}

fn is_break(c: &str) -> bool {
    matches!(c, "\n" | "\r" | "\r\n")
}

impl DelimitedText {
    pub const COLUMNS: [&'static str; 8] = [
        "shortcut",
        "content",
        "name",
        "folder",
        "description",
        "trigger",
        "template",
        "enabled",
    ];

    pub(crate) fn parse(text: &str, delimiter: char) -> Result<Vec<Row>, ImportError> {
        struct State {
            rows: Vec<Row>,
            fields: Vec<String>,
            field: String,
            raw: String,
            length: usize,
            after_quote: bool,
            line: usize,
            record_line: usize,
        }
        impl State {
            fn end_field(&mut self) -> Result<(), ImportError> {
                if self.fields.len() >= ImportLimits::MAX_COLUMNS {
                    return Err(ImportError::at(
                        format!("more than {} columns", ImportLimits::MAX_COLUMNS),
                        self.record_line,
                    ));
                }
                self.fields.push(std::mem::take(&mut self.field));
                self.length = 0;
                self.after_quote = false;
                Ok(())
            }
            fn end_row(&mut self) -> Result<(), ImportError> {
                self.end_field()?;
                self.rows.push(Row {
                    line: self.record_line,
                    fields: std::mem::take(&mut self.fields),
                    raw: std::mem::take(&mut self.raw),
                });
                if self.rows.len() > ImportLimits::MAX_RECORDS + 1 {
                    return Err(ImportError::new(format!(
                        "more than {} records",
                        ImportLimits::MAX_RECORDS
                    )));
                }
                self.record_line = self.line;
                Ok(())
            }
            fn grow(&mut self) -> Result<(), ImportError> {
                self.length += 1;
                if self.length > ImportLimits::MAX_FIELD_LENGTH {
                    return Err(ImportError::at(
                        format!(
                            "field is longer than {} characters",
                            ImportLimits::MAX_FIELD_LENGTH
                        ),
                        self.record_line,
                    ));
                }
                Ok(())
            }
        }
        let mut st = State {
            rows: Vec::new(),
            fields: Vec::new(),
            field: String::new(),
            raw: String::new(),
            length: 0,
            after_quote: false,
            line: 1,
            record_line: 1,
        };
        let mut in_quotes = false;
        let mut delim_buf = [0u8; 4];
        let delim: &str = delimiter.encode_utf8(&mut delim_buf);
        for c in text.graphemes(true) {
            if is_break(c) {
                st.line += 1;
            }
            if in_quotes {
                if c == "\"" {
                    in_quotes = false;
                    st.after_quote = true;
                } else {
                    st.field.push_str(if c == "\r\n" { "\n" } else { c });
                }
                st.raw.push_str(c);
                st.grow()?;
                continue;
            }
            if st.after_quote && c == "\"" {
                st.field.push('"');
                in_quotes = true;
                st.after_quote = false;
                st.raw.push_str(c);
                continue;
            }
            if c == delim {
                st.end_field()?;
                st.raw.push_str(c);
                continue;
            }
            if is_break(c) {
                st.end_row()?;
                continue;
            }
            if st.after_quote {
                return Err(ImportError::at(
                    "unexpected text after a closing quote",
                    st.line,
                ));
            }
            if c == "\"" {
                if !st.field.is_empty() {
                    return Err(ImportError::at(
                        "quote inside an unquoted field (quote the whole field and double inner quotes)",
                        st.line,
                    ));
                }
                in_quotes = true;
            } else {
                st.field.push_str(c);
                st.grow()?;
            }
            st.raw.push_str(c);
        }
        if in_quotes {
            return Err(ImportError::at("unterminated quoted field", st.record_line));
        }
        if !st.field.is_empty() || !st.fields.is_empty() || st.after_quote {
            st.end_row()?;
        }
        Ok(st.rows)
    }

    pub(crate) fn candidates(
        text: &str,
        delimiter: char,
        warnings: &mut Vec<ImportWarning>,
    ) -> Result<Vec<Candidate>, ImportError> {
        let rows = Self::parse(text, delimiter)?;
        let header = rows
            .first()
            .ok_or_else(|| ImportError::new("file is empty"))?;
        let names: Vec<String> = header
            .fields
            .iter()
            .map(|f| f.trim_matches(crate::is_space).to_lowercase())
            .collect();
        let mut col: HashMap<&str, usize> = HashMap::new();
        for (i, n) in names.iter().enumerate().filter(|(_, n)| !n.is_empty()) {
            if col.insert(n, i).is_some() {
                return Err(ImportError::at(
                    format!("duplicate column “{n}” in the header"),
                    1,
                ));
            }
        }
        let (Some(&shortcut_col), Some(&content_col)) = (col.get("shortcut"), col.get("content"))
        else {
            return Err(ImportError::at(
                format!(
                    "the header row must name the columns, including shortcut and content (found: {})",
                    names.join(", ")
                ),
                1,
            ));
        };
        let ignored: Vec<&str> = names
            .iter()
            .map(String::as_str)
            .filter(|n| !n.is_empty() && !Self::COLUMNS.contains(n))
            .collect();
        if !ignored.is_empty() {
            warnings.push(ImportWarning {
                line: Some(1),
                message: format!("ignored column(s): {}", ignored.join(", ")),
                ..Default::default()
            });
        }

        let mut out = Vec::new();
        for (n, row) in rows.iter().skip(1).enumerate() {
            if row.fields.len() == 1 && row.fields[0].is_empty() {
                continue; // blank line
            }
            let mut reject = |m: String| {
                warnings.push(ImportWarning {
                    record: Some(n + 1),
                    line: Some(row.line),
                    message: m,
                    source: Some(row.raw.clone()),
                    rejected: true,
                })
            };
            if row.fields.len() != names.len() {
                reject(format!(
                    "has {} fields, the header has {}",
                    row.fields.len(),
                    names.len()
                ));
                continue;
            }
            let value = |k: &str| {
                col.get(k)
                    .map(|&i| row.fields[i].as_str())
                    .filter(|v| !v.is_empty())
            };
            let flag = |k: &str, default: bool| -> Option<bool> {
                let Some(v) = value(k).map(str::to_lowercase) else {
                    return Some(default);
                };
                if ["true", "yes", "1"].contains(&v.as_str()) {
                    Some(true)
                } else if ["false", "no", "0"].contains(&v.as_str()) {
                    Some(false)
                } else {
                    None
                }
            };
            let shortcut = &row.fields[shortcut_col];
            let mut trigger = Trigger::Immediate;
            if let Some(t) = value("trigger") {
                match t.to_lowercase().as_str() {
                    "immediate" => trigger = Trigger::Immediate,
                    "delimiter" => trigger = Trigger::Delimiter,
                    _ => {
                        reject(format!("trigger “{t}” must be immediate or delimiter"));
                        continue;
                    }
                }
            }
            let Some(is_template) = flag("template", false) else {
                reject("template must be true/false, yes/no or 1/0".into());
                continue;
            };
            let Some(enabled) = flag("enabled", true) else {
                reject("enabled must be true/false, yes/no or 1/0".into());
                continue;
            };
            let mut s = Snippet::new(
                value("name").unwrap_or(shortcut),
                shortcut.as_str(),
                row.fields[content_col].as_str(),
            );
            s.description = value("description").map(str::to_string);
            s.folder = value("folder").map(str::to_string);
            s.is_template = is_template;
            s.trigger = trigger;
            s.enabled = enabled;
            out.push(Candidate {
                snippet: s,
                record: n + 1,
                line: Some(row.line),
                source: Some(row.raw.clone()),
            });
        }
        Ok(out)
    }

    /// Exports with the columns `COLUMNS`, CRLF line ends (RFC 4180), quoting only where needed.
    /// Note: spreadsheet apps may treat cells starting with =, +, - or @ as formulas; values are written unchanged.
    pub fn encode(snippets: &[Snippet], delimiter: char) -> String {
        let cell = |s: &str| -> String {
            let needs = s.chars().any(|c| {
                c == delimiter
                    || c == '"'
                    || matches!(c, '\u{A}'..='\u{D}' | '\u{85}' | '\u{2028}' | '\u{2029}')
            });
            if needs {
                format!("\"{}\"", s.replace('"', "\"\""))
            } else {
                s.to_string()
            }
        };
        let sep = delimiter.to_string();
        let mut out = Self::COLUMNS.join(&sep) + "\r\n";
        for s in snippets {
            let trigger = match s.trigger {
                Trigger::Immediate => "immediate",
                Trigger::Delimiter => "delimiter",
            };
            let fields = [
                s.shortcut.as_str(),
                s.content.as_str(),
                s.name.as_str(),
                s.folder.as_deref().unwrap_or(""),
                s.description.as_deref().unwrap_or(""),
                trigger,
                if s.is_template { "true" } else { "false" },
                if s.enabled { "true" } else { "false" },
            ];
            out += &fields.map(cell).join(&sep);
            out += "\r\n";
        }
        out
    }
}
