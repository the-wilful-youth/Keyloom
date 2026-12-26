//! The settings window (port of `SettingsView.swift`). The macOS window is a sidebar of categories beside a grouped
//! form; here that is an `adw::NavigationSplitView` (it collapses to one pane on narrow screens) whose sidebar lists
//! the categories and whose content is one `adw::PreferencesPage` per category. Every value comes from, and goes to,
//! `keyloom-appmodel` (`AppSettings`, `AgentMonitor`, `ExclusionsModel`, `TemplateData`, `UpdateChecker`).
//!
//! Also here, because the tray and the main window share them with Settings: the Stop-agent confirmation
//! (`confirm_stop_agent`, macOS `AgentStopConfirmation`). Check for Updates, backup and restore are the application's
//! and `archive`'s flows, shared with the menus.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use chrono::{DateTime, Local, Utc};
use gtk::{gdk, gio, glib};
use keyloom_appmodel::agent_monitor::AgentMonitor;
use keyloom_appmodel::auto_backup::{AutoBackup, BackupFrequency};
use keyloom_appmodel::data_services::{ExcludedAppEntry, ExclusionsModel};
use keyloom_appmodel::settings::{AppAppearance, InterfaceDensity};
use keyloom_appmodel::template_data::TemplateData;
use keyloom_core::agent_status::AgentStatus;
use keyloom_core::model::Trigger;
use keyloom_storage::SnippetStore;

use crate::shared::Ctx;

pub const WINDOW_TITLE: &str = "Keyloom Settings";

/// Settings categories, in sidebar order. `id` is what `settings.json` remembers (`settings.category`, as on macOS).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Expansion,
    Agent,
    Keyboard,
    Exclusions,
    Templates,
    Privacy,
    Backups,
    Sync,
    About,
}

impl Page {
    pub const ALL: [Page; 10] = [
        Page::General,
        Page::Expansion,
        Page::Agent,
        Page::Keyboard,
        Page::Exclusions,
        Page::Templates,
        Page::Privacy,
        Page::Backups,
        Page::Sync,
        Page::About,
    ];
    pub const STORAGE_KEY: &'static str = "settings.category";

    pub fn id(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Expansion => "expansion",
            Page::Agent => "agent",
            Page::Keyboard => "keyboard",
            Page::Exclusions => "exclusions",
            Page::Templates => "templates",
            Page::Privacy => "privacy",
            Page::Backups => "data",
            Page::Sync => "sync",
            Page::About => "about",
        }
    }

    /// An unknown stored value falls back to General (macOS behaviour); "appearance" and "permissions" were macOS
    /// categories whose rows live in General and Background Agent here.
    pub fn from_id(id: &str) -> Page {
        match id {
            "appearance" => Page::General,
            "permissions" => Page::Agent,
            _ => Page::ALL
                .into_iter()
                .find(|p| p.id() == id)
                .unwrap_or(Page::General),
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Page::General => "General",
            Page::Expansion => "Expansion",
            Page::Agent => "Background Agent",
            Page::Keyboard => "Keyboard",
            Page::Exclusions => "Exclusions",
            Page::Templates => "Templates",
            Page::Privacy => "Privacy",
            Page::Backups => "Data & Backups",
            Page::Sync => "Sync",
            Page::About => "About",
        }
    }

    pub fn subtitle(self) -> Option<&'static str> {
        Some(match self {
            Page::General => "Choose how Keyloom looks, opens and where it appears.",
            Page::Expansion => "Control when shortcuts expand.",
            Page::Agent => "The separate process that expands your shortcuts.",
            Page::Keyboard => "The keyboard layout Keyloom uses to read and type characters.",
            Page::Exclusions => "Apps in which Keyloom stays quiet.",
            Page::Templates => "Manage the variables and counters your templates use.",
            Page::Privacy => "What Keyloom observes, what it stores, and what it never does.",
            Page::Backups => "Back up and restore your snippets.",
            Page::Sync => "Experimental: keep snippets in step across your computers.",
            Page::About => return None,
        })
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::General => "emblem-system-symbolic",
            Page::Expansion => "edit-paste-symbolic",
            Page::Agent => "system-run-symbolic",
            Page::Keyboard => "input-keyboard-symbolic",
            Page::Exclusions => "action-unavailable-symbolic",
            Page::Templates => "accessories-text-editor-symbolic",
            Page::Privacy => "security-high-symbolic",
            Page::Backups => "drive-harddisk-symbolic",
            Page::Sync => "emblem-synchronizing-symbolic",
            Page::About => "help-about-symbolic",
        }
    }
}

// MARK: shared helpers (also used by sync_settings, onboarding and form_window)

/// The window around a page: where its dialogs attach and its toasts appear.
#[derive(Clone)]
pub(crate) struct Shell {
    pub window: gtk::Window,
    pub toasts: adw::ToastOverlay,
}

impl Shell {
    pub fn toast(&self, message: &str) {
        let toast = adw::Toast::new(message);
        toast.set_timeout(5);
        self.toasts.add_toast(toast);
    }
}

/// Colour of a status chip or feedback row. Never the only signal: every chip also has a word and an icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tone {
    Neutral,
    Success,
    Accent,
    Warning,
    Error,
}

impl Tone {
    fn class(self) -> Option<&'static str> {
        match self {
            Tone::Neutral => None,
            Tone::Success => Some("success"),
            Tone::Accent => Some("accent"),
            Tone::Warning => Some("warning"),
            Tone::Error => Some("error"),
        }
    }

    fn icon(self) -> &'static str {
        match self {
            Tone::Neutral | Tone::Accent => "dialog-information-symbolic",
            Tone::Success => "emblem-ok-symbolic",
            Tone::Warning => "dialog-warning-symbolic",
            Tone::Error => "dialog-error-symbolic",
        }
    }
}

/// A small icon + word status indicator (macOS `TintedChip` / `StatusIndicator` chip style).
pub(crate) fn chip(title: &str, icon: &str, tone: Tone) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    b.set_valign(gtk::Align::Center);
    let image = gtk::Image::from_icon_name(icon);
    image.set_accessible_role(gtk::AccessibleRole::Presentation);
    let label = gtk::Label::new(Some(title));
    label.add_css_class("caption-heading");
    b.append(&image);
    b.append(&label);
    if let Some(c) = tone.class() {
        b.add_css_class(c);
    }
    b.update_property(&[gtk::accessible::Property::Label(title)]);
    b
}

/// A wrapped body label.
pub(crate) fn text(s: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(s));
    l.set_wrap(true);
    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    l.set_xalign(0.0);
    l.set_hexpand(true);
    l
}

/// A row that only shows a message (macOS `InlineFeedback`), coloured by `tone`.
pub(crate) fn feedback_row(message: &str, tone: Tone) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(glib::markup_escape_text(message).as_str())
        .activatable(false)
        .build();
    row.set_title_lines(0);
    let icon = gtk::Image::from_icon_name(tone.icon());
    if let Some(c) = tone.class() {
        icon.add_css_class(c);
    }
    icon.set_accessible_role(gtk::AccessibleRole::Presentation);
    row.add_prefix(&icon);
    row.add_css_class("property");
    row
}

/// A plain informational row: wrapped text without a title/subtitle split.
pub(crate) fn text_row(message: &str, dim: bool) -> adw::PreferencesRow {
    let row = adw::PreferencesRow::new();
    row.set_activatable(false);
    let l = text(message);
    l.set_margin_top(12);
    l.set_margin_bottom(12);
    l.set_margin_start(12);
    l.set_margin_end(12);
    if dim {
        l.add_css_class("dim-label");
    }
    row.set_child(Some(&l));
    row.set_title(message);
    row
}

/// A row with a read-only value on the right (SwiftUI `LabeledContent`).
pub(crate) fn value_row(title: &str, value: &str) -> (adw::ActionRow, gtk::Label) {
    let row = adw::ActionRow::builder().title(title).build();
    let v = gtk::Label::new(Some(value));
    v.add_css_class("dim-label");
    v.set_selectable(true);
    v.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    v.set_valign(gtk::Align::Center);
    row.add_suffix(&v);
    (row, v)
}

pub(crate) fn button(label: &str, class: Option<&str>) -> gtk::Button {
    let b = gtk::Button::with_mnemonic(label);
    b.set_valign(gtk::Align::Center);
    if let Some(c) = class {
        b.add_css_class(c);
    }
    b
}

/// An icon-only flat button with a tooltip and an accessible label (never icon alone for assistive tech).
pub(crate) fn icon_button(icon: &str, tooltip: &str, accessible: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.add_css_class("flat");
    b.set_valign(gtk::Align::Center);
    b.set_tooltip_text(Some(tooltip));
    b.update_property(&[gtk::accessible::Property::Label(accessible)]);
    b
}

/// "26 Dec 2026, 14:30" in local time (SwiftUI `.abbreviated` date, `.shortened` time).
pub(crate) fn format_date(d: &DateTime<Utc>) -> String {
    d.with_timezone(&Local)
        .format("%-d %b %Y, %H:%M")
        .to_string()
}

/// A message dialog with one OK button.
pub(crate) fn inform(parent: &impl IsA<gtk::Widget>, heading: &str, body: &str) {
    let d = adw::AlertDialog::new(Some(heading), Some(body));
    d.add_response("ok", "OK");
    d.set_default_response(Some("ok"));
    d.present(Some(parent));
}

