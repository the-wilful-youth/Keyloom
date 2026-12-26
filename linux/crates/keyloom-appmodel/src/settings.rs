//! App preferences (port of `AppSettings` in `AppModel.swift` and the `UserDefaults` keys the macOS app uses).
//!
//! Linux keeps them in one JSON object, `Paths::settings()` (`$XDG_CONFIG_HOME/keyloom/settings.json`), written
//! atomically and owner-only. [`Defaults`] is the `UserDefaults` counterpart: a cloneable handle to that key-value file,
//! shared by [`AppSettings`] and `WhatsNew`, so every key keeps its macOS name and unknown keys
//! (written by another build) survive. The agent reads `keyboardLayout` and `additionalTerminalAppIDs` from the same
//! file (keyloom-agent `system::parse_settings`), so those two names are a contract.
//!
//! Threading: plain synchronous state for the GTK main loop. A setter that changes a value writes the file at once
//! (small, atomic) and calls the observers registered with [`AppSettings::observe`]; an equal assignment changes
//! nothing and notifies nobody (the macOS menu-bar binding loop, beta.3). Snippet data and excluded apps live in the
//! database; update preferences (automatic daily checks, prereleases, the replay floor) live in `updates.json`, owned by
//! `UpdateChecker` (`automatic_checks` / `set_automatic_checks`).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, SecondsFormat, Utc};
use keyloom_core::{Paths, Trigger};
use keyloom_service::Autostart;
use keyloom_storage::{OwnerOnlyFile, TestIsolation};
use serde_json::{Map, Value};

use crate::auto_backup::{AutoBackup, BackupFrequency};
use crate::library::SnippetSort;

/// The keys, as on macOS where one exists.
pub mod keys {
    pub const SHOW_MENU_BAR_ICON: &str = "showMenuBarIcon";
    pub const APPEARANCE: &str = "appearance";
    pub const INTERFACE_DENSITY: &str = "interfaceDensity";
    pub const ONBOARDING_COMPLETED: &str = "onboardingCompleted";
    pub const DEFAULT_TRIGGER: &str = "defaultTrigger";
    pub const AUTO_BACKUP_FREQUENCY: &str = "autoBackup.frequency";
    pub const AUTO_BACKUP_FOLDER: &str = "autoBackup.folder";
    pub const AUTO_BACKUP_KEEP: &str = "autoBackup.keep";
    pub const AUTO_BACKUP_LAST: &str = "autoBackup.last";
    pub const LIBRARY_SORT: &str = "library.sort";
    pub const EDITOR_PREVIEW_SHOWN: &str = "editor.previewShown";
    pub const EDITOR_LINE_NUMBERS: &str = "editor.lineNumbers";
    pub const EDITOR_INSPECTOR_SHOWN: &str = "editor.inspectorShown";
    pub const SIDEBAR_FOLDERS_EXPANDED: &str = "sidebar.foldersExpanded";
    /// Linux: XKB layout override read by the agent, e.g. `de(nodeadkeys)`; absent = detect automatically.
    pub const KEYBOARD_LAYOUT: &str = "keyboardLayout";
    /// Linux: app ids the agent treats as terminals (`keyloom_core::terminal::ADDITIONAL_TERMINALS_KEY`).
    pub const ADDITIONAL_TERMINALS: &str = keyloom_core::terminal::ADDITIONAL_TERMINALS_KEY;
    /// Linux: GTK accelerator that pauses and resumes expansion; absent = none.
    pub const PAUSE_SHORTCUT: &str = "pauseShortcut";
    /// WhatsNew's keys.
    pub const WHATS_NEW_LAST_LAUNCHED: &str = "whatsNewLastLaunchedVersion";
    pub const WHATS_NEW_NOTES: &str = "whatsNewNotes";
}

/// `settings.json` is small; anything larger is ignored on read (the agent applies the same limit).
const MAX_BYTES: u64 = 1 << 20;

struct Inner {
    path: Option<PathBuf>,
    values: Map<String, Value>,
    last_error: Option<String>,
}

