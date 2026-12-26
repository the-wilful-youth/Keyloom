//! Settings → Sync (port of `SyncSettingsView.swift`). Off by default; every action goes through `SyncCoordinator`
//! (setup and join with a folder or a Google / Microsoft sign-in, the sync password flows, devices, conflicts, turning
//! sync off). What the page shows is a [`SyncSnapshot`] read from the coordinator in one borrow, so the status rules
//! are unit-tested without GTK and screenshots can render any state.

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

use adw::prelude::*;
use chrono::{DateTime, Utc};
use gtk::{gio, glib};
use keyloom_appmodel::auto_backup::CloudFolders;
use keyloom_appmodel::cloud_sync::{CloudSync, SignInHandle};
use keyloom_appmodel::sync_coordinator::{ConflictItem, ConflictSide, SyncCoordinator};
use keyloom_appmodel::user_message::UserMessage;
use keyloom_cloud::CloudProviderKind;
use keyloom_storage::{SyncConflictResolution, SyncRecordKind};
use keyloom_sync::keystore::KeyStoreBackend;
use unicode_segmentation::UnicodeSegmentation;

use crate::settings::{
    Again, DynamicRows, Shell, Tone, button, call, chip, confirm, feedback_row, format_date,
    show_in_files, text_row,
};
use crate::shared::Ctx;

/// What a new sync password must be, shared by setup and change (macOS `PasswordRules`).
pub struct PasswordRules;

impl PasswordRules {
    pub fn hint() -> String {
        format!(
            "Use at least {} characters, and not one you use elsewhere. Keyloom can't recover it.",
            SyncCoordinator::MINIMUM_PASSWORD_LENGTH
        )
    }

    /// Counted in user-perceived characters, as the sync password itself is.
    pub fn is_valid_new(password: &str, confirm: &str) -> bool {
        password.graphemes(true).count() >= SyncCoordinator::MINIMUM_PASSWORD_LENGTH
            && password == confirm
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Peer {
    pub device_id: String,
    pub name: String,
    pub last_seen: Option<DateTime<Utc>>,
    pub removed: bool,
}

/// Everything Settings → Sync shows, read from the coordinator in one borrow.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncSnapshot {
    pub enabled: bool,
    pub running: bool,
    pub has_key: bool,
    pub has_password: bool,
    pub needs_password: bool,
    /// An action's problem (setup, join, resolve…).
    pub error: Option<String>,
    /// The last run's problem.
    pub last_error: Option<String>,
    pub last_success: Option<DateTime<Utc>>,
    /// "Google Drive (a@example.com)" for sign-in sync; None for folder sync.
    pub account: Option<String>,
    pub folder: String,
    pub device_name: String,
    pub peers: Vec<Peer>,
    pub conflicts: usize,
    /// This build has sign-in providers (client IDs); otherwise sign-in is hidden.
    pub providers_available: bool,
    /// No Secret Service answered: secrets are in a 0600 file.
    pub file_secrets: bool,
    pub replacing: bool,
}

impl SyncSnapshot {
    pub fn read(ctx: &Ctx) -> Self {
        let cloud = CloudSync::shared();
        let m = ctx.model.borrow();
        let sync = &m.sync;
        let settings = sync.settings();
        SyncSnapshot {
            enabled: sync.is_enabled() && settings.is_some(),
            running: sync.is_running(),
            has_key: sync.has_key(),
            has_password: sync.has_password(),
            needs_password: sync.needs_password(),
            error: sync.error.clone(),
            last_error: settings.and_then(|s| s.last_error.clone()),
            last_success: settings.and_then(|s| s.last_success),
            account: settings.and_then(CloudSync::display_name),
            folder: settings.map(|s| s.folder.clone()).unwrap_or_default(),
            device_name: sync.device_name().to_string(),
            peers: sync
                .peers()
                .iter()
                .map(|p| Peer {
                    device_id: p.device_id.clone(),
                    name: p.name.clone(),
                    last_seen: p.last_seen,
                    removed: p.removed,
                })
                .collect(),
            conflicts: sync.conflicts().len(),
            providers_available: !cloud.providers().is_empty(),
            file_secrets: cloud.credential_backend() == KeyStoreBackend::File,
            replacing: m.is_replacing_local_data(),
        }
    }

    /// Password needed first, then an error, a missing key, a running pass; otherwise connected.
    pub fn status_chip(&self) -> (&'static str, &'static str, Tone) {
        if !self.enabled {
            ("Off", "action-unavailable-symbolic", Tone::Neutral)
        } else if self.needs_password {
            (
                "Password needed",
                "system-lock-screen-symbolic",
                Tone::Warning,
            )
        } else if self.error.is_some() || self.last_error.is_some() {
            ("Error", "dialog-error-symbolic", Tone::Error)
        } else if !self.has_key {
            ("Key missing", "dialog-password-symbolic", Tone::Warning)
        } else if self.running {
            ("Syncing", "emblem-synchronizing-symbolic", Tone::Accent)
        } else {
            ("Connected", "emblem-ok-symbolic", Tone::Success)
        }
    }
}

/// Fixtures for screenshots and tests.
pub mod fixtures {
    use super::*;

    pub fn off() -> SyncSnapshot {
        SyncSnapshot {
            device_name: "laptop".into(),
            ..Default::default()
        }
    }