/// Asks before a consequential action; `on_confirm` runs only for the confirm button (Escape cancels).
pub(crate) fn confirm(
    parent: &impl IsA<gtk::Widget>,
    heading: &str,
    body: &str,
    confirm_label: &str,
    destructive: bool,
    on_confirm: impl Fn() + 'static,
) {
    let d = adw::AlertDialog::new(Some(heading), Some(body));
    d.add_responses(&[("cancel", "Cancel"), ("confirm", confirm_label)]);
    d.set_response_appearance(
        "confirm",
        if destructive {
            adw::ResponseAppearance::Destructive
        } else {
            adw::ResponseAppearance::Suggested
        },
    );
    d.set_default_response(Some(if destructive { "cancel" } else { "confirm" }));
    d.set_close_response("cancel");
    d.connect_response(None, move |_, r| {
        if r == "confirm" {
            on_confirm();
        }
    });
    d.present(Some(parent));
}

/// Opens a URL in the default browser.
pub(crate) fn open_uri(parent: Option<&gtk::Window>, uri: &str) {
    gtk::UriLauncher::new(uri).launch(parent, gio::Cancellable::NONE, |_| {});
}

/// Shows a file or folder in the file manager.
pub(crate) fn show_in_files(parent: Option<&gtk::Window>, path: &Path) {
    let file = gio::File::for_path(path);
    let launcher = gtk::FileLauncher::new(Some(&file));
    if path.is_dir() {
        launcher.launch(parent, gio::Cancellable::NONE, |_| {});
    } else {
        launcher.open_containing_folder(parent, gio::Cancellable::NONE, |_| {});
    }
}

/// A window the app can attach a dialog to: the given one, the active one, or a freshly presented main window.
pub(crate) fn dialog_parent(ctx: &Ctx, parent: Option<&gtk::Window>) -> gtk::Window {
    if let Some(p) = parent {
        return p.clone();
    }
    if let Some(w) = ctx.app.active_window() {
        return w;
    }
    crate::main_window::present(ctx, None);
    ctx.app
        .active_window()
        .or_else(|| ctx.app.windows().into_iter().next())
        .unwrap_or_else(|| {
            let w = gtk::Window::new();
            w.set_application(Some(&ctx.app));
            w
        })
}

fn set_switch(row: &adw::SwitchRow, on: bool) {
    if row.is_active() != on {
        row.set_active(on);
    }
}

fn set_combo(row: &adw::ComboRow, index: usize) {
    if row.selected() != index as u32 {
        row.set_selected(index as u32);
    }
}

fn new_page(page: Page) -> adw::PreferencesPage {
    let p = adw::PreferencesPage::builder()
        .title(page.title())
        .icon_name(page.icon())
        .name(page.id())
        .build();
    if let Some(s) = page.subtitle() {
        p.set_description(s);
    }
    p
}

/// Rows added to a group on each refresh, removed before the next one.
#[derive(Default, Clone)]
pub(crate) struct DynamicRows(Rc<RefCell<Vec<gtk::Widget>>>);

impl DynamicRows {
    pub fn clear(&self, group: &adw::PreferencesGroup) {
        for w in self.0.borrow_mut().drain(..) {
            group.remove(&w);
        }
    }

    pub fn add(&self, group: &adw::PreferencesGroup, row: &impl IsA<gtk::Widget>) {
        group.add(row);
        self.0.borrow_mut().push(row.clone().upcast());
    }
}

type Refresh = Box<dyn Fn()>;

/// A late-bound callback: a closure that needs to call itself again (a list rebuilding after a row's action).
pub(crate) type Again = Rc<RefCell<Option<Rc<dyn Fn()>>>>;

pub(crate) fn call(again: &Again) {
    let f = again.borrow().clone();
    if let Some(f) = f {
        f();
    }
}

type OpenWindow = Option<(adw::Window, Rc<dyn Fn(Page)>)>;

// MARK: the window

thread_local! {
    static OPEN: RefCell<OpenWindow> = const { RefCell::new(None) };
}

/// Builds the window on `page`; the closure selects another page.
pub fn build_page(
    ctx: &Ctx,
    parent: Option<&gtk::Window>,
    page: Page,
) -> (adw::Window, Rc<dyn Fn(Page)>) {
    build_page_with(ctx, parent, page, None)
}

/// `build_page` with a fixed Sync state (screenshots).
pub fn build_page_with(
    ctx: &Ctx,
    parent: Option<&gtk::Window>,
    page: Page,
    sync_fixture: Option<crate::sync_settings::SyncSnapshot>,
) -> (adw::Window, Rc<dyn Fn(Page)>) {
    let window = adw::Window::builder()
        .title(WINDOW_TITLE)
        .default_width(960)
        .default_height(680)
        .width_request(360)
        .height_request(300)
        .build();
    window.set_application(Some(&ctx.app));
    if let Some(p) = parent {
        window.set_transient_for(Some(p));
    }
    let toasts = adw::ToastOverlay::new();
    let shell = Shell {
        window: window.clone().upcast(),
        toasts: toasts.clone(),
    };

    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    let mut refreshers: Vec<Refresh> = Vec::new();
    for p in Page::ALL {
        let (content, refresh) = match p {
            Page::General => general(ctx, &shell),
            Page::Expansion => expansion(ctx, &shell),
            Page::Agent => agent(ctx, &shell),
            Page::Keyboard => keyboard(ctx, &shell),
            Page::Exclusions => exclusions(ctx, &shell),
            Page::Templates => templates(ctx, &shell),
            Page::Privacy => (privacy(), Box::new(|| {}) as Refresh),
            Page::Backups => backups(ctx, &shell),
            Page::Sync => crate::sync_settings::page(ctx, &shell, sync_fixture.clone()),
            Page::About => about(ctx, &shell),
        };
        stack.add_named(&content, Some(p.id()));
        refreshers.push(refresh);
    }
    let refreshers = Rc::new(refreshers);

    // Sidebar
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    list.update_property(&[gtk::accessible::Property::Label("Settings categories")]);
    for p in Page::ALL {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.set_margin_top(6);
        row.set_margin_bottom(6);
        row.set_margin_start(6);
        row.set_margin_end(6);
        let icon = gtk::Image::from_icon_name(p.icon());
        icon.set_accessible_role(gtk::AccessibleRole::Presentation);
        let label = gtk::Label::new(Some(p.title()));
        label.set_xalign(0.0);
        label.set_wrap(true);
        row.append(&icon);
        row.append(&label);
        let lrow = gtk::ListBoxRow::new();
        lrow.set_child(Some(&row));
        lrow.update_property(&[gtk::accessible::Property::Label(p.title())]);
        list.append(&lrow);
    }
    let sidebar_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list)
        .vexpand(true)
        .build();
    let sidebar_view = adw::ToolbarView::new();
    sidebar_view.add_top_bar(&adw::HeaderBar::new());
    sidebar_view.set_content(Some(&sidebar_scroll));
    let sidebar = adw::NavigationPage::builder()
        .title("Settings")
        .child(&sidebar_view)
        .build();

    let content_view = adw::ToolbarView::new();
    content_view.add_top_bar(&adw::HeaderBar::new());
    content_view.set_content(Some(&stack));
    let content = adw::NavigationPage::builder()
        .title(page.title())
        .child(&content_view)
        .build();

    let split = adw::NavigationSplitView::builder()
        .sidebar(&sidebar)
        .content(&content)
        .min_sidebar_width(220.0)
        .max_sidebar_width(300.0)
        .build();
    toasts.set_child(Some(&split));
    window.set_content(Some(&toasts));

    let breakpoint = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        620.0,
        adw::LengthUnit::Sp,
    ));
    breakpoint.add_setter(&split, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(breakpoint);

    let select: Rc<dyn Fn(Page)> = {
        let (stack, content, list, split) =
            (stack.clone(), content.clone(), list.clone(), split.clone());
        Rc::new(move |p: Page| {
            stack.set_visible_child_name(p.id());
            content.set_title(p.title());
            let index = Page::ALL.iter().position(|x| *x == p).unwrap_or(0) as i32;
            if let Some(row) = list.row_at_index(index) {
                if list.selected_row().as_ref() != Some(&row) {
                    list.select_row(Some(&row));
                }
            }
            split.set_show_content(true);
        })
    };
    list.connect_row_selected(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        stack,
        #[weak]
        content,
        #[weak]
        split,
        move |_, row| {
            let Some(row) = row else { return };
            let p = Page::ALL[row.index().clamp(0, Page::ALL.len() as i32 - 1) as usize];
            stack.set_visible_child_name(p.id());
            content.set_title(p.title());
            split.set_show_content(true);
            ctx.model
                .borrow()
                .settings
                .defaults()
                .set(Page::STORAGE_KEY, p.id());
        }
    ));
    select(page);

    // State: one observer per window; the window is hidden on close and reused, so this runs once.
    let weak = window.downgrade();
    let all = refreshers.clone();
    ctx.observe(move || {
        if weak.upgrade().is_some_and(|w| w.is_visible()) {
            for r in all.iter() {
                r();
            }
        }
    });
    for r in refreshers.iter() {
        r();
    }
    window.connect_show(glib::clone!(
        #[strong]
        ctx,
        move |_| on_appear(&ctx)
    ));
    let close = gtk::ShortcutController::new();
    close.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>w"),
        Some(gtk::NamedAction::new("window.close")),
    ));
    window.add_controller(close);
    (window, select)
}

/// The window appearing: re-read what can change behind the app's back (macOS `.task` on the settings scene).
fn on_appear(ctx: &Ctx) {
    {
        let mut m = ctx.model.borrow_mut();
        m.agent.refresh_registration();
        m.agent.refresh_details();
        m.settings.refresh_open_at_login();
        m.sync.refresh();
    }
    ctx.notify();
}

fn stored_page(ctx: &Ctx) -> Page {
    let stored = ctx
        .model
        .borrow()
        .settings
        .defaults()
        .string(Page::STORAGE_KEY);
    stored.map_or(Page::General, |s| Page::from_id(&s))
}

/// Shows the settings window, reusing an open one.
pub fn present(ctx: &Ctx, parent: Option<&gtk::Window>) {
    present_page(ctx, parent, stored_page(ctx));
}

