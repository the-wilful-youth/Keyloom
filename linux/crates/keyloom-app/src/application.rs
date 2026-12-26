//! The application (port of `KeyloomApp.swift` + `AppDelegate`): single-instance `adw::Application`, D-Bus activatable
//! (`--gapplication-service` is handled by GApplication), `--login` starts in the tray only, actions with accelerators,
//! the waker that pumps `AppModel` on the main loop, launch (What's New, forms, sync, backups, update checks), the
//! update flow (`UpdateFlow` in `ArchiveTransfer.swift`), quit confirmation and About.
//!
//! Application actions (`app.<name>`), usable from the tray and other windows: `new-snippet`, `new-folder`, `search`,
//! `save`, `duplicate`, `toggle-enabled`, `toggle-inspector`, `examples`, `import`, `export`, `backup`, `restore`,
//! `settings`, `check-for-updates`, `delete-all`, `whats-new`, `releases`, `about`, `open` (show the main window), `show-forms`
//! (activated by the agent over D-Bus), `quit`.

use std::cell::{Cell, RefCell};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use keyloom_appmodel::app::{AUTO_BACKUP_CHECK_INTERVAL, AppModel, PendingAction};
use keyloom_appmodel::data_services::{ExportFormat, ExportScope};
use keyloom_appmodel::library::SnippetLibrary;
use keyloom_appmodel::settings::Setting;
use keyloom_appmodel::update_checker::{UpdateChecker, UpdateState};
use keyloom_appmodel::update_installer::UpdateInstaller;
use keyloom_appmodel::whats_new::WhatsNew;
use keyloom_core::paths::APP_ID;
use keyloom_storage::{SnippetStore, TestIsolation};

use crate::shared::Ctx;
use crate::{archive, form_window, main_window, settings, style, tray, whats_new};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
    /// Launched with `--login`: the first activation shows no window.
    static LOGIN: Cell<bool> = const { Cell::new(false) };
    /// Keeps the app running without windows while the tray icon is shown.
    static HOLD: RefCell<Option<gio::ApplicationHoldGuard>> = const { RefCell::new(None) };
    static FLOW: RefCell<UpdateFlow> = RefCell::default();
    static FORM_SHOWN: Cell<bool> = const { Cell::new(false) };
    static MONITOR: RefCell<Option<gio::FileMonitor>> = const { RefCell::new(None) };
}

/// One pump scheduled at a time, however many workers wake us.
static PUMP_SCHEDULED: AtomicBool = AtomicBool::new(false);

#[derive(Default)]
struct UpdateFlow {
    /// A manual check is running; its outcome gets an alert.
    manual: bool,
    /// Install and Restart was chosen: (version, notes, can install) once the download is verified.
    installing: Option<(String, String, bool)>,
    /// The daily check downloaded an update; offered when a Keyloom window is active.
    waiting: bool,
}

pub fn run() -> glib::ExitCode {
    #[cfg(debug_assertions)]
    {
        let args: Vec<String> = std::env::args().collect();
        if args.get(1).map(String::as_str) == Some("--screenshot") {
            return crate::screenshot::run(&args[2..]);
        }
    }
    TestIsolation::enforce("keyloom-app"); // before the model opens a database (fail closed)
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.add_main_option(
        keyloom_service::LOGIN_ARGUMENT.trim_start_matches('-'),
        glib::Char::from(0u8),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Start in the background (tray icon only), as at login",
        None,
    );
    app.connect_handle_local_options(|app, options| {
        if options.contains("login") {
            // Already running: a login launch has nothing to show.
            if app.register(None::<&gio::Cancellable>).is_ok() && app.is_remote() {
                return std::ops::ControlFlow::Break(glib::ExitCode::SUCCESS);
            }
            LOGIN.set(true);
        }
        std::ops::ControlFlow::Continue(())
    });
    app.connect_startup(startup);
    app.connect_activate(|app| {
        if LOGIN.replace(false) {
            if !shows_tray() {
                app.quit(); // no tray: nothing to show, the agent keeps expanding
            }
            return;
        }
        if let Some(ctx) = ctx() {
            main_window::present(&ctx, None);
        }
    });
    app.run()
}

/// The application's context (None before startup).
pub fn ctx() -> Option<Ctx> {
    CTX.with(|c| c.borrow().clone())
}