    pub fn connected() -> SyncSnapshot {
        SyncSnapshot {
            enabled: true,
            has_key: true,
            has_password: true,
            folder: "/home/sam/Nextcloud/Keyloom Sync".into(),
            device_name: "laptop".into(),
            last_success: DateTime::from_timestamp(1_798_700_000, 0),
            peers: vec![
                Peer {
                    device_id: "B".into(),
                    name: "desktop".into(),
                    last_seen: DateTime::from_timestamp(1_798_690_000, 0),
                    removed: false,
                },
                Peer {
                    device_id: "D".into(),
                    name: "office-pc".into(),
                    last_seen: DateTime::from_timestamp(1_798_600_000, 0),
                    removed: false,
                },
                Peer {
                    device_id: "C".into(),
                    name: "old-netbook".into(),
                    last_seen: None,
                    removed: true,
                },
            ],
            ..Default::default()
        }
    }

    pub fn needs_password() -> SyncSnapshot {
        SyncSnapshot {
            needs_password: true,
            last_error: Some("The sync password was changed on another device.".into()),
            ..connected()
        }
    }
}

// MARK: the page

/// Settings → Sync. `fixture` replaces the live state (screenshots).
pub(crate) fn page(
    ctx: &Ctx,
    shell: &Shell,
    fixture: Option<SyncSnapshot>,
) -> (adw::PreferencesPage, Box<dyn Fn()>) {
    let page = adw::PreferencesPage::builder()
        .title("Sync")
        .icon_name("emblem-synchronizing-symbolic")
        .name("sync")
        .description("Experimental: keep snippets in step across your computers.")
        .build();
    let groups: Rc<RefCell<Vec<adw::PreferencesGroup>>> = Rc::default();
    let shown: Rc<RefCell<Option<(SyncSnapshot, bool)>>> = Rc::default();
    let busy = Rc::new(Cell::new(false));
    // Kept across rebuilds, so a password being typed survives a status change.
    let unlock = adw::PasswordEntryRow::builder()
        .title("Sync password")
        .show_apply_button(true)
        .build();
    let unlock_group: Rc<RefCell<Option<adw::PreferencesGroup>>> = Rc::default();
    {
        let (ctx, busy) = (ctx.clone(), busy.clone());
        unlock.connect_apply(move |row| {
            let password = row.text().to_string();
            if password.is_empty() || busy.get() {
                return;
            }
            busy.set(true);
            let (row, b2, c2) = (row.clone(), busy.clone(), ctx.clone());
            ctx.model
                .borrow_mut()
                .sync
                .unlock(&password, move |s, result| {
                    if let Err(e) = &result {
                        s.error = Some(UserMessage::text(e));
                    }
                    glib::idle_add_local_once(move || {
                        b2.set(false);
                        if result.is_ok() {
                            row.set_text("");
                        }
                        c2.notify();
                    });
                });
            ctx.notify();
        });
    }

    let ctx2 = ctx.clone();
    let shell = shell.clone();
    let page2 = page.clone();
    let refresh = Box::new(move || {
        let snapshot = fixture.clone().unwrap_or_else(|| SyncSnapshot::read(&ctx2));
        let key = (snapshot.clone(), busy.get());
        if shown.borrow().as_ref() == Some(&key) {
            return;
        }
        *shown.borrow_mut() = Some(key);
        if let Some(g) = unlock_group.borrow_mut().take() {
            g.remove(&unlock);
        }
        for g in groups.borrow_mut().drain(..) {
            page2.remove(&g);
        }
        let built = build_groups(&ctx2, &shell, &snapshot, &busy, &unlock, &unlock_group);
        for g in &built {
            page2.add(g);
        }
        page2.set_sensitive(!snapshot.replacing);
        *groups.borrow_mut() = built;
    });
    (page, refresh)
}

fn build_groups(
    ctx: &Ctx,
    shell: &Shell,
    s: &SyncSnapshot,
    busy: &Rc<Cell<bool>>,
    unlock: &adw::PasswordEntryRow,
    unlock_group: &Rc<RefCell<Option<adw::PreferencesGroup>>>,
) -> Vec<adw::PreferencesGroup> {
    let mut groups = Vec::new();
    let status = adw::PreferencesGroup::builder().title("Status").build();
    if let Some(e) = &s.error {
        status.add(&feedback_row(e, Tone::Error));
    }
    let status_row = adw::ActionRow::builder().title("Status").build();
    let (t, i, tone) = s.status_chip();
    status_row.add_suffix(&chip(t, i, tone));
    status.add(&status_row);

    if !s.enabled {
        status.add(&text_row(
            if s.providers_available {
                "Sign in with the same account on each computer, enter your sync password, and your snippets follow you. A shared folder works too. Everything is encrypted with your sync password. Experimental: not part of the supported 1.0 features."
            } else {
                "Keep your snippets in step across your computers through a folder that Nextcloud, Dropbox, Syncthing or a network share keeps in step. Keyloom never signs in: that app moves the files. Everything is encrypted with your sync password; the folder's provider sees only encrypted files. Experimental: not part of the supported 1.0 features."
            },
            false,
        ));
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.set_margin_top(12);
        let set_up = button("Set _Up Sync…", Some("suggested-action"));
        let join = button("_Join from Another Computer…", None);
        bar.append(&set_up);
        bar.append(&join);
        let_shrink(&bar);
        status.add(&bar);
        for (b, joining) in [(&set_up, false), (&join, true)] {
            b.connect_clicked(glib::clone!(
                #[strong]
                ctx,
                #[strong]
                shell,
                move |_| join_dialog(&ctx, &shell, joining)
            ));
        }
        groups.push(status);
    } else {
        if let Some(account) = &s.account {
            let row = adw::ActionRow::builder()
                .title("Account")
                .subtitle("Keyloom's own app folder in this account. Only encrypted files are written there; Keyloom can't see your other files.")
                .build();
            let v = gtk::Label::new(Some(account));
            v.add_css_class("dim-label");
            v.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
            row.add_suffix(&v);
            status.add(&row);
        } else {
            let row = adw::ActionRow::builder()
                .title("Storage location")
                .subtitle(glib::markup_escape_text(&s.folder).as_str())
                .activatable(true)
                .tooltip_text("Show in Files")
                .build();
            row.set_subtitle_selectable(true);
            row.add_suffix(&gtk::Image::from_icon_name("folder-open-symbolic"));
            row.update_property(&[gtk::accessible::Property::Label(&format!(
                "Show sync folder in Files: {}",
                s.folder
            ))]);
            let folder = PathBuf::from(&s.folder);
            row.connect_activated(glib::clone!(
                #[strong]
                shell,
                move |_| show_in_files(Some(&shell.window), &folder)
            ));
            status.add(&row);
        }
        status.add(&crate::settings::value_row("This computer", &s.device_name).0);
        let last = adw::ActionRow::builder()
            .title("Last sync")
            .subtitle(s.last_success.as_ref().map_or("Never".into(), format_date))
            .build();
        let now = button("Sync _Now", None);
        now.set_sensitive(!s.running);
        now.connect_clicked(glib::clone!(
            #[strong]
            ctx,
            move |_| {
                ctx.model.borrow_mut().sync.request_sync();
                ctx.notify();
            }
        ));
        last.add_suffix(&now);
        status.add(&last);
        if let (Some(e), false) = (&s.last_error, s.needs_password) {
            status.add(&feedback_row(e, Tone::Warning));
        }
        let conflicts = adw::ActionRow::builder().title("Conflicts").build();
        if s.conflicts == 0 {
            conflicts.add_suffix(&chip("None", "emblem-ok-symbolic", Tone::Success));
        } else {
            conflicts.set_subtitle("Choose which version to keep.");
            conflicts.add_suffix(&chip(
                &s.conflicts.to_string(),
                "dialog-warning-symbolic",
                Tone::Warning,
            ));
            let resolve = button("_Resolve…", None);
            resolve.connect_clicked(glib::clone!(
                #[strong]
                ctx,
                #[strong]
                shell,
                move |_| conflicts_dialog(&ctx, &shell)
            ));
            conflicts.add_suffix(&resolve);
        }
        status.add(&conflicts);
        if s.file_secrets {
            status.add(&feedback_row("No keyring service (GNOME Keyring or KWallet) answered, so Keyloom keeps the sync key and sign-ins in a file only you can read. Install and unlock a keyring to keep them there instead.", Tone::Warning));
        }
        groups.push(status);

        let devices = adw::PreferencesGroup::builder()
            .title("Connected computers")
            .description("Removing a computer ignores its changes. You then choose a new sync password, so it can't read new ones.")
            .build();
        if s.peers.is_empty() {
            devices.add(&text_row("No other computers have synced yet.", true));
        }
        for peer in &s.peers {
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&peer.name).as_str())
                .subtitle(peer.last_seen.as_ref().map_or("Not seen yet".into(), |d| {
                    format!("Last seen {}", format_date(d))
                }))
                .build();
            if peer.removed {
                row.add_suffix(&chip("Removed", "window-close-symbolic", Tone::Neutral));
            } else {
                let remove = button("Remove…", None);
                remove.update_property(&[gtk::accessible::Property::Label(&format!(
                    "Remove {}…",
                    peer.name
                ))]);
                remove.set_sensitive(!busy.get() && s.has_password);
                if !s.has_password {
                    remove.set_tooltip_text(Some("Set a sync password first."));
                }
                let (id, name) = (peer.device_id.clone(), peer.name.clone());
                remove.connect_clicked(glib::clone!(
                    #[strong]
                    ctx,
                    #[strong]
                    shell,
                    #[strong]
                    busy,
                    move |_| remove_device(&ctx, &shell, &busy, &id, &name)
                ));
                row.add_suffix(&remove);
            }
            devices.add(&row);
        }
        groups.push(devices);