/// Shows the settings window on `page` (the main window's sync row opens Sync; onboarding opens Keyboard).
pub fn present_page(ctx: &Ctx, parent: Option<&gtk::Window>, page: Page) {
    let open = OPEN.with(|o| o.borrow().clone());
    let (window, select) = match open {
        Some(open) => open,
        None => {
            let (window, select) = build_page(ctx, parent, page);
            window.set_hide_on_close(true);
            OPEN.with(|o| *o.borrow_mut() = Some((window.clone(), select.clone())));
            (window, select)
        }
    };
    select(page);
    window.present();
}

// MARK: General

const APPEARANCES: [(AppAppearance, &str); 3] = [
    (AppAppearance::System, "System"),
    (AppAppearance::Light, "Light"),
    (AppAppearance::Dark, "Dark"),
];
const DENSITIES: [(InterfaceDensity, &str); 3] = [
    (InterfaceDensity::Compact, "Compact"),
    (InterfaceDensity::Balanced, "Balanced"),
    (InterfaceDensity::Spacious, "Spacious"),
];

fn tray_description(shown: bool) -> &'static str {
    if shown {
        "Closing the Keyloom window keeps Keyloom in the tray."
    } else {
        "Closing the Keyloom window quits the app. Expansion keeps running either way."
    }
}

fn general(ctx: &Ctx, shell: &Shell) -> (adw::PreferencesPage, Refresh) {
    let page = new_page(Page::General);

    let look = adw::PreferencesGroup::builder().title("Appearance").build();
    let appearance = adw::ComboRow::builder()
        .title("App appearance")
        .subtitle("Follow the system style, or always use light or dark.")
        .model(&gtk::StringList::new(&APPEARANCES.map(|(_, t)| t)))
        .build();
    appearance.connect_selected_notify(glib::clone!(
        #[strong]
        ctx,
        move |row| {
            let Some((a, _)) = APPEARANCES.get(row.selected() as usize) else {
                return;
            };
            if ctx.model.borrow().settings.appearance() == *a {
                return;
            }
            ctx.model.borrow_mut().settings.set_appearance(*a);
            ctx.notify();
        }
    ));
    let density = adw::ComboRow::builder()
        .title("Interface density")
        .subtitle("Control the amount of spacing and information in the interface.")
        .model(&gtk::StringList::new(&DENSITIES.map(|(_, t)| t)))
        .build();
    density.connect_selected_notify(glib::clone!(
        #[strong]
        ctx,
        move |row| {
            let Some((d, _)) = DENSITIES.get(row.selected() as usize) else {
                return;
            };
            if ctx.model.borrow().settings.interface_density() == *d {
                return;
            }
            ctx.model.borrow_mut().settings.set_interface_density(*d);
            ctx.notify();
        }
    ));
    look.add(&appearance);
    look.add(&density);
    page.add(&look);

    let tray = adw::PreferencesGroup::builder()
        .title("Tray")
        .description("The tray icon needs a desktop with a system tray (KDE Plasma, Xfce, Cinnamon, or GNOME with the AppIndicator extension).")
        .build();
    let show = adw::SwitchRow::builder()
        .title("Show Keyloom in the tray")
        .build();
    show.connect_active_notify(glib::clone!(
        #[strong]
        ctx,
        move |row| {
            if ctx.model.borrow().settings.show_menu_bar_icon() == row.is_active() {
                return;
            }
            ctx.model
                .borrow_mut()
                .settings
                .set_show_menu_bar_icon(row.is_active());
            ctx.notify();
        }
    ));
    let login = adw::SwitchRow::builder()
        .title("Open Keyloom in the tray at login")
        .subtitle("This only affects the app. Expansion at login is under Background Agent.")
        .build();
    login.connect_active_notify(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |row| {
            if ctx.model.borrow().settings.open_at_login() == row.is_active() {
                return;
            }
            let result = ctx
                .model
                .borrow_mut()
                .settings
                .set_open_at_login(row.is_active());
            if let Err(e) = result {
                shell.toast(&e);
            }
            ctx.notify();
        }
    ));
    tray.add(&show);
    tray.add(&login);
    page.add(&tray);

    let ctx = ctx.clone();
    let refresh = Box::new(move || {
        let (a, d, shown, at_login, error) = {
            let m = ctx.model.borrow();
            let s = &m.settings;
            (
                s.appearance(),
                s.interface_density(),
                s.show_menu_bar_icon(),
                s.open_at_login(),
                s.defaults().last_error(),
            )
        };
        set_combo(
            &appearance,
            APPEARANCES.iter().position(|(x, _)| *x == a).unwrap_or(0),
        );
        set_combo(
            &density,
            DENSITIES.iter().position(|(x, _)| *x == d).unwrap_or(1),
        );
        set_switch(&show, shown);
        show.set_subtitle(tray_description(shown));
        set_switch(&login, at_login);
        login.set_sensitive(shown);
        look.set_description(
            error
                .map(|e| format!("Settings couldn't be saved: {e}"))
                .as_deref(),
        );
    });
    (page, refresh)
}

// MARK: Expansion

/// "Ctrl+Alt+P", or "None".
pub fn shortcut_label(accelerator: Option<&str>) -> String {
    accelerator
        .and_then(|a| gtk::accelerator_parse(a).map(|(k, m)| gtk::accelerator_get_label(k, m)))
        .map(|l| l.to_string())
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "None".into())
}

fn expansion(ctx: &Ctx, shell: &Shell) -> (adw::PreferencesPage, Refresh) {
    let page = new_page(Page::Expansion);

    let pause_group = adw::PreferencesGroup::builder().title("Pause").build();
    let pause = adw::SwitchRow::builder()
        .title("Pause expansion")
        .subtitle("While paused, Keyloom ignores typing completely. The setting is kept across restarts until you resume.")
        .build();
    pause.connect_active_notify(glib::clone!(
        #[strong]
        ctx,
        move |row| {
            if ctx.model.borrow().agent.is_paused() == row.is_active() {
                return;
            }
            ctx.model.borrow_mut().agent.set_paused(row.is_active());
            ctx.notify();
        }
    ));
    let shortcut = adw::ActionRow::builder()
        .title("Pause shortcut")
        .subtitle("Pauses and resumes expansion from any app. The expansion agent watches for it.")
        .activatable(true)
        .build();
    let shortcut_value = gtk::ShortcutLabel::new("");
    shortcut_value.set_disabled_text("None");
    shortcut_value.set_valign(gtk::Align::Center);
    shortcut.add_suffix(&shortcut_value);
    shortcut.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    shortcut.connect_activated(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |_| capture_pause_shortcut(&ctx, &shell)
    ));
    pause_group.add(&pause);
    pause_group.add(&shortcut);
    page.add(&pause_group);

    let new_group = adw::PreferencesGroup::builder()
        .title("New snippets")
        .build();
    let triggers = [
        (Trigger::Immediate, "Immediately when typed"),
        (Trigger::Delimiter, "After a space or punctuation"),
    ];
    let trigger = adw::ComboRow::builder()
        .title("Default trigger")
        .use_subtitle(true)
        .model(&gtk::StringList::new(&triggers.map(|(_, t)| t)))
        .build();
    trigger.connect_selected_notify(glib::clone!(
        #[strong]
        ctx,
        move |row| {
            let Some((t, _)) = triggers.get(row.selected() as usize) else {
                return;
            };
            if ctx.model.borrow().settings.default_trigger() == *t {
                return;
            }
            ctx.model.borrow_mut().settings.set_default_trigger(*t);
            ctx.notify();
        }
    ));
    new_group.add(&trigger);
    page.add(&new_group);

    let how = adw::PreferencesGroup::builder()
        .title("How triggers work")
        .build();
    how.add(&text_row("Immediate shortcuts expand as soon as the last character is typed. If two shortcuts end the same way, the longer one wins.", false));
    how.add(&text_row("Delimiter shortcuts expand when followed by a space or punctuation at the start of a word. The space or punctuation is kept after the expansion. Return and Tab never trigger them.", false));
    page.add(&how);

    let ctx = ctx.clone();
    let refresh = Box::new(move || {
        let (paused, can, accel, t) = {
            let m = ctx.model.borrow();
            (
                m.agent.is_paused(),
                m.agent.can_control(),
                m.settings.pause_shortcut(),
                m.settings.default_trigger(),
            )
        };
        set_switch(&pause, paused);
        pause.set_sensitive(can);
        pause
            .set_tooltip_text((!can).then_some("Start the expansion agent to pause or resume it."));
        shortcut_value.set_accelerator(accel.as_deref().unwrap_or(""));
        shortcut.update_property(&[gtk::accessible::Property::Description(&format!(
            "Current shortcut: {}",
            shortcut_label(accel.as_deref())
        ))]);
        set_combo(
            &trigger,
            triggers.iter().position(|(x, _)| *x == t).unwrap_or(0),
        );
    });
    (page, refresh)
}

fn is_modifier(key: gdk::Key) -> bool {
    use gdk::Key;
    [
        Key::Shift_L,
        Key::Shift_R,
        Key::Control_L,
        Key::Control_R,
        Key::Alt_L,
        Key::Alt_R,
        Key::Meta_L,
        Key::Meta_R,
        Key::Super_L,
        Key::Super_R,
        Key::Hyper_L,
        Key::Hyper_R,
        Key::ISO_Level3_Shift,
        Key::ISO_Level5_Shift,
        Key::Caps_Lock,
        Key::Num_Lock,
    ]
    .contains(&key)
}

