//! The main window's view of the database (port of `SnippetLibrary.swift`): sidebar items and counts, sorting, search,
//! folders and writes. Validation, conflicts, filtering and folder rules live in keyloom-core / keyloom-storage; this
//! type only orchestrates them and notifies the agent after each write.
//!
//! Threading: owned by the GTK main loop (not `Send`; derived lists are shared as `Rc`). Every call is synchronous and
//! short (one SQLite statement or transaction). macOS follows changes made elsewhere through a Darwin notification;
//! Linux has none, so the GTK layer watches the database directory (a `gio::FileMonitor` on
//! `store_path().parent()`) and calls [`SnippetLibrary::reload_if_changed`], which compares file stamps and is a no-op
//! for our own writes. Observers registered with [`SnippetLibrary::observe`] run after every reload or close.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

use keyloom_core::filter::{matches_terms, standard_compare};
use keyloom_core::{Folder, ShortcutTable, Snippet, Trigger, ValidationError};
use keyloom_storage::{
    ChangeNotification, DatabaseMaintenanceLock, FileStamp, LockMode, SnippetStore, StoreError,
    StoreOptions,
};
use keyloom_templates::TemplateExample;
use uuid::Uuid;

use crate::user_message::{AppError, UserMessage};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SidebarItem {
    All,
    Enabled,
    Disabled,
    Unfiled,
    Templates,
    Folder(Uuid),
}

impl SidebarItem {
    pub fn includes(&self, s: &Snippet) -> bool {
        match self {
            SidebarItem::All => true,
            SidebarItem::Enabled => s.enabled,
            SidebarItem::Disabled => !s.enabled,
            SidebarItem::Unfiled => s.folder_id.is_none(),
            SidebarItem::Templates => s.is_template,
            SidebarItem::Folder(id) => s.folder_id == Some(*id),
        }
    }

    /// Snippet count for every sidebar item, in one pass. Computed once per library reload, never per render.
    pub fn counts(snippets: &[Snippet]) -> HashMap<SidebarItem, usize> {
        let mut counts = HashMap::from([(SidebarItem::All, snippets.len())]);
        for s in snippets {
            *counts
                .entry(if s.enabled {
                    SidebarItem::Enabled
                } else {
                    SidebarItem::Disabled
                })
                .or_default() += 1;
            if s.is_template {
                *counts.entry(SidebarItem::Templates).or_default() += 1;
            }
            *counts
                .entry(
                    s.folder_id
                        .map_or(SidebarItem::Unfiled, SidebarItem::Folder),
                )
                .or_default() += 1;
        }
        counts
    }
}

/// The list's order. Name and date ties keep the store order; Shortcut A–Z is the store's own order (SQLite BINARY,
/// i.e. code-point order), so the default changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SnippetSort {
    NameAscending,
    NameDescending,
    #[default]
    ShortcutAscending,
    ShortcutDescending,
    RecentlyModified,
    RecentlyCreated,
}

impl SnippetSort {
    pub const ALL: [SnippetSort; 6] = [
        Self::NameAscending,
        Self::NameDescending,
        Self::ShortcutAscending,
        Self::ShortcutDescending,
        Self::RecentlyModified,
        Self::RecentlyCreated,
    ];

