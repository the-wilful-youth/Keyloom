//! Turns store and validation errors into sentences for the UI (port of `UserMessage.swift`). The raw error text stays
//! available through [`UserMessage::with_details`] (alerts show it under the message), so nothing needed for
//! troubleshooting is lost. Pure functions; no threading concerns.

use std::error::Error;

use keyloom_storage::StoreError;

/// Errors the app model hands around: any error, so the original type stays inspectable (`downcast_ref`).
pub type AppError = Box<dyn Error + Send + Sync + 'static>;

pub struct UserMessage;

impl UserMessage {
    pub fn text(error: &(dyn Error + 'static)) -> String {
        let Some(store) = error.downcast_ref::<StoreError>() else {
            return Self::sentence(&error.to_string());
        };
        match store {
            StoreError::Conflict(m) if m.contains("changed elsewhere") => {
                "This snippet was changed elsewhere (CLI or another window). Revert to load the current version.".into()
            }
            StoreError::Conflict(m) if m.contains("pending journal") => {
                "The database is in use. Quit any running keyloom command, pause expansion, then try again.".into()
            }
            StoreError::Conflict(m) if m.contains("already exists in the database") => {
                "This file contains snippets that are already in your library (same identifiers); it may have been imported before.".into()
            }
            StoreError::Conflict(m) if m.contains("folder no longer exists") => {
                "The snippet's folder was deleted. Choose another folder (or None), then save again.".into()
            }
            StoreError::Conflict(m) | StoreError::Invalid(m) => Self::sentence(m),
            StoreError::NotFound(_) => {
                "It no longer exists. It may have been deleted in another window, by sync or by the keyloom command.".into()
            }
            StoreError::Corrupt(_) => {
                "The database file is damaged or isn't a Keyloom database. If it's your library, restore a backup in Settings → Data & Backups.".into()
            }
            StoreError::NewerSchema { .. } => {
                "This database was written by a newer version of Keyloom. Update Keyloom to open it.".into()
            }
            // SQLITE_BUSY, SQLITE_LOCKED (extended codes included)
            StoreError::Sqlite { code, .. } if code & 0xFF == 5 || code & 0xFF == 6 => {
                "The database is busy. Try again in a moment.".into()
            }
            StoreError::Sqlite { .. } => {
                "The database couldn't be read or written. Check that the disk has free space, then try again.".into()
            }
        }
    }

    /// The message, plus the raw error when it adds something (for alerts with a details area).
    pub fn with_details(error: &(dyn Error + 'static)) -> String {
        let message = Self::text(error);
        let raw = error.to_string();
        if message == Self::sentence(&raw) {
            message
        } else {
            format!("{message}\n\nDetails: {raw}")
        }
    }

    /// "a folder named … already exists" → "A folder named … already exists."
    pub fn sentence(s: &str) -> String {
        let t = s.trim();
        let mut chars = t.chars();
        let Some(first) = chars.next() else {
            return "Something went wrong.".into();
        };
        let body: String = first.to_uppercase().chain(chars).collect();
        if body.ends_with(['.', '!', '?', ')']) {
            body
        } else {
            body + "."
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyloom_core::ValidationError;

    fn text(e: impl Error + 'static) -> String {
        UserMessage::text(&e)
    }

    /// Port of `userMessagesAreSentencesForEveryStoreError`.
    #[test]
    fn user_messages_are_sentences_for_every_store_error() {
        assert!(
            text(StoreError::Conflict(
                "snippet changed elsewhere (revision 3, expected 2)".into()
            ))
            .contains("Revert")
        );
        assert!(text(StoreError::Corrupt("malformed".into())).contains("restore a backup"));
        assert!(
            text(StoreError::NewerSchema {
                found: 9,
                supported: 4
            })
            .contains("Update Keyloom")
        );
        let sqlite = |code, m: &str| StoreError::Sqlite {
            code,
            message: m.into(),
        };
        assert!(text(sqlite(5, "database is locked")).contains("busy"));
        assert!(text(sqlite(261, "busy recovery")).contains("busy")); // extended code
        assert!(text(sqlite(13, "full")).contains("free space"));
        assert_eq!(
            text(ValidationError("shortcut must not be empty".into())),
            "Shortcut must not be empty."
        );
        assert_eq!(
            UserMessage::with_details(&ValidationError("already fine.".into())),
            "Already fine."
        ); // no duplicate details
        assert!(
            UserMessage::with_details(&StoreError::NotFound("x".into()))
                .ends_with("Details: not found: x")
        );
        assert_eq!(UserMessage::sentence("  "), "Something went wrong.");
        assert_eq!(UserMessage::sentence("é (x)"), "É (x)");
    }
}