        let password = adw::PreferencesGroup::builder()
            .title("Sync password")
            .description(format!(
                "A new device needs only your {} and this password. Neither Keyloom nor your storage provider can read your snippets without it. Forgot it? Choose Change Sync Password on any computer that still syncs.",
                if s.account.is_some() { "account" } else { "sync folder" }
            ))
            .build();
        if !s.has_key {
            password.add(&feedback_row("Sync isn't set up on this computer anymore. Turn off sync, then set it up again with your sync password.", Tone::Warning));
        } else if s.needs_password {
            password.add(&feedback_row(
                "The sync password was changed on another device. Enter the new one to keep syncing.",
                Tone::Warning,
            ));
            unlock.set_sensitive(!busy.get());
            password.add(unlock);
            *unlock_group.borrow_mut() = Some(password.clone());
        } else if !s.has_password {
            password.add(&feedback_row(
                "Set a sync password so your other devices can join with it.",
                Tone::Warning,
            ));
        }
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.set_margin_top(12);
        let change = button(
            if s.has_password {
                "_Change Sync Password…"
            } else {
                "_Set Sync Password…"
            },
            None,
        );
        change.set_sensitive(!busy.get() && s.has_key);
        change.connect_clicked(glib::clone!(
            #[strong]
            ctx,
            #[strong]
            shell,
            move |_| password_dialog(&ctx, &shell)
        ));
        let off = button("_Turn Off Sync…", Some("destructive-action"));
        off.set_sensitive(!busy.get());
        let has_password = s.has_password;
        off.connect_clicked(glib::clone!(
            #[strong]
            ctx,
            #[strong]
            shell,
            move |_| {
                let ctx = ctx.clone();
                confirm(
                    &shell.window,
                    "Turn off sync?",
                    "Your snippets stay on this computer. To turn sync back on, set it up again with your sync password.",
                    "Turn Off Sync",
                    true,
                    move || {
                        // A group from before sync passwords keeps its key: without a password there'd be no way back.
                        let result = ctx.model.borrow_mut().sync.disable(has_password);
                        if let Err(e) = result {
                            ctx.model.borrow_mut().sync.error = Some(UserMessage::text(&e));
                        }
                        ctx.notify();
                    },
                );
            }
        ));
        bar.append(&change);
        bar.append(&off);
        let_shrink(&bar);
        password.add(&bar);
        groups.push(password);
    }

    let what = adw::PreferencesGroup::builder().title("What syncs").build();
    what.add(&text_row(
        "Snippets, folders and templates, and variables you mark Sync in Settings → Templates.",
        false,
    ));
    what.add(&text_row(
        "Never: typed text, the clipboard, counters, sensitive variables or logs.",
        false,
    ));
    what.add(&text_row("Encryption protects the sync location. The database on each computer is protected by your user account and disk encryption, as before. Sync runs only while Keyloom is open.", true));
    groups.push(what);
    groups
}

