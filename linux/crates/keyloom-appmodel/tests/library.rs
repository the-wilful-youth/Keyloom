//! SnippetLibrary: ports of AppModelTests (library parts), SnippetSortTests, LibraryPerformanceTests,
//! UsabilityTests (search/folders/load errors) and DataLifecycleTests K-07 (reopen after restore/repair/erase).
//! Temp databases only; `notifies: false`, so the agent socket is never touched.

use std::path::{Path, PathBuf};

use chrono::{DateTime, Duration, Utc};
use keyloom_appmodel::data_services::LocalData;
use keyloom_appmodel::library::{SidebarItem, SnippetLibrary, SnippetSort};
use keyloom_appmodel::user_message::UserMessage;
use keyloom_core::filter::{matches, matches_terms};
use keyloom_core::{Snippet, Trigger};
use keyloom_storage::{OpenMode, SnippetStore};
use keyloom_templates::TemplateExamples;
use tempfile::TempDir;
use uuid::Uuid;

fn sn(name: &str, shortcut: &str, content: &str) -> Snippet {
    Snippet::new(name, shortcut, content)
}

fn template(name: &str, shortcut: &str, content: &str) -> Snippet {
    let mut s = sn(name, shortcut, content);
    s.is_template = true;
    s
}

fn store_with(seed: &[Snippet]) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyloom.db");
    let store = SnippetStore::open(&path).unwrap();
    for s in seed {
        store.insert(s).unwrap();
    }
    drop(store);
    (dir, path)
}

fn library(seed: &[Snippet]) -> (TempDir, SnippetLibrary) {
    let (dir, path) = store_with(seed);
    let mut lib = SnippetLibrary::new(path, false);
    lib.open();
    (dir, lib)
}

fn shortcuts(v: &[Snippet]) -> Vec<String> {
    v.iter().map(|s| s.shortcut.clone()).collect()
}

fn names(v: &[Snippet]) -> Vec<String> {
    v.iter().map(|s| s.name.clone()).collect()
}

fn insert_elsewhere(path: &Path, s: &Snippet) {
    SnippetStore::open(path).unwrap().insert(s).unwrap();
}

// MARK: AppModelTests

#[test]
fn library_manages_persistent_folders_and_filters() {
    let (_d, mut lib) = library(&[sn("A", "/a", "alpha"), template("T", "/t", "{date}")]);
    let work = lib.create_folder("Work").unwrap();
    let empty = lib.create_folder("Empty").unwrap();
    let folder_names: Vec<&str> = lib.folders().iter().map(|f| f.name.as_str()).collect();
    assert_eq!(folder_names, ["Empty", "Work"]); // empty folders are listed
    assert_eq!(lib.count(SidebarItem::Folder(empty.id)), 0);
    let a = lib
        .snippets()
        .iter()
        .find(|s| s.shortcut == "/a")
        .unwrap()
        .id;
    lib.move_snippets(&[a], Some(work.id)).unwrap();
    lib.sidebar = SidebarItem::Folder(work.id);
    assert_eq!(shortcuts(&lib.visible()), ["/a"]);
    lib.sidebar = SidebarItem::Templates;
    assert_eq!(shortcuts(&lib.visible()), ["/t"]);
    lib.sidebar = SidebarItem::Folder(work.id);
    lib.delete_folder(work.id).unwrap();
    assert_eq!(lib.sidebar, SidebarItem::Unfiled);
    assert_eq!(lib.snippets().len(), 2);
    assert!(lib.snippets().iter().all(|s| s.folder_id.is_none()));
    lib.close();
    assert!(lib.snippets().is_empty() && lib.folders().is_empty()); // closing frees the data
}