/// Waits for a key combination and stores it as the pause shortcut.
fn capture_pause_shortcut(ctx: &Ctx, shell: &Shell) {
    const BODY: &str = "Press the keys to use, for example Ctrl+Alt+P. Press Escape to cancel.";
    let d = adw::AlertDialog::new(Some("Pause Shortcut"), Some(BODY));
    d.add_responses(&[("cancel", "Cancel"), ("clear", "Remove Shortcut")]);
    d.set_response_appearance("clear", adw::ResponseAppearance::Destructive);
    d.set_close_response("cancel");
    d.set_default_response(None);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(glib::clone!(
        #[strong]
        ctx,
        #[weak]
        d,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, state| {
            let mods = state & gtk::accelerator_get_default_mod_mask();
            if key == gdk::Key::Escape && mods.is_empty() {
                d.close();
                return glib::Propagation::Stop;
            }
            if is_modifier(key) || (mods.is_empty() && key == gdk::Key::Tab) {
                return glib::Propagation::Proceed;
            }
            let name = gtk::accelerator_name(key.to_lower(), mods);
            let accepted = ctx
                .model
                .borrow_mut()
                .settings
                .set_pause_shortcut(Some(name.as_str()));
            if accepted {
                d.close();
                ctx.notify();
            } else {
                d.set_body(&format!(
                    "{} can't be used: add Ctrl, Alt or Super to a key. {BODY}",
                    gtk::accelerator_get_label(key.to_lower(), mods)
                ));
            }
            glib::Propagation::Stop
        }
    ));
    d.add_controller(keys);
    d.connect_response(
        Some("clear"),
        glib::clone!(
            #[strong]
            ctx,
            move |_, _| {
                ctx.model.borrow_mut().settings.set_pause_shortcut(None);
                ctx.notify();
            }
        ),
    );
    d.present(Some(&shell.window));
}

// MARK: Background Agent

/// The one Stop-agent confirmation, shared by the tray, Settings and the main window (macOS `AgentStopConfirmation`).
pub fn confirm_stop_agent(ctx: &Ctx, parent: Option<&gtk::Window>) {
    let parent = dialog_parent(ctx, parent);
    let ctx = ctx.clone();
    confirm(
        &parent,
        "Stop the expansion agent?",
        "Shortcuts won't expand until you start the agent again from Keyloom (or at the next login, if it starts at login). The agent stays running when you quit Keyloom.",
        "Stop Agent",
        true,
        move || {
            ctx.model.borrow_mut().agent.stop();
            ctx.notify();
        },
    );
}

/// What the agent page shows, read in one borrow.
struct AgentView {
    summary: &'static str,
    status: AgentStatus,
    running: bool,
    crash_loop: bool,
    installed: bool,
    masked: bool,
    starts_at_login: bool,
    login_description: String,
    replacing: bool,
    pid: i32,
    details: Option<(usize, String)>,
    error: Option<String>,
}

impl AgentView {
    fn read(ctx: &Ctx) -> Self {
        let m = ctx.model.borrow();
        let a = &m.agent;
        AgentView {
            summary: a.summary(),
            status: *a.status(),
            running: a.is_running(),
            crash_loop: a.status().crash_loop,
            installed: a.is_installed(),
            masked: a.registration().masked,
            starts_at_login: a.starts_at_login(),
            login_description: a.registration().login_description.clone(),
            replacing: m.is_replacing_local_data(),
            pid: a.status().pid,
            details: a
                .details()
                .map(|d| (d.snippet_count, d.agent_version.clone())),
            error: a.last_error.clone(),
        }
    }
}

/// Running / Paused / Not running / Needs attention, from the agent's published state.
pub(crate) fn agent_chip(status: &AgentStatus) -> (&'static str, &'static str, Tone) {
    if status.crash_loop && !status.running {
        ("Stopped", "dialog-error-symbolic", Tone::Error)
    } else if !status.running {
        ("Not running", "media-playback-stop-symbolic", Tone::Warning)
    } else if status.paused {
        ("Paused", "media-playback-pause-symbolic", Tone::Warning)
    } else if status.input_monitoring_denied || status.post_event_denied {
        ("Needs attention", "dialog-warning-symbolic", Tone::Warning)
    } else {
        ("Running", "emblem-ok-symbolic", Tone::Success)
    }
}

fn agent(ctx: &Ctx, shell: &Shell) -> (adw::PreferencesPage, Refresh) {
    let page = new_page(Page::Agent);

    let startup = adw::PreferencesGroup::builder().title("Startup").build();
    let at_login = adw::SwitchRow::builder()
        .title("Start expansion automatically at login")
        .subtitle("Independent of starting or stopping it now: you can always start the agent manually below. It is separate from this app; quitting Keyloom doesn't stop it.")
        .build();
    at_login.connect_active_notify(glib::clone!(
        #[strong]
        ctx,
        move |row| {
            if ctx.model.borrow().agent.starts_at_login() == row.is_active() {
                return;
            }
            ctx.model
                .borrow_mut()
                .agent
                .set_start_at_login(row.is_active());
            ctx.notify();
        }
    ));
    startup.add(&at_login);
    let startup_rows = DynamicRows::default();
    page.add(&startup);

    let status = adw::PreferencesGroup::builder().title("Status").build();
    let agent_row = adw::ActionRow::builder().title("Agent").build();
    let chip_slot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    agent_row.add_suffix(&chip_slot);
    let (service_row, service_value) = value_row("Background service", "");
    status.add(&agent_row);
    status.add(&service_row);
    let status_rows = DynamicRows::default();
    page.add(&status);

    let controls = adw::PreferencesGroup::builder().title("Controls").build();
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let start = button("_Start", Some("suggested-action"));
    let restart = button("_Restart", None);
    let stop = button("St_op…", None);
    bar.append(&start);
    bar.append(&restart);
    bar.append(&stop);
    bar.set_margin_bottom(12);
    controls.add(&bar);
    start.connect_clicked(glib::clone!(
        #[strong]
        ctx,
        move |_| {
            ctx.model.borrow_mut().agent.start();
            ctx.notify();
        }
    ));
    restart.connect_clicked(glib::clone!(
        #[strong]
        ctx,
        move |_| {
            ctx.model.borrow_mut().agent.restart();
            ctx.notify();
        }
    ));
    stop.connect_clicked(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |_| confirm_stop_agent(&ctx, Some(&shell.window))
    ));
    let error_rows = DynamicRows::default();
    page.add(&controls);

    let guide = adw::PreferencesGroup::builder()
        .title("Welcome guide")
        .build();
    let guide_row = adw::ActionRow::builder()
        .title("Welcome guide")
        .subtitle(
            "Walk through setup again and check the keyboard service, the agent and your layout.",
        )
        .build();
    let show_guide = button("Show Welcome Guide", None);
    show_guide.connect_clicked(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |_| crate::onboarding::present(&ctx, Some(&shell.window))
    ));
    guide_row.add_suffix(&show_guide);
    guide_row.set_activatable_widget(Some(&show_guide));
    guide.add(&guide_row);
    page.add(&guide);

    let ctx = ctx.clone();
    let refresh = Box::new(move || {
        let v = AgentView::read(&ctx);
        set_switch(&at_login, v.starts_at_login);
        at_login.set_sensitive(!v.replacing && v.installed && !v.masked);
        startup_rows.clear(&startup);
        if v.masked {
            startup_rows.add(&startup, &feedback_row("The agent's service is masked, so it can't start. Run “systemctl --user unmask keyloom-agent” in a terminal, then try again.", Tone::Warning));
        } else if !v.login_description.is_empty() && !v.installed {
            startup_rows.add(&startup, &feedback_row(&v.login_description, Tone::Warning));
        }

        agent_row.set_subtitle(v.summary);
        while let Some(c) = chip_slot.first_child() {
            chip_slot.remove(&c);
        }
        let (t, i, tone) = agent_chip(&v.status);
        chip_slot.append(&chip(t, i, tone));
        service_value.set_text(if v.installed {
            "Installed"
        } else {
            "Not installed (reinstall Keyloom)"
        });
        status_rows.clear(&status);
        if let Some((count, version)) = &v.details {
            status_rows.add(&status, &value_row("Snippets loaded", &count.to_string()).0);
            status_rows.add(&status, &value_row("Agent version", version).0);
        }
        if v.running {
            status_rows.add(&status, &value_row("Process ID", &v.pid.to_string()).0);
        }
        if v.crash_loop {
            status_rows.add(&status, &feedback_row("The agent stopped itself after crashing repeatedly. Starting it again resets this.", Tone::Warning));
        }

        start.set_sensitive(!v.running && !v.replacing);
        restart.set_sensitive(v.running && !v.replacing);
        stop.set_sensitive(v.running);
        error_rows.clear(&controls);
        if let Some(e) = &v.error {
            error_rows.add(&controls, &feedback_row(e, Tone::Warning));
        }
    });
    (page, refresh)
}

// MARK: Keyboard

/// An XKB layout as the agent reads it: `us`, `de(nodeadkeys)`, `us(intl)`; letters, digits, `_` and `-`.
pub fn is_valid_layout(s: &str) -> bool {
    let name_ok = |n: &str| {
        !n.is_empty()
            && n.len() <= 64
            && n.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    };
    let s = s.trim();
    match s.split_once('(') {
        None => name_ok(s),
        Some((layout, rest)) => name_ok(layout) && rest.strip_suffix(')').is_some_and(name_ok),
    }
}

