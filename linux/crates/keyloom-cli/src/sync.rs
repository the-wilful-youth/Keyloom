//! `keyloom sync …`: drives keyloom-sync from the CLI (port of `KeyloomCLI/SyncCommands.swift`). Settings live next
//! to the database in sync.json (0600): the folder, whether sync is on and the last run's outcome. The keyring lives
//! in the Secret Service (or the secrets file without one); the group's key file, locked with the sync password, lives
//! in the sync folder. Sign-in sync (Google Drive, OneDrive) is refused here: the app runs it.

use std::io::{BufRead, IsTerminal, Read, Write};
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use keyloom_core::{Paths, isolation};
use keyloom_storage::{ChangeNotification, OpenMode, SnippetStore};
use keyloom_sync::{
    FolderTransport, InMemoryKeyStore, SyncConflict, SyncConflictResolution, SyncEngine, SyncError,
    SyncKeyFileStorage, SyncKeyStore, SyncLimits, SyncPassword, SyncRunResult, SyncSettings,
    SyncTransport,
};

use crate::args::{Args, count, lower_id, pad};
use crate::commands::{absolute, open_store};
use crate::{CliResult, ExitCode, Failure};

impl From<SyncError> for Failure {
    fn from(e: SyncError) -> Self {
        sync_failure(&e)
    }
}

pub fn sync_failure(e: &SyncError) -> Failure {
    use SyncError::*;
    match e {
        NoKeys | KeyIdCollision(_) | WrongPassword | PasswordTooShort(_) | PasswordRequired
        | PasswordNotSet => Failure::new(ExitCode::Invalid, e.to_string()),
        Database(m) => Failure::new(ExitCode::Storage, format!("database error: {m}")),
        _ => Failure::new(ExitCode::Error, e.to_string()),
    }
}

fn load_settings(store: &SnippetStore) -> CliResult<Option<SyncSettings>> {
    SyncSettings::load(store.path()).map_err(|_| {
        Failure::new(
            ExitCode::Error,
            format!(
                "{} is unreadable; fix or delete it and run `keyloom sync setup` again",
                SyncSettings::path_for_store(store.path()).display()
            ),
        )
    })
}

fn save_settings(settings: &SyncSettings, store: &SnippetStore) -> CliResult {
    settings
        .save(store.path())
        .map_err(|e| Failure::new(ExitCode::Error, format!("cannot save sync settings: {e}")))
}

/// Debug builds only: `KEYLOOM_SYNC_KEYSTORE=file:/path` keeps the keyring in a 0600 file instead of the Secret
/// Service, so scripts/test-cli.sh never touches the real one. Release builds ignore the variable.
fn file_override() -> Option<String> {
    if !cfg!(debug_assertions) {
        return None;
    }
    std::env::var("KEYLOOM_SYNC_KEYSTORE")
        .ok()
        .and_then(|v| v.strip_prefix("file:").map(String::from))
}

/// Under test isolation the real keyring is never read, overwritten or deleted.
fn key_store() -> Arc<dyn SyncKeyStore> {
    let file = file_override();
    match isolation::sync_key_store(file.is_some(), crate::agent::isolated()) {
        isolation::SyncKeyStoreKind::File => match file {
            Some(f) => Arc::new(keyloom_sync::FileKeyStore::new(f)),
            None => Arc::new(InMemoryKeyStore::new(None)), // unreachable: File needs an override
        },
        isolation::SyncKeyStoreKind::Memory => Arc::new(InMemoryKeyStore::new(None)),
        isolation::SyncKeyStoreKind::SecretService => {
            Arc::from(keyloom_sync::system_key_store(&Paths::resolve()).0)
        }
    }
}

