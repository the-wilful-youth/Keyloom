//! Turns other tools' export files into an `ImportPlan` (port of `macos/Sources/KeyloomMigration`). Pure parsing:
//! nothing in an imported file is executed, fetched or evaluated, and nothing is written; the store does the final
//! all-or-nothing import.

mod delimited;
mod espanso;
mod macos;
mod textblaze;
mod yaml;

pub use delimited::DelimitedText;

use keyloom_core::rules;
use keyloom_core::{Snippet, SnippetArchive};
use keyloom_templates::TemplateCompiler;
use std::collections::{BTreeMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImportFormat {
    Keyloom,
    Csv,
    Tsv,
    Espanso,
    Macos,
    Textblaze,
}

impl ImportFormat {
    pub const ALL: [ImportFormat; 6] = [
        ImportFormat::Keyloom,
        ImportFormat::Csv,
        ImportFormat::Tsv,
        ImportFormat::Espanso,
        ImportFormat::Macos,
        ImportFormat::Textblaze,
    ];

    /// The raw value (`--format` argument).
    pub fn as_str(self) -> &'static str {
        match self {
            ImportFormat::Keyloom => "keyloom",
            ImportFormat::Csv => "csv",
            ImportFormat::Tsv => "tsv",
            ImportFormat::Espanso => "espanso",
            ImportFormat::Macos => "macos",
            ImportFormat::Textblaze => "textblaze",
        }
    }

    pub fn from_raw(raw: &str) -> Option<ImportFormat> {
        Self::ALL.into_iter().find(|f| f.as_str() == raw)
    }

    /// Detection from the file extension, then the content. Fails if neither is conclusive (pass a format explicitly).
    pub fn detect(data: &[u8], file_extension: Option<&str>) -> Result<ImportFormat, ImportError> {
        let head = &data[..data.len().min(512)];
        if head.starts_with(b"bplist00") {
            return Ok(ImportFormat::Macos);
        }
        let decoded = String::from_utf8_lossy(head);
        let text = decoded.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
        match file_extension.map(str::to_lowercase).as_deref() {
            Some("json") => return Ok(Self::json(data)),
            Some("csv") => return Ok(ImportFormat::Csv),
            Some("tsv" | "tab") => return Ok(ImportFormat::Tsv),
            Some("yml" | "yaml") => return Ok(ImportFormat::Espanso),
            Some("plist") => return Ok(ImportFormat::Macos),
            _ => {}
        }
        if text.starts_with("<?xml")
            || text.starts_with("<!DOCTYPE plist")
            || text.starts_with("<plist")
        {
            return Ok(ImportFormat::Macos);
        }
        if text.starts_with('{') {
            return Ok(Self::json(data));
        }
        if text.starts_with("matches:") || text.starts_with("global_vars:") {
            return Ok(ImportFormat::Espanso);
        }
        Err(ImportError::new(
            "can't tell the file's format; pass --format keyloom|csv|tsv|espanso|macos|textblaze",
        ))
    }

    fn json(data: &[u8]) -> ImportFormat {
        if textblaze::looks_like_export(data) {
            ImportFormat::Textblaze
        } else {
            ImportFormat::Keyloom
        }
    }
}

impl std::fmt::Display for ImportFormat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportWarning {
    /// 1-based record number in the source (match, row, entry), None for file-level warnings.
    pub record: Option<usize>,
    /// 1-based line in the source, when the format has lines.
    pub line: Option<usize>,
    pub message: String,
    /// The record's original text, so nothing is lost even when it can't be mapped.
    pub source: Option<String>,
    /// The record is not in the plan.
    pub rejected: bool,
}

impl ImportWarning {
    pub fn new(message: impl Into<String>) -> Self {
        ImportWarning {
            message: message.into(),
            ..Default::default()
        }
    }
}

impl std::fmt::Display for ImportWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let place: Vec<String> = [
            self.line.map(|l| format!("line {l}")),
            self.record.map(|r| format!("record {r}")),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !place.is_empty() {
            write!(f, "{}: ", place.join(", "))?;
        }
        if self.rejected {
            f.write_str("skipped: ")?;
        }
        f.write_str(&self.message)
    }
}

#[derive(Debug, Clone, Default)]
pub struct ImportPlan {
    pub snippets: Vec<Snippet>,
    pub folders: Vec<String>,
    pub warnings: Vec<ImportWarning>,
    /// Keyloom archives only: carried so the caller can opt in to importing them.
    pub variables: BTreeMap<String, String>,
    pub counters: BTreeMap<String, i64>,
}

impl ImportPlan {
    pub fn rejected_count(&self) -> usize {
        self.warnings.iter().filter(|w| w.rejected).count()
    }
}

/// Malformed or oversized input: nothing is imported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportError(pub String);

impl ImportError {
    pub fn new(message: impl Into<String>) -> Self {
        ImportError(message.into())
    }

    pub fn at(message: impl std::fmt::Display, line: usize) -> Self {
        ImportError(format!("line {line}: {message}"))
    }
}

impl std::fmt::Display for ImportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ImportError {}

pub struct ImportLimits;

impl ImportLimits {
    pub const MAX_BYTES: u64 = SnippetArchive::MAX_BYTES;
    pub const MAX_RECORDS: usize = SnippetArchive::MAX_SNIPPETS;
    pub const MAX_FIELD_LENGTH: usize = 200_000;
    pub const MAX_COLUMNS: usize = 256;
    pub const MAX_NESTING: usize = yaml::MAX_DEPTH;
    pub const MAX_LINE_LENGTH: usize = yaml::MAX_LINE_LENGTH;
}