/// Sidebar badges come from one pass per reload, not per render; every item, folders included, adds up.
#[test]
fn sidebar_counts_cover_every_item_in_one_pass() {
    let work = Uuid::new_v4();
    let a = sn("a", ";a", "x");
    let mut b = template("b", ";b", "{date}");
    b.folder_id = Some(work);
    let mut c = sn("c", ";c", "y");
    c.folder_id = Some(work);
    c.enabled = false;
    let counts = SidebarItem::counts(&[a, b, c]);
    assert_eq!(counts[&SidebarItem::All], 3);
    assert_eq!(counts[&SidebarItem::Enabled], 2);
    assert_eq!(counts[&SidebarItem::Disabled], 1);
    assert_eq!(counts[&SidebarItem::Templates], 1);
    assert_eq!(counts[&SidebarItem::Unfiled], 1);
    assert_eq!(counts[&SidebarItem::Folder(work)], 2);
    assert_eq!(
        SidebarItem::counts(&[]),
        [(SidebarItem::All, 0)].into_iter().collect()
    );
}

#[test]
fn library_counts_follow_writes_and_close() {
    let dir = tempfile::tempdir().unwrap();
    let mut lib = SnippetLibrary::new(dir.path().join("sub/keyloom.db"), false);
    lib.open();
    assert_eq!(lib.count(SidebarItem::All), 0);
    let folder = lib.create_folder("Work").unwrap();
    let mut a = sn("a", ";a", "x");
    a.folder_id = Some(folder.id);
    lib.save(&a, true).unwrap();
    assert_eq!(lib.count(SidebarItem::All), 1);
    assert_eq!(lib.count(SidebarItem::Folder(folder.id)), 1);
    assert_eq!(lib.count(SidebarItem::Unfiled), 0);
    let id = lib.snippets()[0].id;
    lib.move_snippets(&[id], None).unwrap();
    assert_eq!(lib.count(SidebarItem::Folder(folder.id)), 0);
    assert_eq!(lib.count(SidebarItem::Unfiled), 1);
    lib.close();
    assert_eq!(lib.count(SidebarItem::All), 0);
}

#[test]
fn examples_are_added_disabled() {
    let (_d, mut lib) = library(&[]);
    let example = &TemplateExamples::ALL[0];
    let s = lib.add_example(example, " ;mine ", None).unwrap();
    assert!(!s.enabled && s.is_template);
    assert_eq!(s.shortcut, ";mine");
    assert_eq!(s.content, example.source);
}

#[test]
fn observers_run_after_reload_and_close() {
    let (_d, mut lib) = library(&[]);
    let seen = std::rc::Rc::new(std::cell::Cell::new(0));
    let s = seen.clone();
    lib.observe(move || s.set(s.get() + 1));
    lib.reload();
    lib.create_folder("X").unwrap(); // a write reloads
    lib.close();
    assert_eq!(seen.get(), 3);
}

// MARK: SnippetSortTests

fn t0() -> DateTime<Utc> {
    DateTime::from_timestamp(1_000_000, 0).unwrap()
}

fn dated(name: &str, shortcut: &str, created: i64, modified: i64) -> Snippet {
    let mut s = sn(name, shortcut, "x");
    s.created_at = t0() + Duration::seconds(created);
    s.modified_at = t0() + Duration::seconds(modified);
    s
}

fn sort_seed() -> Vec<Snippet> {
    vec![
        dated("item 10", ";b", 0, 50),
        dated("Item 2", "/a", 30, 30),
        dated("Élan", ";a", 10, 90),
        dated("alpha", ";c", 30, 10),
    ]
}