/// Never from an argument (shell history, process list): a prompt on the terminal, else one line on standard input.
fn read_password(prompt: &str, confirm: bool) -> CliResult<String> {
    if !std::io::stdin().is_terminal() {
        return password_from_line(&mut std::io::stdin().lock());
    }
    let password = tty::ask(prompt);
    if password.is_empty() {
        return Err(Failure::new(ExitCode::Usage, "no sync password entered"));
    }
    if confirm && tty::ask("Confirm password: ") != password {
        return Err(Failure::new(ExitCode::Usage, "the passwords don't match"));
    }
    Ok(password)
}

/// Swift's `readLine()`: one line without its line end; nothing or an empty line is no password.
fn password_from_line(input: &mut impl BufRead) -> CliResult<String> {
    let mut line = String::new();
    let _ = input.read_line(&mut line);
    let line = line
        .strip_suffix('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .unwrap_or(&line)
        .to_string();
    if line.is_empty() {
        return Err(Failure::new(
            ExitCode::Usage,
            "no sync password on standard input",
        ));
    }
    Ok(line)
}

/// `readpassphrase(…, RPP_REQUIRE_TTY)`: prompt on and read from /dev/tty with echo off; "" if there is no terminal.
mod tty {
    use super::*;
    use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};

    /// readpassphrase's buffer: longer input is cut.
    const MAX_BYTES: usize = 1023;

    pub fn ask(prompt: &str) -> String {
        let Ok(mut tty) = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
        else {
            return String::new();
        };
        let Ok(saved) = tcgetattr(&tty) else {
            return String::new();
        };
        let mut quiet = saved.clone();
        quiet.local_modes.remove(LocalModes::ECHO);
        // shortcut: a signal (Ctrl-C) while prompting leaves echo off until `reset`; readpassphrase restores it.
        // Install a handler if users report it.
        if tcsetattr(&tty, OptionalActions::Flush, &quiet).is_err() {
            return String::new();
        }
        let _ = tty.write_all(prompt.as_bytes());
        let _ = tty.flush();
        let mut bytes = Vec::new();
        let mut byte = [0u8; 1];
        while let Ok(1) = tty.read(&mut byte) {
            if byte[0] == b'\n' || byte[0] == b'\r' {
                break;
            }
            if bytes.len() < MAX_BYTES {
                bytes.push(byte[0]);
            }
        }
        let _ = tcsetattr(&tty, OptionalActions::Flush, &saved);
        let _ = tty.write_all(b"\n");
        String::from_utf8(bytes).unwrap_or_else(|e| {
            let mut b = e.into_bytes();
            b.fill(0);
            String::new()
        })
    }
}

fn folder_path(path: &str) -> CliResult<String> {
    if !Path::new(path).is_dir() {
        return Err(Failure::new(
            ExitCode::NotFound,
            format!("sync folder {path} doesn't exist or isn't a folder"),
        ));
    }
    Ok(absolute(Path::new(path)).to_string_lossy().into_owned())
}

fn folder_transport(config: &SyncSettings) -> CliResult<FolderTransport> {
    // Sign-in sync needs the app's network code and account sign-in; the CLI has neither.
    if let Some(provider) = &config.provider {
        return Err(Failure::new(
            ExitCode::Invalid,
            format!(
                "this computer syncs through {}; the Keyloom app runs that sync",
                if provider == "oneDrive" {
                    "OneDrive"
                } else {
                    "Google Drive"
                }
            ),
        ));
    }
    Ok(FolderTransport::new(folder_path(&config.folder)?))
}

fn engine(
    store: &Rc<SnippetStore>,
    config: &SyncSettings,
) -> CliResult<SyncEngine<Rc<SnippetStore>>> {
    let transport = folder_transport(config)?;
    let name = store
        .sync_device_name()?
        .unwrap_or_else(default_device_name);
    Ok(SyncEngine::new(
        store.clone(),
        Arc::new(transport),
        key_store(),
        &name,
        SyncLimits::default(),
    ))
}

