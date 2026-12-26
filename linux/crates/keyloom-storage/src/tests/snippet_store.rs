//! Port of `SnippetStoreTests.swift`.

use super::*;
use crate::rules::MAX_CONTENT_LENGTH;
use keyloom_core::Trigger;
use std::collections::HashSet;
use std::time::{Duration, Instant};

#[test]
fn creates_with_owner_only_permissions_and_schema() {
    let url = temp_db();
    let mut store = open(&url);
    assert_eq!(
        store.current_schema_version().unwrap(),
        SnippetStore::SCHEMA_VERSION
    );
    assert!(!store.device_id().is_empty());
    assert_eq!(mode_of(&url), 0o600);
    assert_eq!(mode_of(url.parent().unwrap()), 0o700);
    let device = store.device_id().to_string();
    store.close();
    // reopening is idempotent and keeps the device id
    assert_eq!(open(&url).device_id(), device);
}

#[test]
fn crud_round_trip_with_unicode_and_multiline() {
    let store = open(&temp_db());
    let mut s = snippet("Signature ✍️", ";sig", "Best,\nAnu 👩🏽‍💻\n\ttab");
    s.description = Some("d".into());
    s.folder = Some("Work".into());
    store.insert(&s).unwrap();
    let got = store.find(";sig").unwrap().unwrap();
    assert!(
        got.content == s.content
            && got.name == s.name
            && got.folder.as_deref() == Some("Work")
            && got.revision == 1
    );
    assert_eq!(
        store.find(&uuid_string(&s.id)).unwrap().unwrap().shortcut,
        ";sig"
    );

    let mut edited = got;
    edited.content = "changed".into();
    let saved = store.update(&edited).unwrap();
    assert_eq!(saved.revision, 2);
    assert_eq!(store.find(";sig").unwrap().unwrap().content, "changed");

    store.delete(&s.id).unwrap();
    assert!(store.find(";sig").unwrap().is_none());
    assert_eq!(store.counts().unwrap().tombstones, 1);
    // the shortcut is free again after deletion
    store.insert(&snip(";sig")).unwrap();
}

#[test]
fn deleted_content_is_erased_from_the_row() {
    let url = temp_db();
    let mut store = open(&url);
    let s = snippet("secret-name", "/pw", "very-secret-content");
    store.insert(&s).unwrap();
    store.delete(&s.id).unwrap();
    store.close();
    assert!(!file_contains(&url, "very-secret-content")); // secure_delete + tombstone erase
    assert!(!file_contains(&url, "secret-name"));
}

#[test]
fn duplicate_and_unreachable_shortcuts_are_rejected() {
    let store = open(&temp_db());
    store.insert(&snip("/email")).unwrap();
    assert!(store.insert(&snip("/email")).is_err());
    assert!(store.insert(&snip_t("/email", Trigger::Delimiter)).is_err());
    assert!(store.insert(&snip("/e")).is_err()); // fires inside /email
    store.insert(&snip_t("/e", Trigger::Delimiter)).unwrap(); // delimiter: fine
    store.insert(&snip("mail")).unwrap(); // suffix: longest wins
    assert_eq!(store.all().unwrap().len(), 3);
}

#[test]
fn invalid_snippets_are_rejected() {
    let store = open(&temp_db());
    assert!(store.insert(&snip("has space")).is_err());
    assert!(store.insert(&snip_c("/x", "")).is_err());
    assert!(
        store
            .insert(&snip_c("/x", &"a".repeat(MAX_CONTENT_LENGTH + 1)))
            .is_err()
    );
    assert_eq!(store.counts().unwrap().live, 0);
}

#[test]
fn disabled_snippets_are_not_indexed() {
    let store = open(&temp_db());
    let mut a = snip("/a");
    a.enabled = false;
    store.insert(&a).unwrap();
    store.insert(&snip_t("/b", Trigger::Delimiter)).unwrap();
    let entries = store.index_entries().unwrap();
    assert_eq!(
        entries
            .iter()
            .map(|e| e.shortcut.as_str())
            .collect::<Vec<_>>(),
        ["/b"]
    );
    assert_eq!(entries[0].trigger, Trigger::Delimiter);
    let c = store.counts().unwrap();
    assert!(c.live == 2 && c.enabled == 1);
}