/// Lets a button row's labels ellipsize, so its minimum width stays under the page clamp's tightening threshold
/// and the Sync page lines up with the other pages (at normal widths nothing is cut).
fn let_shrink(bar: &gtk::Box) {
    let mut child = bar.first_child();
    while let Some(c) = child {
        if let Some(label) = c
            .downcast_ref::<gtk::Button>()
            .and_then(|b| b.child())
            .and_downcast::<gtk::Label>()
        {
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        }
        child = c.next_sibling();
    }
}

fn remove_device(ctx: &Ctx, shell: &Shell, busy: &Rc<Cell<bool>>, id: &str, name: &str) {
    let (ctx, shell2, busy, id) = (ctx.clone(), shell.clone(), busy.clone(), id.to_string());
    confirm(
        &shell.window,
        &format!("Remove {name}?"),
        "Its changes are ignored from now on. Next, choose a new sync password so it can't read new changes; your other devices ask for it once.",
        "Remove and Change Password…",
        true,
        move || {
            busy.set(true);
            let (c2, s2, b2) = (ctx.clone(), shell2.clone(), busy.clone());
            ctx.model
                .borrow_mut()
                .sync
                .remove_device(&id, move |s, result| {
                    if let Err(e) = &result {
                        s.error = Some(UserMessage::text(e));
                    }
                    glib::idle_add_local_once(move || {
                        b2.set(false);
                        if result.is_ok() {
                            password_dialog(&c2, &s2);
                        }
                        c2.notify();
                    });
                });
            ctx.notify();
        },
    );
}

// MARK: dialogs

/// A dialog with Cancel and a primary button in its header bar, around a preferences page.
struct Sheet {
    dialog: adw::Dialog,
    primary: gtk::Button,
    content: adw::PreferencesPage,
    error: adw::PreferencesGroup,
    error_rows: DynamicRows,
}

impl Sheet {
    fn new(title: &str, primary: &str, width: i32) -> Self {
        let dialog = adw::Dialog::builder()
            .title(title)
            .content_width(width)
            .build();
        let header = adw::HeaderBar::builder()
            .show_start_title_buttons(false)
            .show_end_title_buttons(false)
            .build();
        let cancel = gtk::Button::with_mnemonic("_Cancel");
        cancel.connect_clicked(glib::clone!(
            #[weak]
            dialog,
            move |_| {
                dialog.close();
            }
        ));
        let primary = gtk::Button::with_mnemonic(primary);
        primary.add_css_class("suggested-action");
        primary.set_sensitive(false);
        header.pack_start(&cancel);
        header.pack_end(&primary);
        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        let content = adw::PreferencesPage::new();
        let error = adw::PreferencesGroup::new();
        content.add(&error);
        view.set_content(Some(&content));
        dialog.set_child(Some(&view));
        dialog.set_default_widget(Some(&primary));
        Sheet {
            dialog,
            primary,
            content,
            error,
            error_rows: DynamicRows::default(),
        }
    }

    /// Adds a group above the error group.
    fn add(&self, group: &adw::PreferencesGroup) {
        self.content.remove(&self.error);
        self.content.add(group);
        self.content.add(&self.error);
    }

    fn show_error(&self, message: Option<&str>) {
        self.error_rows.clear(&self.error);
        if let Some(m) = message {
            self.error_rows
                .add(&self.error, &feedback_row(m, Tone::Error));
        }
    }
}

fn provider_label(kind: CloudProviderKind) -> &'static str {
    match kind {
        CloudProviderKind::GoogleDrive => "Continue with Google",
        CloudProviderKind::OneDrive => "Continue with Microsoft",
    }
}

