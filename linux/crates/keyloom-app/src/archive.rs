//! Dialogs around `ArchiveService`, restore and Delete All (port of `ArchiveTransfer.swift`): file choosers, the
//! import options panel (variables, counters, notes and warnings), the two Delete All confirmations, and the result
//! alerts. The work itself runs as an `AppModel` data operation off the main thread.
//!
//! Part B (Settings → Data & Backups) calls these entry points: `run_import`, `run_export`, `run_backup`,
//! `run_restore`, `run_delete_all` (also the `app.delete-all` action).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use adw::prelude::*;
use gtk::{gio, glib};
use keyloom_appmodel::data_services::{ArchiveService, ExportFormat, ExportScope, LocalData, Plan};
use keyloom_appmodel::user_message::{AppError, UserMessage};
use keyloom_migration::ImportFormat;
use keyloom_storage::TestIsolation;

use crate::shared::Ctx;
use crate::style::{bulleted, counted, spacing};

/// A result alert (`ArchiveTransfer.inform`).
pub fn inform(parent: Option<&gtk::Widget>, message: &str, detail: &str) {
    let dialog = adw::AlertDialog::new(Some(message), (!detail.is_empty()).then_some(detail));
    dialog.add_response("ok", "OK");
    dialog.present(parent);
}

fn parent_widget(parent: Option<&gtk::Window>) -> Option<gtk::Widget> {
    parent.map(|w| w.clone().upcast())
}

/// Shows the result of a data operation once the model is no longer borrowed (`done` runs inside `pump`).
fn later(f: impl FnOnce() + 'static) {
    glib::idle_add_local_once(f);
}

fn store_path(ctx: &Ctx) -> PathBuf {
    ctx.library.borrow().store_path().to_path_buf()
}

/// Whether `path` (a file to write, or a folder) lies inside one of `directories` (`isInsideDataDirectory`): exports
/// and backups must stay outside Keyloom's data folder, which Delete All removes.
pub fn is_inside_data_directory(path: &Path, directories: &[PathBuf]) -> bool {
    let canonical = |p: &Path| -> String {
        let resolved = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        resolved.to_string_lossy().to_lowercase()
    };
    let destination = canonical(path);
    let containing = path.parent().map(canonical).unwrap_or_default();
    directories.iter().any(|d| {
        let dir = canonical(d);
        let inside = |p: &str| p == dir || p.starts_with(&format!("{dir}/"));
        inside(&destination) || inside(&containing)
    })
}

fn data_directories(ctx: &Ctx) -> Vec<PathBuf> {
    let mut dirs = vec![
        TestIsolation::support_directory(),
        LocalData::support_directory(),
    ];
    if let Some(parent) = store_path(ctx).parent() {
        dirs.push(parent.to_path_buf());
    }
    dirs
}

fn allows_destination(ctx: &Ctx, parent: Option<&gtk::Window>, path: &Path) -> bool {
    if !is_inside_data_directory(path, &data_directories(ctx)) {
        return true;
    }
    inform(
        parent_widget(parent).as_ref(),
        "Choose another folder.",
        "Save exports and backups outside Keyloom's data folder.",
    );
    false
}

/// Starts archive work; a refusal (another operation running) is shown at once.
fn begin<T: Send + 'static>(
    ctx: &Ctx,
    parent: Option<&gtk::Window>,
    failure: &'static str,
    work: impl FnOnce() -> Result<T, AppError> + Send + 'static,
    done: impl FnOnce(Result<T, AppError>) + 'static,
) {
    let started = ctx
        .model
        .borrow_mut()
        .begin_archive_operation(work, move |_, result| later(move || done(result)));
    if let Err(e) = started {
        inform(
            parent_widget(parent).as_ref(),
            failure,
            &UserMessage::with_details(e.as_ref()),
        );
    }
    ctx.notify(); // shows the progress banner
}

// MARK: import

pub fn run_import(ctx: &Ctx, parent: Option<&gtk::Window>, format: Option<ImportFormat>) {
    let dialog = gtk::FileDialog::builder()
        .title("Choose a file to import: a Keyloom export, CSV/TSV, Espanso YAML, macOS text replacements or Text Blaze")
        .accept_label("Import")
        .modal(true)
        .build();
    let (ctx, owned) = (ctx.clone(), parent.cloned());
    dialog.open(parent, None::<&gio::Cancellable>, move |result| {
        let parent = owned;
        let Some(path) = result.ok().and_then(|f| f.path()) else {
            return;
        };
        let store = store_path(&ctx);
        let (c, p) = (ctx.clone(), parent.clone());
        begin(
            &ctx,
            parent.as_ref(),
            "Nothing was imported.",
            move || ArchiveService::prepare_import(&path, format, &store),
            move |result| match result {
                Ok(plan) => import_options(&c, p.as_ref(), plan).present(p.as_ref()),
                Err(e) => inform(
                    parent_widget(p.as_ref()).as_ref(),
                    "Nothing was imported.",
                    &UserMessage::with_details(e.as_ref()),
                ),
            },
        );
    });
}