#[test]
fn search_is_case_insensitive_and_escapes_wildcards() {
    let store = open(&temp_db());
    store
        .insert(&snippet("Address", "/addr", "221B Baker St"))
        .unwrap();
    store
        .insert(&snippet("Percent", "/pct", "100% sure"))
        .unwrap();
    store.insert(&snippet("Other", "/o", "100 sure")).unwrap();
    let shortcuts = |q: &str| {
        store
            .search(q)
            .unwrap()
            .into_iter()
            .map(|s| s.shortcut)
            .collect::<Vec<_>>()
    };
    assert_eq!(shortcuts("baker"), ["/addr"]);
    assert_eq!(shortcuts("0%"), ["/pct"]); // % is literal
    assert!(shortcuts("_").is_empty()); // _ is literal
}

#[test]
fn optimistic_concurrency_detects_lost_updates() {
    let url = temp_db();
    let a = open(&url);
    let b = open(&url);
    a.insert(&snip_c("/c", "v1")).unwrap();
    let mut from_a = a.find("/c").unwrap().unwrap();
    let mut from_b = b.find("/c").unwrap().unwrap();
    from_a.content = "A".into();
    from_b.content = "B".into();
    a.update(&from_a).unwrap();
    assert!(b.update(&from_b).is_err()); // B edited a stale revision
    assert_eq!(b.find("/c").unwrap().unwrap().content, "A");
}

