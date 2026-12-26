//! AppSettings and Defaults: ports of MenuBarVisibilityTests and InterfaceDensityTests (equal assignments are silent
//! and write nothing), plus the Linux file format: settings.json location, permissions, unknown keys, the keys the
//! agent reads, and the autostart entry. Temp files only.

use std::cell::RefCell;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::rc::Rc;

use keyloom_appmodel::auto_backup::BackupFrequency;
use keyloom_appmodel::library::SnippetSort;
use keyloom_appmodel::settings::{
    AppAppearance, AppSettings, Defaults, InterfaceDensity, Setting, TEST_ISOLATION_REFUSAL,
    is_valid_accelerator, keys,
};
use keyloom_core::Trigger;
use keyloom_service::Autostart;
use tempfile::TempDir;

fn settings_file() -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config/keyloom/settings.json");
    (dir, path)
}

fn settings(defaults: Defaults, dir: &Path) -> AppSettings {
    AppSettings::for_testing(defaults, dir.join("autostart"))
}

fn recorder(s: &mut AppSettings) -> Rc<RefCell<Vec<Setting>>> {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let r = seen.clone();
    s.observe(move |k| r.borrow_mut().push(k));
    seen
}

#[test]
fn menu_bar_icon_equal_assignment_is_silent_and_real_change_persists() {
    let (dir, path) = settings_file();
    let mut s = settings(Defaults::open(&path), dir.path());
    assert!(s.show_menu_bar_icon()); // default
    let seen = recorder(&mut s);
    s.set_show_menu_bar_icon(true);
    assert!(seen.borrow().is_empty());
    assert!(!s.defaults().contains(keys::SHOW_MENU_BAR_ICON) && !path.exists()); // nothing written
    s.set_show_menu_bar_icon(false);
    assert_eq!(*seen.borrow(), [Setting::ShowMenuBarIcon]);
    assert_eq!(s.defaults().bool(keys::SHOW_MENU_BAR_ICON), Some(false));
    assert!(!settings(Defaults::open(&path), dir.path()).show_menu_bar_icon()); // persisted
    seen.borrow_mut().clear();
    s.set_show_menu_bar_icon(false);
    assert!(seen.borrow().is_empty());
}

#[test]
fn density_defaults_to_balanced_and_equal_assignment_is_silent() {
    let (dir, path) = settings_file();
    let mut s = settings(Defaults::open(&path), dir.path());
    assert_eq!(s.interface_density(), InterfaceDensity::Balanced);
    let seen = recorder(&mut s);
    s.set_interface_density(InterfaceDensity::Balanced);
    assert!(seen.borrow().is_empty() && !s.defaults().contains(keys::INTERFACE_DENSITY));
    s.set_interface_density(InterfaceDensity::Compact);
    assert_eq!(*seen.borrow(), [Setting::InterfaceDensity]);
    assert_eq!(
        s.defaults().string(keys::INTERFACE_DENSITY).as_deref(),
        Some("compact")
    );
    assert_eq!(
        settings(Defaults::open(&path), dir.path()).interface_density(),
        InterfaceDensity::Compact
    );
    s.set_interface_density(InterfaceDensity::Compact);
    assert_eq!(seen.borrow().len(), 1);
    s.defaults().set(keys::INTERFACE_DENSITY, "unknown");
    assert_eq!(
        settings(Defaults::open(&path), dir.path()).interface_density(),
        InterfaceDensity::Balanced
    );
}

#[test]
fn defaults_match_macos_and_values_persist() {
    let (dir, path) = settings_file();
    let mut s = settings(Defaults::open(&path), dir.path());
    assert_eq!(s.appearance(), AppAppearance::System);
    assert!(!s.onboarding_completed());
    assert_eq!(s.default_trigger(), Trigger::Immediate);
    assert_eq!(s.auto_backup_frequency(), BackupFrequency::Off);
    assert_eq!(s.auto_backup_folder(), None);
    assert_eq!(s.auto_backup_keep(), 10);
    assert_eq!(s.last_auto_backup(), None);
    assert_eq!(s.library_sort(), SnippetSort::ShortcutAscending);
    assert!(s.editor_preview_shown() && !s.editor_line_numbers() && !s.editor_inspector_shown());
    assert!(s.sidebar_folders_expanded());
    assert_eq!(s.keyboard_layout(), None);
    assert!(s.additional_terminals().is_empty());
    assert_eq!(s.pause_shortcut(), None);

    let now = chrono::Utc::now(); // sub-second precision must survive
    s.set_appearance(AppAppearance::Dark);
    s.set_onboarding_completed(true);
    s.set_default_trigger(Trigger::Delimiter);
    s.set_auto_backup_frequency(BackupFrequency::Weekly);
    s.set_auto_backup_folder(Some("/backups".into()));
    s.set_auto_backup_keep(3);
    s.set_last_auto_backup(Some(now));
    s.set_library_sort(SnippetSort::RecentlyModified);
    s.set_editor_line_numbers(true);
    let r = settings(Defaults::open(&path), dir.path());
    assert_eq!(r.appearance(), AppAppearance::Dark);
    assert!(r.onboarding_completed());
    assert_eq!(r.default_trigger(), Trigger::Delimiter);
    assert_eq!(r.auto_backup_frequency(), BackupFrequency::Weekly);
    assert_eq!(r.auto_backup_folder().as_deref(), Some("/backups"));
    assert_eq!(r.auto_backup_keep(), 3);
    assert_eq!(r.last_auto_backup(), Some(now));
    assert_eq!(r.library_sort(), SnippetSort::RecentlyModified);
    assert!(r.editor_line_numbers());
    // Same raw values as the macOS UserDefaults.
    let d = r.defaults();
    assert_eq!(
        d.string(keys::DEFAULT_TRIGGER).as_deref(),
        Some("delimiter")
    );
    assert_eq!(
        d.string(keys::AUTO_BACKUP_FREQUENCY).as_deref(),
        Some("weekly")
    );
    assert_eq!(
        d.string(keys::LIBRARY_SORT).as_deref(),
        Some("recentlyModified")
    );

    s.set_auto_backup_folder(None);
    assert!(!s.defaults().contains(keys::AUTO_BACKUP_FOLDER));
    s.defaults().set(keys::AUTO_BACKUP_KEEP, 1000); // out of range
    assert_eq!(s.auto_backup_keep(), 10);
}

