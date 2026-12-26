//! Everything a reload produces, swapped as a unit (port of `loadIndex` in main.swift): opens the store, reads enabled
//! snippets, compiles templates once (never per keystroke), collects the snippets they reference (transitively,
//! bounded) and the variables, then closes the store: no connection is held between reloads.

use keyloom_core::{Entry, ShortcutIndex};
use keyloom_storage::{OpenMode, SnippetStore, StoreError, StoreOptions};
use keyloom_templates::{CompiledTemplate, TemplateCompiler, TemplateSnippetSource};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Default)]
pub struct Snapshot {
    pub index: ShortcutIndex,
    pub templates: HashMap<String, Arc<CompiledTemplate>>,
    pub sources: HashMap<String, TemplateSnippetSource>,
    pub variables: HashMap<String, String>,
    pub excluded: HashSet<String>,
}

/// Referenced snippets followed at most this many (macOS: 1,000).
const MAX_REFERENCED: usize = 1_000;

/// `check_integrity`: `quick_check` on the first successful open only (a reload is a hot path for large libraries; a
/// file corrupted later still fails its queries, which keeps the last good index).
pub fn load(path: &Path, mode: OpenMode, check_integrity: bool) -> Result<Snapshot, StoreError> {
    let mut store = SnippetStore::open_with(
        path,
        StoreOptions {
            mode,
            check_integrity,
            ..StoreOptions::default()
        },
    )?;
    let result = read(&store);
    store.close();
    result
}

fn read(store: &SnippetStore) -> Result<Snapshot, StoreError> {
    let entries = store.index_entries()?;
    let mut templates = HashMap::new();
    for e in entries.iter().filter(|e| e.is_template) {
        // Storage validates on write; one that doesn't compile is left out of the index, so its shortcut is never
        // erased for nothing.
        if let Ok(t) = TemplateCompiler::compile(&e.expansion) {
            templates.insert(e.shortcut.clone(), Arc::new(t));
        }
    }
    let mut sources = HashMap::new();
    let mut wanted: HashSet<String> = templates
        .values()
        .flat_map(|t| t.snippet_references.iter().cloned())
        .collect();
    let mut seen = HashSet::new();
    while !wanted.is_empty() && seen.len() < MAX_REFERENCED {
        let batch: HashSet<String> = wanted.difference(&seen).cloned().collect();
        seen.extend(batch.iter().cloned());
        wanted.clear();
        for (shortcut, (content, is_template)) in store.snippet_bodies(&batch)? {
            if !is_template {
                sources.insert(shortcut, TemplateSnippetSource::Plain(content));
            } else if let Ok(t) = TemplateCompiler::compile(&content) {
                wanted.extend(t.snippet_references.iter().cloned());
                sources.insert(shortcut, TemplateSnippetSource::Template(Arc::new(t)));
            }
        }
    }
    let variables = if templates.is_empty() {
        HashMap::new()
    } else {
        store.variables()?.into_iter().collect()
    };
    let index = ShortcutIndex::new(
        entries
            .into_iter()
            .filter(|e| !e.is_template || templates.contains_key(&e.shortcut))
            .map(|e| Entry {
                shortcut: e.shortcut,
                expansion: e.expansion,
                trigger: e.trigger,
                is_template: e.is_template,
            }),
    );
    let excluded = store
        .excluded_apps()?
        .into_iter()
        .map(|a| a.bundle_id)
        .collect();
    Ok(Snapshot {
        index,
        templates,
        sources,
        variables,
        excluded,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyloom_core::{Snippet, Trigger};

    pub fn snippet(shortcut: &str, content: &str, template: bool) -> Snippet {
        let mut s = Snippet::new(format!("n {shortcut}"), shortcut, content);
        s.is_template = template;
        s
    }

    #[test]
    fn loads_index_templates_references_variables_and_exclusions() {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("keyloom.db");
        let store = SnippetStore::open(&db).unwrap();
        store.insert(&snippet("/a", "alpha", false)).unwrap();
        let mut d = snippet("/d", "delimited", false);
        d.trigger = Trigger::Delimiter;
        store.insert(&d).unwrap();
        store
            .insert(&snippet("/t", "{snippet:/inner} {var:who}", true))
            .unwrap();
        let mut inner = snippet("/inner", "{snippet:/leaf}!", true);
        inner.enabled = false; // references reach disabled snippets too
        store.insert(&inner).unwrap();
        store.insert(&snippet("/leaf", "leaf", false)).unwrap();
        store.set_variable("who", Some("Ada")).unwrap();
        drop(store);

        let s = load(&db, OpenMode::ReadWrite, true).unwrap();
        assert_eq!(s.index.count(), 4); // /a, /d, /t, /leaf (not the disabled /inner)
        assert!(s.templates.contains_key("/t"));
        assert!(matches!(
            s.sources.get("/inner"),
            Some(TemplateSnippetSource::Template(_))
        ));
        assert_eq!(
            s.sources.get("/leaf"),
            Some(&TemplateSnippetSource::Plain("leaf".into()))
        );
        assert_eq!(s.variables.get("who").map(String::as_str), Some("Ada"));
        // Password managers are excluded on first use.
        assert!(!s.excluded.is_empty());
        let ro = load(&db, OpenMode::ReadOnly, false).unwrap();
        assert_eq!(ro.index.count(), 4);
    }

    #[test]
    fn missing_database_read_only_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert!(load(&dir.path().join("none.db"), OpenMode::ReadOnly, false).is_err());
    }
}