fn shows_tray() -> bool {
    ctx().is_some_and(|c| c.model.borrow().settings.show_menu_bar_icon())
}

/// Schedules `pump` on the main loop; safe from any thread.
pub fn waker() -> keyloom_appmodel::sync_coordinator::Waker {
    Arc::new(|| {
        if !PUMP_SCHEDULED.swap(true, Ordering::SeqCst) {
            // Always deferred (an idle source, not `invoke`, which runs at once on the main thread): the caller may
            // hold the model.
            glib::idle_add_once(|| {
                PUMP_SCHEDULED.store(false, Ordering::SeqCst);
                pump();
            });
        }
    })
}

/// Applies finished background work, then lets every window re-read state.
fn pump() {
    let Some(ctx) = ctx() else { return };
    ctx.model.borrow_mut().pump();
    ctx.library.borrow_mut().reload_if_changed();
    process_update_flow(&ctx);
    present_form_if_needed(&ctx);
    let enabled = update_action_enabled(ctx.model.borrow().updates.state());
    if let Some(a) = ctx
        .app
        .lookup_action("check-for-updates")
        .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
    {
        a.set_enabled(enabled);
    }
    ctx.notify();
}

fn present_form_if_needed(ctx: &Ctx) {
    let open = ctx
        .model
        .borrow()
        .forms
        .session()
        .is_some_and(|s| s.phase().is_open());
    if open && !FORM_SHOWN.replace(true) {
        form_window::present(ctx, None);
    } else if !open {
        FORM_SHOWN.set(false);
    }
}

fn startup(app: &adw::Application) {
    style::load();
    let ctx = Ctx::new(app.clone(), AppModel::system(), SnippetLibrary::standard());
    CTX.with(|c| *c.borrow_mut() = Some(ctx.clone()));
    {
        let mut m = ctx.model.borrow_mut();
        m.set_waker(waker());
        style::apply_appearance(m.settings.appearance());
        m.settings.observe(|setting| {
            // Observers run while the setter holds the model: re-read once it's released.
            glib::idle_add_local_once(move || settings_changed(setting));
        });
        let form_ctx = ctx.clone();
        m.forms.on_present = Some(Box::new(move |_| {
            let c = form_ctx.clone();
            glib::idle_add_local_once(move || {
                FORM_SHOWN.set(true);
                form_window::present(&c, None);
            });
        }));
        m.agent.observe();
    }
    install_actions(&ctx);
    watch_database(&ctx);

    let login = LOGIN.get();
    let startup = ctx.model.borrow_mut().startup(VERSION, login);
    {
        let mut m = ctx.model.borrow_mut();
        m.check_pending_forms(); // the agent may have launched us for one
        m.sync.activate(); // watches the sync location only while the app runs
    }
    update_tray(&ctx);
    start_timers(&ctx);
    if startup.whats_new.is_some() {
        let c = ctx.clone();
        glib::idle_add_local_once(move || whats_new::present(&c, None));
    }
}

fn settings_changed(setting: Setting) {
    let Some(ctx) = ctx() else { return };
    match setting {
        Setting::Appearance => style::apply_appearance(ctx.model.borrow().settings.appearance()),
        Setting::InterfaceDensity => {
            let density = ctx.model.borrow().settings.interface_density();
            if let Some(w) = main_window::current() {
                style::apply_density(&w.window, density);
            }
        }
        Setting::ShowMenuBarIcon => update_tray(&ctx),
        _ => {}
    }
    ctx.notify();
}

/// The tray icon keeps the app alive without windows; without it, closing the last window quits.
fn update_tray(ctx: &Ctx) {
    let shown = ctx.model.borrow().settings.show_menu_bar_icon();
    HOLD.with(|h| {
        let mut h = h.borrow_mut();
        if shown && h.is_none() {
            *h = Some(ctx.app.hold());
        } else if !shown {
            h.take();
        }
    });
    // Starts once; the tray follows the setting and the model itself from then on.
    tray::install(ctx);
}

