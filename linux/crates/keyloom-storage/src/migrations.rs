//! Schema migrations, identical to macOS (`SnippetStore.migrations`): released schemas are immutable, so these
//! strings must never change; a schema change is a new migration. Restore compares a backup's schema with what these
//! create, so they also have to match the Mac's byte for byte (modulo whitespace) for backups to move between them.

pub(crate) const MIGRATIONS: [&str; 3] = [
    // v1
    r#"CREATE TABLE snippets (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  shortcut TEXT NOT NULL,
  content TEXT NOT NULL,
  description TEXT,
  folder TEXT,
  trigger TEXT NOT NULL DEFAULT 'immediate' CHECK (trigger IN ('immediate','delimiter')),
  enabled INTEGER NOT NULL DEFAULT 1 CHECK (enabled IN (0,1)),
  created_at INTEGER NOT NULL,
  modified_at INTEGER NOT NULL,
  revision INTEGER NOT NULL DEFAULT 1,
  device_id TEXT NOT NULL,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))
) STRICT;
CREATE UNIQUE INDEX snippets_live_shortcut ON snippets(shortcut) WHERE deleted = 0;
CREATE INDEX snippets_live_folder ON snippets(folder) WHERE deleted = 0;
CREATE TABLE meta (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL) STRICT;
INSERT INTO meta (key, value) VALUES ('device_id', lower(hex(randomblob(16))));
"#,
    // v2: folder entities (empty folders, stable ids, one-row renames), templates, counters, variables.
    r#"CREATE TABLE folders (
  id TEXT PRIMARY KEY NOT NULL,
  name TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  modified_at INTEGER NOT NULL,
  revision INTEGER NOT NULL DEFAULT 1,
  device_id TEXT NOT NULL,
  deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1))
) STRICT;
CREATE UNIQUE INDEX folders_live_name ON folders(name COLLATE NOCASE) WHERE deleted = 0;
INSERT INTO folders (id, name, created_at, modified_at, revision, device_id)
  SELECT upper(hex(randomblob(4)) || '-' || hex(randomblob(2)) || '-' || hex(randomblob(2)) || '-' ||
               hex(randomblob(2)) || '-' || hex(randomblob(6))),
         min(trim(folder)), CAST(unixepoch('subsec') * 1000 AS INTEGER), CAST(unixepoch('subsec') * 1000 AS INTEGER), 1,
         (SELECT value FROM meta WHERE key = 'device_id')
  FROM snippets WHERE deleted = 0 AND folder IS NOT NULL AND trim(folder) != ''
  GROUP BY trim(folder) COLLATE NOCASE;
ALTER TABLE snippets ADD COLUMN folder_id TEXT;
ALTER TABLE snippets ADD COLUMN is_template INTEGER NOT NULL DEFAULT 0 CHECK (is_template IN (0,1));
UPDATE snippets SET folder_id = (SELECT f.id FROM folders f WHERE f.name = trim(snippets.folder) COLLATE NOCASE)
  WHERE deleted = 0 AND folder IS NOT NULL AND trim(folder) != '';
UPDATE snippets SET folder = NULL;
DROP INDEX snippets_live_folder;
CREATE INDEX snippets_live_folder_id ON snippets(folder_id) WHERE deleted = 0;
CREATE TABLE counters (name TEXT PRIMARY KEY NOT NULL, value INTEGER NOT NULL, modified_at INTEGER NOT NULL) STRICT;
CREATE TABLE variables (name TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL, modified_at INTEGER NOT NULL) STRICT;
"#,
    // v3: app exclusions, variable flags + revisions/tombstones (sync), and the sync journal and bookkeeping.
    // `sync_log` is written only by triggers, which stay silent while a `meta.sync_applying` row exists. Sensitive
    // variables are never journaled. Existing rows are seeded into the log (folders first). Counters never sync.
    r#"CREATE TABLE excluded_apps (bundle_id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, added_at INTEGER NOT NULL) STRICT;