fn keyboard(ctx: &Ctx, shell: &Shell) -> (adw::PreferencesPage, Refresh) {
    let page = new_page(Page::Keyboard);
    let group = adw::PreferencesGroup::builder()
        .title("Keyboard layout")
        .description("Keyloom turns key presses into characters with this layout. It is detected from your desktop; set it here only if expansions come out wrong.")
        .build();
    let detected = adw::ActionRow::builder().title("Detected layout").build();
    detected.set_subtitle_selectable(true);
    let entry = adw::EntryRow::builder()
        .title("Layout override (for example de or us(intl))")
        .show_apply_button(true)
        .build();
    let clear = icon_button(
        "edit-clear-symbolic",
        "Detect automatically",
        "Clear the layout override and detect it automatically",
    );
    entry.add_suffix(&clear);
    let apply = glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |entry: &adw::EntryRow| {
            let raw = entry.text();
            let value = raw.trim();
            if !value.is_empty() && !is_valid_layout(value) {
                entry.add_css_class("error");
                shell.toast("Enter an XKB layout name such as us, de or fr(azerty).");
                return;
            }
            entry.remove_css_class("error");
            let current = ctx.model.borrow().settings.keyboard_layout();
            if current.as_deref() == Some(value).filter(|v| !v.is_empty()) {
                return;
            }
            ctx.model
                .borrow_mut()
                .settings
                .set_keyboard_layout((!value.is_empty()).then_some(value));
            shell.toast(if value.is_empty() {
                "Keyloom detects the layout automatically."
            } else {
                "The expansion agent uses the new layout from now on."
            });
            ctx.notify();
        }
    );
    entry.connect_apply(apply.clone());
    entry.connect_changed(|e| {
        let t = e.text();
        if t.trim().is_empty() || is_valid_layout(&t) {
            e.remove_css_class("error");
        } else {
            e.add_css_class("error");
        }
    });
    clear.connect_clicked(glib::clone!(
        #[weak]
        entry,
        move |_| {
            entry.set_text("");
            apply(&entry);
        }
    ));
    group.add(&detected);
    group.add(&entry);
    page.add(&group);

    let paste = adw::PreferencesGroup::builder()
        .title("Characters your layout can't type")
        .description("Keyloom pastes them through the clipboard, then restores what was there.")
        .build();
    let paste_row = adw::ActionRow::builder().title("Clipboard tool").build();
    paste_row.set_subtitle_lines(0);
    paste.add(&paste_row);
    page.add(&paste);

    let ctx = ctx.clone();
    let refresh = Box::new(move || {
        let (details, layout) = {
            let m = ctx.model.borrow();
            (
                m.agent
                    .details()
                    .filter(|_| m.agent.is_running())
                    .map(|d| (d.layout.clone(), d.layout_source.clone(), d.paste_available)),
                m.settings.keyboard_layout(),
            )
        };
        match &details {
            Some((l, source, _)) => detected.set_subtitle(&format!("{l} (from {source})")),
            None => detected.set_subtitle("Shown once the expansion agent runs."),
        }
        if !entry.has_focus() && entry.text().as_str() != layout.as_deref().unwrap_or("") {
            entry.set_text(layout.as_deref().unwrap_or(""));
        }
        paste_row.set_subtitle(match details {
            None => "Shown once the expansion agent runs.",
            Some((_, _, true)) => "Available.",
            Some((_, _, false)) => "Not found. Install wl-clipboard (Wayland) or xclip (X11) so Keyloom can insert any character.",
        });
    });
    (page, refresh)
}

// MARK: Exclusions

fn exclusions(ctx: &Ctx, shell: &Shell) -> (adw::PreferencesPage, Refresh) {
    let page = new_page(Page::Exclusions);
    let model = Rc::new(RefCell::new(ExclusionsModel::standard()));
    model.borrow_mut().load();

    let note_group = adw::PreferencesGroup::new();
    let note = feedback_row(AgentMonitor::GNOME_WAYLAND_NOTE, Tone::Warning);
    note_group.add(&note);
    page.add(&note_group);

    let group = adw::PreferencesGroup::builder()
        .title("Excluded apps")
        .description("Keyloom never expands shortcuts while one of these apps is in front.")
        .build();
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let add = button("_Add App…", None);
    let restore = button("Restore _Defaults", None);
    restore.set_tooltip_text(Some(
        "Adds the password apps Keyloom excludes by default back to this list",
    ));
    header.append(&add);
    header.append(&restore);
    group.set_header_suffix(Some(&header));
    let rows = DynamicRows::default();
    page.add(&group);

    let rebuild: Again = Rc::default();
    let rebuild_fn: Rc<dyn Fn()> = {
        let (model, group, rows, rebuild) = (model.clone(), group.clone(), rows, rebuild.clone());
        Rc::new(move || {
            rows.clear(&group);
            let (apps, error) = {
                let m = model.borrow();
                (m.apps().to_vec(), m.error.clone())
            };
            if apps.is_empty() {
                rows.add(&group, &text_row("None", true));
            }
            for app in apps {
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&app.name).as_str())
                    .subtitle(glib::markup_escape_text(&app.bundle_id).as_str())
                    .build();
                row.set_subtitle_selectable(true);
                let remove = icon_button(
                    "list-remove-symbolic",
                    "Remove",
                    &format!("Stop excluding {}", app.name),
                );
                remove.connect_clicked(glib::clone!(
                    #[strong]
                    model,
                    #[strong]
                    rebuild,
                    move |_| {
                        model.borrow_mut().remove(&app);
                        call(&rebuild);
                    }
                ));
                row.add_suffix(&remove);
                rows.add(&group, &row);
            }
            if let Some(e) = error {
                rows.add(&group, &feedback_row(&e, Tone::Error));
            }
        })
    };
    *rebuild.borrow_mut() = Some(rebuild_fn.clone());

    restore.connect_clicked(glib::clone!(
        #[strong]
        model,
        #[strong]
        rebuild_fn,
        move |_| {
            model.borrow_mut().restore_defaults();
            rebuild_fn();
        }
    ));
    add.connect_clicked(glib::clone!(
        #[strong]
        model,
        #[strong]
        rebuild_fn,
        #[strong]
        shell,
        move |_| {
            let (model, rebuild_fn) = (model.clone(), rebuild_fn.clone());
            choose_app(&shell, move |app| {
                model.borrow_mut().add(&app);
                rebuild_fn();
            });
        }
    ));
    rebuild_fn();

    let ctx = ctx.clone();
    let refresh = Box::new(move || {
        let backend = ctx
            .model
            .borrow()
            .agent
            .details()
            .map(|d| d.focus_backend.clone());
        note_group.set_visible(backend.as_deref() == Some("unknown"));
    });
    (page, refresh)
}

/// `.desktop` files of installed apps: `$XDG_DATA_HOME/applications` then each `$XDG_DATA_DIRS/applications`; the
/// first file with a given id wins (the XDG lookup order), hidden and `NoDisplay` entries are skipped.
pub fn installed_apps() -> Vec<ExcludedAppEntry> {
    let mut dirs: Vec<PathBuf> = vec![glib::user_data_dir().join("applications")];
    dirs.extend(
        glib::system_data_dirs()
            .into_iter()
            .map(|d| d.join("applications")),
    );
    installed_apps_in(&dirs)
}

pub fn installed_apps_in(dirs: &[PathBuf]) -> Vec<ExcludedAppEntry> {
    let mut seen = std::collections::HashSet::new();
    let mut apps: Vec<ExcludedAppEntry> = Vec::new();
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "desktop"))
            .collect();
        files.sort();
        for path in files {
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if !seen.insert(name) {
                continue;
            }
            let hidden = std::fs::read_to_string(&path).is_ok_and(|s| {
                s.lines().any(|l| {
                    let l = l.trim();
                    l == "NoDisplay=true" || l == "Hidden=true"
                })
            });
            if hidden {
                continue;
            }
            if let Some(app) = ExclusionsModel::app_at(&path) {
                if !apps.iter().any(|a| a.bundle_id == app.bundle_id) {
                    apps.push(app);
                }
            }
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// A searchable list of installed apps (the macOS app chooser panel).
fn choose_app(shell: &Shell, chosen: impl Fn(ExcludedAppEntry) + 'static) {
    let dialog = adw::Dialog::builder()
        .title("Add App")
        .content_width(420)
        .content_height(520)
        .build();
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let search = gtk::SearchEntry::builder()
        .placeholder_text("Search apps")
        .hexpand(true)
        .build();
    search.update_property(&[gtk::accessible::Property::Label("Search apps")]);
    view.add_top_bar(&header);
    let search_bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
    search.set_margin_start(12);
    search.set_margin_end(12);
    search.set_margin_bottom(6);
    search_bar.append(&search);
    view.add_top_bar(&search_bar);

    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    list.set_margin_start(12);
    list.set_margin_end(12);
    list.set_margin_top(6);
    list.set_margin_bottom(12);
    list.set_valign(gtk::Align::Start);
    let apps = installed_apps();
    let status = adw::StatusPage::builder()
        .icon_name("application-x-executable-symbolic")
        .title("No Apps Found")
        .description("Keyloom looks for apps in the standard application folders.")
        .build();
    let chosen = Rc::new(chosen);
    for app in &apps {
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&app.name).as_str())
            .subtitle(glib::markup_escape_text(&app.bundle_id).as_str())
            .activatable(true)
            .build();
        row.add_suffix(&gtk::Image::from_icon_name("list-add-symbolic"));
        let app = app.clone();
        row.connect_activated(glib::clone!(
            #[strong]
            chosen,
            #[weak]
            dialog,
            move |_| {
                chosen(app.clone());
                dialog.close();
            }
        ));
        list.append(&row);
    }
    let filter_text = Rc::new(RefCell::new(String::new()));
    list.set_filter_func(glib::clone!(
        #[strong]
        filter_text,
        move |row| {
            let needle = filter_text.borrow();
            if needle.is_empty() {
                return true;
            }
            row.downcast_ref::<adw::ActionRow>().is_some_and(|r| {
                r.title().to_lowercase().contains(needle.as_str())
                    || r.subtitle()
                        .is_some_and(|s| s.to_lowercase().contains(needle.as_str()))
            })
        }
    ));
    search.connect_search_changed(glib::clone!(
        #[weak]
        list,
        move |s| {
            *filter_text.borrow_mut() = s.text().to_lowercase();
            list.invalidate_filter();
        }
    ));
    search.connect_activate(glib::clone!(
        #[weak]
        list,
        move |_| {
            let mut i = 0;
            while let Some(row) = list.row_at_index(i) {
                if row.is_child_visible() {
                    row.activate();
                    return;
                }
                i += 1;
            }
        }
    ));
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&list)
        .build();
    if apps.is_empty() {
        view.set_content(Some(&status));
    } else {
        view.set_content(Some(&scroll));
    }
    dialog.set_child(Some(&view));
    dialog.set_focus(Some(&search));
    dialog.present(Some(&shell.window));
}