    /// The Swift raw value (stored as `library.sort`).
    pub fn raw_value(self) -> &'static str {
        match self {
            Self::NameAscending => "nameAscending",
            Self::NameDescending => "nameDescending",
            Self::ShortcutAscending => "shortcutAscending",
            Self::ShortcutDescending => "shortcutDescending",
            Self::RecentlyModified => "recentlyModified",
            Self::RecentlyCreated => "recentlyCreated",
        }
    }

    pub fn from_raw(raw: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.raw_value() == raw)
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::NameAscending => "Name A–Z",
            Self::NameDescending => "Name Z–A",
            Self::ShortcutAscending => "Shortcut A–Z",
            Self::ShortcutDescending => "Shortcut Z–A",
            Self::RecentlyModified => "Recently Modified",
            Self::RecentlyCreated => "Recently Created",
        }
    }

    fn compare(self, a: &Snippet, b: &Snippet) -> Ordering {
        match self {
            Self::NameAscending => standard_compare(&a.name, &b.name),
            Self::NameDescending => standard_compare(&b.name, &a.name),
            // UTF-8 byte order is code-point order, i.e. SQLite BINARY.
            Self::ShortcutAscending => a.shortcut.as_bytes().cmp(b.shortcut.as_bytes()),
            Self::ShortcutDescending => b.shortcut.as_bytes().cmp(a.shortcut.as_bytes()),
            Self::RecentlyModified => b.modified_at.cmp(&a.modified_at),
            Self::RecentlyCreated => b.created_at.cmp(&a.created_at),
        }
    }

    /// Stable: equal keys keep their input order.
    pub fn sorted(self, snippets: &[Snippet]) -> Vec<Snippet> {
        let mut v = snippets.to_vec();
        v.sort_by(|a, b| self.compare(a, b));
        v
    }
}

/// Lexical normalisation (`URL.standardizedFileURL`): `.` dropped, `..` applied, no symlinks resolved.
fn standardized(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other),
        }
    }
    out
}

/// Store locations a restore or Delete All of this process is replacing or removing right now. Libraries neither read
/// nor reopen them meanwhile (a reopen would recreate the database mid-deletion). Keyed by path, so unrelated stores
/// are unaffected. Process-wide (the macOS type is a main-actor static); thread-safe because jobs release it.
pub struct DataOperationLock;

fn busy_paths() -> &'static Mutex<HashSet<PathBuf>> {
    static PATHS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    PATHS.get_or_init(|| Mutex::new(HashSet::new()))
}

impl DataOperationLock {
    pub fn is_busy(path: &Path) -> bool {
        let path = standardized(path);
        busy_paths()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .any(|p| path.starts_with(p))
    }

    pub fn acquire(path: &Path) -> bool {
        let mut paths = busy_paths().lock().unwrap_or_else(|e| e.into_inner());
        let p = standardized(path);
        if paths.iter().any(|b| p.starts_with(b)) {
            return false;
        }
        paths.insert(p);
        true
    }

    pub fn release(path: &Path) {
        busy_paths()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&standardized(path));
    }

    /// Shared access across processes: refused while another cooperating process (the CLI's restore or repair, or
    /// another Keyloom) maintains this database. Hold the result for the duration of the access.
    pub fn cross_process_access(store: &Path) -> Result<DatabaseMaintenanceLock, AppError> {
        match DatabaseMaintenanceLock::try_acquire_for_database(store, LockMode::Shared)? {
            Some(lock) => Ok(lock),
            None => Err(ValidationError(DatabaseMaintenanceLock::BUSY_MESSAGE.into()).into()),
        }
    }
}

/// "Snippets changed" for the agent, on a helper thread so a slow agent never stalls the UI (bounded at 250 ms anyway).
pub(crate) fn post_change() {
    let _ = std::thread::Builder::new()
        .name("keyloom-change".into())
        .spawn(ChangeNotification::post);
}

#[derive(Clone)]
struct VisibleCache {
    revision: u64,
    sidebar: SidebarItem,
    query: String,
    sort: SnippetSort,
    result: Rc<Vec<Snippet>>,
}

pub struct SnippetLibrary {
    snippets: Vec<Snippet>,
    folders: Vec<Folder>,
    variables: BTreeMap<String, String>,
    /// Counter values as of the last reload (the agent's increments make the database change, which reloads).
    counters: HashMap<String, i64>,
    load_error: Option<String>,
    counts: HashMap<SidebarItem, usize>,
    pub sidebar: SidebarItem,
    pub query: String,
    pub sort: SnippetSort,

