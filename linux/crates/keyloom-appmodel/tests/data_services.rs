//! ArchiveService, ExclusionsModel, LocalData and TemplateData: ports of WorkflowAndDataTests (import/export/backup,
//! exclusions, Delete All), AppModelTests (archive round trip, template data), DataIsolationTests, UsabilityTests
//! (export/import errors) and DataLifecycleTests (backup replacement, busy refusals). Temp folders only.

use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use keyloom_appmodel::app::BUSY_MESSAGE;
use keyloom_appmodel::data_services::{
    ArchiveService, ExcludedAppEntry, ExclusionsModel, ExportFormat, ExportScope, LocalData,
};
use keyloom_appmodel::library::{DataOperationLock, SnippetLibrary};
use keyloom_appmodel::template_data::TemplateData;
use keyloom_appmodel::user_message::UserMessage;
use keyloom_core::{Snippet, SnippetArchive};
use keyloom_migration::ImportFormat;
use keyloom_storage::{Refusal, SnippetStore, StoreError};
use tempfile::TempDir;

fn sn(name: &str, shortcut: &str, content: &str) -> Snippet {
    Snippet::new(name, shortcut, content)
}

fn new_store(seed: &[Snippet]) -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyloom.db");
    let store = SnippetStore::open(&path).unwrap();
    for s in seed {
        store.insert(s).unwrap();
    }
    drop(store);
    (dir, path)
}

fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

fn all_shortcuts(db: &Path) -> Vec<String> {
    SnippetStore::open(db)
        .unwrap()
        .all()
        .unwrap()
        .into_iter()
        .map(|s| s.shortcut)
        .collect()
}

fn export_all(file: &Path, store: &Path) -> usize {
    ArchiveService::export(
        file,
        &ExportScope::All,
        ExportFormat::Json,
        &HashSet::new(),
        false,
        store,
    )
    .unwrap()
}

#[test]
fn archive_round_trip_keeps_folders_including_empty_ones() {
    let mut a = sn("A", "/a", "alpha");
    a.folder = Some("Work".into());
    let (dir, db) = new_store(&[a]);
    let mut lib = SnippetLibrary::new(&db, false);
    lib.open();
    lib.create_folder("Empty").unwrap();
    let file = dir.path().join("export.json");
    assert_eq!(export_all(&file, &db), 1);
    assert_eq!(mode(&file), 0o600);
    let (_t, target) = new_store(&[]);
    let plan = ArchiveService::prepare_import(&file, None, &target).unwrap();
    ArchiveService::commit_import(&plan, false, false, &target, false).unwrap();
    let folders: Vec<String> = SnippetStore::open(&target)
        .unwrap()
        .folders()
        .unwrap()
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(folders, ["Empty", "Work"]);
}

#[test]
fn import_preview_discloses_risky_templates_and_is_all_or_nothing() {
    let (dir, db) = new_store(&[sn("Taken", ";taken", "x")]);
    let csv = dir.path().join("in.csv");
    std::fs::write(
        &csv,
        "shortcut,content,name,template\n;addr,{clipboard},Address,true\n;n,No {counter:n},Num,true\n;p,plain,Plain,false\n",
    )
    .unwrap();
    let plan = ArchiveService::prepare_import(&csv, None, &db).unwrap();
    assert_eq!(plan.format, ImportFormat::Csv);
    assert_eq!(plan.snippets().len(), 3);
    assert!(
        plan.notes
            .iter()
            .any(|n| n.contains("clipboard") && n.contains(";addr"))
    ); // S-14
    assert!(
        plan.notes
            .iter()
            .any(|n| n.contains("counters") && n.contains(";n"))
    );
    ArchiveService::commit_import(&plan, false, false, &db, false).unwrap();
    assert_eq!(all_shortcuts(&db).len(), 4);

    let clash = dir.path().join("clash.csv");
    std::fs::write(&clash, "shortcut,content\n;fresh,a\n;taken,b\n").unwrap();
    assert!(ArchiveService::prepare_import(&clash, None, &db).is_err());
    assert_eq!(all_shortcuts(&db).len(), 4); // nothing partial
}

#[test]
fn import_notes_list_at_most_eight_shortcuts() {
    let snippets: Vec<Snippet> = (0..10)
        .map(|i| {
            let mut s = sn("F", &format!(";f{i}"), "{field:x}");
            s.is_template = true;
            s
        })
        .collect();
    let notes = ArchiveService::notes(&snippets);
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with("10 template(s) open a form: ;f0, ;f1"));
    assert!(notes[0].ends_with("(+2 more)."));
}

