//! EditorModel and TemplatePreview: ports of AppModelTests (editor parts), EditorRevertTests, LibraryPerformanceTests
//! (conflicts, references, cached-compile previews) and UsabilityTests (unsaved-change protection). Temp databases.

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use keyloom_appmodel::editor::{EditorModel, PreviewMode, TemplatePreview};
use keyloom_appmodel::library::SnippetLibrary;
use keyloom_core::{Snippet, Trigger};
use keyloom_storage::SnippetStore;
use keyloom_templates::TemplateCompiler;
use tempfile::TempDir;

fn sn(name: &str, shortcut: &str, content: &str) -> Snippet {
    Snippet::new(name, shortcut, content)
}

fn template(name: &str, shortcut: &str, content: &str) -> Snippet {
    let mut s = sn(name, shortcut, content);
    s.is_template = true;
    s
}

fn library(seed: &[Snippet]) -> (TempDir, SnippetLibrary) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyloom.db");
    let store = SnippetStore::open(&path).unwrap();
    for s in seed {
        store.insert(s).unwrap();
    }
    drop(store);
    let mut lib = SnippetLibrary::new(path, false);
    lib.open();
    (dir, lib)
}

fn unopened() -> SnippetLibrary {
    SnippetLibrary::new(PathBuf::from("/dev/null/keyloom.db"), false)
}

// MARK: AppModelTests

#[test]
fn editor_validates_like_the_store_and_reports_conflicts() {
    let (_d, mut lib) = library(&[sn("Email", "/email", "x")]);
    let mut e = EditorModel::new_snippet(None, Trigger::Immediate);
    assert!(!e.is_dirty() && !e.can_save_among(lib.snippets()));
    e.draft.shortcut = "/e".into();
    e.draft.content = "y".into();
    assert!(
        e.conflict_message_among(lib.snippets())
            .unwrap()
            .contains("/email")
    ); // /e would fire inside /email
    e.draft.shortcut = "/new".into();
    assert!(e.can_save_among(lib.snippets()));
    e.draft.is_template = true;
    e.draft.content = "Hi {nope}".into();
    assert!(e.validation_message().unwrap().contains("unknown function")); // the store would reject it too
    e.draft.content = "Hi {snippet:/missing}".into();
    assert!(e.validation_message().is_none());
    assert_eq!(e.missing_references_among(lib.snippets()), ["/missing"]);
    e.draft.content = "Hi {var:name|there}".into();
    assert!(e.save(&mut lib) && !e.is_new());
    assert_eq!(lib.snippets().len(), 2);
}

#[test]
fn duplicate_needs_a_new_shortcut_and_is_dirty() {
    let original = template("Sig", ";sig", "Best");
    let copy = EditorModel::duplicate(&original);
    assert!(copy.is_new() && copy.is_dirty() && copy.draft.shortcut.is_empty());
    assert!(copy.draft.is_template && copy.draft.id != original.id);
    assert_eq!(copy.draft.name, "Sig copy");
}

#[test]
fn revision_conflict_is_reported_not_overwritten() {
    let (_d, mut lib) = library(&[sn("A", "/a", "one")]);
    let mut e = EditorModel::new(lib.snippets()[0].clone(), false);
    let other = SnippetStore::open(lib.store_path()).unwrap(); // e.g. the CLI edits it meanwhile
    let mut s = other.find("/a").unwrap().unwrap();
    s.content = "elsewhere".into();
    other.update(&s).unwrap();
    e.draft.content = "mine".into();
    assert!(!e.save(&mut lib));
    assert!(
        e.save_error
            .as_deref()
            .unwrap()
            .contains("changed elsewhere")
    );
    assert_eq!(other.find("/a").unwrap().unwrap().content, "elsewhere");
}