    store_path: PathBuf,
    notifies: bool,
    store: Option<SnippetStore>,
    last_stamp: Option<FileStamp>,
    opened_stamp: Option<FileStamp>,
    revision: u64,
    visible_cache: RefCell<Option<VisibleCache>>,
    table_cache: RefCell<Option<(u64, Rc<ShortcutTable>)>>,
    observers: Vec<Box<dyn FnMut()>>,
}

impl std::fmt::Debug for SnippetLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SnippetLibrary")
            .field("store_path", &self.store_path)
            .field("snippets", &self.snippets.len())
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

impl SnippetLibrary {
    /// `notifies: false` in tests: no change notifications are sent to the agent.
    pub fn new(store_path: impl Into<PathBuf>, notifies: bool) -> Self {
        SnippetLibrary {
            snippets: Vec::new(),
            folders: Vec::new(),
            variables: BTreeMap::new(),
            counters: HashMap::new(),
            load_error: None,
            counts: HashMap::new(),
            sidebar: SidebarItem::All,
            query: String::new(),
            sort: SnippetSort::default(),
            store_path: store_path.into(),
            notifies,
            store: None,
            last_stamp: None,
            opened_stamp: None,
            revision: 0,
            visible_cache: RefCell::new(None),
            table_cache: RefCell::new(None),
            observers: Vec::new(),
        }
    }

    /// The real database (`SnippetStore::default_path()`), notifying the agent.
    pub fn standard() -> Self {
        Self::new(SnippetStore::default_path(), true)
    }