/// A key-value store persisted as one JSON object (the `UserDefaults` counterpart). Cloning shares the same store.
#[derive(Clone)]
pub struct Defaults {
    inner: Arc<Mutex<Inner>>,
}

impl std::fmt::Debug for Defaults {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Defaults")
            .field("path", &self.path())
            .finish_non_exhaustive()
    }
}

/// ISO 8601 with the full precision, so a stored date reads back equal.
pub fn format_date(d: &DateTime<Utc>) -> String {
    d.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

pub fn parse_date(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

impl Defaults {
    /// `Paths::resolve().settings()`.
    pub fn standard() -> Self {
        Self::open(Paths::resolve().settings())
    }

    /// Reads `path` (missing, oversized or malformed: empty). Writes go back to it.
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let values = Self::read(&path);
        Defaults {
            inner: Arc::new(Mutex::new(Inner {
                path: Some(path),
                values,
                last_error: None,
            })),
        }
    }

    /// Never written to disk (tests, previews).
    pub fn in_memory() -> Self {
        Defaults {
            inner: Arc::new(Mutex::new(Inner {
                path: None,
                values: Map::new(),
                last_error: None,
            })),
        }
    }

    fn read(path: &Path) -> Map<String, Value> {
        use std::io::Read;
        let mut data = Vec::new();
        let ok = std::fs::File::open(path)
            .and_then(|f| f.take(MAX_BYTES + 1).read_to_end(&mut data))
            .is_ok();
        if !ok || data.len() as u64 > MAX_BYTES {
            return Map::new();
        }
        match serde_json::from_slice::<Value>(&data) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn path(&self) -> Option<PathBuf> {
        self.lock().path.clone()
    }

    /// Re-reads the file (changed by another process). Pending in-memory values are replaced.
    pub fn reload(&self) {
        let mut inner = self.lock();
        if let Some(path) = inner.path.clone() {
            inner.values = Self::read(&path);
        }
    }

    /// The last write failure (shown in Settings); None after a successful write.
    pub fn last_error(&self) -> Option<String> {
        self.lock().last_error.clone()
    }

    pub fn get(&self, key: &str) -> Option<Value> {
        self.lock().values.get(key).cloned()
    }

    pub fn contains(&self, key: &str) -> bool {
        self.lock().values.contains_key(key)
    }

    /// Stores `value` and writes the file. A write failure keeps the value in memory and is reported by `last_error`.
    pub fn set(&self, key: &str, value: impl Into<Value>) {
        let mut inner = self.lock();
        inner.values.insert(key.to_owned(), value.into());
        Self::persist(&mut inner);
    }

    pub fn remove(&self, key: &str) {
        let mut inner = self.lock();
        if inner.values.remove(key).is_some() {
            Self::persist(&mut inner);
        }
    }

    fn persist(inner: &mut Inner) {
        let Some(path) = inner.path.clone() else {
            return;
        };
        let result = (|| -> Result<(), String> {
            if let Some(dir) = path.parent() {
                use std::os::unix::fs::DirBuilderExt;
                std::fs::DirBuilder::new()
                    .recursive(true)
                    .mode(0o700)
                    .create(dir)
                    .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            }
            let mut data = serde_json::to_vec_pretty(&Value::Object(inner.values.clone()))
                .map_err(|e| e.to_string())?;
            data.push(b'\n');
            OwnerOnlyFile::write(&data, &path).map_err(|e| e.0)
        })();
        inner.last_error = result.err();
    }

    pub fn bool(&self, key: &str) -> Option<bool> {
        self.get(key).and_then(|v| v.as_bool())
    }

    pub fn string(&self, key: &str) -> Option<String> {
        self.get(key).and_then(|v| v.as_str().map(str::to_owned))
    }

    pub fn integer(&self, key: &str) -> Option<i64> {
        self.get(key).and_then(|v| v.as_i64())
    }

    pub fn date(&self, key: &str) -> Option<DateTime<Utc>> {
        self.string(key).and_then(|s| parse_date(&s))
    }

    pub fn set_date(&self, key: &str, date: Option<DateTime<Utc>>) {
        match date {
            Some(d) => self.set(key, format_date(&d)),
            None => self.remove(key),
        }
    }

    pub fn string_array(&self, key: &str) -> Option<Vec<String>> {
        self.get(key).and_then(|v| {
            v.as_array().map(|a| {
                a.iter()
                    .filter_map(|s| s.as_str().map(str::to_owned))
                    .collect()
            })
        })
    }

    /// A `{String: String}` object; other value types inside are skipped.
    pub fn string_map(&self, key: &str) -> Option<std::collections::BTreeMap<String, String>> {
        self.get(key).and_then(|v| {
            v.as_object().map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
                    .collect()
            })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AppAppearance {
    #[default]
    System,
    Light,
    Dark,
}

impl AppAppearance {
    pub const ALL: [AppAppearance; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.raw_value() == raw)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum InterfaceDensity {
    Compact,
    #[default]
    Balanced,
    Spacious,
}

impl InterfaceDensity {
    pub const ALL: [InterfaceDensity; 3] = [Self::Compact, Self::Balanced, Self::Spacious];

    pub fn raw_value(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Balanced => "balanced",
            Self::Spacious => "spacious",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.raw_value() == raw)
    }
}

/// Which preference changed (observer argument).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Setting {
    ShowMenuBarIcon,
    Appearance,
    InterfaceDensity,
    OnboardingCompleted,
    DefaultTrigger,
    AutoBackupFrequency,
    AutoBackupFolder,
    AutoBackupKeep,
    LastAutoBackup,
    LibrarySort,
    EditorPreviewShown,
    EditorLineNumbers,
    EditorInspectorShown,
    SidebarFoldersExpanded,
    KeyboardLayout,
    AdditionalTerminals,
    PauseShortcut,
    OpenAtLogin,
}

/// Refused under test isolation: the real autostart entry is never changed (macOS `TestIsolationRefusal`).
pub const TEST_ISOLATION_REFUSAL: &str =
    "Test isolation is active: the login item was not changed.";

/// User preferences. Only app-side preferences live here; snippet data and excluded apps live in the database.
pub struct AppSettings {
    defaults: Defaults,
    autostart: Autostart,
    executable: PathBuf,
    is_test_isolated: Box<dyn Fn() -> bool>,
    open_at_login: bool,
    observers: Vec<Box<dyn FnMut(Setting)>>,
}

impl std::fmt::Debug for AppSettings {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AppSettings")
            .field("defaults", &self.defaults)
            .field("open_at_login", &self.open_at_login)
            .finish_non_exhaustive()
    }
}

impl AppSettings {
    /// The real settings file and autostart directory; refusals follow `TestIsolation::is_active`.
    pub fn standard() -> Self {
        let paths = Paths::resolve();
        let executable = std::env::current_exe()
            .unwrap_or_else(|_| PathBuf::from(keyloom_service::DEFAULT_APP_EXECUTABLE));
        Self::new(
            Defaults::open(paths.settings()),
            Autostart::new(&paths),
            executable,
            Box::new(TestIsolation::is_active),
        )
    }

    /// `autostart` and `executable`: the XDG autostart entry ("Open Keyloom at login") and the program it starts.
    pub fn new(
        defaults: Defaults,
        autostart: Autostart,
        executable: PathBuf,
        is_test_isolated: Box<dyn Fn() -> bool>,
    ) -> Self {
        let open_at_login = autostart.is_enabled();
        AppSettings {
            defaults,
            autostart,
            executable,
            is_test_isolated,
            open_at_login,
            observers: Vec::new(),
        }
    }

    /// Settings over `defaults` with an autostart directory that is never the real one (`dir`), for tests.
    pub fn for_testing(defaults: Defaults, autostart_dir: impl Into<PathBuf>) -> Self {
        Self::new(
            defaults,
            Autostart {
                dir: autostart_dir.into(),
            },
            PathBuf::from(keyloom_service::DEFAULT_APP_EXECUTABLE),
            Box::new(|| false),
        )
    }

    pub fn defaults(&self) -> &Defaults {
        &self.defaults
    }

    /// Called after every effective change, with what changed.
    pub fn observe(&mut self, observer: impl FnMut(Setting) + 'static) {
        self.observers.push(Box::new(observer));
    }

    fn changed(&mut self, setting: Setting) {
        for o in &mut self.observers {
            o(setting);
        }
    }

    /// Writes `value` under `key` and notifies, unless `current == new` (equal assignments are silent).
    fn store<T: PartialEq>(
        &mut self,
        current: T,
        new: T,
        setting: Setting,
        write: impl FnOnce(&Defaults),
    ) {
        if current == new {
            return;
        }
        write(&self.defaults);
        self.changed(setting);
    }

    // MARK: appearance and window

    /// Tray icon (StatusNotifierItem). When shown, closing the window keeps Keyloom running; otherwise closing quits.
    pub fn show_menu_bar_icon(&self) -> bool {
        self.defaults.bool(keys::SHOW_MENU_BAR_ICON).unwrap_or(true)
    }

    pub fn set_show_menu_bar_icon(&mut self, on: bool) {
        self.store(
            self.show_menu_bar_icon(),
            on,
            Setting::ShowMenuBarIcon,
            |d| d.set(keys::SHOW_MENU_BAR_ICON, on),
        );
    }

    pub fn appearance(&self) -> AppAppearance {
        self.defaults
            .string(keys::APPEARANCE)
            .and_then(|s| AppAppearance::from_raw(&s))
            .unwrap_or_default()
    }

    pub fn set_appearance(&mut self, a: AppAppearance) {
        self.store(self.appearance(), a, Setting::Appearance, |d| {
            d.set(keys::APPEARANCE, a.raw_value())
        });
    }

    pub fn interface_density(&self) -> InterfaceDensity {
        self.defaults
            .string(keys::INTERFACE_DENSITY)
            .and_then(|s| InterfaceDensity::from_raw(&s))
            .unwrap_or_default()
    }

    pub fn set_interface_density(&mut self, v: InterfaceDensity) {
        self.store(
            self.interface_density(),
            v,
            Setting::InterfaceDensity,
            |d| d.set(keys::INTERFACE_DENSITY, v.raw_value()),
        );
    }

    pub fn onboarding_completed(&self) -> bool {
        self.defaults
            .bool(keys::ONBOARDING_COMPLETED)
            .unwrap_or(false)
    }

    pub fn set_onboarding_completed(&mut self, on: bool) {
        self.store(
            self.onboarding_completed(),
            on,
            Setting::OnboardingCompleted,
            |d| d.set(keys::ONBOARDING_COMPLETED, on),
        );
    }

    /// Trigger of new snippets.
    pub fn default_trigger(&self) -> Trigger {
        match self.defaults.string(keys::DEFAULT_TRIGGER).as_deref() {
            Some("delimiter") => Trigger::Delimiter,
            _ => Trigger::Immediate,
        }
    }

    pub fn set_default_trigger(&mut self, t: Trigger) {
        let raw = match t {
            Trigger::Immediate => "immediate",
            Trigger::Delimiter => "delimiter",
        };
        self.store(self.default_trigger(), t, Setting::DefaultTrigger, |d| {
            d.set(keys::DEFAULT_TRIGGER, raw)
        });
    }

    pub fn library_sort(&self) -> SnippetSort {
        self.defaults
            .string(keys::LIBRARY_SORT)
            .and_then(|s| SnippetSort::from_raw(&s))
            .unwrap_or_default()
    }

    pub fn set_library_sort(&mut self, s: SnippetSort) {
        self.store(self.library_sort(), s, Setting::LibrarySort, |d| {
            d.set(keys::LIBRARY_SORT, s.raw_value())
        });
    }

    pub fn editor_preview_shown(&self) -> bool {
        self.defaults
            .bool(keys::EDITOR_PREVIEW_SHOWN)
            .unwrap_or(true)
    }

    pub fn set_editor_preview_shown(&mut self, on: bool) {
        self.store(
            self.editor_preview_shown(),
            on,
            Setting::EditorPreviewShown,
            |d| d.set(keys::EDITOR_PREVIEW_SHOWN, on),
        );
    }

    pub fn editor_line_numbers(&self) -> bool {
        self.defaults
            .bool(keys::EDITOR_LINE_NUMBERS)
            .unwrap_or(false)
    }

    pub fn set_editor_line_numbers(&mut self, on: bool) {
        self.store(
            self.editor_line_numbers(),
            on,
            Setting::EditorLineNumbers,
            |d| d.set(keys::EDITOR_LINE_NUMBERS, on),
        );
    }

    pub fn editor_inspector_shown(&self) -> bool {
        self.defaults
            .bool(keys::EDITOR_INSPECTOR_SHOWN)
            .unwrap_or(false)
    }

    pub fn set_editor_inspector_shown(&mut self, on: bool) {
        self.store(
            self.editor_inspector_shown(),
            on,
            Setting::EditorInspectorShown,
            |d| d.set(keys::EDITOR_INSPECTOR_SHOWN, on),
        );
    }

    pub fn sidebar_folders_expanded(&self) -> bool {
        self.defaults
            .bool(keys::SIDEBAR_FOLDERS_EXPANDED)
            .unwrap_or(true)
    }

    pub fn set_sidebar_folders_expanded(&mut self, on: bool) {
        self.store(
            self.sidebar_folders_expanded(),
            on,
            Setting::SidebarFoldersExpanded,
            |d| d.set(keys::SIDEBAR_FOLDERS_EXPANDED, on),
        );
    }

    // MARK: automatic backups (Settings → Data & Backups)

    pub fn auto_backup_frequency(&self) -> BackupFrequency {
        self.defaults
            .string(keys::AUTO_BACKUP_FREQUENCY)
            .and_then(|s| BackupFrequency::from_raw(&s))
            .unwrap_or(BackupFrequency::Off)
    }

    pub fn set_auto_backup_frequency(&mut self, f: BackupFrequency) {
        self.store(
            self.auto_backup_frequency(),
            f,
            Setting::AutoBackupFrequency,
            |d| d.set(keys::AUTO_BACKUP_FREQUENCY, f.raw_value()),
        );
    }

    pub fn auto_backup_folder(&self) -> Option<String> {
        self.defaults.string(keys::AUTO_BACKUP_FOLDER)
    }

    pub fn set_auto_backup_folder(&mut self, folder: Option<String>) {
        let current = self.auto_backup_folder();
        let write = folder.clone();
        self.store(
            current,
            folder,
            Setting::AutoBackupFolder,
            |d| match write {
                Some(f) => d.set(keys::AUTO_BACKUP_FOLDER, f),
                None => d.remove(keys::AUTO_BACKUP_FOLDER),
            },
        );
    }

    /// Backups kept; out of `AutoBackup::KEEP_RANGE` (or unset) reads as 10.
    pub fn auto_backup_keep(&self) -> usize {
        self.defaults
            .integer(keys::AUTO_BACKUP_KEEP)
            .and_then(|k| usize::try_from(k).ok())
            .filter(|k| AutoBackup::KEEP_RANGE.contains(k))
            .unwrap_or(10)
    }

    pub fn set_auto_backup_keep(&mut self, keep: usize) {
        self.store(
            self.auto_backup_keep(),
            keep,
            Setting::AutoBackupKeep,
            |d| d.set(keys::AUTO_BACKUP_KEEP, keep as u64),
        );
    }

    pub fn last_auto_backup(&self) -> Option<DateTime<Utc>> {
        self.defaults.date(keys::AUTO_BACKUP_LAST)
    }

    pub fn set_last_auto_backup(&mut self, date: Option<DateTime<Utc>>) {
        self.store(
            self.last_auto_backup(),
            date,
            Setting::LastAutoBackup,
            |d| d.set_date(keys::AUTO_BACKUP_LAST, date),
        );
    }

    // MARK: expansion (Linux)

    /// XKB layout the agent should use (`de(nodeadkeys)`); None = detect from the desktop.
    pub fn keyboard_layout(&self) -> Option<String> {
        self.defaults
            .string(keys::KEYBOARD_LAYOUT)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
    }

    /// Blank clears the override. The agent rereads `settings.json` when it changes.
    pub fn set_keyboard_layout(&mut self, layout: Option<&str>) {
        let new = layout
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let write = new.clone();
        self.store(
            self.keyboard_layout(),
            new,
            Setting::KeyboardLayout,
            |d| match write {
                Some(l) => d.set(keys::KEYBOARD_LAYOUT, l),
                None => d.remove(keys::KEYBOARD_LAYOUT),
            },
        );
    }

    /// App ids (Wayland `app_id` / X11 `WM_CLASS`) the agent treats as terminals, beyond its built-in list.
    pub fn additional_terminals(&self) -> Vec<String> {
        self.defaults
            .string_array(keys::ADDITIONAL_TERMINALS)
            .unwrap_or_default()
    }

    /// Trimmed, blanks and duplicates dropped, order kept.
    pub fn set_additional_terminals(&mut self, ids: &[String]) {
        let mut clean: Vec<String> = Vec::new();
        for id in ids.iter().map(|s| s.trim()).filter(|s| !s.is_empty()) {
            if !clean.iter().any(|c| c == id) {
                clean.push(id.to_owned());
            }
        }
        let write = clean.clone();
        self.store(
            self.additional_terminals(),
            clean,
            Setting::AdditionalTerminals,
            |d| {
                if write.is_empty() {
                    d.remove(keys::ADDITIONAL_TERMINALS)
                } else {
                    d.set(keys::ADDITIONAL_TERMINALS, write)
                }
            },
        );
    }

    /// GTK accelerator (`<Control><Alt>p`) that pauses and resumes expansion; None = no shortcut.
    pub fn pause_shortcut(&self) -> Option<String> {
        self.defaults
            .string(keys::PAUSE_SHORTCUT)
            .filter(|s| is_valid_accelerator(s))
    }

    /// Refuses (returns false, nothing stored) an accelerator without a modifier or key.
    pub fn set_pause_shortcut(&mut self, accelerator: Option<&str>) -> bool {
        let new = accelerator.map(str::trim).filter(|s| !s.is_empty());
        if new.is_some_and(|a| !is_valid_accelerator(a)) {
            return false;
        }
        let new = new.map(str::to_owned);
        let write = new.clone();
        self.store(
            self.pause_shortcut(),
            new,
            Setting::PauseShortcut,
            |d| match write {
                Some(a) => d.set(keys::PAUSE_SHORTCUT, a),
                None => d.remove(keys::PAUSE_SHORTCUT),
            },
        );
        true
    }

    // MARK: open at login (XDG autostart; independent of the agent)

    /// Mirrors the autostart entry as of the last refresh.
    pub fn open_at_login(&self) -> bool {
        self.open_at_login
    }

    pub fn refresh_open_at_login(&mut self) {
        let now = self.autostart.is_enabled();
        if now != self.open_at_login {
            self.open_at_login = now;
            self.changed(Setting::OpenAtLogin);
        }
    }

    /// Writes or removes the autostart entry. Refused under test isolation (never the real login item).
    pub fn set_open_at_login(&mut self, on: bool) -> Result<(), String> {
        if (self.is_test_isolated)() {
            return Err(TEST_ISOLATION_REFUSAL.into());
        }
        let result = self
            .autostart
            .set_enabled(on, &self.executable)
            .map_err(|e| format!("Could not change the autostart entry: {e}"));
        self.refresh_open_at_login();
        result
    }
}

/// `<Modifier>…key`: at least one of Control, Alt, Super, Shift (Shift alone isn't enough: it would type) and a key.
pub fn is_valid_accelerator(a: &str) -> bool {
    let mut rest = a.trim();
    let mut mods: Vec<String> = Vec::new();
    while let Some(stripped) = rest.strip_prefix('<') {
        let Some(end) = stripped.find('>') else {
            return false;
        };
        mods.push(stripped[..end].to_ascii_lowercase());
        rest = &stripped[end + 1..];
    }
    let known = [
        "control", "ctrl", "primary", "alt", "super", "shift", "meta",
    ];
    !rest.is_empty()
        && !rest.contains(['<', '>', ' '])
        && mods.iter().all(|m| known.contains(&m.as_str()))
        && mods.iter().any(|m| m != "shift")
}