fn enabled_config(store: &SnippetStore) -> CliResult<SyncSettings> {
    match load_settings(store)? {
        Some(c) if c.enabled => Ok(c),
        _ => Err(Failure::new(
            ExitCode::Error,
            "sync isn't set up; run `keyloom sync setup FOLDER` or `keyloom sync join FOLDER`",
        )),
    }
}

/// The host name (macOS: the computer's name in Sharing settings).
fn default_device_name() -> String {
    let uname = rustix::system::uname();
    let name = uname.nodename().to_string_lossy().trim().to_string();
    if name.is_empty() {
        "Linux".into()
    } else {
        name
    }
}

fn conflict_ref(reference: &str, store: &SnippetStore) -> CliResult<SyncConflict> {
    let prefix = reference.to_lowercase();
    let mut hits: Vec<SyncConflict> = store
        .conflicts()?
        .into_iter()
        .filter(|c| lower_id(&c.id).starts_with(&prefix))
        .collect();
    if count(reference) < 4 || hits.is_empty() {
        return Err(Failure::new(
            ExitCode::NotFound,
            format!("no conflict {reference}"),
        ));
    }
    if hits.len() != 1 {
        return Err(Failure::new(
            ExitCode::Usage,
            format!("conflict id {reference} is ambiguous"),
        ));
    }
    Ok(hits.remove(0))
}

fn iso(d: &chrono::DateTime<chrono::Utc>) -> String {
    keyloom_core::model::iso8601::format(d)
}

fn add_run(total: &mut SyncRunResult, r: SyncRunResult) {
    total.pushed_bundles += r.pushed_bundles;
    total.pushed_records += r.pushed_records;
    total.applied += r.applied;
    total.unchanged += r.unchanged;
    total.ignored += r.ignored;
    total.conflicts.extend(r.conflicts);
    total.issues.extend(r.issues);
    total.has_more = r.has_more;
}

const USAGE: &str = "usage: keyloom sync status | setup FOLDER | join FOLDER | now | conflicts | resolve ID keep-local|keep-remote|keep-both | devices | remove-device ID | change-password | unlock | disable [--forget-key]\nThe sync password is read from a prompt, or one line on standard input.";

