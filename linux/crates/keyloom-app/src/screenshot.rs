#![cfg(debug_assertions)]
//! Screenshot harness (debug builds only): `keyloom-app --screenshot <name> <out.png>` builds a fixture library in
//! `$KEYLOOM_HOME` (required, so the real library is never touched), opens the named window or state, renders it with
//! `gtk::WidgetPaintable` → `GskRenderer::render_texture` → PNG, and exits. Run it headless:
//!
//! ```sh
//! KEYLOOM_HOME=$(mktemp -d) xvfb-run -a env GDK_BACKEND=x11 keyloom-app --screenshot main docs/screenshots/main.png
//! ```
//!
//! Nothing here starts the agent, sync, timers or update checks, and the model refuses data operations.
//! Other modules add their states with [`register`] from [`register_all`].

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use keyloom_appmodel::agent_monitor::AgentMonitor;
use keyloom_appmodel::app::{AppModel, DataOperationControl};
use keyloom_appmodel::data_services::Plan;
use keyloom_appmodel::editor::EditorModel;
use keyloom_appmodel::forms::FormCoordinator;
use keyloom_appmodel::library::SnippetLibrary;
use keyloom_appmodel::settings::AppSettings;
use keyloom_appmodel::sync_coordinator::SyncCoordinator;
use keyloom_appmodel::update_checker::UpdateChecker;
use keyloom_core::{Snippet, SnippetArchive, Trigger};
use keyloom_migration::ImportFormat;
use keyloom_storage::SnippetStore;
use keyloom_sync::InMemoryKeyStore;

use crate::shared::Ctx;
use crate::{application, archive, examples, main_window, style};

/// Builds a state and returns the window to render (dialogs are presented over the window they belong to).
pub type Builder = fn(&Ctx) -> gtk::Window;