fn check(title: &str, help: &str) -> gtk::CheckButton {
    let b = gtk::CheckButton::with_label(title);
    b.set_tooltip_text(Some(help));
    b.update_property(&[gtk::accessible::Property::Description(help)]);
    b
}

/// The import confirmation with its options panel (screenshot: `import-options`).
pub fn import_options(ctx: &Ctx, parent: Option<&gtk::Window>, plan: Plan) -> adw::AlertDialog {
    let mut lines = vec![format!(
        "Format: {}. They are added to your library, with their folders. Existing snippets aren't changed.",
        plan.format.as_str()
    )];
    if plan.rejected_count > 0 {
        lines.push(format!(
            "{} can't be imported and will be skipped.",
            counted(plan.rejected_count, "record")
        ));
    }
    if !plan.notes.is_empty() {
        lines.push(bulleted("Check before importing:", &plan.notes, usize::MAX));
    }
    if !plan.warnings.is_empty() {
        lines.push(bulleted("Warnings:", &plan.warnings, 10));
    }
    let dialog = adw::AlertDialog::new(
        Some(&format!(
            "Import {}?",
            counted(plan.snippets().len(), "snippet")
        )),
        Some(&lines.join("\n\n")),
    );
    let variables = check(
        &format!("Also import {}", counted(plan.variable_count(), "variable")),
        "Replaces variables with the same name.",
    );
    let counters = check(
        &format!("Also import {}", counted(plan.counter_count(), "counter")),
        "A counter is never moved back to a lower number.",
    );
    let extras = gtk::Box::new(gtk::Orientation::Vertical, spacing::EXTRA_SMALL);
    extras.update_property(&[gtk::accessible::Property::Label("Options")]);
    if plan.variable_count() > 0 {
        extras.append(&variables);
    }
    if plan.counter_count() > 0 {
        extras.append(&counters);
    }
    if extras.first_child().is_some() {
        dialog.set_extra_child(Some(&extras));
    }
    dialog.add_responses(&[("cancel", "Cancel"), ("import", "Import")]);
    dialog.set_response_appearance("import", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("import"));
    dialog.set_close_response("cancel");
    let (ctx, parent) = (ctx.clone(), parent.cloned());
    dialog.connect_response(None, move |_, r| {
        if r != "import" {
            return;
        }
        let (include_variables, include_counters) = (variables.is_active(), counters.is_active());
        let store = store_path(&ctx);
        let n = plan.snippets().len();
        let plan = plan.clone();
        let (c, p) = (ctx.clone(), parent.clone());
        begin(
            &ctx,
            parent.as_ref(),
            "Nothing was imported.",
            move || {
                ArchiveService::commit_import(
                    &plan,
                    include_variables,
                    include_counters,
                    &store,
                    true,
                )
            },
            move |result| {
                c.library.borrow_mut().reload();
                c.notify();
                match result {
                    Ok(()) => inform(
                        parent_widget(p.as_ref()).as_ref(),
                        &format!("Imported {}.", counted(n, "snippet")),
                        "",
                    ),
                    Err(e) => inform(
                        parent_widget(p.as_ref()).as_ref(),
                        "Nothing was imported.",
                        &UserMessage::with_details(e.as_ref()),
                    ),
                }
            },
        );
    });
    dialog
}

// MARK: export and backup

pub fn run_export(
    ctx: &Ctx,
    parent: Option<&gtk::Window>,
    scope: ExportScope,
    format: ExportFormat,
    variables: HashSet<String>,
    counters: bool,
) {
    let ext = match format {
        ExportFormat::Csv => "csv",
        ExportFormat::Json => "json",
    };
    let dialog = gtk::FileDialog::builder()
        .title("Exports are clear text. The file is readable only by you.")
        .initial_name(format!("Keyloom snippets.{ext}"))
        .accept_label("Export")
        .modal(true)
        .build();
    let (ctx, owned) = (ctx.clone(), parent.cloned());
    dialog.save(parent, None::<&gio::Cancellable>, move |result| {
        let parent = owned;
        let Some(path) = result.ok().and_then(|f| f.path()) else {
            return;
        };
        if !allows_destination(&ctx, parent.as_ref(), &path) {
            return;
        }
        let store = store_path(&ctx);
        let p = parent.clone();
        let shown = path.display().to_string();
        let variables = if format == ExportFormat::Csv {
            HashSet::new()
        } else {
            variables
        };
        let counters = format == ExportFormat::Json && counters;
        begin(
            &ctx,
            parent.as_ref(),
            "Export failed.",
            move || ArchiveService::export(&path, &scope, format, &variables, counters, &store),
            move |result| match result {
                Ok(n) => inform(
                    parent_widget(p.as_ref()).as_ref(),
                    &format!("Exported {}.", counted(n, "snippet")),
                    &shown,
                ),
                Err(e) => inform(
                    parent_widget(p.as_ref()).as_ref(),
                    "Export failed.",
                    &UserMessage::with_details(e.as_ref()),
                ),
            },
        );
    });
}