#[test]
fn template_preview_has_no_side_effects_and_samples_the_clipboard() {
    let (_d, mut lib) = library(&[sn("S", "/sig", "— Anu")]);
    let store = SnippetStore::open(lib.store_path()).unwrap();
    store.set_counter("inv", Some(4)).unwrap();
    lib.reload();
    let reads = Cell::new(0);
    let clipboard = || {
        reads.set(reads.get() + 1);
        Some("real".to_owned())
    };
    let mut e = EditorModel::new(
        template("T", "/t", "#{counter:inv} {clipboard} {snippet:/sig}"),
        true,
    );
    let sample = e.template_preview(&lib, &clipboard).unwrap().unwrap();
    assert_eq!(
        sample.text,
        format!("#5 {} — Anu", TemplatePreview::SAMPLE_CLIPBOARD)
    );
    assert_eq!(reads.get(), 0); // sample: real clipboard untouched
    let _ = e.template_preview(&lib, &clipboard);
    assert_eq!(store.counter_value("inv").unwrap(), 4); // previews never increment counters
    e.live_preview = true;
    assert!(
        e.template_preview(&lib, &clipboard)
            .unwrap()
            .unwrap()
            .text
            .contains("real")
    );
    assert_eq!(reads.get(), 1);
}

/// The editor caches one compile per template text; every derived value must follow edits, not the cached text.
#[test]
fn editor_compile_cache_follows_edits() {
    let mut editor = EditorModel::new_snippet(None, Trigger::Immediate);
    editor.draft.is_template = true;
    editor.draft.content = "{field:name|label=Name}".into();
    assert!(editor.template_error().is_none());
    assert_eq!(field_names(&editor), ["name"]);
    editor.draft.content = "{field:name".into(); // broken
    assert!(editor.template_error().is_some() && editor.fields().is_empty());
    assert!(editor.trial_form(&unopened()).is_none());
    editor.draft.content = "{number:qty|1} {snippet:;nope}".into(); // fixed again, with a missing reference
    assert!(editor.template_error().is_none());
    assert_eq!(field_names(&editor), ["qty"]);
    assert_eq!(editor.missing_references_among(&[]), [";nope"]);
    editor.draft.is_template = false;
    assert!(editor.template_error().is_none() && editor.fields().is_empty());
}

fn field_names(e: &EditorModel) -> Vec<String> {
    e.fields().into_iter().map(|f| f.name).collect()
}

#[test]
fn plain_preview_only_for_plain_text() {
    let mut e = EditorModel::new(sn("Sig", ";sig", "Best regards"), true);
    let p = e.plain_preview().unwrap();
    assert_eq!(p.inserted, "Best regards");
    e.draft.is_template = true;
    assert!(e.plain_preview().is_none());
}

#[test]
fn normalized_trims_the_name_and_drops_blank_descriptions() {
    let mut e = EditorModel::new_snippet(None, Trigger::Immediate);
    e.draft.shortcut = ";x".into();
    e.draft.name = "  ".into();
    e.draft.description = Some(String::new());
    e.draft.folder = Some("Stale".into());
    let n = e.normalized();
    assert_eq!(n.name, ";x");
    assert!(n.description.is_none() && n.folder.is_none());
}

// MARK: EditorRevertTests

#[test]
fn confirmed_revert_restores_latest_saved_version() {
    let (_d, mut lib) = library(&[]);
    let saved = lib
        .save(&sn("Signature", ";sig", "Saved 📄"), true)
        .unwrap();
    let mut editor = EditorModel::new(saved.clone(), false);
    assert!(!editor.can_revert());
    editor.draft.content = "Draft ✏️".into();
    editor.draft.description = Some("Unsaved metadata".into());
    editor.save_error = Some("Changed elsewhere".into());
    let mut updated = saved.clone();
    updated.content = "Latest saved 📄".into();
    lib.save(&updated, false).unwrap();
    let latest = lib.snippet(Some(saved.id)).unwrap().clone();
    assert_eq!(latest.content, updated.content);

    assert!(editor.can_revert());
    editor.revert(&lib);
    assert_eq!(editor.draft, latest);
    assert!(editor.save_error.is_none());
    assert!(!editor.can_revert() && !editor.is_dirty());
    assert_eq!(lib.snippet(Some(saved.id)), Some(&latest));
}

