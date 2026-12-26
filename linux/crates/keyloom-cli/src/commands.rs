//! Snippet, folder, variable, counter, template, import/export, backup/restore, status, doctor and reload commands
//! (port of the commands in `KeyloomCLI/main.swift`).

use std::collections::{BTreeMap, HashSet};
use std::io::{IsTerminal, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use keyloom_core::{Folder, Snippet, SnippetArchive, rules};
use keyloom_migration::{DelimitedText, ImportFormat, ImportLimits, Importer};
use keyloom_storage::{
    ChangeNotification, DatabaseMaintenanceLock, LockMode, OpenMode, OwnerOnlyFile, SnippetStore,
    StoreError,
};
use keyloom_templates::TemplateCompiler;

use crate::agent;
use crate::args::{
    Args, count, decode_escapes, lower_id, pad, preview, short_id, table, trigger, trigger_name,
};
use crate::{CliResult, ExitCode, Failure, store_failure};

fn usage(message: impl Into<String>) -> Failure {
    Failure::new(ExitCode::Usage, message)
}

// MARK: helpers

fn read_stdin() -> CliResult<String> {
    let mut data = Vec::new();
    std::io::stdin()
        .read_to_end(&mut data)
        .map_err(|e| Failure::new(ExitCode::Error, format!("cannot read standard input: {e}")))?;
    String::from_utf8(data)
        .map_err(|_| Failure::new(ExitCode::Invalid, "standard input is not UTF-8"))
}

fn read_text_file(path: &str) -> CliResult<String> {
    std::fs::read_to_string(path)
        .map_err(|e| Failure::new(ExitCode::Error, format!("cannot read {path}: {e}")))
}

fn read_content(a: &Args) -> CliResult<Option<String>> {
    if let Some(path) = a.option("content-file") {
        if a.option("content").is_some() {
            return Err(usage("use either --content or --content-file"));
        }
        return read_text_file(path).map(Some);
    }
    match a.option("content") {
        None => Ok(None),
        Some("-") => read_stdin().map(Some),
        Some(c) => Ok(Some(decode_escapes(c))),
    }
}

/// The exclusive maintenance lock for `restore` and `doctor --repair`, held by the caller until it is dropped.
/// Ordinary writes hold the shared lock through their read-write store. Neither waits.
fn exclusive_database_access() -> CliResult<DatabaseMaintenanceLock> {
    DatabaseMaintenanceLock::try_acquire_for_database(&SnippetStore::default_path(), LockMode::Exclusive)?
        .ok_or_else(|| {
            Failure::new(
                ExitCode::Storage,
                "another Keyloom process is using the database (a keyloom command, the agent, or Keyloom itself); \
                 try again when it has finished",
            )
        })
}

/// Commands that only read use `ReadOnly`: the file is never created, migrated or written. Writes migrate in place,
/// keeping the original as `.before-v<N>-<time>`.
pub fn open_store(mode: OpenMode) -> CliResult<SnippetStore> {
    let store = SnippetStore::open_mode(SnippetStore::default_path(), mode)?;
    if let Some(kept) = store.kept_before_migration() {
        eprintln!(
            "note: upgraded the database to schema v{}; the original is kept at {}",
            SnippetStore::SCHEMA_VERSION,
            kept.display()
        );
    }
    Ok(store)
}

/// Subcommands named `list` only read.
fn list_mode(raw: &[String]) -> OpenMode {
    if raw.first().map(String::as_str) == Some("list") {
        OpenMode::ReadOnly
    } else {
        OpenMode::ReadWrite
    }
}

/// Shortcut, full id, or unique id prefix (≥ 4 characters, as printed by `list`).
pub fn resolve(reference: &str, store: &SnippetStore) -> CliResult<Snippet> {
    if let Some(s) = store.find(reference)? {
        return Ok(s);
    }
    if count(reference) >= 4 && reference.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
        let prefix = reference.to_lowercase();
        let hits: Vec<Snippet> = store
            .all()?
            .into_iter()
            .filter(|s| lower_id(&s.id).starts_with(&prefix))
            .collect();
        match hits.len() {
            1 => return Ok(hits.into_iter().next().expect("one hit")),
            0 => {}
            n => {
                return Err(usage(format!(
                    "id prefix {reference} is ambiguous ({n} matches)"
                )));
            }
        }
    }
    Err(Failure::new(
        ExitCode::NotFound,
        format!("no snippet {reference}"),
    ))
}

fn changed(what: &str) {
    ChangeNotification::post();
    say!("{what}");
}

fn file_size(path: &Path) -> u64 {
    std::fs::metadata(path).map(|m| m.len()).unwrap_or(0)
}

/// Exports hold every snippet in clear text: created 0600 from the first byte, then renamed into place.
fn write_owner_only(data: &[u8], path: &str) -> CliResult {
    OwnerOnlyFile::write(data, Path::new(path))
        .map_err(|e| Failure::new(ExitCode::Error, format!("cannot write {path}: {e}")))
}

fn iso(d: &chrono::DateTime<chrono::Utc>) -> String {
    keyloom_core::model::iso8601::format(d)
}