/// Set up (a new group, choosing a password) or join (entering it). The coordinator joins whenever the location
/// already has a key file, so picking the "wrong" button still works.
pub(crate) fn join_dialog(ctx: &Ctx, shell: &Shell, join: bool) {
    let sheet = Rc::new(Sheet::new(
        if join { "Join Sync" } else { "Set Up Sync" },
        if join { "_Join" } else { "Set _Up" },
        480,
    ));
    let folder: Rc<RefCell<Option<PathBuf>>> = Rc::default();
    let signed_in: Rc<RefCell<Option<(CloudProviderKind, String)>>> = Rc::default();
    let signing: Rc<RefCell<Option<(CloudProviderKind, SignInHandle)>>> = Rc::default();
    let connecting = Rc::new(Cell::new(false));
    let refresh: Again = Rc::default();
    let again = {
        let refresh = refresh.clone();
        move || {
            if let Some(r) = refresh.borrow().clone() {
                r();
            }
        }
    };

    // Sign in (hidden when this build has no client IDs)
    let providers: Vec<_> = CloudSync::shared().providers().to_vec();
    let sign_in = adw::PreferencesGroup::builder()
        .title("Sign in")
        .description("Use the same account on every device. Keyloom writes only encrypted files to its own private app folder there, and can't see your other files.")
        .build();
    let account_row = adw::ActionRow::builder().title("Account").build();
    let use_folder = button("Use a _Folder Instead", None);
    account_row.add_suffix(&use_folder);
    sign_in.add(&account_row);
    let mut provider_rows = Vec::new();
    for p in &providers {
        let row = adw::ActionRow::builder()
            .title(provider_label(p.kind))
            .activatable(true)
            .tooltip_text(format!(
                "Opens {} sign-in in your browser. Keyloom gets access to its own app folder only.",
                p.display_name
            ))
            .build();
        row.add_prefix(&gtk::Image::from_icon_name("avatar-default-symbolic"));
        let spinner = gtk::Spinner::new();
        spinner.update_property(&[gtk::accessible::Property::Label("Waiting for sign-in")]);
        row.add_suffix(&spinner);
        let provider = p.clone();
        row.connect_activated(glib::clone!(
            #[strong]
            sheet,
            #[strong]
            signing,
            #[strong]
            signed_in,
            #[strong]
            folder,
            #[strong]
            again,
            #[strong]
            provider,
            move |_| {
                sheet.show_error(None);
                let mut handle =
                    match CloudSync::shared().begin_sign_in(provider.clone(), Arc::new(|| {})) {
                        Ok(h) => h,
                        Err(e) => return sheet.show_error(Some(&UserMessage::text(&e))),
                    };
                // The result is waited for off the main loop; the handle stays here for Cancel.
                let (_unused, placeholder) = mpsc::channel();
                let result = std::mem::replace(&mut handle.result, placeholder);
                *signing.borrow_mut() = Some((provider.kind, handle));
                again();
                let (sheet, signing, signed_in, folder, again, kind) = (
                    sheet.clone(),
                    signing.clone(),
                    signed_in.clone(),
                    folder.clone(),
                    again.clone(),
                    provider.kind,
                );
                glib::spawn_future_local(async move {
                    let outcome = gio::spawn_blocking(move || result.recv()).await;
                    signing.borrow_mut().take();
                    match outcome {
                        Ok(Ok(Ok(creds))) => {
                            *signed_in.borrow_mut() = Some((kind, creds.account));
                            *folder.borrow_mut() = None;
                        }
                        Ok(Ok(Err(e))) => {
                            let m = UserMessage::text(&e);
                            if !m.to_lowercase().contains("cancel") {
                                sheet.show_error(Some(&m));
                            }
                        }
                        _ => sheet.show_error(Some("The sign-in ended unexpectedly.")),
                    }
                    again();
                });
            }
        ));
        sign_in.add(&row);
        provider_rows.push((p.clone(), row, spinner));
    }
    let cancel_sign_in = adw::ActionRow::builder()
        .title("Cancel Sign-In")
        .activatable(true)
        .build();
    sign_in.add(&cancel_sign_in);
    if !providers.is_empty() {
        sheet.add(&sign_in);
    }

    // Folder
    let folder_group = adw::PreferencesGroup::builder()
        .title(if providers.is_empty() { "Folder" } else { "Or use a folder" })
        .description("A folder your computers share, kept in step by an app such as Nextcloud, Dropbox or Syncthing. Only encrypted files are written there.")
        .build();
    let folder_row = adw::ActionRow::builder()
        .title("Folder")
        .subtitle("None")
        .build();
    let choose = button("_Choose…", None);
    folder_row.add_suffix(&choose);
    folder_group.add(&folder_row);
    let home = glib::home_dir();
    let mut cloud_rows = Vec::new();
    for location in CloudFolders::available(&home) {
        let target = location.path.join(CloudFolders::SYNC_FOLDER_NAME);
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&location.name).as_str())
            .subtitle(format!(
                "Uses the “{}” folder in {}. Choose the same on every computer.",
                CloudFolders::SYNC_FOLDER_NAME,
                location.name
            ))
            .activatable(true)
            .build();
        let check = gtk::Image::from_icon_name("object-select-symbolic");
        check.update_property(&[gtk::accessible::Property::Label("Selected")]);
        row.add_suffix(&check);
        row.connect_activated(glib::clone!(
            #[strong]
            folder,
            #[strong]
            target,
            #[strong]
            again,
            move |_| {
                *folder.borrow_mut() = Some(target.clone());
                again();
            }
        ));
        folder_group.add(&row);
        cloud_rows.push((target, row, check));
    }
    sheet.add(&folder_group);

    let device = adw::PreferencesGroup::new();
    let name = adw::EntryRow::builder()
        .title("This computer's name")
        .text(glib::host_name().as_str())
        .build();
    device.add(&name);
    sheet.add(&device);

    let password_group = adw::PreferencesGroup::builder()
        .description(if join {
            "The password you chose when you set up sync on your other device.".to_string()
        } else {
            PasswordRules::hint() + " You'll enter it once on each other device."
        })
        .build();
    let password = adw::PasswordEntryRow::builder()
        .title(if join {
            "Sync password"
        } else {
            "Choose a sync password"
        })
        .build();
    let confirm_row = adw::PasswordEntryRow::builder()
        .title("Confirm password")
        .build();
    password_group.add(&password);
    if !join {
        password_group.add(&confirm_row);
    }
    sheet.add(&password_group);

    let refresh_fn: Rc<dyn Fn()> = {
        let (sheet, folder, signed_in, signing, connecting) = (
            sheet.clone(),
            folder.clone(),
            signed_in.clone(),
            signing.clone(),
            connecting.clone(),
        );
        let (password, confirm_row, folder_group) =
            (password.clone(), confirm_row.clone(), folder_group.clone());
        let (account_row, cancel_sign_in) = (account_row.clone(), cancel_sign_in.clone());
        Rc::new(move || {
            let signed = signed_in.borrow().clone();
            let waiting = signing.borrow().as_ref().map(|(k, _)| *k);
            account_row.set_visible(signed.is_some());
            if let Some((_, account)) = &signed {
                account_row.set_subtitle(&glib::markup_escape_text(account));
            }
            for (p, row, spinner) in &provider_rows {
                row.set_visible(signed.is_none());
                row.set_sensitive(waiting.is_none());
                spinner.set_visible(waiting == Some(p.kind));
                spinner.set_spinning(waiting == Some(p.kind));
            }
            cancel_sign_in.set_visible(waiting.is_some());
            folder_group.set_visible(signed.is_none());
            let chosen = folder.borrow().clone();
            folder_row_subtitle(&folder_row, chosen.as_ref());
            for (target, _row, check) in &cloud_rows {
                check.set_visible(chosen.as_ref() == Some(target));
            }
            let pw = password.text();
            let ok_password = if join {
                !pw.is_empty()
            } else {
                PasswordRules::is_valid_new(&pw, &confirm_row.text())
            };
            sheet.primary.set_label(if signed.is_some() {
                "_Continue"
            } else if join {
                "_Join"
            } else {
                "Set _Up"
            });
            sheet.primary.set_use_underline(true);
            sheet.primary.set_sensitive(
                !connecting.get() && (signed.is_some() || chosen.is_some()) && ok_password,
            );
        })
    };
    *refresh.borrow_mut() = Some(refresh_fn.clone());
    for entry in [&password, &confirm_row] {
        let again = again.clone();
        entry.connect_changed(move |_| again());
    }

    choose.connect_clicked(glib::clone!(
        #[strong]
        folder,
        #[strong]
        again,
        #[strong]
        shell,
        move |_| {
            let dialog = gtk::FileDialog::builder()
                .title("Choose a Folder That Your Computers Share")
                .accept_label("Choose")
                .modal(true)
                .build();
            let (folder, again) = (folder.clone(), again.clone());
            dialog.select_folder(Some(&shell.window), gio::Cancellable::NONE, move |r| {
                if let Some(p) = r.ok().and_then(|f| f.path()) {
                    *folder.borrow_mut() = Some(p);
                    again();
                }
            });
        }
    ));
    use_folder.connect_clicked(glib::clone!(
        #[strong]
        signed_in,
        #[strong]
        again,
        move |_| {
            *signed_in.borrow_mut() = None;
            again();
        }
    ));
    cancel_sign_in.connect_activated(glib::clone!(
        #[strong]
        signing,
        move |_| {
            if let Some((_, h)) = signing.borrow().as_ref() {
                h.cancel();
            }
        }
    ));
    // Closing the sheet ends a waiting sign-in.
    sheet.dialog.connect_closed(glib::clone!(
        #[strong]
        signing,
        move |_| {
            if let Some((_, h)) = signing.borrow().as_ref() {
                h.cancel();
            }
        }
    ));

    let submit = glib::clone!(
        #[strong]
        ctx,
        #[strong]
        sheet,
        #[strong]
        folder,
        #[strong]
        signed_in,
        #[strong]
        connecting,
        #[strong]
        again,
        #[weak]
        password,
        #[weak]
        name,
        move || {
            if !sheet.primary.is_sensitive() {
                return;
            }
            sheet.show_error(None);
            connecting.set(true);
            again();
            let (pw, device) = (password.text().to_string(), name.text().trim().to_string());
            let (s2, c2, a2, ctx2) = (
                sheet.clone(),
                connecting.clone(),
                again.clone(),
                ctx.clone(),
            );
            let done = move |_: &mut SyncCoordinator, result: Result<bool, _>| {
                let result = result.map_err(|e| UserMessage::text(&e));
                glib::idle_add_local_once(move || {
                    c2.set(false);
                    match result {
                        Ok(_) => {
                            s2.dialog.close();
                        }
                        Err(m) => {
                            s2.show_error(Some(&m));
                            a2();
                        }
                    }
                    ctx2.notify();
                });
            };
            let signed = signed_in.borrow().clone();
            if let Some((kind, account)) = signed {
                ctx.model.borrow_mut().sync.connect_provider(
                    kind.as_str(),
                    &account,
                    &pw,
                    &device,
                    done,
                );
            } else if let Some(target) = folder.borrow().clone() {
                // A preset's "Keyloom Sync" folder may not exist yet on the first computer.
                if target
                    .file_name()
                    .is_some_and(|n| n == CloudFolders::SYNC_FOLDER_NAME)
                {
                    if let Err(e) = std::fs::create_dir_all(&target) {
                        connecting.set(false);
                        sheet.show_error(Some(&format!(
                            "Keyloom couldn't create {}: {e}",
                            target.display()
                        )));
                        return again();
                    }
                }
                ctx.model
                    .borrow_mut()
                    .sync
                    .connect_folder(&target, &pw, &device, done);
            }
            ctx.notify();
        }
    );
    sheet.primary.connect_clicked({
        let submit = submit.clone();
        move |_| submit()
    });
    let last = if join {
        password.clone()
    } else {
        confirm_row.clone()
    };
    last.connect_entry_activated(move |_| submit());

    refresh_fn();
    sheet.dialog.present(Some(&shell.window));
}