// MARK: Templates

fn templates(_ctx: &Ctx, shell: &Shell) -> (adw::PreferencesPage, Refresh) {
    let page = new_page(Page::Templates);
    let data = Rc::new(RefCell::new(TemplateData::standard()));

    let vars = adw::PreferencesGroup::builder()
        .title("Variables")
        .description("Use them in templates as {var:name} or {var:name|default}. Sensitive values are masked and stay out of exports unless you tick them.")
        .build();
    let var_rows = DynamicRows::default();
    let new_name = adw::EntryRow::builder().title("New variable name").build();
    new_name.add_css_class("monospace");
    let new_value = adw::EntryRow::builder().title("Value").build();
    let add = button("_Add", None);
    add.set_sensitive(false);
    new_value.add_suffix(&add);
    page.add(&vars);

    let counters = adw::PreferencesGroup::builder()
        .title("Counters")
        .description("Reset makes the next expansion insert 1. Previews never change counters.")
        .build();
    let counter_rows = DynamicRows::default();
    page.add(&counters);
    let error_group = adw::PreferencesGroup::new();
    let error_rows = DynamicRows::default();
    page.add(&error_group);

    let rebuild: Again = Rc::default();
    let rebuild_fn: Rc<dyn Fn()> = {
        let (data, vars, counters, error_group, rebuild, shell) = (
            data.clone(),
            vars.clone(),
            counters.clone(),
            error_group.clone(),
            rebuild.clone(),
            shell.clone(),
        );
        let (new_name, new_value) = (new_name.clone(), new_value.clone());
        Rc::new(move || {
            var_rows.clear(&vars);
            // The add rows stay at the end of the group.
            if new_name.parent().is_some() {
                vars.remove(&new_name);
                vars.remove(&new_value);
            }
            let (variables, counter_list, error) = {
                let d = data.borrow();
                (
                    d.variables().to_vec(),
                    d.counters().to_vec(),
                    d.error.clone(),
                )
            };
            for v in variables {
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&v.name).as_str())
                    .subtitle(if v.sensitive {
                        "••••••".to_string()
                    } else {
                        glib::markup_escape_text(&v.value).to_string()
                    })
                    .build();
                row.set_subtitle_lines(1);
                row.update_property(&[gtk::accessible::Property::Description(if v.sensitive {
                    "hidden value"
                } else {
                    &v.value
                })]);
                let sensitive = gtk::CheckButton::with_label("Sensitive");
                sensitive.set_active(v.sensitive);
                sensitive.set_valign(gtk::Align::Center);
                sensitive.set_tooltip_text(Some(
                    "Masked here, and left out of exports and backups unless you include it",
                ));
                sensitive.update_property(&[gtk::accessible::Property::Label(&format!(
                    "Sensitive, {}",
                    v.name
                ))]);
                let synced = gtk::CheckButton::with_label("Sync");
                synced.set_active(v.synced);
                synced.set_valign(gtk::Align::Center);
                synced.set_tooltip_text(Some(
                    "Share this variable with your other computers when sync is set up",
                ));
                synced.update_property(&[gtk::accessible::Property::Label(&format!(
                    "Sync, {}",
                    v.name
                ))]);
                let remove = icon_button(
                    "list-remove-symbolic",
                    "Remove variable",
                    &format!("Remove {}", v.name),
                );
                for check in [&sensitive, &synced] {
                    let name = v.name.clone();
                    let (other_sensitive, other_synced) = (sensitive.clone(), synced.clone());
                    check.connect_toggled(glib::clone!(
                        #[strong]
                        data,
                        #[strong]
                        rebuild,
                        move |_| {
                            data.borrow_mut().set_flags(
                                &name,
                                other_synced.is_active(),
                                other_sensitive.is_active(),
                            );
                            call(&rebuild);
                        }
                    ));
                }
                let name = v.name.clone();
                remove.connect_clicked(glib::clone!(
                    #[strong]
                    data,
                    #[strong]
                    rebuild,
                    #[strong]
                    shell,
                    move |_| {
                        let (data, rebuild, n) = (data.clone(), rebuild.clone(), name.clone());
                        confirm(
                            &shell.window,
                            &format!("Remove variable “{name}”?"),
                            "Templates that use it insert their default, or fail if they have none. This can't be undone.",
                            "Remove",
                            true,
                            move || {
                                data.borrow_mut().set_variable(&n, None);
                                call(&rebuild);
                            },
                        );
                    }
                ));
                row.add_suffix(&sensitive);
                row.add_suffix(&synced);
                row.add_suffix(&remove);
                var_rows.add(&vars, &row);
            }
            vars.add(&new_name);
            vars.add(&new_value);

            counter_rows.clear(&counters);
            if counter_list.is_empty() {
                counter_rows.add(
                    &counters,
                    &text_row(
                        "No counters yet. A template creates one the first time {counter:name} expands.",
                        true,
                    ),
                );
            }
            for (name, value) in counter_list {
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(&name).as_str())
                    .build();
                let last = gtk::Label::new(Some(&format!("last: {value}")));
                last.add_css_class("dim-label");
                last.add_css_class("numeric");
                let reset = button("Reset…", Some("flat"));
                reset.update_property(&[gtk::accessible::Property::Label(&format!(
                    "Reset {name}…"
                ))]);
                reset.connect_clicked(glib::clone!(
                    #[strong]
                    data,
                    #[strong]
                    rebuild,
                    #[strong]
                    shell,
                    move |_| {
                        let (data, rebuild, n) = (data.clone(), rebuild.clone(), name.clone());
                        confirm(
                            &shell.window,
                            &format!("Reset counter “{name}”?"),
                            "The next expansion inserts 1. Numbers already used may be repeated.",
                            "Reset",
                            true,
                            move || {
                                data.borrow_mut().set_counter(&n, None);
                                call(&rebuild);
                            },
                        );
                    }
                ));
                row.add_suffix(&last);
                row.add_suffix(&reset);
                counter_rows.add(&counters, &row);
            }
            error_rows.clear(&error_group);
            if let Some(e) = error {
                error_rows.add(&error_group, &feedback_row(&e, Tone::Error));
            }
        })
    };
    *rebuild.borrow_mut() = Some(rebuild_fn.clone());

    let valid = glib::clone!(
        #[weak]
        new_name,
        #[weak]
        add,
        move || add.set_sensitive(TemplateData::is_valid_name(
            new_name.text().trim_matches([' ', '\t'])
        ))
    );
    new_name.connect_changed({
        let valid = valid.clone();
        move |_| valid()
    });
    let submit = glib::clone!(
        #[strong]
        data,
        #[strong]
        rebuild_fn,
        #[weak]
        new_name,
        #[weak]
        new_value,
        move || {
            let name = new_name.text().trim_matches([' ', '\t']).to_string();
            if !TemplateData::is_valid_name(&name) {
                return;
            }
            data.borrow_mut()
                .set_variable(&name, Some(new_value.text().as_str()));
            if data.borrow().error.is_none() {
                new_name.set_text("");
                new_value.set_text("");
            }
            rebuild_fn();
        }
    );
    add.connect_clicked({
        let submit = submit.clone();
        move |_| submit()
    });
    new_value.connect_entry_activated(move |_| submit());

    // Rebuilt only when the data changed, so a variable being typed keeps its focus across unrelated updates.
    type Shown = (
        Vec<keyloom_storage::VariableEntry>,
        Vec<(String, i64)>,
        Option<String>,
    );
    let shown: RefCell<Option<Shown>> = RefCell::new(None);
    let refresh = Box::new(move || {
        let key = {
            let mut d = data.borrow_mut();
            d.load();
            (
                d.variables().to_vec(),
                d.counters().to_vec(),
                d.error.clone(),
            )
        };
        if shown.borrow().as_ref() != Some(&key) {
            *shown.borrow_mut() = Some(key);
            rebuild_fn();
        }
    });
    (page, refresh)
}

// MARK: Privacy

fn privacy() -> adw::PreferencesPage {
    let page = new_page(Page::Privacy);
    let observe = adw::PreferencesGroup::builder()
        .title("What Keyloom observes")
        .description("Linux has no equivalent of the “secure input” some systems turn on in password fields, so the agent sees those keys too. It forgets them as quickly as any other: pause expansion or exclude your password manager if you prefer.")
        .build();
    observe.add(&text_row("The background agent sees keystrokes system-wide, so it can recognise shortcuts. It keeps at most the last 66 characters you typed, in memory only, and clears them when you click, switch apps, press Return or move the cursor.", false));
    page.add(&observe);
    let store = adw::PreferencesGroup::builder()
        .title("What Keyloom stores")
        .description("The database is readable only by your user account. It is not encrypted; disk encryption protects it at rest. Other apps running as you can read it.")
        .build();
    store.add(&text_row("Only your snippets, in a local database. Typed text is never written to disk or logged, and nothing is sent over the network: the agent contains no networking code.", false));
    page.add(&store);
    let input = adw::PreferencesGroup::builder()
        .title("The keyboard service")
        .build();
    input.add(&text_row("A small system service, keyloom-inputd, reads the keyboard and hands key events only to your own expansion agent, and only while your session is the active one. It has no access to your files or the network.", false));
    page.add(&input);
    page
}

