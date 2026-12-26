//! SyncSettings: the `sync.json` next to the database.

use std::os::unix::fs::PermissionsExt;

use chrono::DateTime;

use super::support::make_temp_folder;
use crate::*;

#[test]
fn settings_round_trip_next_to_the_store_owner_only() {
    let dir = make_temp_folder();
    let store = dir.path().join("keyloom.db");
    assert_eq!(SyncSettings::load(&store).unwrap(), None);
    let mut s = SyncSettings::new("/home/ada/Sync", true);
    s.last_attempt = DateTime::from_timestamp(1_767_225_600, 0);
    s.last_error = Some("Sync folder error: x.".into());
    s.save(&store).unwrap();
    let path = dir.path().join("sync.json");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.contains("\"lastAttempt\": \"2026-01-01T00:00:00Z\""));
    assert!(!text.contains("provider") && !text.contains("lastSuccess")); // absent optionals omitted
    assert_eq!(SyncSettings::load(&store).unwrap(), Some(s.clone()));
    assert_eq!(s.location(), "/home/ada/Sync");
}

#[test]
fn settings_read_the_mac_shape_and_reject_garbage() {
    let dir = make_temp_folder();
    let store = dir.path().join("keyloom.db");
    let mac = "{\n  \"account\" : \"ada@example.com\",\n  \"enabled\" : true,\n  \"folder\" : \"\",\n  \"lastSuccess\" : \"2026-01-01T00:00:00Z\",\n  \"provider\" : \"googleDrive\"\n}";
    std::fs::write(dir.path().join("sync.json"), mac).unwrap();
    let s = SyncSettings::load(&store).unwrap().unwrap();
    assert_eq!(s.location(), "googleDrive:ada@example.com");
    assert_eq!(s.last_success, DateTime::from_timestamp(1_767_225_600, 0));

    std::fs::write(dir.path().join("sync.json"), "{\"enabled\": true}").unwrap(); // folder is required
    let err = SyncSettings::load(&store).unwrap_err();
    assert!(
        err.0
            .ends_with("sync.json is unreadable; disable sync and set it up again")
    );
    std::fs::write(dir.path().join("sync.json"), " ".repeat(70_000)).unwrap();
    assert!(SyncSettings::load(&store).is_err());
}