#[test]
fn each_order() {
    let seed = sort_seed();
    let by = |s: SnippetSort| names(&s.sorted(&seed));
    assert_eq!(
        by(SnippetSort::NameAscending),
        ["alpha", "Élan", "Item 2", "item 10"]
    ); // case/diacritic-insensitive, numeric
    assert_eq!(
        by(SnippetSort::NameDescending),
        ["item 10", "Item 2", "Élan", "alpha"]
    );
    assert_eq!(
        shortcuts(&SnippetSort::ShortcutAscending.sorted(&seed)),
        ["/a", ";a", ";b", ";c"]
    ); // SQLite BINARY order
    assert_eq!(
        shortcuts(&SnippetSort::ShortcutDescending.sorted(&seed)),
        [";c", ";b", ";a", "/a"]
    );
    assert_eq!(
        by(SnippetSort::RecentlyModified),
        ["Élan", "item 10", "Item 2", "alpha"]
    );
    assert_eq!(
        by(SnippetSort::RecentlyCreated),
        ["Item 2", "alpha", "Élan", "item 10"]
    ); // equal dates keep input order
}

#[test]
fn stable_on_equal_keys() {
    let same: Vec<Snippet> = (0..20)
        .map(|i| {
            let mut s = sn("Same", &format!(";s{i}"), "x");
            s.created_at = t0();
            s.modified_at = t0();
            s
        })
        .collect();
    let ids: Vec<Uuid> = same.iter().map(|s| s.id).collect();
    for sort in SnippetSort::ALL {
        if matches!(
            sort,
            SnippetSort::ShortcutAscending | SnippetSort::ShortcutDescending
        ) {
            continue;
        }
        let sorted: Vec<Uuid> = sort.sorted(&same).iter().map(|s| s.id).collect();
        assert_eq!(sorted, ids, "{sort:?}");
    }
}

#[test]
fn library_default_is_store_order_and_sort_keys_the_memo() {
    let (_d, mut lib) = library(&sort_seed());
    assert_eq!(lib.sort, SnippetSort::ShortcutAscending);
    assert_eq!(*lib.visible(), lib.snippets()); // the store's ORDER BY shortcut: the default changes nothing
    lib.sort = SnippetSort::NameAscending;
    assert_eq!(
        names(&lib.visible()),
        ["alpha", "Élan", "Item 2", "item 10"]
    ); // cache invalidated by the sort
    lib.sort = SnippetSort::ShortcutAscending;
    assert_eq!(*lib.visible(), lib.snippets());
}

// MARK: LibraryPerformanceTests

fn perf_seed() -> Vec<Snippet> {
    let mut note = sn("Invoice note", ";note", "Thanks for the invoice");
    note.trigger = Trigger::Delimiter;
    note.enabled = false;
    let mut e = sn("E", "/e", "e");
    e.trigger = Trigger::Delimiter; // immediate would conflict with /email
    vec![
        template("Invoice", ";inv", "INV-{counter:inv}"),
        note,
        template("Address", ";addr", "Café Straße 1"),
        sn("Email", "/email", "me@example.com"),
        e,
    ]
}

#[test]
fn terms_match_is_the_query_match() {
    for query in [
        "",
        "  ",
        "invoice",
        "cafe strasse",
        "INV note",
        "zzz",
        "é",
        ";",
    ] {
        let terms: Vec<&str> = query.split_whitespace().collect();
        for s in perf_seed() {
            assert_eq!(matches_terms(&s, &terms), matches(&s, query));
        }
    }
}

#[test]
fn visible_equals_direct_filter_and_follows_every_input() {
    let (_d, mut lib) = library(&perf_seed());
    let direct = |lib: &SnippetLibrary| -> Vec<Snippet> {
        lib.snippets()
            .iter()
            .filter(|s| lib.sidebar.includes(s) && matches(s, &lib.query))
            .cloned()
            .collect()
    };
    for sidebar in [
        SidebarItem::All,
        SidebarItem::Enabled,
        SidebarItem::Disabled,
        SidebarItem::Templates,
        SidebarItem::Unfiled,
    ] {
        lib.sidebar = sidebar;
        for query in ["", "invoice", "cafe", "/e"] {
            lib.query = query.into();
            assert_eq!(*lib.visible(), direct(&lib));
            assert_eq!(*lib.visible(), direct(&lib)); // cached answer
        }
    }
    lib.sidebar = SidebarItem::All;
    lib.query = "new".into();
    assert!(lib.visible().is_empty());
    insert_elsewhere(lib.store_path(), &sn("New one", ";new", "x"));
    assert!(lib.visible().is_empty()); // not reloaded yet: unchanged
    let before = lib.revision();
    lib.reload();
    assert_ne!(lib.revision(), before);
    assert_eq!(shortcuts(&lib.visible()), [";new"]); // reload invalidates
    lib.close();
    assert!(lib.visible().is_empty()); // close invalidates
}