thread_local! {
    static REGISTRY: RefCell<Vec<(&'static str, Builder)>> = const { RefCell::new(Vec::new()) };
}

/// Adds a named state to the harness.
pub fn register(name: &'static str, builder: Builder) {
    REGISTRY.with(|r| r.borrow_mut().push((name, builder)));
}

/// Every state, Part A's and the secondary windows'.
pub fn register_all() {
    register("main", |ctx| main_with(ctx, |w| select(w, ctx, ";fu")));
    register("main-empty", |ctx| main_window::build(ctx, None));
    register("editor-template", |ctx| {
        main_with(ctx, |w| {
            w.window.set_default_size(1440, 860); // wide enough for the inline inspector
            select(w, ctx, ";inv");
            if let Some(e) = w.editor() {
                e.set_inspector_visible(true);
            }
        })
    });
    register("editor-conflict", |ctx| {
        main_with(ctx, |w| {
            let mut s = Snippet::new("Signature (short)", ";sig", "Best,\nAnn");
            s.folder_id = ctx.library.borrow().folders().first().map(|f| f.id);
            let mut m = EditorModel::new_snippet(s.folder_id, Trigger::Immediate);
            m.draft = s;
            w.edit(m);
        })
    });
    register("examples", |ctx| {
        main_with(ctx, |w| {
            examples::build_dialog(ctx, None, Some(0), |_| {}).present(Some(&w.window));
        })
    });
    register("import-options", |ctx| {
        main_with(ctx, |w| {
            let parent: gtk::Window = w.window.clone().upcast();
            archive::import_options(ctx, Some(&parent), import_plan()).present(Some(&w.window));
        })
    });
    register("delete-all", |ctx| {
        main_with(ctx, |w| {
            let parent: gtk::Window = w.window.clone().upcast();
            archive::delete_all_first(ctx, Some(&parent)).present(Some(&w.window));
        })
    });
    register("update-prompt", |ctx| {
        main_with(ctx, |w| {
            application::update_prompt(
                "0.2.0",
                "• Faster expansion in terminals\n• Text Blaze import\n• Fixes for sync conflicts",
                true,
            )
            .present(Some(&w.window));
        })
    });
    register("about", |ctx| {
        main_with(ctx, |w| application::about(ctx).present(Some(&w.window)))
    });
    crate::settings::register_screenshots();
}

fn main_with(ctx: &Ctx, f: impl FnOnce(&std::rc::Rc<main_window::MainWindow>)) -> gtk::Window {
    let window = main_window::build(ctx, None);
    if let Some(w) = main_window::current() {
        f(&w);
    }
    window
}

fn select(w: &std::rc::Rc<main_window::MainWindow>, ctx: &Ctx, shortcut: &str) {
    let id = ctx
        .library
        .borrow()
        .snippets()
        .iter()
        .find(|s| s.shortcut == shortcut)
        .map(|s| s.id);
    if let Some(id) = id {
        w.select(id);
    }
}

fn import_plan() -> Plan {
    let mut a = Snippet::new("Greeting", ";hi", "Hello {clipboard}!");
    a.is_template = true;
    let b = Snippet::new("Thanks", ";ty", "Thank you!");
    let mut archive = SnippetArchive::new(vec![a.clone(), b]);
    archive.variables = Some([("company".to_owned(), "Example Corp".to_owned())].into());
    archive.counters = Some([("invoice".to_owned(), 41)].into());
    Plan {
        format: ImportFormat::Keyloom,
        notes: keyloom_appmodel::data_services::ArchiveService::notes(&[a]),
        warnings: vec!["Line 4: the shortcut is empty; skipped.".into()],
        rejected_count: 1,
        archive,
    }
}

/// A library with example content (fictional names), unless it already has snippets.
fn populate(library: &mut SnippetLibrary) {
    library.open();
    if !library.snippets().is_empty() {
        return;
    }
    let mut folder = |name: &str| library.create_folder(name).ok().map(|f| f.id);
    let (work, personal, support) = (folder("Work"), folder("Personal"), folder("Support"));
    type Item<'a> = (
        &'a str,
        &'a str,
        &'a str,
        Option<uuid::Uuid>,
        bool,
        bool,
        Trigger,
    );
    let items: [Item; 9] = [
        (
            "Email signature",
            ";sig",
            "Best regards,\nAnn Example\nExample Corp",
            work,
            false,
            true,
            Trigger::Immediate,
        ),
        (
            "Meeting follow-up",
            ";fu",
            "Hi {field:name|label=First name|required},\n\nThanks for meeting on {date:EEEE d MMM}. As discussed, {cursor}\n\n{snippet:;sig}",
            work,
            true,
            true,
            Trigger::Immediate,
        ),
        (
            "Invoice number",
            ";inv",
            "INV-{date:yyyy}-{counter:invoice|4}\nDue {date:d MMM yyyy|+14d}{if:{checkbox:rush|label=Rush order}| (rush)|}",
            work,
            true,
            true,
            Trigger::Immediate,
        ),
        (
            "Home address",
            ";addr",
            "1 Example Street\nSpringfield 12345",
            personal,
            false,
            true,
            Trigger::Immediate,
        ),
        (
            "Phone number",
            ";tel",
            "+1 555 0100",
            personal,
            false,
            true,
            Trigger::Immediate,
        ),
        (
            "Support thanks",
            ";thx",
            "Thanks for contacting support! We usually reply within one business day.",
            support,
            false,
            true,
            Trigger::Delimiter,
        ),
        (
            "Ticket closed",
            ";closed",
            "I'm closing this ticket for now. Reply any time if the problem comes back.",
            support,
            false,
            true,
            Trigger::Immediate,
        ),
        (
            "Today's date",
            ";date",
            "{date:yyyy-MM-dd}",
            None,
            true,
            true,
            Trigger::Immediate,
        ),
        (
            "Old phone number",
            ";oldtel",
            "+1 555 0199",
            None,
            false,
            false,
            Trigger::Immediate,
        ),
    ];
    for (name, shortcut, content, folder_id, template, enabled, trigger) in items {
        let mut s = Snippet::new(name, shortcut, content);
        s.folder_id = folder_id;
        s.is_template = template;
        s.enabled = enabled;
        s.trigger = trigger;
        let _ = library.save(&s, true);
    }
}