fn folder_row_subtitle(row: &adw::ActionRow, folder: Option<&PathBuf>) {
    row.set_subtitle(&glib::markup_escape_text(
        &folder.map_or("None".into(), |f| f.to_string_lossy().into_owned()),
    ));
}

/// Sets or changes the sync password. Changing it also replaces the group's key.
pub(crate) fn password_dialog(ctx: &Ctx, shell: &Shell) {
    let has_password = ctx.model.borrow().sync.has_password();
    let sheet = Rc::new(Sheet::new(
        if has_password {
            "Change Sync Password"
        } else {
            "Set Sync Password"
        },
        "_Save",
        440,
    ));
    let group = adw::PreferencesGroup::builder()
        .description(
            PasswordRules::hint()
                + " Your other devices ask for it once. Devices you removed can't read new changes.",
        )
        .build();
    let password = adw::PasswordEntryRow::builder()
        .title("New password")
        .build();
    let confirm_row = adw::PasswordEntryRow::builder()
        .title("Confirm password")
        .build();
    group.add(&password);
    group.add(&confirm_row);
    sheet.add(&group);
    let saving = Rc::new(Cell::new(false));
    let validate = glib::clone!(
        #[strong]
        sheet,
        #[strong]
        saving,
        #[weak]
        password,
        #[weak]
        confirm_row,
        move || {
            sheet.primary.set_sensitive(
                !saving.get() && PasswordRules::is_valid_new(&password.text(), &confirm_row.text()),
            )
        }
    );
    for e in [&password, &confirm_row] {
        let v = validate.clone();
        e.connect_changed(move |_| v());
    }
    let save = glib::clone!(
        #[strong]
        ctx,
        #[strong]
        sheet,
        #[strong]
        saving,
        #[strong]
        validate,
        #[weak]
        password,
        move || {
            if !sheet.primary.is_sensitive() {
                return;
            }
            saving.set(true);
            validate();
            let (s2, sv, v2, c2) = (sheet.clone(), saving.clone(), validate.clone(), ctx.clone());
            ctx.model
                .borrow_mut()
                .sync
                .change_password(&password.text(), move |_, result| {
                    let result = result.map_err(|e| UserMessage::text(&e));
                    glib::idle_add_local_once(move || {
                        sv.set(false);
                        match result {
                            Ok(_) => {
                                s2.dialog.close();
                            }
                            Err(m) => {
                                s2.show_error(Some(&m));
                                v2();
                            }
                        }
                        c2.notify();
                    });
                });
            ctx.notify();
        }
    );
    sheet.primary.connect_clicked({
        let save = save.clone();
        move |_| save()
    });
    confirm_row.connect_entry_activated(move |_| save());
    sheet.dialog.present(Some(&shell.window));
}