// MARK: Data & Backups

const FREQUENCIES: [BackupFrequency; 3] = BackupFrequency::ALL;

fn store_path() -> PathBuf {
    SnippetStore::default_path()
}

fn backups(ctx: &Ctx, shell: &Shell) -> (adw::PreferencesPage, Refresh) {
    let page = new_page(Page::Backups);

    let progress_group = adw::PreferencesGroup::new();
    let progress = adw::ActionRow::builder()
        .title("Working…")
        .activatable(false)
        .build();
    let spinner = gtk::Spinner::new();
    spinner.set_spinning(true);
    progress.add_prefix(&spinner);
    progress_group.add(&progress);
    page.add(&progress_group);

    let backup = adw::PreferencesGroup::builder()
        .title("Backup")
        .description("Restoring stops the expansion agent, replaces your library and keeps the previous database next to it.")
        .build();
    let back_up = adw::ActionRow::builder()
        .title("Back up now")
        .subtitle("A copy of your whole library in one file.")
        .build();
    let back_up_button = button("Back _Up Now…", None);
    back_up.add_suffix(&back_up_button);
    back_up.set_activatable_widget(Some(&back_up_button));
    let include = adw::SwitchRow::builder()
        .title("Include sensitive variables")
        .build();
    let restore = adw::ActionRow::builder()
        .title("Restore from backup")
        .subtitle("Replace your library with a backup.")
        .build();
    let restore_button = button("_Restore from Backup…", None);
    restore.add_suffix(&restore_button);
    restore.set_activatable_widget(Some(&restore_button));
    backup.add(&back_up);
    backup.add(&include);
    backup.add(&restore);
    page.add(&backup);

    back_up_button.connect_clicked(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        #[weak]
        include,
        move |_| crate::archive::run_backup(&ctx, Some(&shell.window), include.is_active())
    ));
    restore_button.connect_clicked(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |_| crate::archive::run_restore(&ctx, Some(&shell.window))
    ));

    let auto = adw::PreferencesGroup::builder()
        .title("Automatic backups")
        .description("Runs while Keyloom is open, including from the tray. Older automatic backups are deleted; other files in the folder are never touched. Sensitive variables are left out. A folder your cloud drive syncs keeps copies off this computer.")
        .build();
    let frequency = adw::ComboRow::builder()
        .title("Back up automatically")
        .model(&gtk::StringList::new(&FREQUENCIES.map(|f| f.title())))
        .build();
    let folder = adw::ActionRow::builder().title("Folder").build();
    folder.set_subtitle_selectable(true);
    let open_folder = icon_button(
        "folder-open-symbolic",
        "Show in Files",
        "Show the backup folder in Files",
    );
    let change = button("_Change…", None);
    folder.add_suffix(&open_folder);
    folder.add_suffix(&change);
    let keep = adw::SpinRow::with_range(
        *AutoBackup::KEEP_RANGE.start() as f64,
        *AutoBackup::KEEP_RANGE.end() as f64,
        1.0,
    );
    keep.set_title("Backups to keep");
    let (last, last_value) = value_row("Last automatic backup", "Never");
    auto.add(&frequency);
    auto.add(&folder);
    auto.add(&keep);
    auto.add(&last);
    let auto_rows = DynamicRows::default();
    page.add(&auto);

    frequency.connect_selected_notify(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |row| {
            let Some(f) = FREQUENCIES.get(row.selected() as usize).copied() else {
                return;
            };
            let (current, has_folder) = {
                let m = ctx.model.borrow();
                (
                    m.settings.auto_backup_frequency(),
                    m.settings.auto_backup_folder().is_some(),
                )
            };
            if current == f {
                return;
            }
            if f != BackupFrequency::Off && !has_folder {
                // No folder yet: choose one first; stays Off if cancelled.
                let c = ctx.clone();
                choose_backup_folder(&shell, move |path| {
                    {
                        let mut m = c.model.borrow_mut();
                        m.settings
                            .set_auto_backup_folder(Some(path.to_string_lossy().into_owned()));
                        m.settings.set_auto_backup_frequency(f);
                        m.run_auto_backup_if_due(Utc::now(), &store_path());
                    }
                    c.notify();
                });
                ctx.notify(); // back to Off until a folder is chosen
                return;
            }
            {
                let mut m = ctx.model.borrow_mut();
                m.settings.set_auto_backup_frequency(f);
                m.run_auto_backup_if_due(Utc::now(), &store_path());
            }
            ctx.notify();
        }
    ));
    change.connect_clicked(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |_| {
            let c = ctx.clone();
            choose_backup_folder(&shell, move |path| {
                c.model
                    .borrow_mut()
                    .settings
                    .set_auto_backup_folder(Some(path.to_string_lossy().into_owned()));
                c.notify();
            });
        }
    ));
    open_folder.connect_clicked(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |_| {
            if let Some(f) = ctx.model.borrow().settings.auto_backup_folder() {
                show_in_files(Some(&shell.window), Path::new(&f));
            }
        }
    ));
    keep.connect_value_notify(glib::clone!(
        #[strong]
        ctx,
        move |row| {
            let v = row.value().round() as usize;
            if ctx.model.borrow().settings.auto_backup_keep() == v {
                return;
            }
            ctx.model.borrow_mut().settings.set_auto_backup_keep(v);
            ctx.notify();
        }
    ));

    let location = adw::PreferencesGroup::builder().title("Location").build();
    let database = adw::ActionRow::builder()
        .title("Database")
        .subtitle(glib::markup_escape_text(&store_path().to_string_lossy()).as_str())
        .build();
    database.set_subtitle_selectable(true);
    let show_db = icon_button(
        "folder-open-symbolic",
        "Show in Files",
        "Show the database in Files",
    );
    show_db.connect_clicked(glib::clone!(
        #[strong]
        shell,
        move |_| show_in_files(Some(&shell.window), &store_path())
    ));
    database.add_suffix(&show_db);
    location.add(&database);
    page.add(&location);

    let ctx = ctx.clone();
    let refresh = Box::new(move || {
        let (op, f, dir, k, last_date, error) = {
            let m = ctx.model.borrow();
            let s = &m.settings;
            (
                m.data_operation(),
                s.auto_backup_frequency(),
                s.auto_backup_folder(),
                s.auto_backup_keep(),
                s.last_auto_backup(),
                m.auto_backup_error.clone(),
            )
        };
        progress_group.set_visible(op.is_some());
        progress.set_title(match op {
            Some(keyloom_appmodel::app::DataOperation::Restoring) => "Restoring…",
            Some(keyloom_appmodel::app::DataOperation::DeletingAllData) => {
                "Deleting all local data…"
            }
            _ => "Working…",
        });
        back_up_button.set_sensitive(op.is_none());
        restore_button.set_sensitive(op.is_none());
        set_combo(
            &frequency,
            FREQUENCIES.iter().position(|x| *x == f).unwrap_or(0),
        );
        let on = f != BackupFrequency::Off;
        folder.set_visible(on);
        keep.set_visible(on);
        last.set_visible(on);
        folder.set_subtitle(&glib::markup_escape_text(dir.as_deref().unwrap_or("None")));
        open_folder.set_sensitive(dir.is_some());
        if keep.value().round() as usize != k {
            keep.set_value(k as f64);
        }
        last_value.set_text(&last_date.as_ref().map_or("Never".into(), format_date));
        auto_rows.clear(&auto);
        if let (true, Some(e)) = (on, error) {
            auto_rows.add(&auto, &feedback_row(&e, Tone::Warning));
        }
    });
    (page, refresh)
}

/// A folder for automatic backups, outside Keyloom's data folder (which Delete All removes).
fn choose_backup_folder(shell: &Shell, chosen: impl FnOnce(PathBuf) + 'static) {
    let dialog = gtk::FileDialog::builder()
        .title("Choose a folder for automatic backups, for example a synced cloud folder")
        .accept_label("Choose")
        .modal(true)
        .build();
    let parent = shell.window.clone();
    dialog.select_folder(Some(&shell.window), gio::Cancellable::NONE, move |result| {
        let Some(path) = result.ok().and_then(|f| f.path()) else {
            return;
        };
        let mut data = vec![
            keyloom_appmodel::data_services::LocalData::support_directory(),
            keyloom_storage::TestIsolation::support_directory(),
        ];
        data.extend(store_path().parent().map(Path::to_path_buf));
        if crate::archive::is_inside_data_directory(&path.join("x"), &data) {
            return inform(
                &parent,
                "Choose another folder.",
                "Save backups outside Keyloom's data folder.",
            );
        }
        chosen(path);
    });
}

// MARK: About

/// "Version 0.1.0-alpha.1": the full SemVer, including any prerelease.
pub fn version_line(version: &str) -> String {
    format!("Version {version}")
}

pub const APP_ICON: &str = "io.github.the_wilful_youth.Keyloom";