#[test]
fn concurrent_writers_from_many_connections_all_commit() {
    let url = temp_db();
    drop(open(&url)); // create + migrate once
    let handles: Vec<_> = (0..8)
        .map(|w| {
            let url = url.clone();
            std::thread::spawn(move || {
                let s = SnippetStore::open(&url).unwrap();
                for i in 0..25 {
                    s.insert(&snip(&format!(";w{w}x{i:02}"))).unwrap();
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
    assert_eq!(open(&url).counts().unwrap().live, 200);
}

#[test]
fn import_is_all_or_nothing() {
    let store = open(&temp_db());
    store.insert(&snip("/exists")).unwrap();
    // one bad entry (conflicts with an existing shortcut) rejects the whole batch
    assert!(
        store
            .import_snippets(&[snip("/new1"), snip("/exists")], &[], false)
            .is_err()
    );
    assert!(
        store
            .import_snippets(&[snip("/new1"), snip("/new1")], &[], false)
            .is_err()
    );
    assert!(
        store
            .import_snippets(&[snip("/new1"), snip("bad shortcut")], &[], false)
            .is_err()
    );
    let dup = snip("/new2");
    let mut same_id = snippet("x", "/new3", "x");
    same_id.id = dup.id;
    assert!(store.import_snippets(&[dup, same_id], &[], false).is_err());
    assert_eq!(store.counts().unwrap().live, 1);
    store
        .import_snippets(&[snip("/new1"), snip_c("/new2", "multi\nline")], &[], false)
        .unwrap();
    assert_eq!(store.counts().unwrap().live, 3);
    assert_eq!(store.find("/new2").unwrap().unwrap().content, "multi\nline");
}

#[test]
fn corrupt_database_is_detected_and_salvageable() {
    // garbage file
    let garbage = temp_db();
    std::fs::create_dir_all(garbage.parent().unwrap()).unwrap();
    std::fs::write(&garbage, vec![0x5A; 8192]).unwrap();
    assert!(matches!(
        SnippetStore::open(&garbage),
        Err(StoreError::Corrupt(_))
    ));

    // valid database with a damaged page: salvage recovers what it can read
    let url = temp_db();
    let mut store = open(&url);
    let many: Vec<_> = (0..300)
        .map(|i| snip_c(&format!(";s{i:04}"), &"x".repeat(200)))
        .collect();
    store.import_snippets(&many, &[], false).unwrap();
    store.close();
    let mut bytes = std::fs::read(&url).unwrap();
    let page = 4096;
    assert!(bytes.len() > page * 6);
    // damage a leaf page (page 2 is the table root; damaging it makes content unrecoverable, documented)
    bytes[page * 6..page * 7].fill(0xFF);
    std::fs::write(&url, &bytes).unwrap();
    assert!(SnippetStore::open(&url).is_err());
    let saved = SnippetStore::salvage(&url);
    assert!(saved.len() > 250 && saved.len() <= 300, "{}", saved.len());
    assert_eq!(
        saved.iter().map(|s| s.id).collect::<HashSet<_>>().len(),
        saved.len()
    );
}

#[test]
fn newer_schema_is_refused() {
    let url = temp_db();
    drop(open(&url));
    sql(&url, "PRAGMA user_version = 99");
    assert_eq!(
        SnippetStore::open(&url).err(),
        Some(StoreError::NewerSchema {
            found: 99,
            supported: SnippetStore::SCHEMA_VERSION
        })
    );
}

#[test]
fn persists_across_reopen() {
    let url = temp_db();
    open(&url)
        .insert(&snip_c("/persist", "still here"))
        .unwrap();
    assert_eq!(
        open(&url).index_entries().unwrap()[0].expansion,
        "still here"
    );
}

#[test]
fn index_load_at_10k_snippets_is_fast() {
    let url = temp_db();
    let store = open(&url);
    let many: Vec<_> = (0..10_000)
        .map(|i| {
            snip_c(
                &format!(";k{i:05}"),
                &format!("Body number {i} with some ordinary text."),
            )
        })
        .collect();
    store.import_snippets(&many, &[], false).unwrap();
    let start = Instant::now();
    let entries = open(&url).index_entries().unwrap();
    let t = start.elapsed();
    assert_eq!(entries.len(), 10_000);
    assert!(t < Duration::from_secs(2), "{t:?}"); // generous debug bound
}

#[test]
fn dry_run_import_checks_everything_and_changes_nothing() {
    let store = open(&temp_db());
    store.insert(&snip("/exists")).unwrap();
    assert!(
        store
            .import_snippets(&[snip("/exists")], &[], true)
            .is_err()
    );
    store.import_snippets(&[snip("/new")], &[], true).unwrap();
    assert_eq!(store.counts().unwrap().live, 1);
}

#[test]
fn file_stamp_changes_on_every_write_and_not_otherwise() {
    // Linux file timestamps can be coarse (kernel tick), so each write waits a little first; macOS needs no pause.
    let pause = || std::thread::sleep(Duration::from_millis(20));
    let url = temp_db();
    let store = open(&url);
    let s0 = SnippetStore::file_stamp(&url).unwrap();
    assert_eq!(SnippetStore::file_stamp(&url), Some(s0)); // unchanged file: the agent skips the read
    store.all().unwrap();
    assert_eq!(SnippetStore::file_stamp(&url), Some(s0)); // reads don't change it
    pause();
    let a = snip("/a");
    store.insert(&a).unwrap();
    let s1 = SnippetStore::file_stamp(&url).unwrap();
    assert_ne!(s1, s0);
    pause();
    let mut edited = a;
    edited.content = "bod2".into(); // in-place page rewrite, file size unchanged
    store.update(&edited).unwrap();
    assert_ne!(SnippetStore::file_stamp(&url), Some(s1));
    assert!(SnippetStore::file_stamp(&url.parent().unwrap().join("missing.sqlite3")).is_none());
}

#[test]
fn folders_are_entities_that_can_be_empty_renamed_and_deleted() {
    let store = open(&temp_db());
    let work = store.create_folder("  Work ").unwrap();
    let empty = store.create_folder("Empty").unwrap();
    assert!(store.create_folder("work").is_err()); // case-insensitive uniqueness
    assert!(store.create_folder("   ").is_err());
    let mut a = snip("/a");
    a.folder_id = Some(work.id);
    let mut b = snip("/b");
    b.folder = Some("WORK".into()); // by name: resolves to the same folder
    store.insert(&a).unwrap();
    store.insert(&b).unwrap();
    let fb = store.find("/b").unwrap().unwrap();
    assert!(fb.folder_id == Some(work.id) && fb.folder.as_deref() == Some("Work"));
    let names = |s: &SnippetStore| {
        s.folders()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&store), ["Empty", "Work"]); // empty folders exist

    store.rename_folder(&work.id, "Office").unwrap(); // one row; snippets untouched
    let fa = store.find("/a").unwrap().unwrap();
    assert!(fa.folder.as_deref() == Some("Office") && fa.revision == 1);
    assert!(store.rename_folder(&empty.id, "office").is_err());

    store.move_snippets(&[fa.id], Some(&empty.id)).unwrap();
    let fa = store.find("/a").unwrap().unwrap();
    assert!(fa.folder_id == Some(empty.id) && fa.revision == 2);
    store.delete_folder(&empty.id).unwrap(); // snippets kept, unfiled
    let fa = store.find("/a").unwrap().unwrap();
    assert!(fa.folder_id.is_none() && fa.content == "body");
    assert_eq!(names(&store), ["Office"]);
    let mut stale = store.find("/b").unwrap().unwrap();
    stale.folder_id = Some(empty.id); // writing into a deleted folder fails
    assert!(store.update(&stale).is_err());
}

#[test]
fn migration_from_v1_keeps_snippets_and_turns_folder_names_into_folders() {
    let url = temp_db();
    std::fs::create_dir_all(url.parent().unwrap()).unwrap();
    sql(
        &url,
        "CREATE TABLE snippets (id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, shortcut TEXT NOT NULL, content TEXT NOT NULL,
          description TEXT, folder TEXT, trigger TEXT NOT NULL DEFAULT 'immediate' CHECK (trigger IN ('immediate','delimiter')),
          enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)), created_at INTEGER NOT NULL, modified_at INTEGER NOT NULL,
          revision INTEGER NOT NULL DEFAULT 1, device_id TEXT NOT NULL, deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))) STRICT;
        CREATE UNIQUE INDEX snippets_live_shortcut ON snippets(shortcut) WHERE deleted = 0;
        CREATE INDEX snippets_live_folder ON snippets(folder) WHERE deleted = 0;
        CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;
        INSERT INTO meta VALUES ('device_id', 'dev');
        INSERT INTO snippets (id, name, shortcut, content, folder, created_at, modified_at, device_id) VALUES
          ('11111111-1111-1111-1111-111111111111', 'A', '/a', 'alpha', 'Work', 1, 1, 'dev'),
          ('22222222-2222-2222-2222-222222222222', 'B', '/b', 'beta {x}', ' work ', 1, 1, 'dev'),
          ('33333333-3333-3333-3333-333333333333', 'C', '/c', 'gamma', NULL, 1, 1, 'dev');
        PRAGMA user_version = 1;",
    );
    let store = open(&url);
    assert_eq!(
        store.current_schema_version().unwrap(),
        SnippetStore::SCHEMA_VERSION
    );
    let folders = store.folders().unwrap();
    assert_eq!(folders.len(), 1); // "Work" and " work " merged
    let all = store.all().unwrap();
    assert_eq!(
        all.iter().map(|s| s.content.as_str()).collect::<Vec<_>>(),
        ["alpha", "beta {x}", "gamma"]
    );
    assert!(
        all[0].folder_id == Some(folders[0].id)
            && all[1].folder_id == Some(folders[0].id)
            && all[2].folder_id.is_none()
    );
    assert!(all.iter().all(|s| !s.is_template && s.revision == 1));
}

