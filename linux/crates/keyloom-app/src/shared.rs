//! The contract between the app's modules. Every window module exposes:
//!
//! ```ignore
//! /// Builds the window (also used by `--screenshot`), without showing it.
//! pub fn build(ctx: &Ctx, parent: Option<&gtk::Window>) -> gtk::Window   // or adw::Window / adw::PreferencesWindow
//! /// Shows it, reusing an open instance.
//! pub fn present(ctx: &Ctx, parent: Option<&gtk::Window>)
//! ```
//!
//! Part A entry points other windows and the tray can use:
//! - `main_window::present` (also runs `AppModel::pending_action`), `main_window::current`;
//! - application actions `app.new-snippet`, `app.search`, `app.open`, `app.settings`, `app.check-for-updates`,
//!   `app.about`, `app.quit`, … (list in `application`), and `application::run_update_check`,
//!   `application::update_action_title`;
//! - `archive::run_import`, `run_export`, `run_backup`, `run_restore`, `run_delete_all` (`app.delete-all`);
//! - `style` tokens and widgets; `screenshot::register` (debug builds) for more `--screenshot` states.
//!
//! The application calls `tray::install(ctx)` at startup and holds itself alive while "Show tray icon" is on.
//!
//! `Ctx` is cheap to clone and lives on the GTK main thread. The model is pumped on the main loop by the waker the
//! application installs (keyloom_appmodel::app module docs); widgets observe changes through `Ctx::observe`.

use std::cell::RefCell;
use std::rc::Rc;

use keyloom_appmodel::app::AppModel;
use keyloom_appmodel::library::SnippetLibrary;

type Observer = Box<dyn Fn()>;

#[derive(Clone)]
pub struct Ctx {
    pub app: adw::Application,
    pub model: Rc<RefCell<AppModel>>,
    pub library: Rc<RefCell<SnippetLibrary>>,
    observers: Rc<RefCell<Vec<Observer>>>,
}

impl Ctx {
    pub fn new(app: adw::Application, model: AppModel, library: SnippetLibrary) -> Self {
        Ctx {
            app,
            model: Rc::new(RefCell::new(model)),
            library: Rc::new(RefCell::new(library)),
            observers: Rc::default(),
        }
    }

    /// Called after the model or library changed (from the application's pump). Observers must not hold a borrow of
    /// the model or library while they return, and must re-read state rather than cache it.
    pub fn observe(&self, f: impl Fn() + 'static) {
        self.observers.borrow_mut().push(Box::new(f));
    }

    pub fn notify(&self) {
        let observers = self.observers.borrow();
        for f in observers.iter() {
            f();
        }
    }
}