#[test]
fn new_and_duplicate_drafts_revert_to_their_starting_fields() {
    let lib = unopened();
    let source = template("Signature", ";sig", "Copied 📄");
    let mut new = EditorModel::new_snippet(None, Trigger::Delimiter);
    let mut duplicate = EditorModel::duplicate(&source);
    assert!(!new.is_dirty() && !new.can_revert());
    assert!(duplicate.is_dirty() && !duplicate.can_revert());
    for editor in [&mut new, &mut duplicate] {
        let initial = editor.draft.clone();
        editor.draft.shortcut = ";draft".into();
        editor.draft.content = "Edited ✏️".into();
        assert!(editor.can_revert());
        editor.revert(&lib);
        assert!(editor.draft == initial && editor.is_new() && !editor.can_revert());
    }
    assert!(!new.is_dirty() && duplicate.is_dirty());
    assert!(duplicate.draft.id != source.id && duplicate.draft.content == source.content);
    assert!(lib.snippets().is_empty());
}

// MARK: LibraryPerformanceTests (editor parts)

fn perf_seed() -> Vec<Snippet> {
    let mut note = sn("Invoice note", ";note", "Thanks for the invoice");
    note.trigger = Trigger::Delimiter;
    note.enabled = false;
    let mut e = sn("E", "/e", "e");
    e.trigger = Trigger::Delimiter;
    vec![
        template("Invoice", ";inv", "INV-{counter:inv}"),
        note,
        template("Address", ";addr", "Café Straße 1"),
        sn("Email", "/email", "me@example.com"),
        e,
    ]
}

#[test]
fn library_conflicts_agree_with_snippet_list_conflicts() {
    let (_d, lib) = library(&perf_seed());
    // Editing a stored snippet: its own stored entry isn't a duplicate, /e still fires inside /email.
    let stored_snippet = lib
        .snippets()
        .iter()
        .find(|s| s.shortcut == "/e")
        .unwrap()
        .clone();
    let mut stored = EditorModel::new(stored_snippet, false);
    let mut new = EditorModel::new_snippet(None, Trigger::Immediate);
    new.draft.content = "x".into();
    for editor in [&mut stored, &mut new] {
        for (shortcut, trigger) in [
            ("/e", Trigger::Immediate),
            ("/e", Trigger::Delimiter),
            ("/email", Trigger::Immediate),
            (";in", Trigger::Immediate),
            ("inv", Trigger::Delimiter),
            ("/x", Trigger::Immediate),
            ("", Trigger::Immediate),
            ("a b", Trigger::Immediate),
        ] {
            editor.draft.shortcut = shortcut.into();
            editor.draft.trigger = trigger;
            let via_library = editor.conflict_message_in(&lib);
            let via_list = editor.conflict_message_among(lib.snippets());
            assert_eq!(
                via_library.is_none(),
                via_list.is_none(),
                "{shortcut} {trigger:?}"
            );
            assert_eq!(
                editor.can_save_in(&lib),
                editor.can_save_among(lib.snippets())
            );
        }
    }
    stored.draft.shortcut = "/e".into();
    stored.draft.trigger = Trigger::Immediate;
    assert!(stored.conflict_message_in(&lib).unwrap().contains("/email"));
    new.draft.shortcut = "/email".into();
    assert!(new.conflict_message_in(&lib).unwrap().contains("duplicate"));

    new.draft.is_template = true;
    new.draft.content = "{snippet:/e} {snippet:/missing} {snippet:;inv}".into();
    assert_eq!(new.missing_references_in(&lib), ["/missing"]);
    assert_eq!(
        new.missing_references_in(&lib),
        new.missing_references_among(lib.snippets())
    );
}

