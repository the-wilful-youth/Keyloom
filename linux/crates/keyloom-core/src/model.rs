//! Snippet, folder and archive model: port of `macos/Sources/KeyloomCore/Snippet.swift` (types only; the rules live in
//! `rules.rs`). The JSON shape is the cross-platform interchange format, so an archive exported on a Mac imports here
//! and the other way round.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use uuid::Uuid;

/// When a shortcut expands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Trigger {
    /// As soon as the last character of the shortcut is typed.
    #[default]
    Immediate,
    /// When the shortcut is followed by a delimiter (space or punctuation) at a word boundary.
    Delimiter,
}

/// ISO 8601 dates as Swift's `JSONEncoder.dateEncodingStrategy = .iso8601` writes them: `2026-12-01T00:00:00Z`, whole
/// seconds. Decoding also accepts fractional seconds and offsets (hand-written archives).
pub mod iso8601 {
    use super::*;

    pub fn format(d: &DateTime<Utc>) -> String {
        d.to_rfc3339_opts(SecondsFormat::Secs, true)
    }

    pub fn parse(s: &str) -> Option<DateTime<Utc>> {
        DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|d| d.with_timezone(&Utc))
    }

    pub fn serialize<S: Serializer>(d: &DateTime<Utc>, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&format(d))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<DateTime<Utc>, D::Error> {
        let s = String::deserialize(d)?;
        parse(&s).ok_or_else(|| serde::de::Error::custom(format!("invalid ISO 8601 date \"{s}\"")))
    }

    pub mod option {
        use super::*;

        pub fn serialize<S: Serializer>(
            d: &Option<DateTime<Utc>>,
            s: S,
        ) -> Result<S::Ok, S::Error> {
            match d {
                Some(d) => s.serialize_str(&format(d)),
                None => s.serialize_none(),
            }
        }

        pub fn deserialize<'de, D: Deserializer<'de>>(
            d: D,
        ) -> Result<Option<DateTime<Utc>>, D::Error> {
            Option::<String>::deserialize(d)?
                .map(|s| {
                    parse(&s).ok_or_else(|| {
                        serde::de::Error::custom(format!("invalid ISO 8601 date \"{s}\""))
                    })
                })
                .transpose()
        }
    }
}

/// Whole seconds, like the dates an archive or the store round-trips.
pub fn now() -> DateTime<Utc> {
    let n = Utc::now();
    DateTime::from_timestamp(n.timestamp(), 0).unwrap_or(n)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snippet {
    pub id: Uuid,
    pub name: String,
    pub shortcut: String,
    pub content: String,
    pub description: Option<String>,
    /// Folder name. Read: filled from the folder entity. Write: used to find or create a folder when `folder_id` is
    /// None (CLI `--folder`, archives); `folder_id` wins when both are set.
    pub folder: Option<String>,
    /// Stable folder identity, local to one database: archives carry `folder` (the name) instead. Not serialized.
    pub folder_id: Option<Uuid>,
    /// Template rather than plain text. Plain text never touches the template engine.
    pub is_template: bool,
    pub trigger: Trigger,
    pub enabled: bool,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
    /// Incremented on every change; optimistic concurrency and sync.
    pub revision: i64,
}

impl Snippet {
    /// A new snippet with the Swift initializer's defaults (fresh id, immediate, enabled, revision 1, now).
    pub fn new(
        name: impl Into<String>,
        shortcut: impl Into<String>,
        content: impl Into<String>,
    ) -> Self {
        let created = now();
        Snippet {
            id: Uuid::new_v4(),
            name: name.into(),
            shortcut: shortcut.into(),
            content: content.into(),
            description: None,
            folder: None,
            folder_id: None,
            is_template: false,
            trigger: Trigger::Immediate,
            enabled: true,
            created_at: created,
            modified_at: created,
            revision: 1,
        }
    }
}

/// Wire form: camelCase keys as on macOS; lenient on read (only `shortcut` and `content` are required).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SnippetWire {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<Uuid>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    shortcut: String,
    content: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    is_template: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    trigger: Option<Trigger>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    enabled: Option<bool>,
    #[serde(
        default,
        with = "iso8601::option",
        skip_serializing_if = "Option::is_none"
    )]
    created_at: Option<DateTime<Utc>>,
    #[serde(
        default,
        with = "iso8601::option",
        skip_serializing_if = "Option::is_none"
    )]
    modified_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    revision: Option<i64>,
}

impl Serialize for Snippet {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        SnippetWire {
            id: Some(self.id),
            name: Some(self.name.clone()),
            shortcut: self.shortcut.clone(),
            content: self.content.clone(),
            description: self.description.clone(),
            folder: self.folder.clone(),
            is_template: Some(self.is_template),
            trigger: Some(self.trigger),
            enabled: Some(self.enabled),
            created_at: Some(self.created_at),
            modified_at: Some(self.modified_at),
            revision: Some(self.revision),
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for Snippet {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let w = SnippetWire::deserialize(d)?;
        let created = w.created_at.unwrap_or_else(now);
        Ok(Snippet {
            id: w.id.unwrap_or_else(Uuid::new_v4),
            name: w.name.unwrap_or_else(|| w.shortcut.clone()),
            shortcut: w.shortcut,
            content: w.content,
            description: w.description,
            folder: w.folder,
            folder_id: None,
            is_template: w.is_template.unwrap_or(false),
            trigger: w.trigger.unwrap_or_default(),
            enabled: w.enabled.unwrap_or(true),
            created_at: created,
            modified_at: w.modified_at.unwrap_or(created),
            revision: w.revision.unwrap_or(1),
        })
    }
}

/// A folder: a stable identity, so folders can be empty and renaming touches one row.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Folder {
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub modified_at: DateTime<Utc>,
    pub revision: i64,
}

