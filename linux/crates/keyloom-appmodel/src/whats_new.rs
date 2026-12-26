//! "What's New" after an update (port of `WhatsNew.swift`): shown once, on the first launch of a newer version than the
//! last one launched. The notes come from the signed update manifest (saved just before Install and Restart); a
//! manual update (package manager, tarball) has none saved, so the window links to the release page instead.
//! State lives in `settings.json` through [`Defaults`] under the macOS key names. Synchronous; main thread.

use keyloom_update::SemanticVersion;

use crate::settings::{Defaults, keys};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub version: String,
    pub notes: Option<String>,
}

pub struct WhatsNew;

impl WhatsNew {
    /// Called with the verified manifest's notes before the update is installed. Only the newest is ever needed.
    pub fn remember(version: &str, notes: &str, defaults: &Defaults) {
        defaults.set(keys::WHATS_NEW_NOTES, serde_json::json!({ version: notes }));
    }

    /// The notes saved for `version`, for the window and the Help menu item.
    pub fn notes(version: &str, defaults: &Defaults) -> Option<String> {
        defaults
            .string_map(keys::WHATS_NEW_NOTES)
            .and_then(|m| m.get(version).cloned())
    }

    /// The entry to show now, or None: already seen, a downgrade, or a fresh install (nothing launched before and no
    /// notes saved by an in-app update). Changes nothing; call `mark_seen` once it's shown, so a login launch (tray
    /// only) can leave it for later.
    pub fn pending(current: &str, defaults: &Defaults) -> Option<Entry> {
        let last = defaults.string(keys::WHATS_NEW_LAST_LAUNCHED);
        if last.as_deref() == Some(current) {
            return None;
        }
        if let Some(notes) = Self::notes(current, defaults) {
            return Some(Entry {
                version: current.into(),
                notes: Some(notes),
            });
        }
        let old = SemanticVersion::parse(&last?).ok()?;
        let new = SemanticVersion::parse(current).ok()?;
        (new > old).then(|| Entry {
            version: current.into(),
            notes: None,
        })
    }

    pub fn mark_seen(current: &str, defaults: &Defaults) {
        defaults.set(keys::WHATS_NEW_LAST_LAUNCHED, current);
    }

    /// The Linux release tag (`linux-vX.Y.Z`; the Linux checker reads only those).
    pub fn release_page(version: &str) -> String {
        format!(
            "{}/tag/{}{version}",
            keyloom_update::RELEASES_PAGE,
            keyloom_update::TAG_PREFIX
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(v: &str, notes: Option<&str>) -> Option<Entry> {
        Some(Entry {
            version: v.into(),
            notes: notes.map(Into::into),
        })
    }

    #[test]
    fn fresh_install_shows_nothing() {
        assert_eq!(WhatsNew::pending("1.2.0", &Defaults::in_memory()), None);
    }

    #[test]
    fn in_app_update_shows_saved_notes_once() {
        let d = Defaults::in_memory();
        WhatsNew::mark_seen("1.1.1", &d);
        WhatsNew::remember("1.2.0", "- New thing", &d);
        assert_eq!(WhatsNew::pending("1.1.1", &d), None); // install failed: still on the old one
        assert_eq!(
            WhatsNew::pending("1.2.0", &d),
            entry("1.2.0", Some("- New thing"))
        );
        WhatsNew::mark_seen("1.2.0", &d);
        assert_eq!(WhatsNew::pending("1.2.0", &d), None);
        assert_eq!(WhatsNew::notes("1.2.0", &d).as_deref(), Some("- New thing")); // kept for the Help menu
    }

    #[test]
    fn first_in_app_update_from_a_build_without_the_key_still_shows() {
        let d = Defaults::in_memory();
        WhatsNew::remember("1.2.0", "notes", &d);
        assert_eq!(
            WhatsNew::pending("1.2.0", &d)
                .and_then(|e| e.notes)
                .as_deref(),
            Some("notes")
        );
    }

    #[test]
    fn manual_update_shows_without_notes_but_downgrade_does_not() {
        let d = Defaults::in_memory();
        WhatsNew::mark_seen("1.1.1", &d);
        assert_eq!(
            WhatsNew::pending("1.2.0-beta.1", &d),
            entry("1.2.0-beta.1", None)
        );
        assert_eq!(WhatsNew::pending("1.1.0", &d), None);
    }

    #[test]
    fn release_page_is_the_linux_version_tag() {
        assert_eq!(
            WhatsNew::release_page("1.2.0"),
            "https://github.com/the-wilful-youth/Keyloom/releases/tag/linux-v1.2.0"
        );
    }

    #[test]
    fn state_persists_in_the_settings_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config/settings.json");
        let d = Defaults::open(&path);
        WhatsNew::mark_seen("1.0.0", &d);
        WhatsNew::remember("1.1.0", "n", &d);
        let again = Defaults::open(&path);
        assert_eq!(
            WhatsNew::pending("1.1.0", &again),
            entry("1.1.0", Some("n"))
        );
    }
}