#[test]
fn selective_export_with_opt_in_variables_and_counters() {
    let (dir, db) = new_store(&[]);
    let store = SnippetStore::open(&db).unwrap();
    let work = store.create_folder("Work").unwrap();
    let mut a = sn("A", ";a", "a");
    a.folder_id = Some(work.id);
    store.insert(&a).unwrap();
    store.insert(&sn("B", ";b", "b")).unwrap();
    store.set_variable("name", Some("Anu")).unwrap();
    store.set_variable("token", Some("s3cret")).unwrap();
    store.set_variable_flags("token", false, true).unwrap();
    store.set_counter("inv", Some(9)).unwrap();
    drop(store);
    let out = dir.path().join("out.json");
    let names: HashSet<String> = ["name".to_owned()].into();
    let n = ArchiveService::export(
        &out,
        &ExportScope::Folder(work.id),
        ExportFormat::Json,
        &names,
        true,
        &db,
    )
    .unwrap();
    assert_eq!(n, 1);
    let archive = SnippetArchive::decode(&std::fs::read(&out).unwrap()).unwrap();
    let shortcuts: Vec<&str> = archive
        .snippets
        .iter()
        .map(|s| s.shortcut.as_str())
        .collect();
    assert_eq!(shortcuts, [";a"]);
    assert_eq!(
        archive.variables,
        Some([("name".to_owned(), "Anu".to_owned())].into())
    );
    assert_eq!(archive.counters, Some([("inv".to_owned(), 9)].into()));
    assert_eq!(mode(&out), 0o600);

    // Import into a fresh library: variables and counters only when opted in.
    let (_t, target) = new_store(&[]);
    let plan = ArchiveService::prepare_import(&out, None, &target).unwrap();
    assert_eq!((plan.variable_count(), plan.counter_count()), (1, 1));
    ArchiveService::commit_import(&plan, false, true, &target, false).unwrap();
    let t = SnippetStore::open(&target).unwrap();
    assert!(t.variables().unwrap().is_empty());
    assert_eq!(t.counter_value("inv").unwrap(), 9);

    let csv = dir.path().join("out.csv");
    let n = ArchiveService::export(
        &csv,
        &ExportScope::All,
        ExportFormat::Csv,
        &HashSet::new(),
        false,
        &db,
    )
    .unwrap();
    assert_eq!(n, 2);
    assert!(
        std::fs::read_to_string(&csv)
            .unwrap()
            .starts_with("shortcut,")
    );
}

#[test]
fn export_of_chosen_snippets_contains_only_those() {
    let (dir, db) = new_store(&[sn("A", ";a", "a"), sn("B", ";b", "b"), sn("C", ";c", "c")]);
    let ids: HashSet<_> = SnippetStore::open(&db)
        .unwrap()
        .all()
        .unwrap()
        .into_iter()
        .filter(|s| s.shortcut != ";b")
        .map(|s| s.id)
        .collect();
    let out = dir.path().join("chosen.json");
    let n = ArchiveService::export(
        &out,
        &ExportScope::Snippets(ids),
        ExportFormat::Json,
        &HashSet::new(),
        false,
        &db,
    )
    .unwrap();
    assert_eq!(n, 2);
    let archive = SnippetArchive::decode(&std::fs::read(&out).unwrap()).unwrap();
    let got: HashSet<&str> = archive
        .snippets
        .iter()
        .map(|s| s.shortcut.as_str())
        .collect();
    assert_eq!(got, [";a", ";c"].into());
    assert!(archive.variables.is_none() && archive.counters.is_none());
}

#[test]
fn import_and_restore_failures_are_explained_with_details_kept() {
    let (dir, db) = new_store(&[sn("A", ";a", "a")]);
    let export = dir.path().join("again.json");
    export_all(&export, &db);
    let err = ArchiveService::prepare_import(&export, None, &db).unwrap_err(); // the same file imported twice
    let text = UserMessage::with_details(err.as_ref());
    assert!(
        text.starts_with("This file contains snippets that are already in your library"),
        "{text}"
    );
    assert!(text.contains("Details: conflict:"), "{text}");
    let junk = dir.path().join("junk.db");
    std::fs::write(&junk, "not a database").unwrap();
    let err = ArchiveService::inspect_backup(&junk).unwrap_err();
    let t = UserMessage::text(err.as_ref());
    assert!(
        t.contains("isn't a Keyloom database") || t.starts_with("Not a Keyloom database"),
        "{t}"
    );
}

#[test]
fn oversized_and_undetectable_imports_are_refused() {
    let (dir, db) = new_store(&[]);
    let unknown = dir.path().join("notes.txt");
    std::fs::write(&unknown, "hello").unwrap();
    let err = ArchiveService::prepare_import(&unknown, None, &db).unwrap_err();
    assert!(err.to_string().contains("can't tell the file's format"));
    let big = dir.path().join("big.json");
    std::fs::File::create(&big)
        .unwrap()
        .set_len(SnippetArchive::MAX_BYTES + 1)
        .unwrap();
    let err = ArchiveService::prepare_import(&big, None, &db).unwrap_err();
    assert_eq!(err.to_string(), "the file is larger than 50 MB");
}