/// Swift's `CharacterSet.whitespaces`: spaces and tabs, not line breaks.
pub(crate) fn is_space(c: char) -> bool {
    c.is_whitespace() && !matches!(c, '\u{A}'..='\u{D}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

/// One snippet an adapter produced, before validation.
pub(crate) struct Candidate {
    pub snippet: Snippet,
    pub record: usize,
    pub line: Option<usize>,
    pub source: Option<String>,
}

pub struct Importer;

impl Importer {
    pub fn plan(data: &[u8], format: ImportFormat) -> Result<ImportPlan, ImportError> {
        if data.len() as u64 > ImportLimits::MAX_BYTES {
            return Err(ImportError::new("file is larger than 50 MB"));
        }
        let mut warnings = Vec::new();
        let mut folders = Vec::new();
        let mut archive = None;
        let candidates = match format {
            ImportFormat::Keyloom => {
                let decoded = SnippetArchive::decode(data).map_err(|e| ImportError(e.0))?;
                folders = decoded.folders.clone().unwrap_or_default();
                let c = decoded
                    .snippets
                    .iter()
                    .enumerate()
                    .map(|(n, s)| Candidate {
                        snippet: s.clone(),
                        record: n + 1,
                        line: None,
                        source: None,
                    })
                    .collect();
                archive = Some(decoded);
                c
            }
            ImportFormat::Csv | ImportFormat::Tsv => DelimitedText::candidates(
                &Self::text(data)?,
                if format == ImportFormat::Csv {
                    ','
                } else {
                    '\t'
                },
                &mut warnings,
            )?,
            ImportFormat::Espanso => espanso::candidates(&Self::text(data)?, &mut warnings)?,
            ImportFormat::Macos => macos::replacements(data, &mut warnings)?,
            ImportFormat::Textblaze => textblaze::candidates(data, &mut folders, &mut warnings)?,
        };
        let mut plan = Self::finalize(candidates, &folders, warnings)?;
        if let Some(a) = archive {
            plan.variables = a.variables.unwrap_or_default();
            plan.counters = a.counters.unwrap_or_default();
        }
        Ok(plan)
    }

    /// UTF-8 (BOM optional) or UTF-16 with a BOM (Excel's "Unicode text"); the BOM is dropped.
    pub(crate) fn text(data: &[u8]) -> Result<String, ImportError> {
        let le = data.starts_with(&[0xFF, 0xFE]);
        if le || data.starts_with(&[0xFE, 0xFF]) {
            let bad = || ImportError::new("file is not valid UTF-16");
            if data.len() % 2 != 0 {
                return Err(bad());
            }
            let units = data[2..].chunks_exact(2).map(|b| {
                if le {
                    u16::from_le_bytes([b[0], b[1]])
                } else {
                    u16::from_be_bytes([b[0], b[1]])
                }
            });
            let s: String = char::decode_utf16(units)
                .collect::<Result<_, _>>()
                .map_err(|_| bad())?;
            return Ok(s.strip_prefix('\u{FEFF}').map(str::to_string).unwrap_or(s));
        }
        let s =
            std::str::from_utf8(data).map_err(|_| ImportError::new("file is not valid UTF-8"))?;
        Ok(s.strip_prefix('\u{FEFF}').unwrap_or(s).to_string())
    }

    /// Policy (docs/user-guide/migration.md): records failing the snippet rules or template compilation are skipped
    /// with a warning; an unusable folder name is dropped (snippet unfiled) with a warning; shortcut conflicts are
    /// warnings here and are enforced by the store's all-or-nothing import.
    pub(crate) fn finalize(
        candidates: Vec<Candidate>,
        extra_folders: &[String],
        start: Vec<ImportWarning>,
    ) -> Result<ImportPlan, ImportError> {
        if candidates.len() > ImportLimits::MAX_RECORDS {
            return Err(ImportError::new(format!(
                "more than {} snippets",
                ImportLimits::MAX_RECORDS
            )));
        }
        let mut warnings = start;
        let mut accepted: Vec<Snippet> = Vec::new();
        for c in candidates {
            let mut s = c.snippet;
            let mut warn = |s: &Snippet, m: String, rejected: bool| {
                warnings.push(ImportWarning {
                    record: Some(c.record),
                    line: c.line,
                    message: format!("{}: {m}", s.shortcut),
                    source: c.source.clone(),
                    rejected,
                })
            };
            if let Some(f) = s.folder.take() {
                match rules::folder_name_problem(&f) {
                    Some(p) => warn(&s, format!("folder ignored ({p})"), false),
                    None => s.folder = Some(f.trim().to_string()),
                }
            }
            if let Err(e) = rules::validate(&s) {
                warn(&s, e.0, true);
                continue;
            }
            if s.is_template {
                if let Err(e) = TemplateCompiler::compile(&s.content) {
                    warn(&s, format!("template {}", e.located(&s.content)), true);
                    continue;
                }
            }
            accepted.push(s);
        }
        let entries: Vec<(&str, _)> = accepted
            .iter()
            .map(|s| (s.shortcut.as_str(), s.trigger))
            .collect();
        let conflicts = rules::conflicts(&entries, None);
        for c in conflicts.iter().take(50) {
            warnings.push(ImportWarning::new(format!("conflict: {c}")));
        }
        if conflicts.len() > 50 {
            warnings.push(ImportWarning::new(format!(
                "conflict: {} more",
                conflicts.len() - 50
            )));
        }

        let mut names = Vec::new();
        let mut seen = HashSet::new();
        for f in extra_folders
            .iter()
            .chain(accepted.iter().filter_map(|s| s.folder.as_ref()))
        {
            let t = f.trim();
            if rules::folder_name_problem(t).is_none() && seen.insert(t.to_lowercase()) {
                names.push(t.to_string());
            }
        }
        Ok(ImportPlan {
            snippets: accepted,
            folders: names,
            warnings,
            ..Default::default()
        })
    }
}