// MARK: snippets

pub fn add(raw: &[String]) -> CliResult {
    let a = Args::parse_with(
        raw,
        &[
            "shortcut",
            "content",
            "content-file",
            "name",
            "description",
            "folder",
            "trigger",
        ],
        &["disabled", "template"],
        &[],
    )?;
    a.no_positional()?;
    let shortcut = a
        .option("shortcut")
        .ok_or_else(|| usage("--shortcut is required"))?;
    let content = read_content(&a)?
        .ok_or_else(|| usage("--content, --content-file or --content - is required"))?;
    let mut s = Snippet::new(a.option("name").unwrap_or(shortcut), shortcut, content);
    s.description = a.option("description").map(String::from);
    s.folder = a.option("folder").map(String::from);
    s.is_template = a.flag("template");
    s.trigger = trigger(&a)?.unwrap_or_default();
    s.enabled = !a.flag("disabled");
    let store = open_store(OpenMode::ReadWrite)?;
    store.insert(&s)?;
    changed(&format!("added {} ({})", s.shortcut, short_id(&s)));
    Ok(())
}

pub fn list(raw: &[String]) -> CliResult {
    let a = Args::parse(raw, &["folder"])?;
    a.no_positional()?;
    let store = open_store(OpenMode::ReadOnly)?;
    let rows = match a.option("folder") {
        Some(f) => store.all_in_folder(f)?,
        None => store.all()?,
    };
    say!("{}", table(&rows));
    Ok(())
}

pub fn show(raw: &[String]) -> CliResult {
    let reference = Args::parse(raw, &[])?.one("snippet reference")?;
    let s = resolve(&reference, &open_store(OpenMode::ReadOnly)?)?;
    say!(
        "id:          {}\nshortcut:    {}\nname:        {}\ntrigger:     {}\ntype:        {}\nenabled:     {}\n\
         folder:      {}\ndescription: {}\ncreated:     {}\nmodified:    {}\nrevision:    {}\n\
         content ({} characters):\n{}",
        lower_id(&s.id),
        s.shortcut,
        s.name,
        trigger_name(s.trigger),
        if s.is_template {
            "template"
        } else {
            "plain text"
        },
        if s.enabled { "yes" } else { "no" },
        s.folder.as_deref().unwrap_or("-"),
        s.description.as_deref().unwrap_or("-"),
        iso(&s.created_at),
        iso(&s.modified_at),
        s.revision,
        count(&s.content),
        s.content
    );
    Ok(())
}

pub fn edit(raw: &[String]) -> CliResult {
    let a = Args::parse_with(
        raw,
        &[
            "shortcut",
            "content",
            "content-file",
            "name",
            "description",
            "folder",
            "trigger",
        ],
        &["template", "plain"],
        &[],
    )?;
    if a.flag("template") && a.flag("plain") {
        return Err(usage("--template and --plain are exclusive"));
    }
    let store = open_store(OpenMode::ReadWrite)?;
    let mut s = resolve(&a.one("snippet reference")?, &store)?;
    let before = s.clone();
    if let Some(v) = a.option("shortcut") {
        s.shortcut = v.into();
    }
    if let Some(v) = read_content(&a)? {
        s.content = v;
    }
    if let Some(v) = a.option("name") {
        s.name = v.into();
    }
    if let Some(v) = a.option("description") {
        s.description = (!v.is_empty()).then(|| v.to_string()); // --description "" clears it
    }
    if let Some(v) = a.option("folder") {
        s.folder_id = None;
        s.folder = (!v.is_empty()).then(|| v.to_string()); // --folder "" moves it out of its folder
    }
    if let Some(t) = trigger(&a)? {
        s.trigger = t;
    }
    if a.flag("template") {
        s.is_template = true;
    }
    if a.flag("plain") {
        s.is_template = false;
    }
    if s == before {
        return Err(usage("nothing to change (pass at least one option)"));
    }
    let saved = store.update(&s)?;
    changed(&format!(
        "updated {} (revision {})",
        saved.shortcut, saved.revision
    ));
    Ok(())
}

pub fn delete(raw: &[String]) -> CliResult {
    let store = open_store(OpenMode::ReadWrite)?;
    let s = resolve(&Args::parse(raw, &[])?.one("snippet reference")?, &store)?;
    store.delete(&s.id)?;
    changed(&format!("deleted {} ({})", s.shortcut, short_id(&s)));
    Ok(())
}

pub fn set_enabled(raw: &[String], on: bool) -> CliResult {
    let a = Args::parse(raw, &[])?;
    if a.positional.is_empty() {
        return Err(usage("expected at least one snippet reference"));
    }
    let store = open_store(OpenMode::ReadWrite)?;
    let mut done = Vec::new();
    for reference in &a.positional {
        let mut s = resolve(reference, &store)?;
        if s.enabled == on {
            continue;
        }
        s.enabled = on;
        store.update(&s)?;
        done.push(s.shortcut);
    }
    if done.is_empty() {
        say!("nothing to change");
    } else {
        changed(&format!(
            "{} {}",
            if on { "enabled" } else { "disabled" },
            done.join(", ")
        ));
    }
    Ok(())
}