pub fn sync(raw: &[String]) -> CliResult {
    let Some(action) = raw.first().map(String::as_str) else {
        return Err(Failure::new(ExitCode::Usage, USAGE));
    };
    let a = Args::parse_with(&raw[1..], &["name"], &["forget-key"], &[])?;
    let p = &a.positional;
    let read_only = matches!(action, "status" | "devices" | "conflicts");
    if action == "status" && !SnippetStore::default_path().exists() {
        say!("sync:       not set up (no database yet)");
        return Ok(());
    }
    let store = Rc::new(open_store(if read_only {
        OpenMode::ReadOnly
    } else {
        OpenMode::ReadWrite
    })?);
    match (action, p.len()) {
        ("status", 0) => {
            let config = load_settings(&store)?;
            say!(
                "sync:       {}",
                match &config {
                    Some(c) if c.enabled => "on",
                    None => "not set up",
                    Some(_) => "off",
                }
            );
            if let Some(c) = &config {
                match &c.provider {
                    None => say!("folder:     {}", c.folder),
                    Some(provider) => say!(
                        "provider:   {provider} ({})",
                        c.account.as_deref().unwrap_or("signed in")
                    ),
                }
            }
            say!(
                "device:     {} ({})",
                store.sync_device_name()?.unwrap_or_else(|| "-".into()),
                store.sync_device_id()
            );
            if let Some(c) = &config {
                say!(
                    "last run:   {}{}",
                    c.last_attempt.as_ref().map_or("never".into(), iso),
                    c.last_error
                        .as_ref()
                        .map(|e| format!(" — {e}"))
                        .unwrap_or_default()
                );
                say!(
                    "last ok:    {}",
                    c.last_success.as_ref().map_or("never".into(), iso)
                );
            }
            say!("conflicts:  {}", store.conflicts()?.len());
            let keyring = key_store().load()?;
            say!(
                "password:   {}",
                match keyring {
                    Some(k) if k.has_password() => "set",
                    Some(_) => "not set (run `keyloom sync change-password`)",
                    None => "not set up on this computer",
                }
            );
        }
        ("setup" | "join", 1) => {
            if let Some(c) = load_settings(&store)?.filter(|c| c.enabled) {
                return Err(Failure::new(
                    ExitCode::Invalid,
                    format!(
                        "sync is already on ({}); run `keyloom sync disable` first",
                        c.location()
                    ),
                ));
            }
            let folder = folder_path(&p[0])?;
            let transport = FolderTransport::new(&folder);
            if action == "join"
                && transport.read_key_file()?.is_none()
                && transport.device_ids()?.is_empty()
            {
                return Err(Failure::new(
                    ExitCode::NotFound,
                    format!("no sync group in {folder} yet; run `keyloom sync setup` there first"),
                ));
            }
            let keys = key_store();
            let password = read_password(
                if action == "setup" {
                    "New sync password: "
                } else {
                    "Sync password: "
                },
                action == "setup",
            )?;
            // setup in a folder that already has a group joins it with the password.
            let (keyring, joined) = SyncPassword::connect(
                &transport,
                keys.load()?.as_ref(),
                &password,
                SyncPassword::DEFAULT_ITERATIONS,
            )?;
            keys.save(&keyring)?;
            if let Some(n) = a.option("name") {
                store.set_sync_device_name(n)?;
            } else if store.sync_device_name()?.is_none() {
                store.set_sync_device_name(&default_device_name())?;
            }
            save_settings(&SyncSettings::new(folder.clone(), true), &store)?;
            say!(
                "sync {} with folder {folder} as {}",
                if joined { "joined" } else { "set up" },
                store
                    .sync_device_name()?
                    .unwrap_or_else(default_device_name)
            );
            say!(
                "Run `keyloom sync now` to sync.{}",
                if joined {
                    ""
                } else {
                    " On your other devices, join with the same folder and password."
                }
            );
        }
        ("now", 0) => {
            let mut config = enabled_config(&store)?;
            let e = engine(&store, &config)?;
            let mut runs = 0;
            let mut total: Option<SyncRunResult> = None;
            let outcome = loop {
                match e.sync_once() {
                    Ok(r) => {
                        runs += 1;
                        match &mut total {
                            None => total = Some(r),
                            Some(t) => add_run(t, r),
                        }
                        let more = total.as_ref().is_some_and(|t| t.has_more);
                        if !more || runs >= 50 {
                            break Ok(());
                        }
                    }
                    Err(err) => break Err(err),
                }
            };
            config.last_attempt = Some(chrono::Utc::now());
            let total = match outcome {
                Ok(()) => total.unwrap_or_default(),
                Err(err) => {
                    config.last_error = Some(err.to_string());
                    let _ = save_settings(&config, &store);
                    return Err(err.into());
                }
            };
            config.last_error = total.issues.first().map(|i| i.error.to_string());
            if total.issues.is_empty() {
                config.last_success = Some(chrono::Utc::now());
            }
            let _ = save_settings(&config, &store);
            if total.applied > 0 {
                ChangeNotification::post();
            }
            say!(
                "pushed {} change(s) in {} bundle(s); applied {}, unchanged {}, ignored {}",
                total.pushed_records,
                total.pushed_bundles,
                total.applied,
                total.unchanged,
                total.ignored
            );
            if !total.conflicts.is_empty() {
                say!(
                    "{} new conflict(s); see `keyloom sync conflicts`",
                    total.conflicts.len()
                );
            }
            if total.has_more {
                say!("more changes are waiting; run `keyloom sync now` again");
            }
            for i in &total.issues {
                eprintln!(
                    "issue: {}{}",
                    i.device_id
                        .as_ref()
                        .map(|d| format!("{d}: "))
                        .unwrap_or_default(),
                    i.error
                );
            }
            if !total.issues.is_empty() {
                return Err(Failure::new(
                    ExitCode::Error,
                    format!("{} issue(s) during sync", total.issues.len()),
                ));
            }
        }
        ("conflicts", 0) => {
            let all = store.conflicts()?;
            if all.is_empty() {
                say!("(no conflicts)");
            }
            for c in all {
                let local = c.local.as_ref().map_or("no local copy".to_string(), |l| {
                    format!(
                        "local rev {}{}",
                        l.revision,
                        if l.deleted { " (deleted)" } else { "" }
                    )
                });
                say!(
                    "{}  {}  {}  {local} vs remote rev {}{} from {}  {}",
                    &lower_id(&c.id)[..8],
                    pad(c.kind.as_str(), 8),
                    c.record_id,
                    c.remote.revision,
                    if c.remote.deleted { " (deleted)" } else { "" },
                    c.remote.device_id,
                    iso(&c.detected_at)
                );
            }
        }
        ("resolve", 2) => {
            let r = match p[1].as_str() {
                "keep-local" => SyncConflictResolution::KeepLocal,
                "keep-remote" => SyncConflictResolution::KeepRemote,
                "keep-both" => SyncConflictResolution::KeepBoth,
                _ => {
                    return Err(Failure::new(
                        ExitCode::Usage,
                        "resolution must be keep-local, keep-remote or keep-both",
                    ));
                }
            };
            let c = conflict_ref(&p[0], &store)?;
            store.resolve_conflict(&c.id, r)?;
            ChangeNotification::post();
            say!("resolved conflict {} ({})", &lower_id(&c.id)[..8], p[1]);
        }
        ("devices", 0) => {
            say!(
                "{}  {} (this computer)",
                pad(store.sync_device_id(), 36),
                store.sync_device_name()?.unwrap_or_else(|| "-".into())
            );
            for peer in store.peers()? {
                say!(
                    "{}  {}  seq {}  seen {}{}",
                    pad(&peer.device_id, 36),
                    peer.name,
                    peer.last_sequence,
                    peer.last_seen.as_ref().map_or("never".into(), iso),
                    if peer.removed { "  [removed]" } else { "" }
                );
            }
        }
        ("remove-device", 1) => {
            let config = enabled_config(&store)?;
            if p[0] == store.sync_device_id() {
                return Err(Failure::new(
                    ExitCode::Usage,
                    "can't remove this computer; use `keyloom sync disable`",
                ));
            }
            if !store.peers()?.iter().any(|peer| peer.device_id == p[0]) {
                return Err(Failure::new(
                    ExitCode::NotFound,
                    format!("no device {} (see `keyloom sync devices`)", p[0]),
                ));
            }
            if !key_store().load()?.is_some_and(|k| k.has_password()) {
                return Err(Failure::new(
                    ExitCode::Invalid,
                    "set a sync password first: `keyloom sync change-password`",
                ));
            }
            engine(&store, &config)?.remove_device(&p[0])?;
            say!(
                "removed {}; now run `keyloom sync change-password` so it can't read new changes",
                p[0]
            );
        }
        ("change-password", 0) => {
            let transport = folder_transport(&enabled_config(&store)?)?;
            let keys = key_store();
            let keyring = keys.load()?.ok_or(SyncError::NoKeys)?;
            let password = read_password("New sync password: ", true)?;
            keys.save(&SyncPassword::change(
                &transport,
                &keyring,
                &password,
                SyncPassword::DEFAULT_ITERATIONS,
            )?)?;
            say!(
                "sync password changed; your other devices ask for it once (`keyloom sync unlock`)"
            );
        }
        ("unlock", 0) => {
            let transport = folder_transport(&enabled_config(&store)?)?;
            let keys = key_store();
            let existing = keys.load()?;
            let password = read_password("Sync password: ", false)?;
            keys.save(&SyncPassword::unlock(
                &transport,
                existing.as_ref(),
                &password,
            )?)?;
            say!("unlocked; run `keyloom sync now` to sync");
        }
        ("disable", 0) => {
            let Some(mut c) = load_settings(&store)? else {
                return Err(Failure::new(ExitCode::Error, "sync isn't set up"));
            };
            c.enabled = false;
            save_settings(&c, &store)?;
            let forget = a.flag("forget-key");
            if forget {
                key_store().delete()?;
            }
            say!(
                "sync is off; your snippets stay on this computer{}",
                if forget {
                    " and the sync key was removed"
                } else {
                    ""
                }
            );
        }
        _ => return Err(Failure::new(ExitCode::Usage, USAGE)),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_errors_map_like_the_mac_cli() {
        for e in [
            SyncError::NoKeys,
            SyncError::KeyIdCollision(3),
            SyncError::WrongPassword,
            SyncError::PasswordTooShort(10),
            SyncError::PasswordRequired,
            SyncError::PasswordNotSet,
        ] {
            assert_eq!(sync_failure(&e).code, ExitCode::Invalid, "{e:?}");
        }
        let db = sync_failure(&SyncError::Database("locked".into()));
        assert_eq!(
            (db.code, db.message.as_str()),
            (ExitCode::Storage, "database error: locked")
        );
        let t = sync_failure(&SyncError::Transport("gone".into()));
        assert_eq!(
            (t.code, t.message.as_str()),
            (ExitCode::Error, "Sync folder error: gone.")
        );
    }

    #[test]
    fn password_is_one_line_without_its_line_end() {
        let read = |s: &str| password_from_line(&mut std::io::Cursor::new(s.as_bytes().to_vec()));
        assert_eq!(
            read("correct horse battery\nsecond line\n").unwrap(),
            "correct horse battery"
        );
        assert_eq!(read("crlf password\r\n").unwrap(), "crlf password");
        assert_eq!(read("no newline").unwrap(), "no newline");
        for empty in ["", "\n"] {
            let e = read(empty).unwrap_err();
            assert_eq!(
                (e.code, e.message.as_str()),
                (ExitCode::Usage, "no sync password on standard input")
            );
        }
    }

    #[test]
    fn provider_sync_is_refused() {
        let mut s = SyncSettings::new("", true);
        s.provider = Some("oneDrive".into());
        let e = folder_transport(&s).err().unwrap();
        assert_eq!(e.code, ExitCode::Invalid);
        assert_eq!(
            e.message,
            "this computer syncs through OneDrive; the Keyloom app runs that sync"
        );
        s.provider = Some("googleDrive".into());
        assert!(
            folder_transport(&s)
                .err()
                .unwrap()
                .message
                .contains("Google Drive")
        );
    }

    #[test]
    fn missing_folder_is_not_found() {
        let e = folder_path("/nonexistent/keyloom-sync-test").unwrap_err();
        assert_eq!(e.code, ExitCode::NotFound);
        let dir = tempfile::tempdir().unwrap();
        assert!(Path::new(&folder_path(dir.path().to_str().unwrap()).unwrap()).is_absolute());
    }

    #[test]
    fn device_name_is_never_empty() {
        assert!(!default_device_name().is_empty());
    }

    #[test]
    fn run_totals_add_up() {
        let mut total = SyncRunResult {
            pushed_records: 1,
            applied: 2,
            has_more: true,
            ..Default::default()
        };
        add_run(
            &mut total,
            SyncRunResult {
                pushed_records: 3,
                applied: 1,
                has_more: false,
                conflicts: vec![uuid::Uuid::nil()],
                ..Default::default()
            },
        );
        assert_eq!(
            (
                total.pushed_records,
                total.applied,
                total.has_more,
                total.conflicts.len()
            ),
            (4, 3, false, 1)
        );
    }
}
