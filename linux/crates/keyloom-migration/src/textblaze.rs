//! Text Blaze JSON export (port of `macos/Sources/KeyloomMigration/TextBlaze.swift`, verified there against a real
//! version 7 export): `{ "version": 7, "folders": [{ "name", "info", "app", "snippets": [{ "name", "shortcut",
//! "type", "text", "html" }] }] }`. HTML is never rendered or executed; only the plain `text` is imported.

use crate::{Candidate, ImportError, ImportLimits, ImportWarning};
use keyloom_core::Snippet;
use serde::Deserialize;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Deserialize)]
struct Export {
    folders: Vec<Folder>,
}

#[derive(Deserialize)]
struct Folder {
    name: String,
    snippets: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    name: Option<String>,
    shortcut: Option<String>,
    #[serde(rename = "type")]
    kind: Option<String>,
    text: Option<String>,
}

/// A JSON object with a `folders` array of objects and without Keyloom's `"format"` key.
pub(crate) fn looks_like_export(data: &[u8]) -> bool {
    let Ok(serde_json::Value::Object(o)) = serde_json::from_slice(data) else {
        return false;
    };
    !o.contains_key("format")
        && o.get("folders")
            .and_then(|f| f.as_array())
            .is_some_and(|f| f.iter().all(|v| v.is_object()))
}

pub(crate) fn candidates(
    data: &[u8],
    folders: &mut Vec<String>,
    warnings: &mut Vec<ImportWarning>,
) -> Result<Vec<Candidate>, ImportError> {
    let decoded: Export = serde_json::from_slice(data).map_err(|_| {
        ImportError::new("not a Text Blaze export: expected a JSON object with a \"folders\" array")
    })?;
    let mut out = Vec::new();
    let mut record = 0;
    for folder in decoded.folders {
        let folder_name = folder.name.trim().to_string();
        if !folder_name.is_empty() {
            folders.push(folder_name.clone());
        }
        for entry in folder.snippets {
            record += 1;
            if record > ImportLimits::MAX_RECORDS {
                return Err(ImportError::new(format!(
                    "more than {} snippets",
                    ImportLimits::MAX_RECORDS
                )));
            }
            let reject = |message: String| ImportWarning {
                record: Some(record),
                message,
                rejected: true,
                ..Default::default()
            };
            let (Some(shortcut), Some(text)) =
                (entry.shortcut.filter(|s| !s.is_empty()), entry.text)
            else {
                warnings.push(reject("entry is missing shortcut or text".into()));
                continue;
            };
            if text.graphemes(true).count() > ImportLimits::MAX_FIELD_LENGTH {
                warnings.push(reject(format!("{shortcut}: text exceeds maximum length")));
                continue;
            }
            let name = entry.name.as_deref().map(str::trim).unwrap_or("");
            if entry.kind.is_some_and(|k| k.eq_ignore_ascii_case("html")) {
                warnings.push(ImportWarning {
                    record: Some(record),
                    message: format!("{shortcut}: HTML formatting stripped; plain text kept"),
                    ..Default::default()
                });
            }
            let mut s = Snippet::new(
                if name.is_empty() {
                    shortcut.as_str()
                } else {
                    name
                },
                &shortcut,
                &text,
            );
            s.folder = (!folder_name.is_empty()).then(|| folder_name.clone());
            out.push(Candidate {
                snippet: s,
                record,
                line: None,
                source: Some(format!("{shortcut}\n{text}")),
            });
        }
    }
    Ok(out)
}