    pub fn store_path(&self) -> &Path {
        &self.store_path
    }
    pub fn snippets(&self) -> &[Snippet] {
        &self.snippets
    }
    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }
    pub fn variables(&self) -> &BTreeMap<String, String> {
        &self.variables
    }
    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }
    /// Bumped whenever `snippets` may have changed (reload, close); keys the derived caches.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Runs after every reload and close.
    pub fn observe(&mut self, observer: impl FnMut() + 'static) {
        self.observers.push(Box::new(observer));
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        for o in &mut self.observers {
            o();
        }
    }

    /// The list's snippets, memoised per (revision, sidebar, query, sort): an editor keystroke re-renders without
    /// re-filtering.
    pub fn visible(&self) -> Rc<Vec<Snippet>> {
        if let Some(c) = self.visible_cache.borrow().as_ref() {
            if c.revision == self.revision
                && c.sidebar == self.sidebar
                && c.query == self.query
                && c.sort == self.sort
            {
                return c.result.clone();
            }
        }
        let terms: Vec<&str> = self.query.split_whitespace().collect();
        let filtered: Vec<Snippet> = self
            .snippets
            .iter()
            .filter(|s| self.sidebar.includes(s) && matches_terms(s, &terms))
            .cloned()
            .collect();
        let result = Rc::new(self.sort.sorted(&filtered));
        *self.visible_cache.borrow_mut() = Some(VisibleCache {
            revision: self.revision,
            sidebar: self.sidebar,
            query: self.query.clone(),
            sort: self.sort,
            result: result.clone(),
        });
        result
    }

    /// Shortcut counts for conflict checks and reference lookups, built once per revision.
    pub fn shortcut_table(&self) -> Rc<ShortcutTable> {
        if let Some((rev, t)) = self.table_cache.borrow().as_ref() {
            if *rev == self.revision {
                return t.clone();
            }
        }
        let table = Rc::new(ShortcutTable::from_snippets(&self.snippets));
        *self.table_cache.borrow_mut() = Some((self.revision, table.clone()));
        table
    }

    pub fn count(&self, item: SidebarItem) -> usize {
        self.counts.get(&item).copied().unwrap_or(0)
    }

    pub fn snippet(&self, id: Option<Uuid>) -> Option<&Snippet> {
        let id = id?;
        self.snippets.iter().find(|s| s.id == id)
    }

    pub fn folder(&self, id: Option<Uuid>) -> Option<&Folder> {
        let id = id?;
        self.folders.iter().find(|f| f.id == id)
    }

    /// Window opened: load. (Changes made elsewhere: see the module docs.)
    pub fn open(&mut self) {
        self.reload();
    }

    /// Window closed: drop the connection and the loaded data.
    pub fn close(&mut self) {
        if let Some(mut s) = self.store.take() {
            s.close();
        }
        self.opened_stamp = None;
        self.snippets.clear();
        self.counts.clear();
        self.folders.clear();
        self.variables.clear();
        self.counters.clear();
        self.bump();
    }

    /// The connection, reopened when the file at `store_path` is no longer the one it was opened on (restore, repair,
    /// Delete All), so nothing reads or writes a replaced file. Refused while a restore or deletion is running.
    fn with_store<T>(
        &mut self,
        body: impl FnOnce(&SnippetStore) -> Result<T, StoreError>,
    ) -> Result<T, AppError> {
        if DataOperationLock::is_busy(&self.store_path) {
            return Err(ValidationError(
                "Keyloom is replacing or deleting its data. Try again in a moment.".into(),
            )
            .into());
        }
        let access = DataOperationLock::cross_process_access(&self.store_path)?;
        let same = SnippetStore::file_stamp(&self.store_path)
            .is_some_and(|s| s.is_same_file(self.opened_stamp.as_ref()));
        if !same {
            if let Some(mut open) = self.store.take() {
                open.close();
            }
        }
        if self.store.is_none() {
            // Revalidated under `access` on every use.
            let options = StoreOptions {
                coordinated: false,
                ..StoreOptions::default()
            };
            self.store = Some(SnippetStore::open_with(&self.store_path, options)?);
            self.opened_stamp = SnippetStore::file_stamp(&self.store_path);
        }
        let result = match self.store.as_ref() {
            Some(store) => body(store).map_err(AppError::from),
            None => Err(ValidationError("the database is not open".into()).into()),
        };
        drop(access);
        result
    }

    pub fn reload(&mut self) {
        if DataOperationLock::is_busy(&self.store_path) {
            return; // the end of the operation notifies a change; reload then
        }
        self.last_stamp = SnippetStore::file_stamp(&self.store_path);
        type Loaded = (
            Vec<Snippet>,
            Vec<Folder>,
            BTreeMap<String, String>,
            HashMap<String, i64>,
        );
        let loaded = self.with_store(|store| -> Result<Loaded, StoreError> {
            let snippets = store.all()?;
            let folders = store.folders()?;
            let variables = store.variables()?;
            let counters = store.counters().unwrap_or_default().into_iter().collect();
            Ok((snippets, folders, variables, counters))
        });
        match loaded {
            Ok((snippets, folders, variables, counters)) => {
                self.counts = SidebarItem::counts(&snippets);
                self.snippets = snippets;
                self.folders = folders;
                self.variables = variables;
                self.counters = counters;
                if let SidebarItem::Folder(id) = self.sidebar {
                    if self.folder(Some(id)).is_none() {
                        self.sidebar = SidebarItem::All;
                    }
                }
                self.load_error = None;
            }
            Err(e) => self.load_error = Some(UserMessage::text(e.as_ref())),
        }
        self.bump();
    }

    /// For the directory watch: our own writes change the stamp too, but `reload` already recorded it.
    pub fn reload_if_changed(&mut self) {
        if SnippetStore::file_stamp(&self.store_path) != self.last_stamp {
            self.reload();
        }
    }

    // MARK: writes (each followed by a change notification so the agent reloads)

    pub fn save(&mut self, snippet: &Snippet, is_new: bool) -> Result<Snippet, AppError> {
        let saved = self.with_store(|store| {
            if is_new {
                store.insert(snippet)?;
                Ok(store
                    .find(&snippet.id.hyphenated().to_string().to_uppercase())?
                    .unwrap_or_else(|| snippet.clone()))
            } else {
                store.update(snippet)
            }
        })?;
        self.did_write();
        Ok(saved)
    }

    pub fn delete(&mut self, id: Uuid) -> Result<(), AppError> {
        self.with_store(|s| s.delete(&id))?;
        self.did_write();
        Ok(())
    }

    pub fn set_enabled(&mut self, id: Uuid, enabled: bool) -> Result<(), AppError> {
        let Some(mut s) = self.snippet(Some(id)).cloned() else {
            return Ok(());
        };
        if s.enabled == enabled {
            return Ok(());
        }
        s.enabled = enabled;
        self.with_store(|store| store.update(&s).map(|_| ()))?;
        self.did_write();
        Ok(())
    }

    pub fn create_folder(&mut self, name: &str) -> Result<Folder, AppError> {
        let folder = self.with_store(|s| s.create_folder(name))?;
        self.did_write();
        Ok(folder)
    }

    pub fn rename_folder(&mut self, id: Uuid, name: &str) -> Result<(), AppError> {
        self.with_store(|s| s.rename_folder(&id, name))?;
        self.did_write();
        Ok(())
    }

    /// Deletes the folder; its snippets are kept and become unfiled.
    pub fn delete_folder(&mut self, id: Uuid) -> Result<(), AppError> {
        self.with_store(|s| s.delete_folder(&id))?;
        if self.sidebar == SidebarItem::Folder(id) {
            self.sidebar = SidebarItem::Unfiled;
        }
        self.did_write();
        Ok(())
    }

    pub fn move_snippets(&mut self, ids: &[Uuid], folder_id: Option<Uuid>) -> Result<(), AppError> {
        self.with_store(|s| s.move_snippets(ids, folder_id.as_ref()))?;
        self.did_write();
        Ok(())
    }

    /// Adds a gallery example as a new, disabled template: it never expands until the user enables it.
    pub fn add_example(
        &mut self,
        example: &TemplateExample,
        shortcut: &str,
        folder_id: Option<Uuid>,
    ) -> Result<Snippet, AppError> {
        let mut s = Snippet::new(example.title, shortcut.trim(), example.source);
        s.folder_id = folder_id;
        s.is_template = true;
        s.trigger = Trigger::Immediate;
        s.enabled = false;
        self.save(&s, true)
    }

    /// Would-be next value of a counter (never writes); for previews.
    pub fn peek_counter(&self, name: &str) -> i64 {
        self.counters.get(name).copied().unwrap_or(0) + 1
    }

    /// The loaded counters (for previews built outside the library).
    pub fn counters(&self) -> &HashMap<String, i64> {
        &self.counters
    }

    fn did_write(&mut self) {
        if self.notifies {
            post_change();
        }
        self.reload();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standardized_paths() {
        assert_eq!(
            standardized(Path::new("/a/./b/../c")),
            PathBuf::from("/a/c")
        );
    }

    #[test]
    fn data_operation_lock_covers_children_only_of_its_path() {
        let root = PathBuf::from(format!("/nonexistent-{}/Keyloom", Uuid::new_v4()));
        assert!(DataOperationLock::acquire(&root));
        assert!(!DataOperationLock::acquire(&root));
        assert!(DataOperationLock::is_busy(&root.join("keyloom.db")));
        assert!(!DataOperationLock::is_busy(Path::new(
            "/nonexistent-other/keyloom.db"
        )));
        assert!(!DataOperationLock::is_busy(
            &root.with_file_name("Keyloom2")
        ));
        DataOperationLock::release(&root);
        assert!(!DataOperationLock::is_busy(&root.join("keyloom.db")));
    }

    #[test]
    fn sort_raw_values_round_trip() {
        for s in SnippetSort::ALL {
            assert_eq!(SnippetSort::from_raw(s.raw_value()), Some(s));
        }
        assert_eq!(SnippetSort::from_raw("nope"), None);
    }
}