#[test]
fn backup_and_restore_round_trip() {
    let (dir, db) = new_store(&[sn("A", ";a", "a")]);
    let backups = tempfile::tempdir().unwrap(); // D-3: never beside its source
    let backup = backups.path().join("b.db");
    ArchiveService::backup(&backup, false, &db, false).unwrap();
    assert_eq!(ArchiveService::inspect_backup(&backup).unwrap().snippets, 1);
    SnippetStore::open(&db)
        .unwrap()
        .insert(&sn("B", ";b", "b"))
        .unwrap();
    let kept = ArchiveService::restore(&backup, &db, false).unwrap();
    assert_eq!(all_shortcuts(&db), [";a"]);
    assert!(kept.exists()); // previous database kept
    assert!(ArchiveService::inspect_backup(&dir.path().join("missing")).is_err());
}

#[test]
fn confirmed_backup_replacement_keeps_original_until_new_copy_exists() {
    let (_d, db) = new_store(&[sn("First", ";first", "original")]);
    let backups = tempfile::tempdir().unwrap();
    let backup = backups.path().join("backup.db");
    ArchiveService::backup(&backup, false, &db, false).unwrap();
    let original = std::fs::read(&backup).unwrap();
    SnippetStore::open(&db)
        .unwrap()
        .insert(&sn("Second", ";second", "new"))
        .unwrap();
    let err = ArchiveService::backup(&backup, false, &db, false).unwrap_err();
    assert!(err.downcast_ref::<StoreError>().is_some());
    assert_eq!(std::fs::read(&backup).unwrap(), original);
    let missing = backups.path().join("missing.db");
    let err = ArchiveService::backup(&backup, false, &missing, true).unwrap_err();
    assert!(err.downcast_ref::<StoreError>().is_some());
    assert_eq!(std::fs::read(&backup).unwrap(), original);
    let err = ArchiveService::backup(&db, false, &db, true).unwrap_err();
    assert!(err.downcast_ref::<StoreError>().is_some());
    ArchiveService::backup(&backup, false, &db, true).unwrap();
    assert_eq!(ArchiveService::inspect_backup(&backup).unwrap().snippets, 2);
}

#[test]
fn exclusions_and_variable_flags() {
    let (dir, db) = new_store(&[]);
    let mut ex = ExclusionsModel::new(&db, false);
    let defaults: HashSet<String> = ExclusionsModel::default_apps()
        .into_iter()
        .map(|a| a.bundle_id)
        .collect();
    ex.load();
    let ids = |ex: &ExclusionsModel| -> HashSet<String> {
        ex.apps().iter().map(|a| a.bundle_id.clone()).collect()
    };
    assert_eq!(ids(&ex), defaults); // seeded once (security review A-02)
    let custom = |ex: &ExclusionsModel| -> Vec<ExcludedAppEntry> {
        ex.apps()
            .iter()
            .filter(|a| !defaults.contains(&a.bundle_id))
            .cloned()
            .collect()
    };
    ex.add(&ExcludedAppEntry::new("org.example.Terminal", "Terminal"));
    ex.add(&ExcludedAppEntry::new("org.example.Bank", "Bank"));
    let custom_names: Vec<String> = custom(&ex).into_iter().map(|a| a.name).collect();
    assert_eq!(custom_names, ["Bank", "Terminal"]);
    ex.remove(&ExcludedAppEntry::new("org.example.Bank", "Bank"));
    let custom_ids: Vec<String> = custom(&ex).into_iter().map(|a| a.bundle_id).collect();
    assert_eq!(custom_ids, ["org.example.Terminal"]);
    assert!(ex.error.is_none());
    ex.remove(&ExcludedAppEntry::new("com.bitwarden.desktop", "Bitwarden"));
    ex.load();
    assert!(!ids(&ex).contains("com.bitwarden.desktop")); // a removed default stays removed
    ex.restore_defaults();
    let mut expected = defaults.clone();
    expected.insert("org.example.Terminal".into());
    assert_eq!(ids(&ex), expected);
    assert!(ex.error.is_none());
    ex.add(&ExcludedAppEntry::new("bad id", "x"));
    assert!(ex.error.is_some());

    // A .desktop file chosen by the user (Linux counterpart of picking an .app).
    let desktop = dir.path().join("org.gnome.TextEditor.desktop");
    std::fs::write(
        &desktop,
        "[Desktop Entry]\nName=Text Editor\nName[de]=Texteditor\nExec=gnome-text-editor\n",
    )
    .unwrap();
    assert_eq!(
        ExclusionsModel::app_at(&desktop),
        Some(ExcludedAppEntry::new("org.gnome.TextEditor", "Text Editor"))
    );
    let wm = dir.path().join("code.desktop");
    std::fs::write(&wm, "[Desktop Entry]\nName=Visual Studio Code\nStartupWMClass=Code\n[Desktop Action new]\nName=New Window\n").unwrap();
    assert_eq!(
        ExclusionsModel::app_at(&wm),
        Some(ExcludedAppEntry::new("Code", "Visual Studio Code"))
    );
    let junk = dir.path().join("junk.txt");
    std::fs::write(&junk, "hello").unwrap();
    assert_eq!(ExclusionsModel::app_at(&junk), None);

    let mut data = TemplateData::new(&db, false);
    data.set_variable("token", Some("x"));
    data.set_flags("token", true, true);
    let v = &data.variables()[0];
    assert!(v.synced && v.sensitive);
}