#[test]
fn templates_are_validated_when_saved() {
    let store = open(&temp_db());
    let mut t = snip_c("/t", "Hi {var:name|there}");
    t.is_template = true;
    store.insert(&t).unwrap();
    assert!(store.index_entries().unwrap()[0].is_template);
    let mut bad = snip_c("/bad", "Hi {nope}");
    bad.is_template = true;
    assert!(store.insert(&bad).is_err());
    store.insert(&snip_c("/p", "Hi {nope}")).unwrap(); // plain text: braces are just text
    let mut plain = store.find("/p").unwrap().unwrap();
    plain.is_template = true;
    assert!(store.update(&plain).is_err());
    let bodies = store
        .snippet_bodies(&set(&["/t", "/p", "/missing"]))
        .unwrap();
    assert_eq!(bodies.keys().cloned().collect::<Vec<_>>(), ["/p", "/t"]);
}

/// Save-time validation is the full `TemplateCompiler::compile` check, including the parts that need tz/locale
/// tables and field definitions (the earlier private check accepted these).
#[test]
fn save_time_template_check_is_the_full_compiler_check() {
    let store = open(&temp_db());
    let template = |shortcut: &str, content: &str| {
        let mut s = snip_c(shortcut, content);
        s.is_template = true;
        s
    };
    store
        .insert(&template(
            "/ok",
            "{date:%H:%M||Europe/Berlin} {format:3|2|EUR}",
        ))
        .unwrap();
    for (shortcut, bad, message) in [
        ("/tz", "{date:%H:%M||Mars/Olympus}", "unknown time zone"),
        ("/cur", "{format:3|2|XYZ}", "isn't a currency code"),
        ("/box", "{checkbox:agree|default=maybe}", "true or false"),
        ("/twice", "{field:a}{number:a}", "defined twice"),
    ] {
        let Err(StoreError::Invalid(m)) = store.insert(&template(shortcut, bad)) else {
            panic!("{bad} accepted");
        };
        assert!(
            m.starts_with(&format!("{shortcut}: template ")) && m.contains(message),
            "{m}"
        );
    }
    assert_eq!(store.all().unwrap().len(), 1);
}