#[test]
fn shortcut_table_is_rebuilt_on_reload() {
    let (_d, mut lib) = library(&perf_seed());
    assert!(!lib.shortcut_table().counts.contains_key(";new"));
    insert_elsewhere(lib.store_path(), &sn("New", ";new", "x"));
    lib.reload();
    let table = lib.shortcut_table();
    assert_eq!(table.counts.get(";new"), Some(&1));
    assert_eq!(table.immediate.get("/email"), Some(&1));
    assert!(!table.immediate.contains_key("/e") && !table.immediate.contains_key(";note"));
}

#[test]
fn reload_if_changed_sees_writes_elsewhere_only() {
    let (_d, mut lib) = library(&[sn("A", ";a", "a")]);
    let before = lib.revision();
    lib.reload_if_changed();
    assert_eq!(lib.revision(), before); // nothing changed: no reload
    insert_elsewhere(lib.store_path(), &sn("B", ";b", "b"));
    lib.reload_if_changed();
    assert_eq!(shortcuts(lib.snippets()), [";a", ";b"]);
}

// MARK: UsabilityTests (library parts)

#[test]
fn search_combines_with_sidebar_filters() {
    let mut note = sn("Invoice note", ";note", "Thanks for the invoice");
    note.trigger = Trigger::Delimiter;
    note.enabled = false;
    let (_d, mut lib) = library(&[
        template("Invoice", ";inv", "INV-{counter:inv}"),
        note,
        template("Address", ";addr", "Café Straße 1"),
    ]);
    lib.query = "invoice".into();
    let mut found = shortcuts(&lib.visible());
    found.sort();
    assert_eq!(found, [";inv", ";note"]);
    lib.sidebar = SidebarItem::Templates;
    assert_eq!(shortcuts(&lib.visible()), [";inv"]); // template filter and query together
    lib.sidebar = SidebarItem::Disabled;
    assert_eq!(shortcuts(&lib.visible()), [";note"]);
    lib.sidebar = SidebarItem::All;
    // Diacritic-insensitive with full case folding (ß = ss, as Foundation folds it), every term.
    lib.query = "cafe straße".into();
    assert_eq!(shortcuts(&lib.visible()), [";addr"]);
    lib.query = "CAFE STRASSE".into();
    assert_eq!(shortcuts(&lib.visible()), [";addr"]);
    lib.query = "  ".into();
    assert_eq!(lib.visible().len(), 3);
}

#[test]
fn folder_errors_are_sentences_and_a_folder_selection_survives_deletion() {
    let (_d, mut lib) = library(&[]);
    let work = lib.create_folder("Work").unwrap();
    let err = lib.create_folder("work").unwrap_err();
    assert_eq!(
        UserMessage::text(err.as_ref()),
        "A folder named “work” already exists."
    ); // not "conflict: a folder…"
    lib.sidebar = SidebarItem::Folder(work.id);
    SnippetStore::open(lib.store_path())
        .unwrap()
        .delete_folder(&work.id)
        .unwrap(); // elsewhere (CLI, sync)
    lib.reload();
    assert_eq!(lib.sidebar, SidebarItem::All); // a vanished folder isn't left selected
}

#[test]
fn unreadable_library_reports_a_readable_load_error() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("keyloom.db");
    std::fs::write(&file, vec![0x41u8; 4096]).unwrap(); // not SQLite
    let mut lib = SnippetLibrary::new(&file, false);
    lib.open();
    let error = lib.load_error().expect("a load error").to_owned();
    assert!(error.chars().next().unwrap().is_uppercase());
    assert!(!error.starts_with("database is corrupt") && error.ends_with('.'));
}