pub fn search(raw: &[String]) -> CliResult {
    let a = Args::parse(raw, &[])?;
    if a.positional.is_empty() {
        return Err(usage("expected search text"));
    }
    say!(
        "{}",
        table(&open_store(OpenMode::ReadOnly)?.search(&a.positional.join(" "))?)
    );
    Ok(())
}

// MARK: import / export

pub fn import_file(raw: &[String]) -> CliResult {
    let a = Args::parse_with(
        raw,
        &["format"],
        &[
            "dry-run",
            "skip-invalid",
            "include-variables",
            "include-counters",
        ],
        &[],
    )?;
    let path = a.one("file")?;
    let p = Path::new(&path);
    if file_size(p) > ImportLimits::MAX_BYTES {
        return Err(Failure::new(
            ExitCode::Invalid,
            format!("{path} is larger than 50 MB"),
        ));
    }
    let data = std::fs::read(p)
        .map_err(|e| Failure::new(ExitCode::Error, format!("cannot read {path}: {e}")))?;
    let name = a.option("format").unwrap_or("auto");
    let invalid = |e: keyloom_migration::ImportError| Failure::new(ExitCode::Invalid, e.0);
    let format = if name == "auto" {
        ImportFormat::detect(&data, p.extension().and_then(|e| e.to_str())).map_err(invalid)?
    } else {
        ImportFormat::from_raw(name).ok_or_else(|| {
            let all: Vec<&str> = ImportFormat::ALL.iter().map(|f| f.as_str()).collect();
            usage(format!("--format must be auto, {}", all.join(", ")))
        })?
    };
    let plan = Importer::plan(&data, format).map_err(invalid)?;
    for w in &plan.warnings {
        eprintln!("warning: {w}");
        if let (true, Some(src)) = (w.rejected, &w.source) {
            let quoted: Vec<String> = src.split('\n').map(|l| format!("  | {l}")).collect();
            eprintln!("{}", quoted.join("\n"));
        }
    }
    // Say which imported templates read the clipboard, change counters or pull in other snippets.
    for s in plan.snippets.iter().filter(|s| s.is_template) {
        let Ok(t) = TemplateCompiler::compile(&s.content) else {
            continue;
        };
        let mut refs: Vec<&str> = t.snippet_references.iter().map(String::as_str).collect();
        refs.sort_unstable();
        let uses: Vec<String> = [
            t.uses_clipboard.then(|| "reads the clipboard".to_string()),
            t.uses_counters.then(|| "changes counters".to_string()),
            (!refs.is_empty()).then(|| format!("inserts other snippets ({})", refs.join(", "))),
        ]
        .into_iter()
        .flatten()
        .collect();
        if !uses.is_empty() {
            say!("note: template {} {}", s.shortcut, uses.join(", "));
        }
    }
    let with_vars = a.flag("include-variables");
    let with_counters = a.flag("include-counters");
    if !with_vars && !plan.variables.is_empty() {
        say!(
            "note: the archive has {} variable(s), not imported (pass --include-variables)",
            plan.variables.len()
        );
    }
    if !with_counters && !plan.counters.is_empty() {
        say!(
            "note: the archive has {} counter(s), not imported (pass --include-counters)",
            plan.counters.len()
        );
    }
    if with_vars {
        for name in plan.variables.keys() {
            say!("note: variable {name} will be set (replacing any existing value)");
        }
    }
    let mut summary = format!(
        "{} snippet(s), {} folder(s)",
        plan.snippets.len(),
        plan.folders.len()
    );
    if with_vars {
        summary += &format!(", {} variable(s)", plan.variables.len());
    }
    if with_counters {
        summary += &format!(", {} counter(s)", plan.counters.len());
    }
    let rejected = plan.rejected_count();
    summary += &format!(", {} warning(s), {rejected} skipped", plan.warnings.len());
    if rejected > 0 && !a.flag("skip-invalid") {
        return Err(Failure::new(
            ExitCode::Invalid,
            format!(
                "{rejected} record(s) can't be imported; nothing was imported ({summary}). Fix them, or pass --skip-invalid"
            ),
        ));
    }
    let mut archive = SnippetArchive::new(plan.snippets);
    archive.folders = Some(plan.folders);
    archive.variables = Some(plan.variables);
    archive.counters = Some(plan.counters);
    let dry = a.flag("dry-run");
    // A dry run works on a discarded in-memory copy.
    let store = open_store(if dry {
        OpenMode::ScratchCopy
    } else {
        OpenMode::ReadWrite
    })?;
    store.import_archive(&archive, with_vars, with_counters, dry)?;
    if dry {
        say!("ok: would import {summary}");
    } else {
        changed(&format!("imported {summary}"));
    }
    Ok(())
}