/// Changes made elsewhere (CLI, agent counters, sync in another process) reload the library.
fn watch_database(ctx: &Ctx) {
    let Some(dir) = SnippetStore::default_path()
        .parent()
        .map(|p| p.to_path_buf())
    else {
        return;
    };
    let Ok(monitor) = gio::File::for_path(&dir)
        .monitor_directory(gio::FileMonitorFlags::NONE, None::<&gio::Cancellable>)
    else {
        return;
    };
    monitor.set_rate_limit(150);
    let c = ctx.clone();
    monitor.connect_changed(move |_, _, _, _| {
        let changed = {
            let mut lib = c.library.borrow_mut();
            let before = lib.revision();
            lib.reload_if_changed();
            lib.revision() != before
        };
        if changed {
            c.notify();
        }
    });
    MONITOR.with(|m| *m.borrow_mut() = Some(monitor));
}

fn start_timers(ctx: &Ctx) {
    // Automatic backups: now (catch-up after a quit) and hourly.
    let backup = |c: &Ctx| {
        let store = c.library.borrow().store_path().to_path_buf();
        let started = c
            .model
            .borrow_mut()
            .run_auto_backup_if_due(chrono::Utc::now(), &store);
        if started {
            c.notify();
        }
    };
    backup(ctx);
    let c = ctx.clone();
    glib::timeout_add_local(AUTO_BACKUP_CHECK_INTERVAL, move || {
        backup(&c);
        glib::ControlFlow::Continue
    });
    // Hourly ticks; check_if_due lets one check a day through (none when turned off). The first waits a minute so
    // launch and login stay quiet.
    let c = ctx.clone();
    glib::timeout_add_local_once(Duration::from_secs(60), move || {
        automatic_update_check(&c);
        let c2 = c.clone();
        glib::timeout_add_local(Duration::from_secs(3600), move || {
            automatic_update_check(&c2);
            glib::ControlFlow::Continue
        });
    });
}

// MARK: actions

pub(crate) fn install_actions(ctx: &Ctx) {
    let app = &ctx.app;
    let add = |name: &str, accels: &[&str], f: Box<dyn Fn(&Ctx)>| {
        let action = gio::SimpleAction::new(name, None);
        let c = ctx.clone();
        action.connect_activate(move |_, _| f(&c));
        app.add_action(&action);
        if !accels.is_empty() {
            app.set_accels_for_action(&format!("app.{name}"), accels);
        }
    };
    add(
        "new-snippet",
        &["<Control>n"],
        Box::new(|c| {
            c.model.borrow_mut().pending_action = Some(PendingAction::NewSnippet);
            main_window::present(c, None);
        }),
    );
    add(
        "search",
        &["<Control>f"],
        Box::new(|c| {
            c.model.borrow_mut().pending_action = Some(PendingAction::Search);
            main_window::present(c, None);
        }),
    );
    add(
        "new-folder",
        &["<Control><Shift>n"],
        Box::new(|c| with_main(c, |w| w.new_folder())),
    );
    add(
        "examples",
        &[],
        Box::new(|c| with_main(c, |w| w.show_examples())),
    );
    add(
        "save",
        &["<Control>s"],
        Box::new(|c| with_main(c, |w| w.save())),
    );
    add(
        "duplicate",
        &["<Control>d"],
        Box::new(|c| with_main(c, |w| w.duplicate())),
    );
    add(
        "toggle-enabled",
        &["<Control><Shift>e"],
        Box::new(|c| with_main(c, |w| w.toggle_enabled())),
    );
    add(
        "toggle-inspector",
        &["<Control><Alt>i"],
        Box::new(|c| with_main(c, |w| w.toggle_inspector())),
    );
    add("open", &[], Box::new(|c| main_window::present(c, None)));
    add(
        "settings",
        &["<Control>comma"],
        Box::new(|c| settings::present(c, active_window(c).as_ref())),
    );
    add(
        "import",
        &[],
        Box::new(|c| archive::run_import(c, active_window(c).as_ref(), None)),
    );
    add(
        "export",
        &[],
        Box::new(|c| {
            archive::run_export(
                c,
                active_window(c).as_ref(),
                ExportScope::All,
                ExportFormat::Json,
                Default::default(),
                false,
            )
        }),
    );
    add(
        "backup",
        &[],
        Box::new(|c| archive::run_backup(c, active_window(c).as_ref(), false)),
    );
    add(
        "restore",
        &[],
        Box::new(|c| archive::run_restore(c, active_window(c).as_ref())),
    );
    add("check-for-updates", &[], Box::new(run_update_check));
    add(
        "delete-all",
        &[],
        Box::new(|c| archive::run_delete_all(c, active_window(c).as_ref())),
    );
    add(
        "whats-new",
        &[],
        Box::new(|c| whats_new::present(c, active_window(c).as_ref())),
    );
    add(
        "releases",
        &[],
        Box::new(|c| open_uri(c, UpdateChecker::RELEASES_PAGE)),
    );
    add(
        "about",
        &[],
        Box::new(|c| about(c).present(active_window(c).as_ref())),
    );
    add(
        "show-forms",
        &[],
        Box::new(|c| c.model.borrow_mut().check_pending_forms()),
    );
    add("quit", &["<Control>q"], Box::new(request_quit));
    app.set_accels_for_action("win.show-help-overlay", &["<Control>question"]);
    // Before a main window exists these do nothing; it enables them as its editor allows.
    for name in ["save", "duplicate", "toggle-enabled"] {
        if let Some(a) = app
            .lookup_action(name)
            .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
        {
            a.set_enabled(false);
        }
    }
}