fn kind_title(kind: SyncRecordKind) -> &'static str {
    match kind {
        SyncRecordKind::Snippet => "Snippet",
        SyncRecordKind::Folder => "Folder",
        SyncRecordKind::Variable => "Variable",
    }
}

fn side_card(heading: &str, icon: &str, side: Option<&ConflictSide>) -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
    card.add_css_class("card");
    card.set_hexpand(true);
    let inner = gtk::Box::new(gtk::Orientation::Vertical, 4);
    inner.set_margin_top(12);
    inner.set_margin_bottom(12);
    inner.set_margin_start(12);
    inner.set_margin_end(12);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    head.append(&gtk::Image::from_icon_name(icon));
    let h = gtk::Label::new(Some(heading));
    h.add_css_class("heading");
    h.set_accessible_role(gtk::AccessibleRole::Heading);
    head.append(&h);
    inner.append(&head);
    match side {
        Some(s) => {
            let title = gtk::Label::new(Some(&s.title));
            title.add_css_class("monospace");
            title.set_xalign(0.0);
            title.set_selectable(true);
            inner.append(&title);
            for line in &s.lines {
                let l = crate::settings::text(line);
                l.set_lines(6);
                l.set_ellipsize(gtk::pango::EllipsizeMode::End);
                l.set_selectable(true);
                if s.deleted {
                    l.add_css_class("dim-label");
                }
                inner.append(&l);
            }
            let meta = gtk::Label::new(Some(&format!(
                "{}, {}",
                s.device,
                format_date(&s.modified_at)
            )));
            meta.add_css_class("dim-label");
            meta.add_css_class("caption");
            meta.set_xalign(0.0);
            inner.append(&meta);
        }
        None => {
            let l = gtk::Label::new(Some("Not on this computer"));
            l.add_css_class("dim-label");
            l.set_xalign(0.0);
            inner.append(&l);
        }
    }
    card.append(&inner);
    card
}