pub fn run_backup(ctx: &Ctx, parent: Option<&gtk::Window>, include_sensitive: bool) {
    let dialog = gtk::FileDialog::builder()
        .title(if include_sensitive {
            "The backup includes sensitive variables."
        } else {
            "Sensitive variables are left out of the backup."
        })
        .initial_name(format!(
            "Keyloom backup {}.sqlite3",
            chrono::Local::now().format("%Y-%m-%d")
        ))
        .accept_label("Back Up")
        .modal(true)
        .build();
    let (ctx, owned) = (ctx.clone(), parent.cloned());
    dialog.save(parent, None::<&gio::Cancellable>, move |result| {
        let parent = owned;
        let Some(path) = result.ok().and_then(|f| f.path()) else {
            return;
        };
        if !allows_destination(&ctx, parent.as_ref(), &path) {
            return;
        }
        let store = store_path(&ctx);
        let p = parent.clone();
        let shown = path.display().to_string();
        // The file chooser confirms replacement; the previous backup is kept until the new file is complete.
        begin(
            &ctx,
            parent.as_ref(),
            "Backup failed.",
            move || ArchiveService::backup(&path, include_sensitive, &store, true),
            move |result| match result {
                Ok(()) => inform(parent_widget(p.as_ref()).as_ref(), "Backup saved.", &shown),
                Err(e) => inform(
                    parent_widget(p.as_ref()).as_ref(),
                    "Backup failed.",
                    &UserMessage::with_details(e.as_ref()),
                ),
            },
        );
    });
}

// MARK: restore

pub fn run_restore(ctx: &Ctx, parent: Option<&gtk::Window>) {
    let dialog = gtk::FileDialog::builder()
        .title("Choose a Keyloom backup")
        .accept_label("Restore")
        .modal(true)
        .build();
    let (ctx, owned) = (ctx.clone(), parent.cloned());
    dialog.open(parent, None::<&gio::Cancellable>, move |result| {
        let parent = owned;
        let Some(path) = result.ok().and_then(|f| f.path()) else {
            return;
        };
        let (c, p) = (ctx.clone(), parent.clone());
        let file = path.clone();
        begin(
            &ctx,
            parent.as_ref(),
            "Nothing was restored.",
            move || ArchiveService::inspect_backup(&file),
            move |result| match result {
                Ok(info) => confirm_restore(&c, p.as_ref(), path, info.snippets, info.folders),
                Err(e) => inform(
                    parent_widget(p.as_ref()).as_ref(),
                    "Nothing was restored.",
                    &UserMessage::with_details(e.as_ref()),
                ),
            },
        );
    });
}