/// Runs `f` on the main window, opening it first.
fn with_main(ctx: &Ctx, f: impl FnOnce(&std::rc::Rc<main_window::MainWindow>)) {
    main_window::present(ctx, None);
    if let Some(w) = main_window::current() {
        f(&w);
    }
}

pub fn active_window(ctx: &Ctx) -> Option<gtk::Window> {
    ctx.app
        .active_window()
        .or_else(|| main_window::current().map(|w| w.window.clone().upcast()))
}

fn open_uri(ctx: &Ctx, uri: &str) {
    gtk::UriLauncher::new(uri).launch(
        active_window(ctx).as_ref(),
        None::<&gio::Cancellable>,
        |_| {},
    );
}

/// Quit, after confirming when edits would be lost.
fn request_quit(ctx: &Ctx) {
    let prompt = ctx.model.borrow().quit_prompt();
    let Some(prompt) = prompt else {
        ctx.app.quit();
        return;
    };
    let dialog = adw::AlertDialog::new(Some(prompt.message), Some(prompt.informative));
    dialog.add_responses(&[("cancel", "Cancel"), ("quit", "Quit Anyway")]);
    dialog.set_response_appearance("quit", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let app = ctx.app.clone();
    dialog.connect_response(None, move |_, r| {
        if r == "quit" {
            app.quit();
        }
    });
    match active_window(ctx) {
        Some(w) => dialog.present(Some(&w)),
        None => {
            // Tray-only with a stashed draft: show the main window so the question has a parent.
            main_window::present(ctx, None);
            dialog.present(active_window(ctx).as_ref());
        }
    }
}

/// The About dialog (screenshot: `about`).
pub fn about(_ctx: &Ctx) -> adw::AboutDialog {
    adw::AboutDialog::builder()
        .application_name("Keyloom")
        .application_icon(APP_ID)
        .version(VERSION)
        .developer_name("The Keyloom Authors")
        .copyright("© 2026 The Keyloom Authors")
        .license_type(gtk::License::Apache20)
        .website("https://github.com/the-wilful-youth/Keyloom")
        .issue_url("https://github.com/the-wilful-youth/Keyloom/issues")
        .comments("Turn short abbreviations into text, templates and forms.")
        .build()
}

// MARK: updates

/// The menu item's title for the checker's state (`UpdateFlow.actionTitle`).
pub fn update_action_title(state: &UpdateState) -> &'static str {
    match state {
        UpdateState::Checking => "Checking for Updates…",
        UpdateState::Downloading => "Downloading Update…",
        UpdateState::Downloaded(_) => "Install Update…",
        _ => "Check for Updates…",
    }
}

/// Enabled while idle, and when a background download is waiting to be installed.
pub fn update_action_enabled(state: &UpdateState) -> bool {
    matches!(state, UpdateState::Idle | UpdateState::Downloaded(_))
}

/// "Check for Updates…" (menu, tray, Settings → About).
pub fn run_update_check(ctx: &Ctx) {
    let state = ctx.model.borrow().updates.state().clone();
    match state {
        UpdateState::Downloaded(_) => offer_ready(ctx),
        UpdateState::Idle => {
            FLOW.with(|f| f.borrow_mut().manual = true);
            ctx.model.borrow_mut().updates.check();
            process_update_flow(ctx);
            ctx.notify();
        }
        _ => {}
    }
}