/// Local and remote side by side, with Keep Mine / Keep Theirs / Keep Both.
pub(crate) fn conflicts_dialog(ctx: &Ctx, shell: &Shell) {
    let dialog = adw::Dialog::builder()
        .title("Conflicts")
        .content_width(680)
        .content_height(480)
        .build();
    let header = adw::HeaderBar::builder()
        .show_start_title_buttons(false)
        .show_end_title_buttons(false)
        .build();
    let done = gtk::Button::with_mnemonic("_Done");
    done.add_css_class("suggested-action");
    done.connect_clicked(glib::clone!(
        #[weak]
        dialog,
        move |_| {
            dialog.close();
        }
    ));
    header.pack_end(&done);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&header);
    let footer = crate::settings::text(
        "Keep Mine keeps this computer's version. Keep Theirs takes the other computer's. Keep Both keeps yours and adds theirs as a disabled snippet with a conflict-… shortcut.",
    );
    footer.add_css_class("dim-label");
    footer.set_margin_start(18);
    footer.set_margin_end(18);
    footer.set_margin_top(6);
    footer.set_margin_bottom(12);
    view.add_bottom_bar(&footer);
    dialog.set_child(Some(&view));
    dialog.set_default_widget(Some(&done));

    let rebuild: Again = Rc::default();
    let rebuild_fn: Rc<dyn Fn()> = {
        let (ctx, view, rebuild) = (ctx.clone(), view.clone(), rebuild.clone());
        Rc::new(move || {
            let (items, error): (Vec<ConflictItem>, Option<String>) = {
                let m = ctx.model.borrow();
                (m.sync.conflicts().to_vec(), m.sync.error.clone())
            };
            if items.is_empty() && error.is_none() {
                let status = adw::StatusPage::builder()
                    .icon_name("emblem-ok-symbolic")
                    .title("No Conflicts")
                    .build();
                view.set_content(Some(&status));
                return;
            }
            let list = gtk::Box::new(gtk::Orientation::Vertical, 18);
            list.set_margin_top(12);
            list.set_margin_bottom(12);
            list.set_margin_start(18);
            list.set_margin_end(18);
            if let Some(e) = error {
                let l = gtk::ListBox::new();
                l.add_css_class("boxed-list");
                l.append(&feedback_row(&e, Tone::Error));
                list.append(&l);
            }
            for c in items {
                let item = gtk::Box::new(gtk::Orientation::Vertical, 6);
                let kind = gtk::Label::new(Some(kind_title(c.kind)));
                kind.add_css_class("dim-label");
                kind.add_css_class("caption-heading");
                kind.set_xalign(0.0);
                item.append(&kind);
                let sides = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                sides.set_homogeneous(true);
                sides.append(&side_card(
                    "This computer (Mine)",
                    "computer-symbolic",
                    c.local.as_ref(),
                ));
                sides.append(&side_card(
                    "Other computer (Theirs)",
                    "network-server-symbolic",
                    Some(&c.remote),
                ));
                item.append(&sides);
                let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                buttons.set_halign(gtk::Align::End);
                // None is the default: neither side is the safer choice.
                let mut choices = vec![
                    ("Keep Mine", SyncConflictResolution::KeepLocal),
                    ("Keep Theirs", SyncConflictResolution::KeepRemote),
                ];
                if c.can_keep_both() {
                    choices.push(("Keep Both", SyncConflictResolution::KeepBoth));
                }
                for (label, resolution) in choices {
                    let b = gtk::Button::with_label(label);
                    if resolution == SyncConflictResolution::KeepBoth {
                        b.set_tooltip_text(Some("Keeps yours and adds theirs as a disabled copy with a conflict-… shortcut, to compare and merge by hand."));
                    }
                    let id = c.id;
                    b.connect_clicked(glib::clone!(
                        #[strong]
                        ctx,
                        #[strong]
                        rebuild,
                        move |_| {
                            ctx.model.borrow_mut().sync.resolve(id, resolution);
                            ctx.notify();
                            call(&rebuild);
                        }
                    ));
                    buttons.append(&b);
                }
                item.append(&buttons);
                list.append(&item);
            }
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vexpand(true)
                .child(&list)
                .build();
            view.set_content(Some(&scroll));
        })
    };
    *rebuild.borrow_mut() = Some(rebuild_fn.clone());
    rebuild_fn();
    dialog.present(Some(&shell.window));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_rules_count_characters_and_need_a_match() {
        let ten = "abcdefghij";
        assert!(PasswordRules::is_valid_new(ten, ten));
        assert!(!PasswordRules::is_valid_new("abcdefghi", "abcdefghi"));
        assert!(!PasswordRules::is_valid_new(ten, "abcdefghiJ"));
        // Ten user-perceived characters, more code points: still valid, as the sync password counts graphemes.
        let accents = "e\u{301}".repeat(10);
        assert!(PasswordRules::is_valid_new(&accents, &accents));
        let nine = "e\u{301}".repeat(9);
        assert!(!PasswordRules::is_valid_new(&nine, &nine));
        assert!(PasswordRules::hint().contains("at least 10 characters"));
    }

    #[test]
    fn status_chip_puts_the_password_first() {
        assert_eq!(fixtures::off().status_chip().0, "Off");
        assert_eq!(fixtures::connected().status_chip().0, "Connected");
        assert_eq!(
            fixtures::needs_password().status_chip().0,
            "Password needed"
        );
        let mut s = fixtures::connected();
        s.running = true;
        assert_eq!(s.status_chip().0, "Syncing");
        s.has_key = false;
        assert_eq!(s.status_chip().0, "Key missing");
        s.last_error = Some("x".into());
        assert_eq!(s.status_chip().0, "Error");
        s.needs_password = true;
        assert_eq!(s.status_chip().0, "Password needed");
    }
}
