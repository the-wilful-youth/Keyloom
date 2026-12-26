//! macOS Text Replacements: the file System Settings → Keyboard → Text Replacements writes when entries are dragged
//! out ("Text Substitutions.plist" or "property list.plist"): a property-list array of dictionaries with `shortcut`
//! and `phrase` strings. XML, binary (`bplist00`) and old-style ASCII property lists are read, as on macOS.
//! Phrases are kept byte-for-byte (CRLF included), never compiled as templates.

use crate::{Candidate, ImportError, ImportLimits, ImportWarning};
use keyloom_core::{Snippet, Trigger};
use plist::stream::{Event, Reader};
use std::io::Cursor;

/// The parts of a property-list value this importer reads.
enum Value {
    String(String),
    Array(Vec<Value>),
    Dict(Vec<(String, Value)>),
    Other(String),
}

impl Value {
    /// A short description for warnings, in the style of Swift's `"\(item)"`.
    fn describe(&self) -> String {
        match self {
            Value::String(s) => s.clone(),
            Value::Other(s) => s.clone(),
            Value::Array(a) => format!(
                "[{}]",
                a.iter().map(Value::describe).collect::<Vec<_>>().join(", ")
            ),
            Value::Dict(d) => {
                if d.is_empty() {
                    return "[:]".into();
                }
                let items: Vec<String> = d
                    .iter()
                    .map(|(k, v)| format!("\"{k}\": {}", v.describe()))
                    .collect();
                format!("[{}]", items.join(", "))
            }
        }
    }

    fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Dict(d) => d.iter().rev().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn string(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
}

/// Real exports are two levels deep; anything far deeper is refused before it costs memory.
const MAX_DEPTH: usize = 256;

fn parse(data: &[u8]) -> Result<Value, String> {
    enum Frame {
        Array(Vec<Value>),
        Dict(Vec<(String, Value)>, Option<String>),
    }
    let mut stack: Vec<Frame> = Vec::new();
    let mut root: Option<Value> = None;
    for event in Reader::new(Cursor::new(data)) {
        let event = event.map_err(|e| e.to_string())?;
        if root.is_some() {
            return Err("unexpected content after the root value".into());
        }
        let value = match event {
            Event::StartArray(_) | Event::StartDictionary(_) => {
                if stack.len() >= MAX_DEPTH {
                    return Err(format!("nested more than {MAX_DEPTH} levels deep"));
                }
                stack.push(if matches!(event, Event::StartArray(_)) {
                    Frame::Array(Vec::new())
                } else {
                    Frame::Dict(Vec::new(), None)
                });
                continue;
            }
            Event::EndCollection => match stack.pop() {
                Some(Frame::Array(a)) => Value::Array(a),
                Some(Frame::Dict(d, None)) => Value::Dict(d),
                Some(Frame::Dict(_, Some(_))) => {
                    return Err("dictionary key without a value".into());
                }
                None => return Err("unbalanced collection".into()),
            },
            Event::String(s) => Value::String(s.into_owned()),
            Event::Boolean(b) => Value::Other(b.to_string()),
            Event::Integer(i) => Value::Other(i.to_string()),
            Event::Real(r) => Value::Other(r.to_string()),
            Event::Date(d) => Value::Other(format!("{d:?}")),
            Event::Data(d) => Value::Other(format!("{} bytes", d.len())),
            _ => Value::Other("?".into()),
        };
        match stack.last_mut() {
            None => root = Some(value),
            Some(Frame::Array(a)) => a.push(value),
            Some(Frame::Dict(d, key)) => match key.take() {
                Some(k) => d.push((k, value)),
                None => match value {
                    Value::String(k) => *key = Some(k),
                    _ => return Err("dictionary key is not a string".into()),
                },
            },
        }
    }
    root.ok_or_else(|| "no value".into())
}

pub(crate) fn replacements(
    data: &[u8],
    warnings: &mut Vec<ImportWarning>,
) -> Result<Vec<Candidate>, ImportError> {
    let root = parse(data).map_err(|e| ImportError(format!("not a property list: {e}")))?;
    let Value::Array(items) = root else {
        return Err(ImportError::new(
            "expected a list of text replacements (an array of dictionaries)",
        ));
    };
    if items.len() > ImportLimits::MAX_RECORDS {
        return Err(ImportError::new(format!(
            "more than {} entries",
            ImportLimits::MAX_RECORDS
        )));
    }
    let mut out = Vec::new();
    for (n, item) in items.iter().enumerate() {
        let (Some(shortcut), Some(phrase)) = (
            item.get("shortcut").and_then(Value::string),
            item.get("phrase").and_then(Value::string),
        ) else {
            warnings.push(ImportWarning {
                record: Some(n + 1),
                message: "entry has no shortcut/phrase strings".into(),
                source: Some(item.describe()),
                rejected: true,
                ..Default::default()
            });
            continue;
        };
        // macOS replaces after a word boundary, which is Keyloom's delimiter trigger.
        let mut s = Snippet::new(shortcut, shortcut, phrase);
        s.trigger = Trigger::Delimiter;
        out.push(Candidate {
            snippet: s,
            record: n + 1,
            line: None,
            source: Some(format!("shortcut: {shortcut}\nphrase: {phrase}")),
        });
    }
    Ok(out)
}