fn about(ctx: &Ctx, shell: &Shell) -> (adw::PreferencesPage, Refresh) {
    let page = new_page(Page::About);
    let hero = adw::PreferencesGroup::new();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 20);
    row.set_margin_top(6);
    row.set_margin_bottom(6);
    let icon = gtk::Image::from_icon_name(APP_ICON);
    icon.set_pixel_size(96);
    icon.set_accessible_role(gtk::AccessibleRole::Presentation);
    let texts = gtk::Box::new(gtk::Orientation::Vertical, 4);
    texts.set_valign(gtk::Align::Center);
    let name = gtk::Label::new(Some("Keyloom"));
    name.add_css_class("title-1");
    name.set_xalign(0.0);
    name.set_accessible_role(gtk::AccessibleRole::Heading);
    let tagline = gtk::Label::new(Some("A few keys. Endless possibilities."));
    tagline.add_css_class("dim-label");
    tagline.set_xalign(0.0);
    let version = gtk::Label::new(Some(&version_line(env!("CARGO_PKG_VERSION"))));
    version.add_css_class("dim-label");
    version.add_css_class("caption");
    version.set_xalign(0.0);
    version.set_selectable(true);
    texts.append(&name);
    texts.append(&tagline);
    texts.append(&version);
    row.append(&icon);
    row.append(&texts);
    hero.add(&row);
    page.add(&hero);

    let group = adw::PreferencesGroup::builder()
        .title("About Keyloom")
        .build();
    group.add(&text_row("A native, local-first text expander. No account needed, no telemetry. The network is used only to check for updates and, if you set it up, for sign-in sync.", false));
    group.add(&value_row("Licence", "Apache License 2.0").0);
    let automatic = adw::SwitchRow::builder()
        .title("Check for updates automatically")
        .build();
    automatic.connect_active_notify(glib::clone!(
        #[strong]
        ctx,
        move |row| {
            if ctx.model.borrow().updates.automatic_checks() == row.is_active() {
                return;
            }
            ctx.model
                .borrow_mut()
                .updates
                .set_automatic_checks(row.is_active());
            ctx.notify();
        }
    ));
    let updates = adw::ActionRow::builder()
        .title("Updates")
        .subtitle("Signed and verified before anything is installed.")
        .build();
    let check = button("Check for Updates…", None);
    check.connect_clicked(glib::clone!(
        #[strong]
        ctx,
        move |_| crate::application::run_update_check(&ctx)
    ));
    updates.add_suffix(&check);
    let whats_new = adw::ActionRow::builder()
        .title("What's New in This Version")
        .activatable(true)
        .build();
    whats_new.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    whats_new.connect_activated(glib::clone!(
        #[strong]
        ctx,
        #[strong]
        shell,
        move |_| crate::whats_new::present(&ctx, Some(&shell.window))
    ));
    group.add(&automatic);
    group.add(&updates);
    group.add(&whats_new);
    page.add(&group);

    let ctx = ctx.clone();
    let refresh = Box::new(move || {
        let (on, state) = {
            let m = ctx.model.borrow();
            (m.updates.automatic_checks(), m.updates.state().clone())
        };
        set_switch(&automatic, on);
        automatic.set_subtitle(if on {
            "Once a day. When there's an update, Keyloom downloads and verifies it, then asks before installing."
        } else {
            "Keyloom checks only when you ask."
        });
        check.set_label(crate::application::update_action_title(&state));
        check.set_sensitive(crate::application::update_action_enabled(&state));
    });
    (page, refresh)
}

// MARK: screenshots

/// The secondary windows' `--screenshot` states (debug builds).
#[cfg(debug_assertions)]
pub fn register_screenshots() {
    use crate::onboarding::Checks;
    use crate::screenshot::register;
    use crate::sync_settings::fixtures;

    fn page(ctx: &Ctx, p: Page) -> gtk::Window {
        build_page(ctx, None, p).0.upcast()
    }
    fn sync(ctx: &Ctx, s: crate::sync_settings::SyncSnapshot) -> (adw::Window, Shell) {
        let (w, _) = build_page_with(ctx, None, Page::Sync, Some(s));
        let shell = Shell {
            window: w.clone().upcast(),
            toasts: adw::ToastOverlay::new(),
        };
        (w, shell)
    }
    register("settings-general", |c| page(c, Page::General));
    register("settings-expansion", |c| page(c, Page::Expansion));
    register("settings-agent", |c| page(c, Page::Agent));
    register("settings-keyboard", |c| page(c, Page::Keyboard));
    register("settings-exclusions", |c| page(c, Page::Exclusions));
    register("settings-templates", |c| {
        let mut data = TemplateData::standard();
        data.set_variable("company", Some("Example Corp"));
        data.set_variable("api_token", Some("not-a-real-token"));
        data.set_flags("api_token", false, true);
        data.set_flags("company", true, false);
        data.set_counter("invoice", Some(41));
        page(c, Page::Templates)
    });
    register("settings-privacy", |c| page(c, Page::Privacy));
    register("settings-backups", |c| page(c, Page::Backups));
    register("settings-about", |c| page(c, Page::About));
    register("settings-sync-off", |c| sync(c, fixtures::off()).0.upcast());
    register("settings-sync-on", |c| {
        sync(c, fixtures::connected()).0.upcast()
    });
    register("sync-needs-password", |c| {
        let (w, _) = sync(c, fixtures::needs_password());
        w.set_default_size(960, 1050); // tall enough to show the "Enter the new one" row under Sync password
        w.upcast()
    });
    register("sync-setup", |c| {
        let (w, shell) = sync(c, fixtures::off());
        crate::sync_settings::join_dialog(c, &shell, false);
        w.upcast()
    });
    register("sync-join", |c| {
        let (w, shell) = sync(c, fixtures::off());
        crate::sync_settings::join_dialog(c, &shell, true);
        w.upcast()
    });
    register("sync-password", |c| {
        let (w, shell) = sync(c, fixtures::connected());
        crate::sync_settings::password_dialog(c, &shell);
        w.upcast()
    });
    register("onboarding-1", |c| {
        crate::onboarding::build_step(c, None, 0, Some(Checks::fixture_ready())).upcast()
    });
    register("onboarding-2", |c| {
        crate::onboarding::build_step(c, None, 1, Some(Checks::fixture_problem())).upcast()
    });
    register("onboarding-3", |c| {
        crate::onboarding::build_step(c, None, 2, Some(Checks::fixture_ready())).upcast()
    });
    register("onboarding-3-problem", |c| {
        crate::onboarding::build_step(c, None, 2, Some(Checks::fixture_problem())).upcast()
    });
    register("whats-new-notes", |c| {
        let entry = keyloom_appmodel::whats_new::Entry {
            version: "0.2.0".into(),
            notes: Some("**Highlights**\n- Faster expansion in terminals\n- Text Blaze import (`keyloom import`)\n- Fixes for sync conflicts\n\nFull list on [GitHub](https://github.com/the-wilful-youth/Keyloom/releases).".into()),
        };
        crate::whats_new::build_entry(c, None, &entry).upcast()
    });
    register("form", |c| {
        crate::form_window::present_fixture(c);
        crate::form_window::build(c, None).upcast()
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_round_trip_through_their_stored_id() {
        for p in Page::ALL {
            assert_eq!(Page::from_id(p.id()), p);
        }
        assert_eq!(Page::from_id("bogus"), Page::General);
        assert_eq!(Page::from_id("appearance"), Page::General);
        assert_eq!(Page::from_id("permissions"), Page::Agent);
        assert_eq!(Page::Backups.id(), "data"); // the macOS value, so a shared settings.json keeps meaning
    }

    #[test]
    fn about_is_the_only_page_without_a_subtitle() {
        for p in Page::ALL {
            assert_eq!(p.subtitle().is_none(), p == Page::About, "{p:?}");
        }
    }

    #[test]
    fn layouts_are_validated_like_the_agent_reads_them() {
        for ok in [
            "us",
            "de(nodeadkeys)",
            "us(intl)",
            "fr(azerty)",
            "gb",
            "ch(de_nodeadkeys)",
            "  us ",
        ] {
            assert!(is_valid_layout(ok), "{ok}");
        }
        for bad in [
            "",
            "us(",
            "us()",
            "(intl)",
            "us intl",
            "us;rm",
            "de(no dead)",
            "us(intl)x",
            "a/b",
        ] {
            assert!(!is_valid_layout(bad), "{bad}");
        }
    }

    #[test]
    fn counts_and_version_read_naturally() {
        assert_eq!(version_line("0.1.0-alpha.1"), "Version 0.1.0-alpha.1");
        assert_eq!(
            tray_description(true),
            "Closing the Keyloom window keeps Keyloom in the tray."
        );
    }

    #[test]
    fn agent_chip_says_the_state_in_words() {
        let s = |f: fn(&mut AgentStatus)| {
            let mut st = AgentStatus::default();
            f(&mut st);
            agent_chip(&st).0
        };
        assert_eq!(s(|st| st.running = true), "Running");
        assert_eq!(
            s(|st| {
                st.running = true;
                st.paused = true
            }),
            "Paused"
        );
        assert_eq!(s(|_| {}), "Not running");
        assert_eq!(s(|st| st.crash_loop = true), "Stopped");
        assert_eq!(
            s(|st| {
                st.running = true;
                st.post_event_denied = true
            }),
            "Needs attention"
        );
    }

    #[test]
    fn installed_apps_follow_the_xdg_lookup_order() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let entry = |name: &str, extra: &str| {
            format!("[Desktop Entry]\nType=Application\nName={name}\nExec=x\n{extra}")
        };
        std::fs::write(
            a.path().join("org.example.Editor.desktop"),
            entry("Editor (user)", ""),
        )
        .unwrap();
        std::fs::write(
            b.path().join("org.example.Editor.desktop"),
            entry("Editor (system)", ""),
        )
        .unwrap();
        std::fs::write(
            b.path().join("hidden.desktop"),
            entry("Hidden", "NoDisplay=true"),
        )
        .unwrap();
        std::fs::write(
            b.path().join("alpha.desktop"),
            entry("alpha", "StartupWMClass=Alpha"),
        )
        .unwrap();
        std::fs::write(b.path().join("notes.txt"), "x").unwrap();
        let apps = installed_apps_in(&[
            a.path().to_path_buf(),
            b.path().to_path_buf(),
            PathBuf::from("/nonexistent"),
        ]);
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["alpha", "Editor (user)"]);
        assert_eq!(apps[0].bundle_id, "Alpha");
    }
}