fn automatic_update_check(ctx: &Ctx) {
    ctx.model.borrow_mut().updates.check_if_due(|_, ready| {
        if ready {
            FLOW.with(|f| f.borrow_mut().waiting = true);
            glib::idle_add_local_once(|| {
                if let Some(c) = self::ctx() {
                    offer_waiting_update(&c);
                }
            });
        }
    });
}

/// The daily check's prompt waits until a Keyloom window is active, so it never pops up while the user types elsewhere.
pub fn offer_waiting_update(ctx: &Ctx) {
    let waiting = FLOW.with(|f| f.borrow().waiting);
    if !waiting || !ctx.app.active_window().is_some_and(|w| w.is_active()) {
        return;
    }
    FLOW.with(|f| f.borrow_mut().waiting = false);
    if matches!(
        ctx.model.borrow().updates.state(),
        UpdateState::Downloaded(_)
    ) {
        offer_ready(ctx);
    }
}

fn inform(ctx: &Ctx, message: &str, detail: &str) {
    let parent = active_window(ctx).map(|w| w.upcast::<gtk::Widget>());
    archive::inform(parent.as_ref(), message, detail);
}

fn offer_releases_page(ctx: &Ctx, title: &str, detail: &str) {
    let dialog = adw::AlertDialog::new(Some(title), Some(detail));
    dialog.add_responses(&[("ok", "OK"), ("open", "Open Releases Page")]);
    dialog.set_default_response(Some("ok"));
    let c = ctx.clone();
    dialog.connect_response(None, move |_, r| {
        if r == "open" {
            open_uri(&c, UpdateChecker::RELEASES_PAGE);
        }
    });
    dialog.present(active_window(ctx).as_ref());
}

/// Outcomes of a manual check or of the download after Install and Restart.
fn process_update_flow(ctx: &Ctx) {
    let state = ctx.model.borrow().updates.state().clone();
    let manual = FLOW.with(|f| f.borrow().manual);
    if manual && state != UpdateState::Checking {
        FLOW.with(|f| f.borrow_mut().manual = false);
        let mut reset = true;
        match &state {
            UpdateState::Unverifiable => offer_releases_page(
                ctx,
                "Updates can't be verified in this build.",
                "This copy of Keyloom has no update signing key, so it won't download anything. You can check the releases page yourself.",
            ),
            UpdateState::UpToDate(v) => inform(
                ctx,
                "Keyloom is up to date.",
                &format!("You have the latest version, {v}."),
            ),
            UpdateState::Unsupported { reason, .. } => {
                inform(ctx, "This update isn't available for this system.", reason)
            }
            UpdateState::Available { .. } => {
                reset = false;
                offer_ready(ctx);
            }
            UpdateState::Failed(m) => offer_releases_page(ctx, "Couldn't check for updates.", m),
            _ => reset = false,
        }
        if reset {
            ctx.model.borrow_mut().updates.reset();
        }
    }
    let installing = FLOW.with(|f| f.borrow().installing.clone());
    if let Some((version, notes, can_install)) = installing {
        match state {
            UpdateState::Downloaded(file) => {
                FLOW.with(|f| f.borrow_mut().installing = None);
                install(ctx, file, version, notes, can_install);
            }
            UpdateState::Failed(m) => {
                FLOW.with(|f| f.borrow_mut().installing = None);
                ctx.model.borrow_mut().updates.reset();
                inform(ctx, "Couldn't download the update.", &m);
            }
            UpdateState::Downloading | UpdateState::Available { .. } => {}
            _ => FLOW.with(|f| f.borrow_mut().installing = None),
        }
    }
}

/// The one prompt for a found or downloaded update (screenshot: `update-prompt`).
pub fn update_prompt(version: &str, notes: &str, can_install: bool) -> adw::AlertDialog {
    let mut body: String = notes.chars().take(2000).collect();
    if can_install {
        body.push_str("\n\n");
        body.push_str(UpdateInstaller::INSTALL_EXPLANATION);
    }
    let dialog = adw::AlertDialog::new(
        Some(&format!("Keyloom {version} is available.")),
        Some(body.trim()),
    );
    dialog.add_responses(&[
        ("later", "Later"),
        (
            "install",
            if can_install {
                "Install and Restart"
            } else {
                "Download"
            },
        ),
    ]);
    dialog.set_response_appearance("install", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("install"));
    dialog.set_close_response("later");
    dialog
}