#[test]
fn template_data_stores_variables_and_counters() {
    let (_d, db) = new_store(&[]);
    let mut data = TemplateData::new(&db, false);
    data.set_variable(" first_name ", Some("Anu"));
    data.set_counter("invoice", Some(41));
    let names: Vec<&str> = data.variables().iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, ["first_name"]);
    assert_eq!(data.counters()[0].1, 41);
    assert!(data.error.is_none());
    data.set_variable("1bad", Some("x"));
    assert!(data.error.is_some());
    assert!(TemplateData::is_valid_name("ok_name") && !TemplateData::is_valid_name("1bad"));
}

#[test]
fn data_maintenance_refuses_variable_and_exclusion_writes() {
    let (_d, db) = new_store(&[]);
    let mut variables = TemplateData::new(&db, false);
    let mut exclusions = ExclusionsModel::new(&db, false);
    assert!(DataOperationLock::acquire(&db));
    variables.set_variable("blocked", Some("value"));
    exclusions.add(&ExcludedAppEntry::new("example.blocked", "Blocked"));
    DataOperationLock::release(&db);
    assert_eq!(variables.error.as_deref(), Some(BUSY_MESSAGE));
    assert_eq!(exclusions.error.as_deref(), Some(BUSY_MESSAGE));
}

// MARK: Delete All's folder rules

#[test]
fn delete_all_data_removes_only_keylooms_folder() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("keyloom");
    std::fs::create_dir_all(&dir).unwrap();
    let outside = root.path().join("precious.txt");
    std::fs::write(&outside, "keep").unwrap();
    std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
    std::fs::write(dir.join("keyloom.db"), "db").unwrap();
    LocalData::erase(&dir).unwrap();
    assert!(!dir.exists() && outside.exists());
    LocalData::erase(&dir).unwrap(); // already gone: fine
    assert!(LocalData::erase(root.path()).is_err()); // not named keyloom
    let other = tempfile::tempdir().unwrap();
    let linked = other.path().join("keyloom");
    std::os::unix::fs::symlink(root.path(), &linked).unwrap();
    assert!(LocalData::erase(&linked).is_err()); // a symlink is never followed
    assert!(outside.exists());
    let leftovers: Vec<_> = std::fs::read_dir(root.path())
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.file_name()
                .to_string_lossy()
                .starts_with(".keyloom-deleting-")
        })
        .collect();
    assert!(leftovers.is_empty());
}

/// Delete All must never reach the real data folder while test isolation is active (beta.3 review).
#[test]
fn delete_all_targets_only_the_isolated_folder() {
    let data = PathBuf::from("/home/someone/.local/share/keyloom");
    assert_eq!(
        LocalData::support_directory_for(Ok(None), data.clone()),
        data
    );
    let test = PathBuf::from("/home/someone/KeyloomTest/ui-review/keyloom.db");
    assert_eq!(
        LocalData::support_directory_for(Ok(Some(test)), data.clone()),
        PathBuf::from("/home/someone/KeyloomTest/ui-review")
    );
    assert!(
        LocalData::support_directory_for(Err(Refusal::new("bad marker")), data.clone())
            .starts_with("/dev/null/")
    );
    // A marker naming a folder spelled like the real one must still never yield a folder erase() accepts.
    let sneaky = PathBuf::from("/home/someone/.local/share/KEYLOOM/t.db");
    assert!(LocalData::support_directory_for(Ok(Some(sneaky)), data).starts_with("/dev/null/"));
    // Under KEYLOOM_HOME the data root is `$KEYLOOM_HOME/data`: erase refuses it, nothing is deleted.
    let home = tempfile::tempdir().unwrap();
    let isolated = home.path().join("data");
    std::fs::create_dir_all(&isolated).unwrap();
    assert!(LocalData::erase(&isolated).is_err());
    assert!(isolated.exists());
}