pub fn export_file(raw: &[String]) -> CliResult {
    let a = Args::parse_with(raw, &["format"], &["counters"], &["snippets", "variables"])?;
    if a.positional.len() > 1 {
        return Err(usage(
            "expected at most one file (put FILE before --snippets/--variables)",
        ));
    }
    let store = open_store(OpenMode::ReadOnly)?;
    let ids = match a.lists.get("snippets") {
        Some(refs) => Some(
            refs.iter()
                .map(|r| resolve(r, &store).map(|s| s.id))
                .collect::<CliResult<HashSet<_>>>()?,
        ),
        None => None,
    };
    let names: HashSet<String> = a
        .lists
        .get("variables")
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .collect();
    let known = store.variables()?;
    let mut missing: Vec<&String> = names.iter().filter(|n| !known.contains_key(*n)).collect();
    missing.sort();
    if let Some(m) = missing.first() {
        return Err(Failure::new(ExitCode::NotFound, format!("no variable {m}")));
    }
    let data = match a.option("format").unwrap_or("keyloom") {
        "keyloom" => store
            .export_archive(ids.as_ref(), ids.is_none(), &names, a.flag("counters"))?
            .encode(),
        "csv" => {
            if !names.is_empty() || a.flag("counters") {
                return Err(usage("CSV holds snippets only (no --variables/--counters)"));
            }
            let rows: Vec<Snippet> = store
                .all()?
                .into_iter()
                .filter(|s| ids.as_ref().is_none_or(|ids| ids.contains(&s.id)))
                .collect();
            DelimitedText::encode(&rows, ',').into_bytes()
        }
        _ => return Err(usage("--format must be keyloom or csv")),
    };
    let Some(path) = a.positional.first() else {
        let mut out = std::io::stdout().lock();
        out.write_all(&data)
            .and_then(|_| out.write_all(b"\n"))
            .map_err(|e| Failure::new(ExitCode::Error, format!("cannot write output: {e}")))?;
        return Ok(());
    };
    write_owner_only(&data, path)?;
    say!("exported to {path}");
    Ok(())
}

// MARK: backup / restore

pub fn backup(raw: &[String]) -> CliResult {
    let a = Args::parse_with(raw, &[], &["include-sensitive"], &[])?;
    let path = a.one("backup file")?;
    let sensitive = a.flag("include-sensitive");
    open_store(OpenMode::ReadOnly)?.backup(Path::new(&path), sensitive, false)?;
    say!(
        "backed up to {path}{}",
        if sensitive {
            " (sensitive variables included)"
        } else {
            ""
        }
    );
    Ok(())
}

pub fn restore(raw: &[String]) -> CliResult {
    let a = Args::parse_with(raw, &[], &["yes"], &[])?;
    let path = absolute(Path::new(&a.one("backup file")?));
    let info = match SnippetStore::validate_backup(&path) {
        Ok(i) => i,
        Err(StoreError::Corrupt(m)) => {
            return Err(Failure::new(
                ExitCode::Invalid,
                format!("{} is not a usable backup: {m}", path.display()),
            ));
        }
        Err(e) => return Err(e.into()),
    };
    say!(
        "backup: {} snippet(s), {} folder(s), schema v{}",
        info.snippets,
        info.folders,
        info.schema
    );
    if agent::published_state().is_running() {
        eprintln!(
            "warning: the agent is running; stop it first (`keyloom agent stop`), then start it again after restoring"
        );
    }
    if !a.flag("yes") {
        if !std::io::stdin().is_terminal() {
            return Err(usage(
                "restore replaces the database; pass --yes to confirm",
            ));
        }
        let mut out = std::io::stdout();
        let _ = write!(out, "Replace the current database with this backup? [y/N] ");
        let _ = out.flush();
        let mut answer = String::new();
        let _ = std::io::stdin().read_line(&mut answer);
        let answer = answer.trim_end_matches(['\n', '\r']).to_lowercase();
        if answer != "y" && answer != "yes" {
            return Err(Failure::new(ExitCode::Error, "cancelled"));
        }
    }
    let lock = exclusive_database_access()?;
    let kept = SnippetStore::restore(&path, &SnippetStore::default_path())?;
    drop(lock); // released before the post, so the agent's reload isn't refused by this process's lock
    changed(&format!(
        "restored {} snippet(s); the previous database is kept at {}",
        info.snippets,
        kept.display()
    ));
    Ok(())
}