#[test]
fn cached_compile_preview_equals_source_preview() {
    let mut seed = perf_seed();
    seed.push(template("Sig", ";sig", "Best, {var:name|me}"));
    let (_d, lib) = library(&seed);
    let now: DateTime<Utc> = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    let peek = |n: &str| lib.peek_counter(n);
    let none = HashMap::new();
    for source in [
        "Hi {clipboard} {random:a|b|c} {uuid}",
        "No {counter:inv|4} {snippet:;sig} {upper:{snippet:/e}}",
        "{field:who|label=Who} {value:who}{cursor}!",
        "{date:yyyy-MM-dd} {if:{eq:a|a}|yes|no}",
        "{broken",
        "{nope}",
    ] {
        let via_source = TemplatePreview::evaluate(
            source,
            ";t",
            lib.snippets(),
            lib.variables(),
            &peek,
            PreviewMode::Sample,
            now,
            &none,
        );
        if let Ok(t) = TemplateCompiler::compile(source) {
            let via_template = TemplatePreview::evaluate_compiled(
                &t,
                ";t",
                lib.snippets(),
                lib.variables(),
                &peek,
                PreviewMode::Sample,
                now,
                &none,
            );
            assert_eq!(via_template, via_source, "{source}");
        }
        // The editor's preview (cached compile) agrees with the source-based one where the clock doesn't matter.
        let mut editor = EditorModel::new_snippet(None, Trigger::Immediate);
        editor.draft.is_template = true;
        editor.draft.shortcut = ";t".into();
        editor.draft.content = source.into();
        if !source.contains("{date") {
            let via_editor = editor
                .template_preview(&lib, &|| Some("live".into()))
                .unwrap();
            assert_eq!(via_editor, via_source, "{source}");
        }
    }
    // Side-effect-free: peeking never advances the counter.
    assert_eq!(lib.peek_counter("inv"), lib.peek_counter("inv"));
}

// MARK: UsabilityTests (unsaved changes)

#[test]
fn own_folder_delete_and_move_do_not_turn_unsaved_edits_into_conflicts() {
    let (_d, mut lib) = library(&[]);
    let work = lib.create_folder("Work").unwrap();
    let home = lib.create_folder("Home").unwrap();
    let mut a = sn("A", ";a", "one");
    a.folder_id = Some(work.id);
    let s = lib.save(&a, true).unwrap();
    let mut e = EditorModel::new(s.clone(), false);
    e.draft.content = "mine".into(); // unsaved edit
    lib.delete_folder(work.id).unwrap(); // bumps the snippet's revision
    let current = lib.snippet(Some(s.id)).unwrap().clone();
    assert!(current.revision == s.revision + 1 && current.folder_id.is_none());

    let mut stale = EditorModel::new(s.clone(), false);
    stale.draft.content = "mine".into();
    stale.draft.folder_id = None;
    assert!(!stale.save(&mut lib)); // the defect without rebase
    assert!(
        stale
            .save_error
            .as_deref()
            .unwrap()
            .contains("changed elsewhere")
    );

    e.rebase(&current);
    assert!(e.is_dirty() && e.draft.content == "mine" && e.draft.folder_id.is_none());
    lib.move_snippets(&[s.id], Some(home.id)).unwrap(); // another own write
    let moved = lib.snippet(Some(s.id)).unwrap().clone();
    e.rebase(&moved);
    assert_eq!(e.draft.folder_id, Some(home.id));
    assert!(e.save(&mut lib));
    assert_eq!(lib.snippet(Some(s.id)).unwrap().content, "mine");
}