#[test]
fn counter_reservations_commit_or_roll_back() {
    let url = temp_db();
    let store = open(&url);
    store.begin_transaction().unwrap();
    assert_eq!(store.reserve_counter("invoice").unwrap(), 1);
    assert_eq!(store.reserve_counter("invoice").unwrap(), 2);
    store.rollback(); // failed expansion: nothing consumed
    assert_eq!(store.counter_value("invoice").unwrap(), 0);
    store.begin_transaction().unwrap();
    assert_eq!(store.reserve_counter("invoice").unwrap(), 1);
    store.commit().unwrap();
    assert_eq!(open(&url).counter_value("invoice").unwrap(), 1); // persists across connections/restarts
    store.set_counter("invoice", Some(41)).unwrap();
    store.begin_transaction().unwrap();
    assert_eq!(store.reserve_counter("invoice").unwrap(), 42);
    store.commit().unwrap();
    store.set_counter("invoice", None).unwrap();
    assert!(store.counters().unwrap().is_empty());
}

#[test]
fn concurrent_counter_reservations_never_repeat() {
    let url = temp_db();
    drop(open(&url));
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let url = url.clone();
            std::thread::spawn(move || {
                let store = SnippetStore::open_with(
                    &url,
                    StoreOptions {
                        check_integrity: false,
                        ..Default::default()
                    },
                )
                .unwrap();
                let mut got = Vec::new();
                for _ in 0..25 {
                    store.begin_transaction().unwrap();
                    got.push(store.reserve_counter("n").unwrap());
                    store.commit().unwrap();
                }
                got
            })
        })
        .collect();
    let mut values: Vec<i64> = handles
        .into_iter()
        .flat_map(|h| h.join().unwrap())
        .collect();
    values.sort();
    assert_eq!(values, (1..=100).collect::<Vec<_>>());
}

#[test]
fn variables_are_stored_and_validated() {
    let store = open(&temp_db());
    store.set_variable("first_name", Some("Anu")).unwrap();
    assert_eq!(
        store.variables().unwrap(),
        [("first_name".to_string(), "Anu".to_string())].into()
    );
    assert!(store.set_variable("1bad", Some("x")).is_err());
    store.set_variable("first_name", None).unwrap();
    assert!(store.variables().unwrap().is_empty());
}

#[test]
fn archive_import_recreates_folders_including_empty_ones() {
    let store = open(&temp_db());
    let mut s = snip("/x");
    s.folder = Some("Clients".into());
    s.folder_id = Some(uuid::Uuid::new_v4()); // a foreign id from another database is ignored
    store
        .import_snippets(&[s], &["Clients".into(), "Empty".into()], false)
        .unwrap();
    assert_eq!(
        store
            .folders()
            .unwrap()
            .into_iter()
            .map(|f| f.name)
            .collect::<Vec<_>>(),
        ["Clients", "Empty"]
    );
    assert_eq!(
        store.find("/x").unwrap().unwrap().folder.as_deref(),
        Some("Clients")
    );
}