/// Foundation's `URL(fileURLWithPath:)`: relative to the working directory, `.` and `..` removed lexically.
pub fn absolute(p: &Path) -> PathBuf {
    let joined = std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
    let mut out = PathBuf::new();
    for c in joined.components() {
        match c {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

// MARK: exclusions, folders, move, variables, counters

pub fn exclude(raw: &[String]) -> CliResult {
    let p = Args::parse(raw.get(1..).unwrap_or(&[]), &[])?.positional;
    let store = open_store(list_mode(raw))?;
    match (raw.first().map(String::as_str), p.len()) {
        (Some("list"), 0) => {
            let apps = store.excluded_apps()?;
            if apps.is_empty() {
                say!("(no excluded apps)");
            }
            for app in apps {
                say!("{}  {}", pad(&app.bundle_id, 40), app.name);
            }
        }
        (Some("add"), 1 | 2) => {
            store.set_excluded(&p[0], if p.len() == 2 { &p[1] } else { &p[0] }, true)?;
            changed(&format!("excluded {}", p[0]));
        }
        (Some("remove" | "rm"), 1) => {
            if !store.excluded_apps()?.iter().any(|a| a.bundle_id == p[0]) {
                return Err(Failure::new(
                    ExitCode::NotFound,
                    format!("{} is not excluded", p[0]),
                ));
            }
            store.set_excluded(&p[0], "", false)?;
            changed(&format!("removed exclusion for {}", p[0]));
        }
        _ => {
            return Err(usage(
                "usage: keyloom exclude list | add APP_ID [NAME] | remove APP_ID",
            ));
        }
    }
    Ok(())
}

fn folder_named(name: &str, store: &SnippetStore) -> CliResult<Folder> {
    let t = name.trim().to_lowercase();
    store
        .folders()?
        .into_iter()
        .find(|f| f.name.to_lowercase() == t)
        .ok_or_else(|| {
            Failure::new(
                ExitCode::NotFound,
                format!("no folder {name} (create it with `keyloom folder add`)"),
            )
        })
}

pub fn folder(raw: &[String]) -> CliResult {
    let p = Args::parse(raw.get(1..).unwrap_or(&[]), &[])?.positional;
    let store = open_store(list_mode(raw))?;
    match (raw.first().map(String::as_str), p.len()) {
        (Some("list"), 0) => {
            let mut counts: BTreeMap<String, usize> = BTreeMap::new();
            for s in store.all()? {
                if let Some(f) = s.folder {
                    *counts.entry(f.to_lowercase()).or_default() += 1;
                }
            }
            let folders = store.folders()?;
            if folders.is_empty() {
                say!("(no folders)");
            }
            for f in folders {
                let n = counts.get(&f.name.to_lowercase()).copied().unwrap_or(0);
                say!("{}  {n} snippet(s)", pad(&f.name, 24));
            }
        }
        (Some("add"), 1) => {
            let f = store.create_folder(&p[0])?;
            changed(&format!("added folder {}", f.name));
        }
        (Some("rename"), 2) => {
            store.rename_folder(&folder_named(&p[0], &store)?.id, &p[1])?;
            changed(&format!("renamed folder {} to {}", p[0], p[1].trim()));
        }
        (Some("delete" | "rm"), 1) => {
            let f = folder_named(&p[0], &store)?;
            store.delete_folder(&f.id)?;
            changed(&format!(
                "deleted folder {} (its snippets are now unfiled)",
                f.name
            ));
        }
        _ => {
            return Err(usage(
                "usage: keyloom folder list | add NAME | rename NAME NEW | delete NAME",
            ));
        }
    }
    Ok(())
}

pub fn move_snippet(raw: &[String]) -> CliResult {
    let a = Args::parse_with(raw, &[], &["unfiled"], &[])?;
    let unfiled = a.flag("unfiled");
    if a.positional.len() != if unfiled { 1 } else { 2 } {
        return Err(usage(
            "usage: keyloom move <ref> <folder> | move <ref> --unfiled",
        ));
    }
    let store = open_store(OpenMode::ReadWrite)?;
    let s = resolve(&a.positional[0], &store)?;
    let target = if unfiled {
        None
    } else {
        Some(folder_named(&a.positional[1], &store)?)
    };
    store.move_snippets(&[s.id], target.as_ref().map(|f| &f.id))?;
    changed(&format!(
        "moved {} to {}",
        s.shortcut,
        target.as_ref().map_or("unfiled", |f| f.name.as_str())
    ));
    Ok(())
}

pub fn variable(raw: &[String]) -> CliResult {
    let a = Args::parse_with(
        raw.get(1..).unwrap_or(&[]),
        &[],
        &["synced", "no-synced", "sensitive", "no-sensitive"],
        &[],
    )?;
    let p = &a.positional;
    let sub = raw.first().map(String::as_str);
    if sub != Some("set") && !a.flags.is_empty() {
        return Err(usage("flags apply to `var set` only"));
    }
    let store = open_store(list_mode(raw))?;
    match (sub, p.len()) {
        (Some("list"), 0) => {
            let vars = store.variable_entries()?;
            if vars.is_empty() {
                say!("(no variables)");
            }
            for v in vars {
                let flags: Vec<&str> = [
                    v.synced.then_some("synced"),
                    v.sensitive.then_some("sensitive"),
                ]
                .into_iter()
                .flatten()
                .collect();
                say!(
                    "{}  {}  {}",
                    pad(&v.name, 24),
                    pad(&flags.join(","), 16),
                    if v.sensitive {
                        "••••".to_string()
                    } else {
                        preview(&v.value, 60)
                    }
                );
            }
        }
        (Some("set"), 2) => {
            for f in ["synced", "sensitive"] {
                if a.flag(f) && a.flag(&format!("no-{f}")) {
                    return Err(usage(format!("--{f} and --no-{f} are exclusive")));
                }
            }
            // `-` reads the value from stdin, keeping secrets out of shell history and the process list.
            let mut value = p[1].clone();
            if value == "-" {
                let text = read_stdin()?;
                // One trailing newline (from echo) is dropped.
                value = text.strip_suffix('\n').map(String::from).unwrap_or(text);
            }
            let flag = |on: &str| {
                if a.flag(on) {
                    Some(true)
                } else if a.flag(&format!("no-{on}")) {
                    Some(false)
                } else {
                    None
                }
            };
            // One transaction: a sensitive value is never stored (or journaled for sync) before its flag.
            store.set_variable_with_flags(&p[0], &value, flag("synced"), flag("sensitive"))?;
            let current = store
                .variable_entries()?
                .into_iter()
                .find(|v| v.name == p[0]);
            let synced = current.as_ref().is_some_and(|v| v.synced);
            let sensitive = current.as_ref().is_some_and(|v| v.sensitive);
            changed(&format!(
                "set {}{}{}",
                p[0],
                if synced { " (synced)" } else { "" },
                if sensitive { " (sensitive)" } else { "" }
            ));
        }
        (Some("unset"), 1) => {
            if !store.variables()?.contains_key(&p[0]) {
                return Err(Failure::new(
                    ExitCode::NotFound,
                    format!("no variable {}", p[0]),
                ));
            }
            store.set_variable(&p[0], None)?;
            changed(&format!("unset {}", p[0]));
        }
        _ => {
            return Err(usage(
                "usage: keyloom var list | set NAME VALUE [--synced|--no-synced] [--sensitive|--no-sensitive] | unset NAME",
            ));
        }
    }
    Ok(())
}

pub fn counter(raw: &[String]) -> CliResult {
    let p = Args::parse(raw.get(1..).unwrap_or(&[]), &[])?.positional;
    let store = open_store(list_mode(raw))?;
    match (raw.first().map(String::as_str), p.len()) {
        (Some("list"), 0) => {
            let all = store.counters()?;
            if all.is_empty() {
                say!("(no counters)");
            }
            for (name, value) in all {
                say!("{}  {value}", pad(&name, 24));
            }
        }
        (Some("set"), 2) => {
            let v = p[1]
                .parse::<i64>()
                .ok()
                .filter(|v| *v >= 0)
                .ok_or_else(|| usage("counter value must be a whole number ≥ 0"))?;
            store.set_counter(&p[0], Some(v))?;
            changed(&format!(
                "set {} to {v} (next use inserts {})",
                p[0],
                v.saturating_add(1)
            ));
        }
        (Some("reset"), 1) => {
            if !store.counters()?.iter().any(|(n, _)| *n == p[0]) {
                return Err(Failure::new(
                    ExitCode::NotFound,
                    format!("no counter {}", p[0]),
                ));
            }
            store.set_counter(&p[0], None)?;
            changed(&format!("reset {} (next use inserts 1)", p[0]));
        }
        _ => {
            return Err(usage(
                "usage: keyloom counter list | set NAME VALUE | reset NAME",
            ));
        }
    }
    Ok(())
}

// MARK: templates

pub fn template(raw: &[String]) -> CliResult {
    if raw.first().map(String::as_str) != Some("check") {
        return Err(usage(
            "usage: keyloom template check <ref> | template check --file PATH",
        ));
    }
    let a = Args::parse(&raw[1..], &["file"])?;
    let source = match a.option("file") {
        Some(path) => {
            if !a.positional.is_empty() {
                return Err(usage("use either <ref> or --file"));
            }
            read_text_file(path)?
        }
        None => {
            resolve(
                &a.one("snippet reference")?,
                &open_store(OpenMode::ReadOnly)?,
            )?
            .content
        }
    };
    let t = TemplateCompiler::compile(&source).map_err(|e| {
        Failure::new(
            ExitCode::Invalid,
            format!("template error: {}", e.located(&source)),
        )
    })?;
    say!("ok: template compiles");
    if !t.snippet_references.is_empty() {
        let mut refs: Vec<&str> = t.snippet_references.iter().map(String::as_str).collect();
        refs.sort_unstable();
        say!("snippets:  {}", refs.join(", "));
    }
    let uses: Vec<&str> = [
        t.uses_clipboard.then_some("clipboard"),
        t.uses_counters.then_some("counters"),
        t.has_cursor.then_some("cursor"),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !uses.is_empty() {
        say!("uses:      {}", uses.join(", "));
    }
    for f in &t.fields {
        let mut details = vec![f.kind.raw_value().to_string()];
        if f.required {
            details.push("required".into());
        }
        if let Some(c) = &f.required_if {
            details.push(format!("required if {c}"));
        }
        if let Some(c) = &f.visible_if {
            details.push(format!("shown if {c}"));
        }
        if !f.options.is_empty() {
            details.push(format!("options: {}", f.options.join(" | ")));
        }
        say!(
            "field:     {} ({}){}",
            f.name,
            details.join("; "),
            f.label
                .as_ref()
                .map(|l| format!(" — {l}"))
                .unwrap_or_default()
        );
    }
    Ok(())
}

// MARK: status, doctor, reload

pub fn status(raw: &[String]) -> CliResult {
    Args::parse(raw, &[])?;
    match SnippetStore::open_mode(SnippetStore::default_path(), OpenMode::ReadOnly) {
        Ok(store) => {
            let c = store.counts()?;
            let v = store.file_schema_version();
            let latest = SnippetStore::SCHEMA_VERSION;
            say!(
                "database:  {} ({} bytes, schema v{v}{})",
                store.path().display(),
                file_size(store.path()),
                if v < latest {
                    format!(", upgraded to v{latest} by the next change")
                } else {
                    String::new()
                }
            );
            say!(
                "snippets:  {} ({} enabled, {} deleted tombstones)",
                c.live,
                c.enabled,
                c.tombstones
            );
        }
        Err(StoreError::NotFound(_)) => say!(
            "database:  {} (no database yet; it is created by the first change)",
            SnippetStore::default_path().display()
        ),
        Err(e) => return Err(store_failure(&e)),
    }
    let state = agent::published_state();
    if state.is_running() {
        let index = agent::agent_index()
            .map(|(n, g)| format!("index has {n} snippet(s), reload #{g}"))
            .unwrap_or_else(|| "no index published yet".into());
        say!("agent:     {state}; {index}");
    } else {
        say!("agent:     {state}");
    }
    Ok(())
}

pub fn doctor(raw: &[String]) -> CliResult {
    let a = Args::parse_with(raw, &[], &["repair"], &[])?;
    let path = SnippetStore::default_path();
    let mut problems = 0;
    let mut report = |ok: bool, msg: String| {
        say!("{} {msg}", if ok { "✓" } else { "✗" });
        if !ok {
            problems += 1;
        }
    };
    let exists = path.exists();
    let repairing = a.flag("repair");
    let lock = if repairing {
        Some(exclusive_database_access()?)
    } else {
        None
    };
    if !exists && !repairing {
        report(
            true,
            format!(
                "database {} (no database yet; it is created by the first change)",
                path.display()
            ),
        );
        return Ok(());
    }
    report(
        true,
        format!(
            "database {}{}",
            path.display(),
            if exists { "" } else { " (will be created)" }
        ),
    );
    // Only --repair may write (and therefore migrate); a plain check never changes the file.
    let mode = if repairing {
        OpenMode::ReadWrite
    } else {
        OpenMode::ReadOnly
    };
    let checked = (|| -> Result<(), StoreError> {
        let store = SnippetStore::open_mode(&path, mode)?;
        let latest = SnippetStore::SCHEMA_VERSION;
        if let Some(kept) = store.kept_before_migration() {
            report(
                true,
                format!(
                    "upgraded to schema v{latest}; the original is kept at {}",
                    kept.display()
                ),
            );
        }
        let perms = std::fs::metadata(store.path())
            .map(|m| m.permissions().mode() & 0o7777)
            .unwrap_or(0);
        report(
            perms & 0o077 == 0,
            format!("file permissions {perms:o} (owner-only expected)"),
        );
        let v = store.file_schema_version();
        report(
            true,
            format!(
                "integrity check passed, schema v{v}{}",
                if v < latest {
                    format!(" (upgraded to v{latest} by the next change, keeping the original)")
                } else {
                    String::new()
                }
            ),
        );
        let entries: Vec<(String, keyloom_core::Trigger)> = store
            .all()?
            .into_iter()
            .map(|s| (s.shortcut, s.trigger))
            .collect();
        let conflicts = rules::conflicts(&entries, None);
        report(
            conflicts.is_empty(),
            if conflicts.is_empty() {
                "no shortcut conflicts".into()
            } else {
                let first: Vec<String> = conflicts.iter().take(5).map(|c| c.to_string()).collect();
                format!("shortcut conflicts: {}", first.join("; "))
            },
        );
        let enabled = store.counts()?.enabled;
        let state = agent::published_state();
        if state.is_running() {
            let index = agent::agent_index().map(|(n, _)| n);
            let same = index.is_some_and(|n| n as i64 == enabled);
            report(
                same,
                format!(
                    "agent running; index {} vs {enabled} enabled in database{}",
                    index.map_or("unknown".to_string(), |n| n.to_string()),
                    if same { "" } else { " (try `keyloom reload`)" }
                ),
            );
        } else {
            report(false, format!("agent {state}"));
        }
        Ok(())
    })();
    match checked {
        Ok(()) => {}
        Err(StoreError::Corrupt(m)) => {
            report(false, format!("database is corrupt: {m}"));
            if !repairing {
                say!(
                    "Run `keyloom doctor --repair` to move it aside and recover readable snippets."
                );
                return Err(Failure::new(ExitCode::Storage, "corrupt database"));
            }
            return repair(&path, lock);
        }
        Err(e) => return Err(store_failure(&e)),
    }
    if problems > 0 {
        return Err(Failure::new(
            ExitCode::Error,
            format!("{problems} problem(s) found"),
        ));
    }
    Ok(())
}

/// Moves the damaged file aside (never deletes it), creates a fresh database and imports whatever could be read.
fn repair(path: &Path, lock: Option<DatabaseMaintenanceLock>) -> CliResult {
    let stamp = chrono::Utc::now().format("%Y-%m-%dT%H-%M-%SZ");
    let aside = PathBuf::from(format!("{}.corrupt-{stamp}", path.display()));
    let saved = SnippetStore::salvage(path);
    let extras = SnippetStore::salvage_extras(path); // empty folders, variables (with flags), counters
    let moved = (|| -> std::io::Result<()> {
        std::fs::rename(path, &aside)?;
        let journal = PathBuf::from(format!("{}-journal", path.display()));
        if journal.exists() {
            std::fs::rename(&journal, format!("{}-journal", aside.display()))?;
        }
        Ok(())
    })();
    moved.map_err(|e| {
        Failure::new(
            ExitCode::Storage,
            format!("cannot move the corrupt database aside: {e}"),
        )
    })?;
    let mut store = open_store(OpenMode::ReadWrite)?;
    let restored = store.adopt_salvage(&saved, &extras)?;
    store.close();
    drop(lock); // released before the post, so the agent's reload isn't refused by this process's lock
    ChangeNotification::post();
    say!("repaired: kept the damaged file at {}", aside.display());
    say!(
        "recovered {} of {} readable snippet(s), {} folder(s), {} variable(s), {} counter(s) into a new database",
        restored.snippets,
        saved.len(),
        restored.folders,
        restored.variables,
        restored.counters
    );
    Ok(())
}

/// `--wait [seconds]`: None without `--wait`, 5 s by default, else the number (0 < seconds ≤ 600). The number is
/// taken only when the next argument parses as one; the remaining arguments are returned.
pub fn parse_reload_wait(raw: &[String]) -> CliResult<(Option<f64>, Vec<String>)> {
    let mut parts = raw.to_vec();
    let mut wait = None;
    if let Some(i) = parts.iter().position(|p| p == "--wait") {
        wait = Some(5.0);
        if let Some(v) = parts.get(i + 1).and_then(|s| s.parse::<f64>().ok()) {
            // NaN, infinities and negatives would never or immediately time out.
            if !(v.is_finite() && v > 0.0 && v <= 600.0) {
                return Err(usage("--wait takes seconds between 0 and 600"));
            }
            wait = Some(v);
            parts.remove(i + 1);
        }
        parts.remove(i);
    }
    Ok((wait, parts))
}

pub fn reload(raw: &[String]) -> CliResult {
    let (wait, rest) = parse_reload_wait(raw)?;
    Args::parse(&rest, &[])?;
    let Some(timeout) = wait else {
        ChangeNotification::post();
        say!("reload requested");
        return Ok(());
    };
    if !agent::published_state().is_running() {
        return Err(Failure::new(ExitCode::Error, "agent not running"));
    }
    let (count, generation, ms) = agent::reload_and_wait(timeout)?;
    say!("reloaded: {count} snippet(s), reload #{generation}, {ms:.1} ms");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reload_wait_parsing() {
        assert_eq!(parse_reload_wait(&v(&[])).unwrap(), (None, v(&[])));
        assert_eq!(
            parse_reload_wait(&v(&["--wait"])).unwrap(),
            (Some(5.0), v(&[]))
        );
        assert_eq!(
            parse_reload_wait(&v(&["--wait", "2.5"])).unwrap(),
            (Some(2.5), v(&[]))
        );
        assert_eq!(
            parse_reload_wait(&v(&["--wait", "x"])).unwrap(),
            (Some(5.0), v(&["x"]))
        );
        for bad in ["nan", "-5", "0", "601", "inf"] {
            let e = parse_reload_wait(&v(&["--wait", bad])).unwrap_err();
            assert_eq!(e.code, ExitCode::Usage, "{bad}");
            assert_eq!(e.message, "--wait takes seconds between 0 and 600");
        }
    }

    #[test]
    fn absolute_paths_are_standardized() {
        assert_eq!(absolute(Path::new("/a/./b/../c")), PathBuf::from("/a/c"));
        assert!(absolute(Path::new("rel")).is_absolute());
    }

    #[test]
    fn list_subcommands_only_read() {
        assert_eq!(list_mode(&v(&["list"])), OpenMode::ReadOnly);
        assert_eq!(list_mode(&v(&["add", "x"])), OpenMode::ReadWrite);
        assert_eq!(list_mode(&v(&[])), OpenMode::ReadWrite);
    }

    #[test]
    fn resolve_by_shortcut_id_and_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let store = SnippetStore::open(dir.path().join("k.db")).unwrap();
        let a = Snippet::new("A", "/a", "x");
        store.insert(&a).unwrap();
        assert_eq!(resolve("/a", &store).unwrap().id, a.id);
        assert_eq!(resolve(&lower_id(&a.id), &store).unwrap().id, a.id);
        assert_eq!(
            resolve(&lower_id(&a.id)[..6].to_uppercase(), &store)
                .unwrap()
                .id,
            a.id
        );
        assert_eq!(
            resolve("/nope", &store).unwrap_err().code,
            ExitCode::NotFound
        );
        // Too short for a prefix.
        assert_eq!(
            resolve(&lower_id(&a.id)[..3], &store).unwrap_err().code,
            ExitCode::NotFound
        );
    }
}