ALTER TABLE variables ADD COLUMN synced INTEGER NOT NULL DEFAULT 0 CHECK (synced IN (0,1));
ALTER TABLE variables ADD COLUMN sensitive INTEGER NOT NULL DEFAULT 0 CHECK (sensitive IN (0,1));
ALTER TABLE variables ADD COLUMN revision INTEGER NOT NULL DEFAULT 1;
ALTER TABLE variables ADD COLUMN device_id TEXT NOT NULL DEFAULT '';
ALTER TABLE variables ADD COLUMN deleted INTEGER NOT NULL DEFAULT 0 CHECK (deleted IN (0,1));
UPDATE variables SET device_id = (SELECT value FROM meta WHERE key = 'device_id');
CREATE TABLE sync_log (seq INTEGER PRIMARY KEY AUTOINCREMENT, kind TEXT NOT NULL, record_id TEXT NOT NULL,
  revision INTEGER NOT NULL, at INTEGER NOT NULL) STRICT;
CREATE TABLE sync_state (kind TEXT NOT NULL, record_id TEXT NOT NULL, synced_revision INTEGER NOT NULL, synced_hash TEXT NOT NULL,
  PRIMARY KEY (kind, record_id)) STRICT;
CREATE TABLE sync_peers (device_id TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL, last_sequence INTEGER NOT NULL DEFAULT 0,
  last_seen INTEGER, removed INTEGER NOT NULL DEFAULT 0 CHECK (removed IN (0,1))) STRICT;
CREATE TABLE sync_conflicts (id TEXT PRIMARY KEY NOT NULL, kind TEXT NOT NULL, record_id TEXT NOT NULL, local_json TEXT,
  remote_json TEXT, remote_revision INTEGER NOT NULL, remote_hash TEXT NOT NULL, detected_at INTEGER NOT NULL,
  resolved INTEGER NOT NULL DEFAULT 0 CHECK (resolved IN (0,1))) STRICT;
CREATE INDEX sync_conflicts_record ON sync_conflicts(kind, record_id);
CREATE TRIGGER snippets_sync_insert AFTER INSERT ON snippets
  WHEN NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('snippet', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER snippets_sync_update AFTER UPDATE ON snippets
  WHEN NEW.revision IS NOT OLD.revision AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('snippet', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER folders_sync_insert AFTER INSERT ON folders
  WHEN NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('folder', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER folders_sync_update AFTER UPDATE ON folders
  WHEN NEW.revision IS NOT OLD.revision AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('folder', NEW.id, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER variables_sync_insert AFTER INSERT ON variables
  WHEN NEW.synced = 1 AND NEW.sensitive = 0 AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('variable', NEW.name, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER variables_sync_update AFTER UPDATE ON variables
  WHEN NEW.synced = 1 AND NEW.sensitive = 0 AND (NEW.revision IS NOT OLD.revision OR OLD.synced = 0 OR OLD.sensitive = 1)
    AND NOT EXISTS (SELECT 1 FROM meta WHERE key = 'sync_applying')
  BEGIN INSERT INTO sync_log (kind, record_id, revision, at)
    VALUES ('variable', NEW.name, NEW.revision, CAST(unixepoch('subsec') * 1000 AS INTEGER)); END;
CREATE TRIGGER snippets_erase_conflicts AFTER UPDATE OF deleted ON snippets WHEN NEW.deleted = 1
  BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'snippet' AND record_id = NEW.id; END;
CREATE TRIGGER folders_erase_conflicts AFTER UPDATE OF deleted ON folders WHEN NEW.deleted = 1
  BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'folder' AND record_id = NEW.id; END;
CREATE TRIGGER variables_erase_conflicts AFTER UPDATE OF deleted ON variables WHEN NEW.deleted = 1
  BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'variable' AND record_id = NEW.name; END;
CREATE TRIGGER variables_erase_conflicts_on_delete AFTER DELETE ON variables
  BEGIN UPDATE sync_conflicts SET local_json = NULL, remote_json = NULL, resolved = 1 WHERE kind = 'variable' AND record_id = OLD.name; END;
INSERT INTO sync_log (kind, record_id, revision, at)
  SELECT 'folder', id, revision, CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM folders ORDER BY rowid;
INSERT INTO sync_log (kind, record_id, revision, at)
  SELECT 'snippet', id, revision, CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM snippets ORDER BY rowid;
"#,
];