/// A model with no side effects: in-memory sync key, no agent transport, every data operation refused.
fn fixture_model() -> AppModel {
    let store = SnippetStore::default_path();
    let control = DataOperationControl {
        hold_agent_lock: Box::new(|| None),
        stop: Box::new(|| {}),
        can_manage_login_items: Box::new(|| false),
        uninstall_login_items: Box::new(|| Ok(())),
        notify_change: Box::new(|| {}),
        wait_for_registration_changes: Box::new(|| true),
    };
    let mut settings = AppSettings::standard();
    settings.set_onboarding_completed(true);
    AppModel::new(
        settings,
        AgentMonitor::system(),
        FormCoordinator::new(|| None, store.clone()),
        SyncCoordinator::new(store, Arc::new(InMemoryKeyStore::new(None))),
        UpdateChecker::system(),
        control,
        Box::new(|| true),
    )
}

fn render(window: &gtk::Window, out: &Path) -> Result<(), String> {
    let (w, h) = (window.width(), window.height());
    if w <= 0 || h <= 0 {
        return Err("the window has no size".into());
    }
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(w), f64::from(h));
    let node = snapshot.to_node().ok_or("nothing was drawn")?;
    let renderer = window.renderer().ok_or("the window has no renderer")?;
    let texture = renderer.render_texture(
        &node,
        Some(&gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32)),
    );
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    texture.save_to_png(out).map_err(|e| e.to_string())
}

pub fn run(args: &[String]) -> glib::ExitCode {
    let (Some(name), Some(out)) = (args.first().cloned(), args.get(1).map(PathBuf::from)) else {
        eprintln!("usage: keyloom-app --screenshot <name> <out.png>");
        return glib::ExitCode::FAILURE;
    };
    if std::env::var_os("KEYLOOM_HOME").is_none() {
        eprintln!(
            "keyloom-app --screenshot needs KEYLOOM_HOME (a throwaway directory for the fixture library)"
        );
        return glib::ExitCode::FAILURE;
    }
    let dark = std::env::var("KEYLOOM_SCREENSHOT_DARK").is_ok_and(|v| v == "1");
    register_all();
    let Some(builder) =
        REGISTRY.with(|r| r.borrow().iter().find(|(n, _)| *n == name).map(|(_, b)| *b))
    else {
        let names: Vec<&str> = REGISTRY.with(|r| r.borrow().iter().map(|(n, _)| *n).collect());
        eprintln!("unknown screenshot {name}; known: {}", names.join(", "));
        return glib::ExitCode::FAILURE;
    };
    let app = adw::Application::builder()
        .application_id(format!("{}.Screenshot", keyloom_core::paths::APP_ID))
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let status = std::rc::Rc::new(std::cell::Cell::new(glib::ExitCode::FAILURE));
    let result = status.clone();
    app.connect_activate(move |app| {
        style::load();
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_enable_animations(false);
        }
        if dark {
            adw::StyleManager::default().set_color_scheme(adw::ColorScheme::ForceDark);
        }
        let mut library = SnippetLibrary::new(SnippetStore::default_path(), false);
        if name != "main-empty" {
            populate(&mut library);
        }
        let ctx = Ctx::new(app.clone(), fixture_model(), library);
        application::install_actions(&ctx);
        let window = builder(&ctx);
        window.set_application(Some(app));
        window.present();
        let (app, out, status, keep) = (app.clone(), out.clone(), status.clone(), ctx.clone());
        // Retried a few times: under Xvfb the first frame can arrive late.
        let attempts = std::cell::Cell::new(0);
        glib::timeout_add_local(Duration::from_millis(1500), move || {
            attempts.set(attempts.get() + 1);
            match render(&window, &out) {
                Ok(()) => status.set(glib::ExitCode::SUCCESS),
                Err(e) if attempts.get() < 5 => {
                    eprintln!("screenshot: {e}; retrying");
                    return glib::ControlFlow::Continue;
                }
                Err(e) => eprintln!("screenshot failed: {e}"),
            }
            let _ = &keep;
            app.quit();
            glib::ControlFlow::Break
        });
    });
    app.run_with_args(&["keyloom-app"]);
    result.get()
}