fn offer_ready(ctx: &Ctx) {
    let offered = ctx.model.borrow().updates.offered();
    let Some((version, notes)) = offered else {
        ctx.model.borrow_mut().updates.reset();
        return;
    };
    let can_install = UpdateInstaller::system().why_not_installable().is_none();
    let dialog = update_prompt(&version, &notes, can_install);
    let c = ctx.clone();
    dialog.connect_response(None, move |_, r| {
        if r != "install" {
            c.model.borrow_mut().updates.reset();
            c.notify();
            return;
        }
        FLOW.with(|f| {
            f.borrow_mut().installing = Some((version.clone(), notes.clone(), can_install))
        });
        let available = matches!(
            c.model.borrow().updates.state(),
            UpdateState::Available { .. }
        );
        if available {
            c.model.borrow_mut().updates.download();
        }
        process_update_flow(&c);
        c.notify();
    });
    dialog.present(active_window(ctx).as_ref());
}

fn install(ctx: &Ctx, file: std::path::PathBuf, version: String, notes: String, can_install: bool) {
    if !can_install {
        let why = UpdateInstaller::system().why_not_installable();
        show_file(ctx, &file, why);
        ctx.model.borrow_mut().updates.reset();
        return;
    }
    // Checked before anything changes on disk, so a cancelled quit can't leave a replaced app running.
    if ctx.model.borrow().needs_quit_confirmation() {
        ctx.model.borrow_mut().updates.reset();
        inform(
            ctx,
            "Save or discard your changes first.",
            "A snippet you're editing hasn't been saved. Save it, then choose Check for Updates… again.",
        );
        return;
    }
    let c = ctx.clone();
    glib::MainContext::default().spawn_local(async move {
        let (f, v) = (file.clone(), version.clone());
        let result = gio::spawn_blocking(move || UpdateInstaller::system().install_update(&f, &v))
            .await
            .unwrap_or_else(|_| {
                Err(keyloom_appmodel::update_installer::Failure {
                    description: "The installer stopped unexpectedly.".into(),
                })
            });
        match result {
            Ok(()) => {
                {
                    let m = c.model.borrow();
                    WhatsNew::remember(&version, &notes, m.settings.defaults()); // shown once the new copy opens
                }
                if let Err(e) = UpdateInstaller::system().relaunch_installed() {
                    inform(
                        &c,
                        "Keyloom was updated.",
                        &format!("{e} Open Keyloom again to use the new version."),
                    );
                }
                c.app.quit();
            }
            Err(e) => {
                c.model.borrow_mut().updates.reset();
                show_file(&c, &file, Some(e.description));
            }
        }
    });
}

/// Shows the verified package in the file manager, with what to do by hand.
fn show_file(ctx: &Ctx, file: &std::path::Path, reason: Option<String>) {
    gtk::FileLauncher::new(Some(&gio::File::for_path(file))).open_containing_folder(
        active_window(ctx).as_ref(),
        None::<&gio::Cancellable>,
        |_| {},
    );
    let manual = UpdateInstaller::system().manual_steps(file);
    match reason {
        None => inform(ctx, "Download verified.", &manual),
        Some(r) => inform(
            ctx,
            "Keyloom couldn't install the update itself.",
            &format!("{r}\n\n{manual}"),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_menu_titles() {
        assert_eq!(
            update_action_title(&UpdateState::Idle),
            "Check for Updates…"
        );
        assert_eq!(
            update_action_title(&UpdateState::Checking),
            "Checking for Updates…"
        );
        assert_eq!(
            update_action_title(&UpdateState::Downloading),
            "Downloading Update…"
        );
        assert_eq!(
            update_action_title(&UpdateState::Downloaded("/tmp/x.deb".into())),
            "Install Update…"
        );
        assert!(update_action_enabled(&UpdateState::Idle));
        assert!(update_action_enabled(&UpdateState::Downloaded(
            "/tmp/x".into()
        )));
        assert!(!update_action_enabled(&UpdateState::Checking));
    }
}