#[test]
fn the_file_is_private_and_keeps_unknown_keys() {
    let (dir, path) = settings_file();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, r#"{"futureKey":{"a":1},"appearance":"light"}"#).unwrap();
    let mut s = settings(Defaults::open(&path), dir.path());
    assert_eq!(s.appearance(), AppAppearance::Light);
    s.set_appearance(AppAppearance::Dark);
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(v["futureKey"], serde_json::json!({"a": 1}));
    assert_eq!(v["appearance"], "dark");
    assert_eq!(
        std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
        0o600
    );
    assert!(s.defaults().last_error().is_none());

    // Malformed or oversized: read as defaults.
    std::fs::write(&path, "not json").unwrap();
    assert_eq!(
        settings(Defaults::open(&path), dir.path()).appearance(),
        AppAppearance::System
    );
    std::fs::write(&path, "[1,2]").unwrap();
    assert_eq!(
        settings(Defaults::open(&path), dir.path()).appearance(),
        AppAppearance::System
    );

    // Reload picks up another process's write.
    let d = Defaults::open(&path);
    std::fs::write(&path, r#"{"appearance":"dark"}"#).unwrap();
    assert_eq!(d.string(keys::APPEARANCE), None);
    d.reload();
    assert_eq!(d.string(keys::APPEARANCE).as_deref(), Some("dark"));
}

#[test]
fn a_write_failure_is_reported_and_kept_in_memory() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("config"),
        "a file where the folder should be",
    )
    .unwrap();
    let d = Defaults::open(dir.path().join("config/settings.json"));
    d.set(keys::APPEARANCE, "dark");
    assert!(d.last_error().is_some());
    assert_eq!(d.string(keys::APPEARANCE).as_deref(), Some("dark"));
}

/// The agent reads `keyboardLayout` and `additionalTerminalAppIDs` (keyloom-agent `system::parse_settings`).
#[test]
fn expansion_settings_use_the_keys_the_agent_reads() {
    let (dir, path) = settings_file();
    let mut s = settings(Defaults::open(&path), dir.path());
    s.set_keyboard_layout(Some("  de(nodeadkeys) "));
    s.set_additional_terminals(&[" code ".into(), "".into(), "Zed".into(), "code".into()]);
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(v["keyboardLayout"], "de(nodeadkeys)");
    assert_eq!(
        v["additionalTerminalAppIDs"],
        serde_json::json!(["code", "Zed"])
    );
    s.set_keyboard_layout(Some(" "));
    s.set_additional_terminals(&[]);
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert!(v.get("keyboardLayout").is_none() && v.get("additionalTerminalAppIDs").is_none());
}

#[test]
fn pause_shortcut_needs_a_modifier_and_a_key() {
    let (dir, path) = settings_file();
    let mut s = settings(Defaults::open(&path), dir.path());
    assert!(s.set_pause_shortcut(Some("<Control><Alt>p")));
    assert_eq!(s.pause_shortcut().as_deref(), Some("<Control><Alt>p"));
    assert!(!s.set_pause_shortcut(Some("p"))); // would type
    assert!(!s.set_pause_shortcut(Some("<Shift>p")));
    assert!(!s.set_pause_shortcut(Some("<Control>")));
    assert_eq!(s.pause_shortcut().as_deref(), Some("<Control><Alt>p")); // refused: unchanged
    assert!(s.set_pause_shortcut(None));
    assert_eq!(s.pause_shortcut(), None);
    assert!(is_valid_accelerator("<Super>space") && !is_valid_accelerator("<Hyper>x"));
}

#[test]
fn open_at_login_writes_the_autostart_entry_and_refuses_under_isolation() {
    let dir = tempfile::tempdir().unwrap();
    let autostart = Autostart {
        dir: dir.path().join("autostart"),
    };
    let mut s = AppSettings::new(
        Defaults::in_memory(),
        autostart.clone(),
        "/usr/bin/keyloom-app".into(),
        Box::new(|| false),
    );
    assert!(!s.open_at_login());
    let seen = recorder(&mut s);
    s.set_open_at_login(true).unwrap();
    assert!(s.open_at_login() && autostart.is_enabled());
    assert_eq!(*seen.borrow(), [Setting::OpenAtLogin]);
    s.set_open_at_login(false).unwrap();
    assert!(!s.open_at_login() && !autostart.path().exists());

    let mut isolated = AppSettings::new(
        Defaults::in_memory(),
        autostart.clone(),
        "/usr/bin/keyloom-app".into(),
        Box::new(|| true),
    );
    assert_eq!(
        isolated.set_open_at_login(true),
        Err(TEST_ISOLATION_REFUSAL.into())
    );
    assert!(!autostart.path().exists());
}