fn confirm_restore(
    ctx: &Ctx,
    parent: Option<&gtk::Window>,
    backup: PathBuf,
    snippets: i64,
    folders: i64,
) {
    let dialog = adw::AlertDialog::new(
        Some("Replace your library with this backup?"),
        Some(&format!(
            "The backup holds {} in {}. Everything in your current library is replaced; the current database is kept next to it (…before-restore-…) in case you need it back.\n\nKeyloom stops the expansion agent first if it is running. You can start it again after restoring.",
            counted(snippets.max(0) as usize, "snippet"),
            counted(folders.max(0) as usize, "folder"),
        )),
    );
    dialog.add_responses(&[("cancel", "Cancel"), ("restore", "Restore")]);
    dialog.set_response_appearance("restore", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let anchor = parent_widget(parent);
    let (ctx, parent) = (ctx.clone(), parent.cloned());
    dialog.connect_response(None, move |_, r| {
        if r != "restore" {
            return;
        }
        let store = store_path(&ctx);
        let (c, p) = (ctx.clone(), parent.clone());
        let started = ctx
            .model
            .borrow_mut()
            .begin_restore(&backup, &store, move |_, result| {
                later(move || {
                    c.library.borrow_mut().reload();
                    c.notify();
                    match result {
                        Ok(kept) => inform(
                            parent_widget(p.as_ref()).as_ref(),
                            "Backup restored.",
                            &format!(
                                "The previous database was kept as {}.",
                                kept.file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default()
                            ),
                        ),
                        Err(e) => inform(
                            parent_widget(p.as_ref()).as_ref(),
                            "Nothing was restored.",
                            &UserMessage::with_details(e.as_ref()),
                        ),
                    }
                })
            });
        if let Err(e) = started {
            inform(
                parent_widget(parent.as_ref()).as_ref(),
                "Nothing was restored.",
                &UserMessage::with_details(e.as_ref()),
            );
        }
        ctx.notify();
    });
    dialog.present(anchor.as_ref());
}

// MARK: Delete All

/// The first Delete All confirmation (screenshot: `delete-all`).
pub fn delete_all_first(ctx: &Ctx, parent: Option<&gtk::Window>) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(
        Some("Delete all Keyloom data on this computer?"),
        Some(&format!(
            "This removes every snippet, folder, variable and counter, and the backups Keyloom kept when restoring, from:\n{}\n\nIt can't be undone. Export your snippets first if you might want them back.",
            LocalData::support_directory().display()
        )),
    );
    dialog.add_responses(&[
        ("cancel", "Cancel"),
        ("export", "Export First…"),
        ("continue", "Continue…"),
    ]);
    dialog.set_response_appearance("continue", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let (ctx, parent) = (ctx.clone(), parent.cloned());
    dialog.connect_response(None, move |_, r| match r {
        "export" => run_export(
            &ctx,
            parent.as_ref(),
            ExportScope::All,
            ExportFormat::Json,
            HashSet::new(),
            false,
        ),
        "continue" => delete_all_second(&ctx, parent.as_ref())
            .present(parent_widget(parent.as_ref()).as_ref()),
        _ => {}
    });
    dialog
}

/// The second confirmation, with what else to remove.
pub fn delete_all_second(ctx: &Ctx, parent: Option<&gtk::Window>) -> adw::AlertDialog {
    let dialog = adw::AlertDialog::new(
        Some("Delete everything now?"),
        Some(
            "The expansion agent is stopped first. Shortcuts stop working until you add snippets again.",
        ),
    );
    let key = check(
        "Also remove sync from this computer's keyring",
        "To sync again, set it up with your sync password.",
    );
    key.set_active(true);
    let login = check(
        "Also remove Keyloom's login items (agent and app)",
        "Nothing of Keyloom starts at login any more. You can turn it back on in Settings.",
    );
    login.set_active(true);
    let extras = gtk::Box::new(gtk::Orientation::Vertical, spacing::EXTRA_SMALL);
    extras.update_property(&[gtk::accessible::Property::Label("Options")]);
    extras.append(&key);
    extras.append(&login);
    dialog.set_extra_child(Some(&extras));
    dialog.add_responses(&[("cancel", "Cancel"), ("delete", "Delete All Data")]);
    dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let (ctx, parent) = (ctx.clone(), parent.cloned());
    dialog.connect_response(None, move |_, r| {
        if r != "delete" {
            return;
        }
        let (c, p) = (ctx.clone(), parent.clone());
        let directory = LocalData::support_directory();
        // Off the main thread: stops the agent (bounded) first and deletes nothing if it can't be confirmed stopped.
        let started = ctx.model.borrow_mut().begin_delete_all(
            key.is_active(),
            login.is_active(),
            &directory,
            move |_, problems| {
                later(move || {
                    c.library.borrow_mut().reload();
                    c.notify();
                    if problems.is_empty() {
                        inform(
                            parent_widget(p.as_ref()).as_ref(),
                            "All local data was deleted.",
                            "",
                        );
                    } else {
                        inform(
                            parent_widget(p.as_ref()).as_ref(),
                            "Some data couldn't be deleted.",
                            &problems.join("\n"),
                        );
                    }
                })
            },
        );
        if let Err(problems) = started {
            inform(
                parent_widget(parent.as_ref()).as_ref(),
                "Some data couldn't be deleted.",
                &problems.join("\n"),
            );
        }
        ctx.notify();
    });
    dialog
}

/// Confirmed twice; recommends exporting first.
pub fn run_delete_all(ctx: &Ctx, parent: Option<&gtk::Window>) {
    delete_all_first(ctx, parent).present(parent_widget(parent).as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations_inside_the_data_folder_are_refused() {
        let root = tempfile::tempdir().expect("tempdir");
        let data = root.path().join("keyloom");
        std::fs::create_dir_all(data.join("Backups")).expect("mkdir");
        let dirs = vec![data.clone()];
        assert!(is_inside_data_directory(&data.join("export.json"), &dirs));
        assert!(is_inside_data_directory(
            &data.join("Backups/b.sqlite3"),
            &dirs
        ));
        assert!(is_inside_data_directory(&data, &dirs));
        assert!(!is_inside_data_directory(
            &root.path().join("export.json"),
            &dirs
        ));
        // A sibling whose name only starts like the data folder is outside.
        assert!(!is_inside_data_directory(
            &root.path().join("keyloom2/x.json"),
            &dirs
        ));
        // Case-insensitive, like the macOS check.
        assert!(is_inside_data_directory(
            &root.path().join("KEYLOOM/x.json"),
            &dirs
        ));
    }
}