#[test]
fn deleting_the_open_snippets_folder_keeps_a_clean_editor_clean() {
    let (_d, mut lib) = library(&[]);
    let work = lib.create_folder("Work").unwrap();
    let mut a = sn("A", ";a", "one");
    a.folder_id = Some(work.id);
    let s = lib.save(&a, true).unwrap();
    let mut clean = EditorModel::new(s.clone(), false);
    let mut fresh = EditorModel::new_snippet(Some(work.id), Trigger::Immediate);
    let b = lib.save(&sn("B", ";b", "b"), true).unwrap();
    let mut moved = EditorModel::new(b, false);
    moved.draft.folder_id = Some(work.id);
    moved.draft.content = "edited".into(); // unsaved edits, one picks the folder
    lib.delete_folder(work.id).unwrap();
    for e in [&mut clean, &mut fresh, &mut moved] {
        e.folder_deleted(work.id);
    }
    assert!(!clean.is_dirty() && clean.draft.folder_id == Some(work.id)); // left for the clean-editor reload
    assert!(!fresh.is_dirty() && fresh.draft.folder_id.is_none());
    assert!(moved.is_dirty() && moved.draft.folder_id.is_none());
    assert!(moved.save(&mut lib));
    let mut reloaded = EditorModel::new(lib.snippet(Some(s.id)).unwrap().clone(), false); // what a clean-editor refresh does
    reloaded.draft.content = "two".into();
    assert!(reloaded.save(&mut lib));
    assert!(lib.snippet(Some(s.id)).unwrap().folder_id.is_none());
}

#[test]
fn unsaved_edits_to_a_snippet_deleted_elsewhere_can_be_saved_as_new() {
    let (_d, mut lib) = library(&[sn("A", ";a", "one")]);
    let s = lib.snippets()[0].clone();
    let mut e = EditorModel::new(s.clone(), false);
    e.draft.content = "mine".into();
    SnippetStore::open(lib.store_path())
        .unwrap()
        .delete(&s.id)
        .unwrap(); // CLI, sync or restore
    lib.reload();
    assert!(!e.save(&mut lib) && e.is_new() && e.is_dirty() && e.draft.content == "mine");
    assert!(
        e.save_error
            .as_deref()
            .unwrap()
            .contains("deleted elsewhere")
    );
    assert!(e.snippet_id() == e.draft.id && e.draft.id != s.id);
    assert!(e.can_save_in(&lib) && e.save(&mut lib) && !e.is_new());
    let contents: Vec<&str> = lib.snippets().iter().map(|s| s.content.as_str()).collect();
    assert_eq!(contents, ["mine"]);
    assert_eq!(lib.snippets()[0].shortcut, ";a");
}

#[test]
fn rebase_keeps_the_users_own_choice_on_the_same_field() {
    let (_d, mut lib) = library(&[sn("A", ";a", "x")]);
    let s = lib.snippets()[0].clone();
    let mut e = EditorModel::new(s.clone(), false);
    e.draft.enabled = false;
    e.draft.name = "Renamed".into();
    lib.set_enabled(s.id, false).unwrap(); // context menu on the edited row
    let current = lib.snippet(Some(s.id)).unwrap().clone();
    e.rebase(&current);
    assert!(e.draft.name == "Renamed" && !e.draft.enabled);
    assert!(e.save(&mut lib));
    let mut fresh = EditorModel::new_snippet(None, Trigger::Immediate);
    fresh.draft.content = "new".into();
    fresh.rebase(&s); // never for a new snippet
    assert!(fresh.draft.content == "new" && fresh.is_new());
}

#[test]
fn saving_into_a_deleted_folder_explains_what_to_do() {
    let (_d, mut lib) = library(&[sn("A", ";a", "x")]);
    let gone = lib.create_folder("Gone").unwrap();
    let mut e = EditorModel::new(lib.snippets()[0].clone(), false);
    e.draft.folder_id = Some(gone.id);
    lib.delete_folder(gone.id).unwrap();
    assert!(!e.save(&mut lib));
    assert!(
        e.save_error
            .as_deref()
            .unwrap()
            .contains("Choose another folder")
    );
}