#[test]
fn preview_counters_come_from_the_loaded_library() {
    let (_d, mut lib) = library(&[]);
    SnippetStore::open(lib.store_path())
        .unwrap()
        .set_counter("inv", Some(4))
        .unwrap();
    assert_eq!(lib.peek_counter("inv"), 1); // no database read per preview
    lib.reload(); // the agent's change
    assert_eq!(lib.peek_counter("inv"), 5);
    assert_eq!(lib.peek_counter("other"), 1);
    lib.close();
    assert_eq!(lib.peek_counter("inv"), 1);
}

// MARK: DataLifecycleTests K-07: the library reopens a replaced or deleted database

/// A data folder named `keyloom` (LocalData::erase insists) holding a database with `seed`.
fn support_folder(seed: &[Snippet]) -> (TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("keyloom");
    let db = dir.join("keyloom.db");
    let store = SnippetStore::open(&db).unwrap();
    for s in seed {
        store.insert(s).unwrap();
    }
    drop(store);
    (root, dir, db)
}

#[test]
fn library_reopens_its_store_after_a_restore() {
    let (root, _dir, db) = support_folder(&[sn("Old", ";old", "before")]);
    let source = root.path().join("other.db");
    SnippetStore::open(&source)
        .unwrap()
        .insert(&sn("New", ";new", "restored"))
        .unwrap();
    std::fs::create_dir_all(root.path().join("backups")).unwrap();
    let backup = root.path().join("backups/backup.db");
    SnippetStore::open_mode(&source, OpenMode::ReadOnly)
        .unwrap()
        .backup(&backup, false, false)
        .unwrap();

    let mut lib = SnippetLibrary::new(&db, false);
    lib.open();
    assert_eq!(shortcuts(lib.snippets()), [";old"]);
    SnippetStore::restore(&backup, &db).unwrap(); // as the CLI or another window would, behind the library's back
    lib.reload();
    assert_eq!(shortcuts(lib.snippets()), [";new"]); // not the pre-restore library
    assert!(lib.load_error().is_none());
    lib.save(&sn("After", ";after", "x"), true).unwrap(); // no "readonly database"
    assert_eq!(
        shortcuts(&SnippetStore::open(&db).unwrap().all().unwrap()),
        [";after", ";new"]
    );
    lib.close();
}

#[test]
fn library_writes_go_to_the_new_file_after_a_repair_style_replacement() {
    let (_root, dir, db) = support_folder(&[sn("A", ";a", "a")]);
    let mut lib = SnippetLibrary::new(&db, false);
    lib.open();
    // doctor --repair: a new database renamed over the path, without the library reloading first.
    let fresh = dir.join("fresh.db");
    let s = SnippetStore::open(&fresh).unwrap();
    s.insert(&sn("R", ";r", "repaired")).unwrap();
    drop(s);
    std::fs::rename(&fresh, &db).unwrap();
    lib.save(&sn("B", ";b", "b"), true).unwrap();
    assert_eq!(
        shortcuts(&SnippetStore::open(&db).unwrap().all().unwrap()),
        [";b", ";r"]
    );
    lib.close();
}

#[test]
fn library_starts_empty_after_the_database_is_deleted() {
    let (_root, dir, db) = support_folder(&[sn("A", ";a", "a")]);
    let mut lib = SnippetLibrary::new(&db, false);
    lib.open();
    LocalData::erase(&dir).unwrap();
    lib.reload();
    assert!(lib.snippets().is_empty() && lib.load_error().is_none());
    lib.save(&sn("B", ";b", "b"), true).unwrap();
    assert_eq!(
        shortcuts(&SnippetStore::open(&db).unwrap().all().unwrap()),
        [";b"]
    );
    lib.close();
}