impl Folder {
    pub fn new(name: impl Into<String>) -> Self {
        let created = now();
        Folder {
            id: Uuid::new_v4(),
            name: name.into(),
            created_at: created,
            modified_at: created,
            revision: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationError(pub String);

impl std::fmt::Display for ValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ValidationError {}

/// Export metadata (archive v2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveMetadata {
    #[serde(
        default,
        with = "iso8601::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub exported_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub generator: Option<String>,
    /// True when only part of the library was exported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selective: Option<bool>,
}

/// JSON interchange format for `keyloom import/export`, identical to macOS. v2 adds opt-in variables, counters and
/// export metadata; v1 archives (snippets and folders only) still decode.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnippetArchive {
    pub format: String,
    pub version: i64,
    pub snippets: Vec<Snippet>,
    /// All folder names, so empty folders survive a round trip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variables: Option<std::collections::BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counters: Option<std::collections::BTreeMap<String, i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<ArchiveMetadata>,
}

impl SnippetArchive {
    pub const FORMAT_NAME: &'static str = "keyloom";
    pub const CURRENT_VERSION: i64 = 2;
    pub const MAX_SNIPPETS: usize = 100_000;
    pub const MAX_VARIABLES: usize = 10_000;
    /// Largest archive file accepted for import (check before reading it).
    pub const MAX_BYTES: u64 = 50_000_000;

    pub fn new(snippets: Vec<Snippet>) -> Self {
        SnippetArchive {
            format: Self::FORMAT_NAME.into(),
            version: Self::CURRENT_VERSION,
            snippets,
            folders: None,
            variables: None,
            counters: None,
            metadata: None,
        }
    }

    pub fn decode(data: &[u8]) -> Result<Self, ValidationError> {
        let a: SnippetArchive = serde_json::from_slice(data)
            .map_err(|e| ValidationError(format!("not a valid Keyloom JSON archive: {e}")))?;
        if a.format != Self::FORMAT_NAME {
            return Err(ValidationError(format!("unknown format \"{}\"", a.format)));
        }
        if a.version < 1 {
            return Err(ValidationError(format!(
                "invalid archive version {}",
                a.version
            )));
        }
        if a.version > Self::CURRENT_VERSION {
            return Err(ValidationError(format!(
                "archive version {} is newer than supported ({})",
                a.version,
                Self::CURRENT_VERSION
            )));
        }
        if a.snippets.len() > Self::MAX_SNIPPETS {
            return Err(ValidationError(format!(
                "archive has more than {} snippets",
                Self::MAX_SNIPPETS
            )));
        }
        if a.variables.as_ref().map_or(0, |v| v.len()) > Self::MAX_VARIABLES
            || a.counters.as_ref().map_or(0, |v| v.len()) > Self::MAX_VARIABLES
        {
            return Err(ValidationError(format!(
                "archive has more than {} variables or counters",
                Self::MAX_VARIABLES
            )));
        }
        Ok(a)
    }

    /// Pretty-printed with sorted keys (serde_json keeps struct field order; maps are BTreeMaps), slashes unescaped.
    pub fn encode(&self) -> Vec<u8> {
        let value = serde_json::to_value(self).expect("archive serializes");
        serde_json::to_vec_pretty(&value).expect("value serializes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenient_decode_fills_defaults() {
        let a = SnippetArchive::decode(
            br#"{"format":"keyloom","version":1,"snippets":[{"shortcut":";a","content":"x"}]}"#,
        )
        .unwrap();
        let s = &a.snippets[0];
        assert_eq!(s.name, ";a");
        assert_eq!(s.trigger, Trigger::Immediate);
        assert!(s.enabled && !s.is_template);
        assert_eq!(s.revision, 1);
        assert_eq!(s.modified_at, s.created_at);
    }

    #[test]
    fn round_trip_matches_the_mac_shape() {
        let mut s = Snippet::new("Sig", ";sig", "Best, Ada");
        s.created_at = iso8601::parse("2026-12-01T00:00:00Z").unwrap();
        s.modified_at = s.created_at;
        s.trigger = Trigger::Delimiter;
        let json = String::from_utf8(SnippetArchive::new(vec![s.clone()]).encode()).unwrap();
        assert!(json.contains("\"createdAt\": \"2026-12-01T00:00:00Z\""));
        assert!(json.contains("\"isTemplate\": false"));
        assert!(json.contains("\"trigger\": \"delimiter\""));
        assert!(!json.contains("folderId") && !json.contains("description"));
        assert_eq!(
            SnippetArchive::decode(json.as_bytes()).unwrap().snippets[0],
            s
        );
    }

    #[test]
    fn rejects_foreign_and_future_archives() {
        assert!(SnippetArchive::decode(br#"{"format":"x","version":1,"snippets":[]}"#).is_err());
        assert!(
            SnippetArchive::decode(br#"{"format":"keyloom","version":3,"snippets":[]}"#).is_err()
        );
        assert!(SnippetArchive::decode(br#"{"format":"keyloom","version":2,"snippets":[],"createdAt":"2026-12-01T00:00:00.5+05:30"}"#).is_ok());
    }
}
