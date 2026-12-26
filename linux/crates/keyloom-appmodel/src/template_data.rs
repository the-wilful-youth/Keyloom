//! Variables and counters for Settings → Templates (port of `TemplateData.swift`). Opens the store per operation (the
//! settings window may be open without the main window) and notifies the agent so its next expansion sees the change.
//!
//! Threading: main loop; each call is one short SQLite transaction. Values are never logged.

use std::path::PathBuf;

use keyloom_storage::{SnippetStore, StoreError, VariableEntry, is_valid_template_name};

use crate::app::BUSY_MESSAGE;
use crate::library::{DataOperationLock, post_change};
use crate::user_message::UserMessage;

pub struct TemplateData {
    /// Variables with their flags. Sensitive values are masked by the view and left out of exports and backups by
    /// default.
    variables: Vec<VariableEntry>,
    counters: Vec<(String, i64)>,
    pub error: Option<String>,
    store_path: PathBuf,
    notifies: bool,
}

impl std::fmt::Debug for TemplateData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TemplateData")
            .field("store_path", &self.store_path)
            .field("variables", &self.variables.len())
            .finish_non_exhaustive()
    }
}

/// Swift's `.whitespaces`: spaces and tabs, not newlines.
fn trim_spaces(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() && c != '\n' && c != '\r')
}

impl TemplateData {
    pub fn new(store_path: impl Into<PathBuf>, notifies: bool) -> Self {
        TemplateData {
            variables: Vec::new(),
            counters: Vec::new(),
            error: None,
            store_path: store_path.into(),
            notifies,
        }
    }

    pub fn standard() -> Self {
        Self::new(SnippetStore::default_path(), true)
    }

    pub fn variables(&self) -> &[VariableEntry] {
        &self.variables
    }

    pub fn counters(&self) -> &[(String, i64)] {
        &self.counters
    }

    pub fn load(&mut self) {
        self.perform(false, |_| Ok(()));
    }

    pub fn set_variable(&mut self, name: &str, value: Option<&str>) {
        let name = trim_spaces(name).to_owned();
        self.perform(true, |s| s.set_variable(&name, value));
    }

    /// `synced`: shared through sync (off by default). `sensitive`: masked, and excluded from exports unless ticked.
    pub fn set_flags(&mut self, name: &str, synced: bool, sensitive: bool) {
        self.perform(true, |s| s.set_variable_flags(name, synced, sensitive));
    }

    /// `value` is the last used number; the next expansion inserts value + 1. None forgets the counter.
    pub fn set_counter(&mut self, name: &str, value: Option<i64>) {
        self.perform(true, |s| s.set_counter(name, value));
    }

    pub fn is_valid_name(name: &str) -> bool {
        is_valid_template_name(name)
    }

    fn perform(
        &mut self,
        notify: bool,
        body: impl FnOnce(&SnippetStore) -> Result<(), StoreError>,
    ) {
        if DataOperationLock::is_busy(&self.store_path) {
            self.error = Some(BUSY_MESSAGE.into());
            return;
        }
        let result = (|| -> Result<(), StoreError> {
            let mut store = SnippetStore::open(&self.store_path)?;
            let r = body(&store).and_then(|_| {
                self.variables = store.variable_entries()?;
                self.counters = store.counters()?;
                Ok(())
            });
            store.close();
            r
        })();
        match result {
            Ok(()) => {
                self.error = None;
                if notify && self.notifies {
                    post_change();
                }
            }
            Err(e) => self.error = Some(UserMessage::text(&e)),
        }
    }
}
