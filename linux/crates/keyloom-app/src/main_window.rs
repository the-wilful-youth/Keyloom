//! The main window (port of `MainWindow.swift`): sidebar (filters, folders with tints and counts, sync, examples) |
//! snippet list (search, sort, multi-select, drag to a folder) | editor or welcome pane. Navigation that would discard
//! unsaved edits asks first; deletions can be undone from a toast.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use keyloom_appmodel::app::{DataOperation, PendingAction};
use keyloom_appmodel::editor::EditorModel;
use keyloom_appmodel::library::{SidebarItem, SnippetSort};
use keyloom_core::{AgentStatus, Snippet, rules};
use keyloom_service::AgentState;
use uuid::Uuid;

use crate::editor::SnippetEditor;
use crate::shared::Ctx;
use crate::style::{self, spacing};

thread_local! {
    static CURRENT: RefCell<Option<Rc<MainWindow>>> = const { RefCell::new(None) };
}

/// The open main window, if any.
pub fn current() -> Option<Rc<MainWindow>> {
    CURRENT.with(|c| c.borrow().clone())
}

/// Builds a new main window (also for `--screenshot`) and makes it the current one, without showing it.
pub fn build(ctx: &Ctx, _parent: Option<&gtk::Window>) -> gtk::Window {
    MainWindow::new(ctx).window.clone().upcast()
}

/// Shows the main window, reusing an open one, and runs a pending tray/menu action.
pub fn present(ctx: &Ctx, _parent: Option<&gtk::Window>) {
    let win = current().unwrap_or_else(|| MainWindow::new(ctx));
    win.window.present();
    win.handle_pending_action();
}

/// Expansion status for the header pill (`InterfaceStatus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InterfaceStatus {
    Active,
    Paused,
    Stopped,
    Starting,
    Checking,
    ServiceUnavailable,
    SecureInput,
    Error,
}

impl InterfaceStatus {
    pub fn new(status: &AgentStatus, lifecycle: &AgentState) -> Self {
        if status.crash_loop {
            return Self::Error;
        }
        if status.input_monitoring_denied || (status.running && status.post_event_denied) {
            return Self::ServiceUnavailable;
        }
        match lifecycle {
            AgentState::PermissionDenied => Self::ServiceUnavailable,
            AgentState::Starting => Self::Starting,
            AgentState::StartupFailed(_)
            | AgentState::Terminated(_)
            | AgentState::ReconciliationRequired(_) => Self::Error,
            AgentState::Stopped => Self::Stopped,
            AgentState::Running { .. } => {
                if !status.running || status.pid <= 0 {
                    Self::Checking
                } else if status.paused {
                    Self::Paused
                } else if status.secure_input_active {
                    Self::SecureInput
                } else {
                    Self::Active
                }
            }
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Self::Active => "Active",
            Self::Paused => "Paused",
            Self::Stopped => "Stopped",
            Self::Starting => "Starting…",
            Self::Checking => "Checking…",
            Self::ServiceUnavailable => "Keyboard service unavailable",
            Self::SecureInput => "Secure Input active",
            Self::Error => "Error",
        }
    }

    pub fn tint(self) -> &'static str {
        match self {
            Self::Active => "tint-green",
            Self::Paused | Self::Stopped => "tint-gray",
            Self::Starting | Self::Checking => "tint-blue",
            Self::ServiceUnavailable => "tint-orange",
            Self::SecureInput => "tint-purple",
            Self::Error => "tint-red",
        }
    }
}

/// What the sidebar sync row shows, from in-memory `SyncCoordinator` state only (`SidebarSyncSummary`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncSummary {
    pub title: String,
    pub subtitle: String,
    /// "Off", "On", "Syncing", "Attention".
    pub state: &'static str,
    pub detail: Option<String>,
}

impl SyncSummary {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        enabled: bool,
        location: Option<String>,
        other_devices: usize,
        has_key: bool,
        running: bool,
        conflicts: usize,
        last_error: Option<String>,
        action_error: Option<String>,
        needs_password: bool,
    ) -> Self {
        let (title, subtitle) = if enabled {
            let name = location
                .map(|l| {
                    std::path::Path::new(&l)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .filter(|_| !l.contains(" ("))
                        .map(str::to_owned)
                        .unwrap_or(l)
                })
                .unwrap_or_default();
            let devices = match other_devices {
                0 => None,
                1 => Some("1 other device".to_owned()),
                n => Some(format!("{n} other devices")),
            };
            let parts: Vec<String> = [(!name.is_empty()).then_some(name), devices]
                .into_iter()
                .flatten()
                .collect();
            ("Sync".to_owned(), parts.join(" · "))
        } else {
            ("Local library".to_owned(), "This computer only".to_owned())
        };
        // Same order as Settings → Sync: a changed password blocks everything else.
        let problem = (enabled && needs_password)
            .then(|| "The sync password was changed on another device.".to_owned())
            .or(action_error)
            .or_else(|| {
                (enabled && !has_key).then(|| "The sync key isn't on this computer.".to_owned())
            })
            .or_else(|| enabled.then_some(last_error).flatten())
            .or_else(|| {
                (enabled && conflicts > 0).then(|| match conflicts {
                    1 => "1 conflict to resolve".to_owned(),
                    n => format!("{n} conflicts to resolve"),
                })
            });
        let state = if problem.is_some() {
            "Attention"
        } else if !enabled {
            "Off"
        } else if running {
            "Syncing"
        } else {
            "On"
        };
        SyncSummary {
            title,
            subtitle,
            state,
            detail: problem,
        }
    }

    fn from_model(ctx: &Ctx) -> Self {
        let m = ctx.model.borrow();
        let s = &m.sync;
        SyncSummary::new(
            s.is_enabled(),
            s.location_name(),
            s.peers().iter().filter(|p| !p.removed).count(),
            s.has_key(),
            s.is_running(),
            s.conflicts().len(),
            s.settings().and_then(|x| x.last_error.clone()),
            s.error.clone(),
            s.needs_password(),
        )
    }
}

/// The list heading for a sidebar selection (same titles as the sidebar).
pub fn list_title(item: SidebarItem, folder_name: Option<&str>) -> String {
    match item {
        SidebarItem::All => "All Snippets".into(),
        SidebarItem::Enabled => "Enabled".into(),
        SidebarItem::Disabled => "Disabled".into(),
        SidebarItem::Templates => "Templates".into(),
        SidebarItem::Unfiled => "Unfiled".into(),
        SidebarItem::Folder(_) => folder_name.unwrap_or("Folder").into(),
    }
}

/// One line of the text for a row (only the start is transformed).
pub fn row_preview(content: &str) -> String {
    content
        .chars()
        .take(256)
        .collect::<String>()
        .replace('\n', " ⏎ ")
}

pub fn row_accessible_label(s: &Snippet) -> String {
    let mut parts = vec![format!("{}, shortcut {}", s.name, s.shortcut)];
    if s.is_template {
        parts.push("template".into());
    }
    if s.trigger == keyloom_core::Trigger::Delimiter {
        parts.push("expands after a space or punctuation".into());
    }
    if !s.enabled {
        parts.push("disabled".into());
    }
    parts.join(", ")
}

/// A navigation that would discard unsaved edits waits for the user's answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Change {
    Select(Option<Uuid>),
    New(Option<Uuid>),
    Duplicate(Uuid),
}

pub struct MainWindow {
    ctx: Ctx,
    pub window: adw::ApplicationWindow,
    actions: gio::SimpleActionGroup,
    toasts: adw::ToastOverlay,
    banner: adw::Banner,
    sidebar: gtk::ListBox,
    sidebar_rows: RefCell<Vec<(gtk::ListBoxRow, SidebarItem)>>,
    list: gtk::ListBox,
    list_ids: RefCell<Vec<Uuid>>,
    list_stack: gtk::Stack,
    empty: adw::StatusPage,
    list_title: adw::WindowTitle,
    search: gtk::SearchEntry,
    select_button: gtk::ToggleButton,
    selection_bar: gtk::ActionBar,
    move_button: gtk::MenuButton,
    selected: RefCell<HashSet<Uuid>>,
    detail: adw::Bin,
    detail_title: adw::WindowTitle,
    inspector_button: gtk::ToggleButton,
    pill_dot: gtk::Box,
    pill_label: gtk::Label,
    pill: gtk::MenuButton,
    inner: adw::NavigationSplitView,
    editor: RefCell<Option<Rc<SnippetEditor>>>,
    /// Set while lists are rebuilt, so selection handlers don't navigate.
    filling: Cell<bool>,
    /// What the list and sidebar were last built from; unchanged state keeps the rows (and keyboard focus).
    list_sig: RefCell<String>,
    sidebar_sig: RefCell<String>,
    /// Quit Anyway was chosen: the next close-request proceeds.
    force_close: Cell<bool>,
}

fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_tooltip_text(Some(tooltip));
    b.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    b
}

fn main_menu(ctx: &Ctx) -> gio::Menu {
    let menu = gio::Menu::new();
    let s1 = gio::Menu::new();
    s1.append(Some("New Snippet"), Some("app.new-snippet"));
    s1.append(Some("New Folder…"), Some("app.new-folder"));
    s1.append(Some("Add from Examples…"), Some("app.examples"));
    menu.append_section(None, &s1);
    let s2 = gio::Menu::new();
    s2.append(Some("Import Snippets…"), Some("app.import"));
    s2.append(Some("Export All Snippets…"), Some("app.export"));
    s2.append(Some("Back Up Now…"), Some("app.backup"));
    s2.append(Some("Restore from Backup…"), Some("app.restore"));
    menu.append_section(None, &s2);
    let s3 = gio::Menu::new();
    s3.append(Some("Settings"), Some("app.settings"));
    let update_title = crate::application::update_action_title(ctx.model.borrow().updates.state());
    s3.append(Some(update_title), Some("app.check-for-updates"));
    s3.append(Some("What's New in Keyloom"), Some("app.whats-new"));
    s3.append(Some("Keyloom Releases"), Some("app.releases"));
    s3.append(Some("Keyboard Shortcuts"), Some("win.show-help-overlay"));
    s3.append(Some("About Keyloom"), Some("app.about"));
    menu.append_section(None, &s3);
    let s4 = gio::Menu::new();
    s4.append(Some("Quit"), Some("app.quit"));
    menu.append_section(None, &s4);
    menu
}

fn shortcuts_window() -> gtk::ShortcutsWindow {
    let section = gtk::ShortcutsSection::builder()
        .section_name("main")
        .build();
    let groups: [(&str, &[(&str, &str)]); 3] = [
        (
            "Snippets",
            &[
                ("<Control>n", "New snippet"),
                ("<Control>s", "Save"),
                ("<Control>d", "Duplicate"),
                ("<Control><Shift>e", "Enable or disable"),
                ("Delete", "Delete the selected snippets (list)"),
            ],
        ),
        (
            "Library",
            &[
                ("<Control><Shift>n", "New folder"),
                ("<Control>f", "Search"),
                ("<Control><Alt>i", "Show or hide the inspector"),
            ],
        ),
        (
            "Application",
            &[
                ("<Control>comma", "Settings"),
                ("<Control>question", "Keyboard shortcuts"),
                ("<Control>q", "Quit"),
            ],
        ),
    ];
    for (title, items) in groups {
        let group = gtk::ShortcutsGroup::builder().title(title).build();
        for (accel, label) in items {
            let s = gtk::ShortcutsShortcut::builder()
                .accelerator(*accel)
                .title(*label)
                .build();
            group.add_shortcut(&s);
        }
        section.add_group(&group);
    }
    let window = gtk::ShortcutsWindow::builder().modal(true).build();
    window.add_section(&section);
    window
}

impl MainWindow {
    fn new(ctx: &Ctx) -> Rc<Self> {
        let window = adw::ApplicationWindow::builder()
            .application(&ctx.app)
            .title("Keyloom")
            .default_width(1120)
            .default_height(740)
            .width_request(360)
            .height_request(480)
            .build();
        window.set_help_overlay(Some(&shortcuts_window()));

        // Sidebar.
        let sidebar = gtk::ListBox::new();
        sidebar.add_css_class("navigation-sidebar");
        sidebar.update_property(&[gtk::accessible::Property::Label("Library")]);
        let sidebar_scroll = gtk::ScrolledWindow::builder()
            .child(&sidebar)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let menu_button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .primary(true)
            .tooltip_text("Main Menu")
            .build();
        menu_button.update_property(&[gtk::accessible::Property::Label("Main Menu")]);
        let sidebar_header = adw::HeaderBar::new();
        sidebar_header.pack_end(&menu_button);
        let examples_label = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        examples_label.append(&gtk::Image::from_icon_name("view-grid-symbolic"));
        examples_label.append(&gtk::Label::new(Some("Examples")));
        let examples = gtk::Button::builder()
            .child(&examples_label)
            .tooltip_text("Browse template examples")
            .action_name("app.examples")
            .build();
        examples.add_css_class("flat");
        examples.update_property(&[gtk::accessible::Property::Label("Add from Examples")]);
        examples.set_margin_start(spacing::SMALL);
        examples.set_margin_end(spacing::SMALL);
        examples.set_margin_top(spacing::EXTRA_SMALL);
        examples.set_margin_bottom(spacing::SMALL);
        let sidebar_view = adw::ToolbarView::new();
        sidebar_view.add_top_bar(&sidebar_header);
        sidebar_view.set_content(Some(&sidebar_scroll));
        sidebar_view.add_bottom_bar(&examples);
        let sidebar_page = adw::NavigationPage::builder()
            .title("Keyloom")
            .child(&sidebar_view)
            .build();

        // Snippet list.
        let list = gtk::ListBox::new();
        list.add_css_class("navigation-sidebar");
        list.update_property(&[gtk::accessible::Property::Label("Snippets")]);
        let list_scroll = gtk::ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let empty = adw::StatusPage::new();
        empty.add_css_class("compact");
        let list_stack = gtk::Stack::new();
        list_stack.add_named(&list_scroll, Some("list"));
        list_stack.add_named(&empty, Some("empty"));
        let list_title = adw::WindowTitle::new("All Snippets", "");
        let select_button = gtk::ToggleButton::builder()
            .icon_name("edit-select-all-symbolic")
            .tooltip_text("Select snippets")
            .build();
        select_button.update_property(&[gtk::accessible::Property::Label("Select snippets")]);
        let sort_button = gtk::MenuButton::builder()
            .label("Sort")
            .always_show_arrow(true)
            .tooltip_text("Sort snippets")
            .build();
        sort_button.add_css_class("flat");
        sort_button.update_property(&[gtk::accessible::Property::Label("Sort snippets")]);
        let sort_menu = gio::Menu::new();
        for s in SnippetSort::ALL {
            let item = gio::MenuItem::new(Some(s.title()), None);
            item.set_action_and_target_value(Some("win.sort"), Some(&s.raw_value().to_variant()));
            sort_menu.append_item(&item);
        }
        let sort_section = gio::Menu::new();
        sort_section.append_section(Some("Sort By"), &sort_menu);
        sort_button.set_menu_model(Some(&sort_section));
        let list_header = adw::HeaderBar::builder().title_widget(&list_title).build();
        list_header.pack_start(&select_button);
        list_header.pack_end(&sort_button);
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search")
            .hexpand(true)
            .build();
        search.update_property(&[gtk::accessible::Property::Label("Search snippets")]);
        let search_bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        search_bar.set_margin_start(spacing::MEDIUM);
        search_bar.set_margin_end(spacing::MEDIUM);
        search_bar.set_margin_bottom(spacing::SMALL);
        search_bar.append(&search);

        let enable_sel = gtk::Button::with_label("Enable");
        enable_sel.set_action_name(Some("win.selection-enable"));
        let disable_sel = gtk::Button::with_label("Disable");
        disable_sel.set_action_name(Some("win.selection-disable"));
        let move_button = gtk::MenuButton::builder()
            .label("Move to")
            .tooltip_text("Move the selected snippets to a folder")
            .direction(gtk::ArrowType::Up)
            .build();
        let delete_sel = icon_button("user-trash-symbolic", "Delete the selected snippets");
        delete_sel.set_action_name(Some("win.selection-delete"));
        delete_sel.add_css_class("destructive-action");
        let action_bar = gtk::ActionBar::new();
        action_bar.pack_start(&enable_sel);
        action_bar.pack_start(&disable_sel);
        action_bar.pack_end(&delete_sel);
        action_bar.pack_end(&move_button);
        // Hidden outside selection mode, so it doesn't widen the list.
        action_bar.set_visible(false);
        let selection_bar = action_bar;

        let list_view = adw::ToolbarView::new();
        list_view.add_top_bar(&list_header);
        list_view.add_top_bar(&search_bar);
        list_view.set_content(Some(&list_stack));
        list_view.add_bottom_bar(&selection_bar);
        let list_page = adw::NavigationPage::builder()
            .title("Snippets")
            .child(&list_view)
            .build();

        // Detail.
        let detail = adw::Bin::new();
        detail.set_vexpand(true);
        let detail_title = adw::WindowTitle::new("", "");
        let pill_dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        pill_dot.add_css_class("status-dot");
        pill_dot.set_valign(gtk::Align::Center);
        let pill_label = gtk::Label::new(None);
        let pill_content = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        pill_content.append(&pill_dot);
        pill_content.append(&pill_label);
        let pill = gtk::MenuButton::builder()
            .child(&pill_content)
            .always_show_arrow(true)
            .build();
        pill.add_css_class("status-pill");
        let new_button = icon_button("list-add-symbolic", "New snippet (Ctrl+N)");
        new_button.set_action_name(Some("app.new-snippet"));
        let inspector_button = gtk::ToggleButton::builder()
            .icon_name("dialog-information-symbolic")
            .tooltip_text("Show folder, description and form fields (Ctrl+Alt+I)")
            .build();
        inspector_button.update_property(&[gtk::accessible::Property::Label("Show Inspector")]);
        let detail_header = adw::HeaderBar::builder()
            .title_widget(&detail_title)
            .build();
        detail_header.pack_start(&pill);
        detail_header.pack_end(&inspector_button);
        detail_header.pack_end(&new_button);
        let detail_view = adw::ToolbarView::new();
        detail_view.add_top_bar(&detail_header);
        detail_view.set_content(Some(&detail));
        let detail_page = adw::NavigationPage::builder()
            .title("Snippet")
            .child(&detail_view)
            .build();

        let inner = adw::NavigationSplitView::builder()
            .sidebar(&list_page)
            .content(&detail_page)
            .min_sidebar_width(240.0)
            .max_sidebar_width(360.0)
            .sidebar_width_fraction(0.32)
            .build();
        let inner_page = adw::NavigationPage::builder()
            .title("Keyloom")
            .child(&inner)
            .build();
        let outer = adw::NavigationSplitView::builder()
            .sidebar(&sidebar_page)
            .content(&inner_page)
            .min_sidebar_width(180.0)
            .max_sidebar_width(300.0)
            .sidebar_width_fraction(0.2)
            .build();

        let banner = adw::Banner::new("");
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&banner);
        outer.set_vexpand(true);
        column.append(&outer);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&column));
        window.set_content(Some(&toasts));

        for (width, split) in [("max-width: 900sp", &inner), ("max-width: 600sp", &outer)] {
            if let Ok(condition) = adw::BreakpointCondition::parse(width) {
                let bp = adw::Breakpoint::new(condition);
                bp.add_setter(split, "collapsed", Some(&true.to_value()));
                window.add_breakpoint(bp);
            }
        }

        let win = Rc::new(MainWindow {
            ctx: ctx.clone(),
            window,
            actions: gio::SimpleActionGroup::new(),
            toasts,
            banner,
            sidebar,
            sidebar_rows: RefCell::default(),
            list,
            list_ids: RefCell::default(),
            list_stack,
            empty,
            list_title,
            search,
            select_button,
            selection_bar,
            move_button,
            selected: RefCell::default(),
            detail,
            detail_title,
            inspector_button,
            pill_dot,
            pill_label,
            pill,
            inner,
            editor: RefCell::default(),
            filling: Cell::new(false),
            list_sig: RefCell::default(),
            sidebar_sig: RefCell::default(),
            force_close: Cell::new(false),
        });
        {
            let ctx = ctx.clone();
            menu_button.set_create_popup_func(move |b| b.set_menu_model(Some(&main_menu(&ctx))));
        }
        win.install_actions();
        win.connect();
        CURRENT.with(|c| *c.borrow_mut() = Some(win.clone()));
        win.opened();
        win
    }

    fn weak(self: &Rc<Self>) -> Weak<Self> {
        Rc::downgrade(self)
    }

    /// An error from an action, in an alert (`actionError`).
    fn alert(&self, message: &str) {
        let dialog = adw::AlertDialog::new(Some("Keyloom"), Some(message));
        dialog.add_response("ok", "OK");
        dialog.present(Some(&self.window));
    }

    fn opened(self: &Rc<Self>) {
        let restored = {
            let mut m = self.ctx.model.borrow_mut();
            m.agent.refresh_registration();
            m.agent.refresh_details();
            m.main_window_opened()
        };
        self.ctx.library.borrow_mut().open();
        {
            let sort = self.ctx.model.borrow().settings.library_sort();
            self.ctx.library.borrow_mut().sort = sort;
        }
        let density = self.ctx.model.borrow().settings.interface_density();
        style::apply_density(&self.window, density);
        self.refresh();
        if let Some(draft) = restored {
            self.set_editor(Some(draft));
            let dialog = adw::AlertDialog::new(
                Some("Unsaved changes restored"),
                Some(
                    "The draft you were editing when the window closed has been restored. It hasn't been saved yet.",
                ),
            );
            dialog.add_response("ok", "OK");
            dialog.present(Some(&self.window));
        } else {
            self.show_welcome();
        }
        let weak = self.weak();
        self.ctx.observe(move || {
            if let Some(w) = weak.upgrade() {
                w.refresh();
            }
        });
        let onboarding_done = self.ctx.model.borrow().settings.onboarding_completed();
        if !onboarding_done {
            let (ctx, window) = (self.ctx.clone(), self.window.clone());
            glib::idle_add_local_once(move || {
                crate::onboarding::present(&ctx, Some(window.upcast_ref()));
            });
        }
    }

    pub fn handle_pending_action(self: &Rc<Self>) {
        let action = self.ctx.model.borrow_mut().take_pending_action();
        match action {
            Some(PendingAction::NewSnippet) => self.new_snippet(),
            Some(PendingAction::Search) => self.find(),
            None => {}
        }
    }

    fn current_folder(&self) -> Option<Uuid> {
        match self.ctx.library.borrow().sidebar {
            SidebarItem::Folder(id) => Some(id),
            _ => None,
        }
    }

    // MARK: commands (menu, accelerators, tray)

    pub fn new_snippet(self: &Rc<Self>) {
        self.request(Change::New(self.current_folder()));
    }

    pub fn find(&self) {
        self.inner.set_show_content(false);
        self.search.grab_focus();
    }

    pub fn save(&self) {
        let editor = self.editor.borrow().clone();
        if let Some(e) = editor {
            e.save();
        }
    }

    pub fn duplicate(self: &Rc<Self>) {
        let id = self
            .editor
            .borrow()
            .as_ref()
            .filter(|e| !e.model().is_new())
            .map(|e| e.model().draft.id);
        if let Some(id) = id {
            self.request(Change::Duplicate(id));
        }
    }

    pub fn toggle_enabled(self: &Rc<Self>) {
        let target = self.editor.borrow().as_ref().and_then(|e| {
            let m = e.model();
            (!m.is_new() && !m.is_dirty()).then(|| (m.draft.id, !m.draft.enabled))
        });
        if let Some((id, on)) = target {
            self.attempt(Some(id), |lib| lib.set_enabled(id, on));
        }
    }

    pub fn toggle_inspector(&self) {
        let editor = self.editor.borrow().clone();
        if let Some(e) = editor {
            e.set_inspector_visible(!e.inspector_visible());
        }
    }

    pub fn show_examples(self: &Rc<Self>) {
        let weak = self.weak();
        crate::examples::present_for(
            &self.ctx,
            Some(self.window.upcast_ref()),
            self.current_folder(),
            move |id| {
                if let Some(w) = weak.upgrade() {
                    w.request(Change::Select(Some(id)));
                }
            },
        );
    }

    pub fn new_folder(self: &Rc<Self>) {
        self.folder_name_dialog(None);
    }

    /// Shows the editor of a snippet (screenshot harness, examples).
    pub fn select(self: &Rc<Self>, id: Uuid) {
        self.request(Change::Select(Some(id)));
    }

    /// Opens an editor on a given draft (screenshot harness).
    pub fn edit(self: &Rc<Self>, model: EditorModel) {
        self.set_editor(Some(model));
    }

    pub fn editor(&self) -> Option<Rc<SnippetEditor>> {
        self.editor.borrow().clone()
    }

    // MARK: actions

    fn install_actions(self: &Rc<Self>) {
        let group = &self.actions;
        let window = &self.window;
        let sort = self.ctx.model.borrow().settings.library_sort();
        let sort_action = gio::SimpleAction::new_stateful(
            "sort",
            Some(glib::VariantTy::STRING),
            &sort.raw_value().to_variant(),
        );
        let weak = self.weak();
        sort_action.connect_activate(move |a, p| {
            let (Some(w), Some(raw)) = (weak.upgrade(), p.and_then(|p| p.get::<String>())) else {
                return;
            };
            let Some(sort) = SnippetSort::from_raw(&raw) else {
                return;
            };
            a.set_state(&raw.to_variant());
            w.ctx.model.borrow_mut().settings.set_library_sort(sort);
            w.ctx.library.borrow_mut().sort = sort;
            w.refresh_list();
        });
        window.add_action(&sort_action);

        let string_action = |name: &str, f: fn(&Rc<MainWindow>, &str)| {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let weak = self.weak();
            action.connect_activate(move |_, p| {
                if let (Some(w), Some(arg)) = (weak.upgrade(), p.and_then(|p| p.get::<String>())) {
                    f(&w, &arg);
                }
            });
            group.add_action(&action);
        };
        string_action("snippet-toggle", |w, arg| {
            if let Some(s) =
                parse(arg).and_then(|id| w.ctx.library.borrow().snippet(Some(id)).cloned())
            {
                w.attempt(Some(s.id), |lib| lib.set_enabled(s.id, !s.enabled));
            }
        });
        string_action("snippet-duplicate", |w, arg| {
            if let Some(id) = parse(arg) {
                w.request(Change::Duplicate(id));
            }
        });
        string_action("snippet-move", |w, arg| {
            let mut parts = arg.splitn(2, '|');
            let ids: Vec<Uuid> = parts
                .next()
                .unwrap_or_default()
                .split(',')
                .filter_map(parse)
                .collect();
            let folder = parts.next().and_then(parse);
            w.move_snippets(&ids, folder);
        });
        string_action("snippet-delete", |w, arg| {
            if let Some(id) = parse(arg) {
                w.delete_snippets(&[id]);
            }
        });
        string_action("folder-new-snippet", |w, arg| {
            w.request(Change::New(parse(arg)));
        });
        string_action("folder-rename", |w, arg| {
            if let Some(f) =
                parse(arg).and_then(|id| w.ctx.library.borrow().folder(Some(id)).cloned())
            {
                w.folder_name_dialog(Some(f));
            }
        });
        string_action("folder-delete", |w, arg| {
            if let Some(f) =
                parse(arg).and_then(|id| w.ctx.library.borrow().folder(Some(id)).cloned())
            {
                w.confirm_delete_folder(f);
            }
        });
        let plain_action = |name: &str, f: fn(&Rc<MainWindow>)| {
            let action = gio::SimpleAction::new(name, None);
            let weak = self.weak();
            action.connect_activate(move |_, _| {
                if let Some(w) = weak.upgrade() {
                    f(&w);
                }
            });
            group.add_action(&action);
        };
        plain_action("selection-enable", |w| w.set_selection_enabled(true));
        plain_action("selection-disable", |w| w.set_selection_enabled(false));
        plain_action("selection-delete", |w| {
            let ids: Vec<Uuid> = w.selected.borrow().iter().copied().collect();
            w.delete_snippets(&ids);
        });
        plain_action("agent-toggle-pause", |w| {
            let paused = w.ctx.model.borrow().agent.is_paused();
            w.ctx.model.borrow_mut().agent.set_paused(!paused);
        });
        plain_action("agent-start", |w| w.ctx.model.borrow_mut().agent.start());
        plain_action("agent-stop", |w| w.confirm_stop_agent());
        plain_action("delete-current", |w| w.delete_current());
        plain_action("agent-settings", |w| {
            crate::settings::present_page(
                &w.ctx,
                Some(w.window.upcast_ref()),
                crate::settings::Page::Agent,
            )
        });
        window.insert_action_group("main", Some(group));
    }

    fn connect(self: &Rc<Self>) {
        let weak = self.weak();
        self.sidebar.connect_row_selected(move |_, row| {
            let (Some(w), Some(row)) = (weak.upgrade(), row) else {
                return;
            };
            if w.filling.get() {
                return;
            }
            let item = w
                .sidebar_rows
                .borrow()
                .iter()
                .find(|(r, _)| r == row)
                .map(|(_, i)| *i);
            if let Some(item) = item {
                w.ctx.library.borrow_mut().sidebar = item;
                w.selected.borrow_mut().clear();
                w.refresh();
            }
        });
        let weak = self.weak();
        self.sidebar.connect_row_activated(move |_, row| {
            if let Some(w) = weak.upgrade() {
                if row.widget_name() == "sync" {
                    crate::settings::present_page(
                        &w.ctx,
                        Some(w.window.upcast_ref()),
                        crate::settings::Page::Sync,
                    );
                }
            }
        });
        let weak = self.weak();
        self.list.connect_row_selected(move |_, row| {
            let (Some(w), Some(row)) = (weak.upgrade(), row) else {
                return;
            };
            if w.filling.get() || w.select_button.is_active() {
                return;
            }
            let id = w.list_ids.borrow().get(row.index() as usize).copied();
            if let Some(id) = id {
                w.request(Change::Select(Some(id)));
                w.inner.set_show_content(true);
            }
        });
        let weak = self.weak();
        self.list.connect_row_activated(move |_, row| {
            let Some(w) = weak.upgrade() else { return };
            let id = w.list_ids.borrow().get(row.index() as usize).copied();
            let Some(id) = id else { return };
            if w.select_button.is_active() {
                {
                    let mut sel = w.selected.borrow_mut();
                    if !sel.remove(&id) {
                        sel.insert(id);
                    }
                }
                w.refresh_list();
            } else {
                w.request(Change::Select(Some(id)));
                w.inner.set_show_content(true);
            }
        });
        let key = gtk::EventControllerKey::new();
        let weak = self.weak();
        key.connect_key_pressed(move |_, keyval, _, _| {
            let Some(w) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if keyval == gdk::Key::Delete || keyval == gdk::Key::KP_Delete {
                if w.select_button.is_active() {
                    let ids: Vec<Uuid> = w.selected.borrow().iter().copied().collect();
                    w.delete_snippets(&ids);
                } else {
                    w.delete_current();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.list.add_controller(key);
        let weak = self.weak();
        self.search.connect_search_changed(move |e| {
            if let Some(w) = weak.upgrade() {
                w.ctx.library.borrow_mut().query = e.text().to_string();
                w.refresh_list();
            }
        });
        let weak = self.weak();
        self.select_button.connect_toggled(move |b| {
            if let Some(w) = weak.upgrade() {
                w.selected.borrow_mut().clear();
                w.selection_bar.set_visible(b.is_active());
                w.list.set_selection_mode(if b.is_active() {
                    gtk::SelectionMode::None
                } else {
                    gtk::SelectionMode::Single
                });
                w.refresh_list();
            }
        });
        let weak = self.weak();
        self.inspector_button.connect_toggled(move |b| {
            let Some(w) = weak.upgrade() else { return };
            if w.filling.get() {
                return;
            }
            let editor = w.editor.borrow().clone();
            if let Some(e) = editor {
                e.set_inspector_visible(b.is_active());
            }
        });
        let weak = self.weak();
        self.pill.set_create_popup_func(move |b| {
            if let Some(w) = weak.upgrade() {
                b.set_menu_model(Some(&w.agent_menu()));
            }
        });
        let weak = self.weak();
        self.window.connect_default_width_notify(move |_| {
            if let Some(w) = weak.upgrade() {
                w.update_inspector_layout();
            }
        });
        let weak = self.weak();
        self.window.connect_close_request(move |_| {
            let Some(w) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            w.close_requested()
        });
        let weak = self.weak();
        self.window.connect_is_active_notify(move |win| {
            if let Some(w) = weak.upgrade() {
                if win.is_active() {
                    w.ctx.model.borrow_mut().agent.recheck();
                    crate::application::offer_waiting_update(&w.ctx);
                }
            }
        });
    }

    fn close_requested(self: &Rc<Self>) -> glib::Propagation {
        let dirty = self.editor.borrow().as_ref().is_some_and(|e| e.is_dirty());
        let quits = self.ctx.model.borrow().quits_when_last_window_closes();
        if dirty && quits && !self.force_close.get() {
            let dialog = adw::AlertDialog::new(
                Some("Quit with unsaved changes?"),
                Some("The snippet you're editing hasn't been saved."),
            );
            dialog.add_responses(&[("cancel", "Cancel"), ("quit", "Quit Anyway")]);
            dialog.set_response_appearance("quit", adw::ResponseAppearance::Destructive);
            dialog.set_default_response(Some("cancel"));
            dialog.set_close_response("cancel");
            let weak = self.weak();
            dialog.connect_response(None, move |_, r| {
                if let (Some(w), "quit") = (weak.upgrade(), r) {
                    w.force_close.set(true);
                    w.window.close();
                }
            });
            dialog.present(Some(&self.window));
            return glib::Propagation::Stop;
        }
        let editor = self.editor.borrow_mut().take();
        {
            let mut m = self.ctx.model.borrow_mut();
            m.main_window_closed(editor.map(|e| e.take_model()));
        }
        CURRENT.with(|c| *c.borrow_mut() = None);
        glib::Propagation::Proceed
    }

    // MARK: refresh

    /// Re-reads the library and the model (called through `Ctx::notify` after every change).
    pub fn refresh(self: &Rc<Self>) {
        self.refresh_clean_editor();
        self.refresh_sidebar();
        self.refresh_list();
        self.refresh_status();
        let editor = self.editor.borrow().clone();
        if let Some(e) = editor {
            e.library_changed();
        }
    }

    /// After any reload (own write, CLI, import), an unedited editor shows the stored version. A dirty draft is left
    /// alone; saving it then reports a revision conflict instead of overwriting.
    fn refresh_clean_editor(self: &Rc<Self>) {
        let target = {
            let editor = self.editor.borrow();
            let Some(e) = editor.as_ref() else { return };
            let m = e.model();
            if m.is_new() || m.is_dirty() {
                return;
            }
            let lib = self.ctx.library.borrow();
            match lib.snippet(Some(m.draft.id)) {
                Some(current) if *current != m.draft => Some(Some(current.clone())),
                Some(_) => None,
                None => Some(None), // deleted elsewhere
            }
        };
        match target {
            Some(Some(current)) => self.set_editor(Some(EditorModel::new(current, false))),
            Some(None) => self.set_editor(None),
            None => {}
        }
    }

    fn refresh_sidebar(self: &Rc<Self>) {
        let sync = SyncSummary::from_model(&self.ctx);
        let sig = {
            let lib = self.ctx.library.borrow();
            let expanded = self.ctx.model.borrow().settings.sidebar_folders_expanded();
            format!("{}|{:?}|{expanded}|{sync:?}", lib.revision(), lib.sidebar)
        };
        if *self.sidebar_sig.borrow() == sig {
            return;
        }
        *self.sidebar_sig.borrow_mut() = sig;
        let had_focus = self.sidebar.focus_child().is_some();
        self.filling.set(true);
        let list = &self.sidebar;
        while let Some(child) = list.first_child() {
            list.remove(&child);
        }
        let mut rows = Vec::new();
        let lib = self.ctx.library.borrow();
        let current = lib.sidebar;
        let mut add = |title: &str, icon: &str, tint: &str, item: SidebarItem| {
            let row = self.sidebar_row(title, icon, tint, lib.count(item));
            list.append(&row);
            if item == current {
                list.select_row(Some(&row));
            }
            if matches!(item, SidebarItem::Unfiled | SidebarItem::Folder(_)) {
                self.make_drop_target(
                    &row,
                    match item {
                        SidebarItem::Folder(id) => Some(id),
                        _ => None,
                    },
                );
            }
            rows.push((row, item));
        };
        add(
            "All Snippets",
            "view-list-symbolic",
            "tint-accent",
            SidebarItem::All,
        );
        add(
            "Enabled",
            "object-select-symbolic",
            "tint-green",
            SidebarItem::Enabled,
        );
        if lib.count(SidebarItem::Disabled) > 0 || current == SidebarItem::Disabled {
            add(
                "Disabled",
                "media-playback-pause-symbolic",
                "tint-orange",
                SidebarItem::Disabled,
            );
        }
        add(
            "Templates",
            "folder-templates-symbolic",
            "tint-purple",
            SidebarItem::Templates,
        );
        if lib.count(SidebarItem::Unfiled) > 0 || current == SidebarItem::Unfiled {
            add(
                "Unfiled",
                "text-x-generic-symbolic",
                "tint-gray",
                SidebarItem::Unfiled,
            );
        }
        let folders: Vec<_> = lib.folders().to_vec();
        drop(lib);
        let expanded = self.ctx.model.borrow().settings.sidebar_folders_expanded();
        list.append(&self.folders_header(expanded));
        if expanded {
            let lib = self.ctx.library.borrow();
            for (i, f) in folders.iter().enumerate() {
                let row = self.sidebar_row(
                    &f.name,
                    "folder-symbolic",
                    style::folder_tint(i),
                    lib.count(SidebarItem::Folder(f.id)),
                );
                self.attach_folder_menu(&row, f.id);
                self.make_drop_target(&row, Some(f.id));
                list.append(&row);
                if current == SidebarItem::Folder(f.id) {
                    list.select_row(Some(&row));
                }
                rows.push((row, SidebarItem::Folder(f.id)));
            }
        }
        if sync.state != "Off" {
            let header = gtk::ListBoxRow::builder()
                .selectable(false)
                .activatable(false)
                .build();
            let label = gtk::Label::new(Some("Sync"));
            label.add_css_class("sidebar-section-title");
            label.set_xalign(0.0);
            label.set_margin_top(spacing::MEDIUM);
            label.set_margin_start(spacing::EXTRA_SMALL);
            label.set_accessible_role(gtk::AccessibleRole::Heading);
            header.set_child(Some(&label));
            list.append(&header);
            list.append(&self.sync_row(&sync));
        }
        if had_focus {
            if let Some(row) = list.selected_row() {
                row.grab_focus();
            }
        }
        *self.sidebar_rows.borrow_mut() = rows;
        self.filling.set(false);
    }

    fn sidebar_row(&self, title: &str, icon: &str, tint: &str, count: usize) -> gtk::ListBoxRow {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        content.append(&style::badge(icon, tint));
        let label = gtk::Label::new(Some(title));
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_xalign(0.0);
        label.set_hexpand(true);
        content.append(&label);
        if count > 0 {
            let c = gtk::Label::new(Some(&count.to_string()));
            c.add_css_class("sidebar-count");
            content.append(&c);
        }
        let row = gtk::ListBoxRow::builder().child(&content).build();
        row.update_property(&[gtk::accessible::Property::Label(&if count > 0 {
            format!("{title}, {}", style::counted(count, "snippet"))
        } else {
            title.to_owned()
        })]);
        row
    }

    fn folders_header(self: &Rc<Self>, expanded: bool) -> gtk::ListBoxRow {
        let label = gtk::Label::new(Some("Folders"));
        label.add_css_class("sidebar-section-title");
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_accessible_role(gtk::AccessibleRole::Heading);
        let toggle = icon_button(
            if expanded {
                "pan-down-symbolic"
            } else {
                "pan-end-symbolic"
            },
            if expanded {
                "Collapse folders"
            } else {
                "Expand folders"
            },
        );
        toggle.add_css_class("flat");
        toggle.add_css_class("circular");
        let weak = self.weak();
        toggle.connect_clicked(move |_| {
            if let Some(w) = weak.upgrade() {
                let on = w.ctx.model.borrow().settings.sidebar_folders_expanded();
                w.ctx
                    .model
                    .borrow_mut()
                    .settings
                    .set_sidebar_folders_expanded(!on);
                w.refresh_sidebar();
            }
        });
        let add = icon_button("list-add-symbolic", "New folder (Ctrl+Shift+N)");
        add.update_property(&[gtk::accessible::Property::Label("New Folder")]);
        add.add_css_class("flat");
        add.add_css_class("circular");
        add.set_action_name(Some("app.new-folder"));
        let content = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        content.set_margin_top(spacing::MEDIUM);
        content.set_margin_start(spacing::EXTRA_SMALL);
        content.append(&label);
        content.append(&toggle);
        content.append(&add);
        gtk::ListBoxRow::builder()
            .child(&content)
            .selectable(false)
            .activatable(false)
            .build()
    }

    fn sync_row(&self, s: &SyncSummary) -> gtk::ListBoxRow {
        let content = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        let attention = s.state == "Attention";
        content.append(&style::badge(
            "view-refresh-symbolic",
            if attention {
                "tint-orange"
            } else {
                "tint-cyan"
            },
        ));
        let label = gtk::Label::new(Some(&s.title));
        label.set_xalign(0.0);
        label.set_hexpand(true);
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        content.append(&label);
        let tint = match s.state {
            "Attention" => "tint-orange",
            "On" => "tint-green",
            _ => "tint-gray",
        };
        if s.state == "Syncing" {
            let spinner = gtk::Spinner::new();
            spinner.start();
            spinner.set_accessible_role(gtk::AccessibleRole::Presentation);
            content.append(&spinner);
        } else {
            let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            dot.add_css_class("status-dot");
            dot.add_css_class(tint);
            dot.set_valign(gtk::Align::Center);
            content.append(&dot);
        }
        let state = gtk::Label::new(Some(s.state));
        state.add_css_class("caption");
        state.add_css_class(tint);
        content.append(&state);
        let row = gtk::ListBoxRow::builder()
            .child(&content)
            .selectable(false)
            .build();
        row.set_widget_name("sync");
        row.set_tooltip_text(Some(s.detail.as_deref().unwrap_or("Open Sync settings")));
        let label: Vec<&str> = ["Sync", s.state, s.detail.as_deref().unwrap_or(&s.subtitle)]
            .into_iter()
            .filter(|p| !p.is_empty())
            .collect();
        row.update_property(&[
            gtk::accessible::Property::Label(&label.join(", ")),
            gtk::accessible::Property::Description("Opens Sync settings"),
        ]);
        row
    }

    fn attach_folder_menu(&self, row: &gtk::ListBoxRow, id: Uuid) {
        let menu = gio::Menu::new();
        let target = id.to_string().to_variant();
        for (label, action) in [
            ("New Snippet in Folder", "main.folder-new-snippet"),
            ("Rename Folder…", "main.folder-rename"),
            ("Delete Folder…", "main.folder-delete"),
        ] {
            let item = gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(Some(action), Some(&target));
            menu.append_item(&item);
        }
        attach_context_menu(row, &menu);
    }

    fn make_drop_target(self: &Rc<Self>, row: &gtk::ListBoxRow, folder: Option<Uuid>) {
        let target = gtk::DropTarget::new(glib::Type::STRING, gdk::DragAction::MOVE);
        let weak = self.weak();
        target.connect_drop(move |_, value, _, _| {
            let (Some(w), Ok(text)) = (weak.upgrade(), value.get::<String>()) else {
                return false;
            };
            let ids: Vec<Uuid> = text.split(',').filter_map(parse).collect();
            if ids.is_empty() {
                return false;
            }
            w.move_snippets(&ids, folder);
            true
        });
        row.add_controller(target);
    }

    fn refresh_list(self: &Rc<Self>) {
        let selecting = self.select_button.is_active();
        let selected = self.selected.borrow().clone();
        let editing = self
            .editor
            .borrow()
            .as_ref()
            .filter(|e| !e.model().is_new())
            .map(|e| e.model().draft.id);
        let sig = {
            let lib = self.ctx.library.borrow();
            let mut chosen: Vec<String> = selected.iter().map(Uuid::to_string).collect();
            chosen.sort();
            format!(
                "{}|{:?}|{}|{:?}|{selecting}|{}",
                lib.revision(),
                lib.sidebar,
                lib.query,
                lib.sort,
                chosen.join(",")
            )
        };
        if *self.list_sig.borrow() == sig {
            // Only the edited snippet changed: move the selection and keep the rows.
            self.filling.set(true);
            let index = editing.and_then(|id| self.list_ids.borrow().iter().position(|x| *x == id));
            match index.and_then(|i| self.list.row_at_index(i as i32)) {
                Some(row) if !selecting => self.list.select_row(Some(&row)),
                _ => self.list.unselect_all(),
            }
            self.filling.set(false);
            return;
        }
        *self.list_sig.borrow_mut() = sig;
        let had_focus = self.list.focus_child().is_some();
        self.filling.set(true);
        let list = &self.list;
        while let Some(child) = list.first_child() {
            list.remove(&child);
        }
        let lib = self.ctx.library.borrow();
        let visible = lib.visible();
        let mut ids = Vec::with_capacity(visible.len());
        for s in visible.iter() {
            let row = self.snippet_row(s, selecting, selected.contains(&s.id));
            list.append(&row);
            if !selecting && Some(s.id) == editing {
                list.select_row(Some(&row));
            }
            ids.push(s.id);
        }
        *self.list_ids.borrow_mut() = ids;
        if had_focus {
            if let Some(row) = list.selected_row().or_else(|| list.row_at_index(0)) {
                row.grab_focus();
            }
        }
        let folder_name = match lib.sidebar {
            SidebarItem::Folder(id) => lib.folder(Some(id)).map(|f| f.name.clone()),
            _ => None,
        };
        let title = list_title(lib.sidebar, folder_name.as_deref());
        self.list_title.set_title(&title);
        let n = selected.len();
        self.list_title.set_subtitle(&if !selecting {
            style::counted(visible.len(), "snippet")
        } else if n == 0 {
            "Select snippets".to_owned()
        } else {
            format!("{n} selected")
        });

        // Empty states.
        if let Some(error) = lib.load_error() {
            self.empty.set_icon_name(Some("dialog-warning-symbolic"));
            self.empty.set_title("Can't Open Your Snippets");
            self.empty
                .set_description(Some(&glib::markup_escape_text(error)));
            let retry = gtk::Button::with_label("Retry");
            retry.add_css_class("pill");
            retry.set_halign(gtk::Align::Center);
            let weak = self.weak();
            retry.connect_clicked(move |_| {
                if let Some(w) = weak.upgrade() {
                    w.ctx.library.borrow_mut().reload();
                    w.ctx.notify();
                }
            });
            self.empty.set_child(Some(&retry));
            self.list_stack.set_visible_child_name("empty");
        } else if visible.is_empty() {
            self.empty.set_child(None::<&gtk::Widget>);
            if !lib.query.trim().is_empty() {
                self.empty.set_icon_name(Some("edit-find-symbolic"));
                self.empty.set_title("No Results");
                self.empty
                    .set_description(Some(&glib::markup_escape_text(&format!(
                        "No snippets match “{}”.",
                        lib.query.trim()
                    ))));
            } else if lib.snippets().is_empty() {
                self.empty.set_icon_name(None);
                self.empty.set_title("No snippets yet");
                self.empty
                    .set_description(Some("Press Ctrl+N to create your first one."));
            } else {
                self.empty.set_icon_name(None);
                self.empty.set_title(&format!("Nothing in {title}"));
                self.empty
                    .set_description(Some("Try another filter or add a snippet here."));
            }
            self.list_stack.set_visible_child_name("empty");
        } else {
            self.list_stack.set_visible_child_name("list");
        }
        let folders: Vec<_> = lib.folders().to_vec();
        drop(lib);

        // Selection bar.
        for name in ["selection-enable", "selection-disable", "selection-delete"] {
            if let Some(a) = self
                .actions
                .lookup_action(name)
                .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
            {
                a.set_enabled(n > 0);
            }
        }
        self.move_button.set_sensitive(n > 0);
        let ids: Vec<String> = selected.iter().map(Uuid::to_string).collect();
        self.move_button
            .set_menu_model(Some(&move_menu(&ids.join(","), None, &folders)));
        self.filling.set(false);
    }

    fn snippet_row(
        self: &Rc<Self>,
        s: &Snippet,
        selecting: bool,
        checked: bool,
    ) -> gtk::ListBoxRow {
        let title = gtk::Label::new(Some(&s.name));
        title.add_css_class("snippet-title");
        if !s.enabled {
            title.add_css_class("disabled-snippet");
        }
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_xalign(0.0);
        title.set_hexpand(true);
        let line1 = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        line1.append(&title);
        if !s.enabled {
            let off = gtk::Label::new(Some("Off"));
            off.add_css_class("caption");
            off.add_css_class("dim-label");
            line1.append(&off);
        }
        if s.name != s.shortcut {
            let shortcut = gtk::Label::new(Some(&s.shortcut));
            shortcut.add_css_class("snippet-shortcut");
            shortcut.set_ellipsize(gtk::pango::EllipsizeMode::End);
            shortcut.set_max_width_chars(16);
            line1.append(&shortcut);
        }
        let line2 = gtk::Box::new(gtk::Orientation::Horizontal, 5);
        if s.is_template {
            let icon = gtk::Image::from_icon_name("insert-object-symbolic");
            icon.add_css_class("dim-label");
            icon.set_pixel_size(12);
            line2.append(&icon);
        }
        let preview = gtk::Label::new(Some(&row_preview(&s.content)));
        preview.add_css_class("snippet-preview");
        preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
        preview.set_xalign(0.0);
        preview.set_hexpand(true);
        line2.append(&preview);
        let column = gtk::Box::new(gtk::Orientation::Vertical, 3);
        column.append(&line1);
        column.append(&line2);
        column.set_hexpand(true);
        let content = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        content.add_css_class("snippet-row");
        if selecting {
            let check = gtk::CheckButton::new();
            check.set_active(checked);
            check.set_can_target(false);
            check.set_can_focus(false);
            content.append(&check);
        }
        content.append(&column);
        let row = gtk::ListBoxRow::builder().child(&content).build();
        let mut label = row_accessible_label(s);
        if selecting {
            label.push_str(if checked {
                ", selected"
            } else {
                ", not selected"
            });
        }
        row.update_property(&[
            gtk::accessible::Property::Label(&label),
            gtk::accessible::Property::Description(
                &s.content
                    .chars()
                    .take(256)
                    .collect::<String>()
                    .split('\n')
                    .collect::<Vec<_>>()
                    .join(" "),
            ),
        ]);

        // Context menu.
        let menu = gio::Menu::new();
        let id = s.id.to_string();
        let item = |label: &str, action: &str| {
            let i = gio::MenuItem::new(Some(label), None);
            i.set_action_and_target_value(Some(action), Some(&id.to_variant()));
            i
        };
        let top = gio::Menu::new();
        top.append_item(&item(
            if s.enabled { "Disable" } else { "Enable" },
            "main.snippet-toggle",
        ));
        top.append_item(&item("Duplicate", "main.snippet-duplicate"));
        let folders: Vec<_> = self.ctx.library.borrow().folders().to_vec();
        top.append_submenu(
            Some("Move to"),
            &move_menu(&id, Some(s.folder_id), &folders),
        );
        menu.append_section(None, &top);
        let bottom = gio::Menu::new();
        bottom.append_item(&item("Delete", "main.snippet-delete"));
        menu.append_section(None, &bottom);
        attach_context_menu(&row, &menu);

        // Drag to a folder: the selection in selection mode, else this snippet.
        let drag = gtk::DragSource::new();
        drag.set_actions(gdk::DragAction::MOVE);
        let weak = self.weak();
        let sid = s.id;
        drag.connect_prepare(move |_, _, _| {
            let w = weak.upgrade()?;
            let ids: Vec<String> =
                if w.select_button.is_active() && w.selected.borrow().contains(&sid) {
                    w.selected.borrow().iter().map(Uuid::to_string).collect()
                } else {
                    vec![sid.to_string()]
                };
            Some(gdk::ContentProvider::for_value(&ids.join(",").to_value()))
        });
        row.add_controller(drag);
        row
    }

    fn refresh_status(&self) {
        let (state, summary, error, operation) = {
            let m = self.ctx.model.borrow();
            let agent = &m.agent;
            (
                InterfaceStatus::new(agent.status(), &agent.agent_state()),
                agent.summary(),
                agent.last_error.clone(),
                m.data_operation(),
            )
        };
        self.pill_label
            .set_text(&format!("Expansion · {}", state.title()));
        for s in [
            InterfaceStatus::Active,
            InterfaceStatus::Paused,
            InterfaceStatus::Starting,
            InterfaceStatus::ServiceUnavailable,
            InterfaceStatus::SecureInput,
            InterfaceStatus::Error,
        ] {
            self.pill_dot.remove_css_class(s.tint());
        }
        self.pill_dot.add_css_class(state.tint());
        self.pill
            .set_tooltip_text(Some(error.as_deref().unwrap_or(summary)));
        self.pill
            .update_property(&[gtk::accessible::Property::Label(&format!(
                "Expansion: {}",
                state.title()
            ))]);
        match operation {
            Some(op) => {
                self.banner.set_title(match op {
                    DataOperation::Restoring => "Restoring Backup…",
                    DataOperation::DeletingAllData => "Deleting Local Data…",
                    DataOperation::TransferringArchive => "Working with Archive…",
                });
                self.banner.set_revealed(true);
            }
            None => self.banner.set_revealed(false),
        }
    }

    fn agent_menu(&self) -> gio::Menu {
        let m = self.ctx.model.borrow();
        let agent = &m.agent;
        let menu = gio::Menu::new();
        let status = gio::Menu::new();
        status.append(Some(agent.summary()), None);
        menu.append_section(None, &status);
        let actions = gio::Menu::new();
        if agent.is_running() {
            actions.append(
                Some(if agent.is_paused() {
                    "Resume Expansion"
                } else {
                    "Pause Expansion"
                }),
                Some("main.agent-toggle-pause"),
            );
            actions.append(Some("Stop Expansion Agent…"), Some("main.agent-stop"));
        } else if !m.is_replacing_local_data() {
            actions.append(Some("Start Expansion Agent"), Some("main.agent-start"));
        }
        menu.append_section(None, &actions);
        let settings = gio::Menu::new();
        settings.append(
            Some("Background Agent Settings…"),
            Some("main.agent-settings"),
        );
        menu.append_section(None, &settings);
        menu
    }

    fn confirm_stop_agent(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::new(
            Some("Stop the expansion agent?"),
            Some(
                "Shortcuts won't expand until you start the agent again from Keyloom (or at the next login, if it starts at login). The agent stays running when you quit Keyloom.",
            ),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("stop", "Stop Agent")]);
        dialog.set_response_appearance("stop", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        let ctx = self.ctx.clone();
        dialog.connect_response(None, move |_, r| {
            if r == "stop" {
                ctx.model.borrow_mut().agent.stop();
            }
        });
        dialog.present(Some(&self.window));
    }

    // MARK: editor and navigation

    fn show_welcome(self: &Rc<Self>) {
        let empty = self.ctx.library.borrow().snippets().is_empty();
        let page = adw::StatusPage::builder()
            .icon_name(if empty {
                "face-smile-big-symbolic"
            } else {
                "text-x-generic-symbolic"
            })
            .title(if empty {
                "Ready when you type"
            } else {
                "Select a snippet"
            })
            .description(if empty {
                "Create your first shortcut or start from a built-in template example."
            } else {
                "Pick a snippet from the list to edit, or create a new one."
            })
            .build();
        let new = gtk::Button::with_label("New Snippet");
        new.add_css_class("pill");
        new.add_css_class("suggested-action");
        new.set_action_name(Some("app.new-snippet"));
        let browse = gtk::Button::with_label("Browse Examples");
        browse.add_css_class("pill");
        browse.set_action_name(Some("app.examples"));
        let buttons = gtk::Box::new(gtk::Orientation::Horizontal, spacing::MEDIUM);
        buttons.set_halign(gtk::Align::Center);
        buttons.append(&new);
        buttons.append(&browse);
        let hints = gtk::Box::new(gtk::Orientation::Horizontal, spacing::LARGE);
        hints.set_halign(gtk::Align::Center);
        hints.set_margin_top(spacing::STANDARD);
        for (key, label) in [
            ("Ctrl+N", "New snippet"),
            ("Ctrl+F", "Search"),
            (";sig", "Type anywhere"),
        ] {
            let k = gtk::Label::new(Some(key));
            k.add_css_class("key-hint");
            let l = gtk::Label::new(Some(label));
            l.add_css_class("caption");
            l.add_css_class("dim-label");
            let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
            b.append(&k);
            b.append(&l);
            hints.append(&b);
        }
        let column = gtk::Box::new(gtk::Orientation::Vertical, spacing::MEDIUM);
        column.append(&buttons);
        column.append(&hints);
        page.set_child(Some(&column));
        self.detail.set_child(Some(&page));
        self.detail_title.set_title("");
        self.inspector_button.set_sensitive(false);
        self.filling.set(true);
        self.inspector_button.set_active(false);
        self.filling.set(false);
        self.ctx.model.borrow_mut().has_unsaved_changes = false;
        set_app_action_enabled(&self.ctx, "save", false);
    }

    /// Window width from which the inspector sits beside the editor.
    const INLINE_INSPECTOR_WIDTH: i32 = 1360;

    fn update_inspector_layout(&self) {
        let narrow =
            self.window.width().max(self.window.default_width()) < Self::INLINE_INSPECTOR_WIDTH;
        if let Some(e) = self.editor.borrow().as_ref() {
            e.set_inspector_collapsed(narrow);
        }
    }

    fn set_editor(self: &Rc<Self>, model: Option<EditorModel>) {
        let Some(model) = model else {
            *self.editor.borrow_mut() = None;
            self.show_welcome();
            self.refresh_list();
            return;
        };
        let is_new = model.is_new();
        let inspector = self.ctx.model.borrow().settings.editor_inspector_shown();
        let editor = SnippetEditor::new(&self.ctx, model, inspector);
        let weak = self.weak();
        editor.set_on_delete(move || {
            if let Some(w) = weak.upgrade() {
                w.delete_current();
            }
        });
        let weak = self.weak();
        editor.set_on_state(move || {
            if let Some(w) = weak.upgrade() {
                w.editor_state_changed();
            }
        });
        let weak = self.weak();
        editor.set_on_inspector(move |shown| {
            if let Some(w) = weak.upgrade() {
                w.ctx
                    .model
                    .borrow_mut()
                    .settings
                    .set_editor_inspector_shown(shown);
                w.filling.set(true);
                w.inspector_button.set_active(shown);
                w.filling.set(false);
            }
        });
        self.detail.set_child(Some(&editor.widget()));
        *self.editor.borrow_mut() = Some(editor.clone());
        self.update_inspector_layout();
        self.inspector_button.set_sensitive(true);
        self.filling.set(true);
        self.inspector_button.set_active(inspector);
        self.filling.set(false);
        self.editor_state_changed();
        self.refresh_list();
        if is_new {
            // Deferred one turn so the field is in the window before it is focused.
            glib::idle_add_local_once(move || editor.focus_shortcut());
        }
    }

    fn editor_state_changed(&self) {
        let Some(e) = self.editor.borrow().clone() else {
            return;
        };
        self.detail_title.set_title(&e.title());
        let dirty = e.is_dirty();
        let can_save = e.can_save();
        self.ctx.model.borrow_mut().has_unsaved_changes = dirty;
        set_app_action_enabled(&self.ctx, "save", can_save);
        let (new, d) = {
            let m = e.model();
            (m.is_new(), m.is_dirty())
        };
        set_app_action_enabled(&self.ctx, "duplicate", !new);
        set_app_action_enabled(&self.ctx, "toggle-enabled", !new && !d);
        self.inspector_button
            .set_tooltip_text(Some(if e.inspector_visible() {
                "Hide folder, description and form fields (Ctrl+Alt+I)"
            } else {
                "Show folder, description and form fields (Ctrl+Alt+I)"
            }));
    }

    fn request(self: &Rc<Self>, change: Change) {
        let editor = self.editor.borrow().clone();
        if let (Change::Select(id), Some(e)) = (change, editor.as_ref()) {
            let m = e.model();
            if id == Some(m.snippet_id()) && !m.is_new() {
                return;
            }
        }
        match editor.filter(|e| e.is_dirty()) {
            None => self.perform(change),
            Some(e) => {
                let dialog = adw::AlertDialog::new(
                    Some("Save changes to this snippet?"),
                    Some("Your changes will be lost if you don't save them."),
                );
                dialog.add_responses(&[
                    ("cancel", "Cancel"),
                    ("discard", "Discard Changes"),
                    ("save", "Save"),
                ]);
                dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
                dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
                dialog.set_response_enabled("save", e.can_save());
                dialog.set_default_response(Some("save"));
                dialog.set_close_response("cancel");
                let weak = self.weak();
                dialog.connect_response(None, move |_, r| {
                    let Some(w) = weak.upgrade() else { return };
                    match r {
                        "discard" => w.perform(change),
                        "save" => {
                            if e.save() {
                                w.perform(change);
                            }
                        }
                        _ => w.refresh_list(), // keep the list selection on the edited snippet
                    }
                });
                dialog.present(Some(&self.window));
            }
        }
    }

    fn perform(self: &Rc<Self>, change: Change) {
        let model = {
            let lib = self.ctx.library.borrow();
            match change {
                Change::Select(id) => lib.snippet(id).map(|s| EditorModel::new(s.clone(), false)),
                Change::New(folder) => {
                    let trigger = self.ctx.model.borrow().settings.default_trigger();
                    Some(EditorModel::new_snippet(folder, trigger))
                }
                Change::Duplicate(id) => {
                    // Deleted elsewhere: duplicate the open draft instead, so its content isn't lost.
                    let draft = self
                        .editor
                        .borrow()
                        .as_ref()
                        .map(|e| e.model().draft.clone())
                        .filter(|d| d.id == id);
                    lib.snippet(Some(id))
                        .cloned()
                        .or(draft)
                        .map(|s| EditorModel::duplicate(&s))
                }
            }
        };
        self.set_editor(model);
        if !matches!(change, Change::Select(_)) {
            self.inner.set_show_content(true);
        }
    }

    /// A write from this window. If it changes the snippet being edited while the draft has unsaved edits, the draft
    /// is rebased so saving doesn't report our own write as "changed elsewhere".
    fn attempt(
        self: &Rc<Self>,
        touching: Option<Uuid>,
        body: impl FnOnce(
            &mut keyloom_appmodel::library::SnippetLibrary,
        ) -> Result<(), keyloom_appmodel::user_message::AppError>,
    ) -> bool {
        let editor = self.editor.borrow().clone();
        let before = editor.as_ref().and_then(|e| {
            let m = e.model();
            (m.is_dirty() && !m.is_new() && Some(m.draft.id) == touching)
                .then(|| m.original().revision)
        });
        let result = body(&mut self.ctx.library.borrow_mut());
        if let Err(e) = result {
            self.alert(&keyloom_appmodel::user_message::UserMessage::text(
                e.as_ref(),
            ));
            return false;
        }
        // shortcut: assumes one revision step is our own write; a CLI edit landing in the same instant would be merged.
        if let (Some(before), Some(e), Some(id)) = (before, editor, touching) {
            let current = self.ctx.library.borrow().snippet(Some(id)).cloned();
            if let Some(current) = current.filter(|c| c.revision == before + 1) {
                e.rebase(&current);
            }
        }
        self.ctx.notify();
        true
    }

    fn move_snippets(self: &Rc<Self>, ids: &[Uuid], folder: Option<Uuid>) {
        let touching = self
            .editor
            .borrow()
            .as_ref()
            .map(|e| e.model().draft.id)
            .filter(|id| ids.contains(id));
        let ids = ids.to_vec();
        self.attempt(touching, move |lib| lib.move_snippets(&ids, folder));
    }

    fn set_selection_enabled(self: &Rc<Self>, on: bool) {
        let ids: Vec<Uuid> = self.selected.borrow().iter().copied().collect();
        let touching = self
            .editor
            .borrow()
            .as_ref()
            .map(|e| e.model().draft.id)
            .filter(|id| ids.contains(id));
        self.attempt(touching, move |lib| {
            for id in &ids {
                lib.set_enabled(*id, on)?;
            }
            Ok(())
        });
    }

    /// The editor's trash button and Delete in the list: a new snippet is discarded, a stored one deleted (undoable).
    fn delete_current(self: &Rc<Self>) {
        let target = self.editor.borrow().as_ref().map(|e| {
            let m = e.model();
            (m.is_new(), m.draft.id)
        });
        match target {
            Some((true, _)) => self.set_editor(None),
            Some((false, id)) => self.delete_snippets(&[id]),
            None => {}
        }
    }

    /// Deletes, then offers Undo in a toast. Undo recreates the snippets (new ids: the store keeps tombstones of the
    /// old ones for sync). Their content is held in memory only while the toast is shown.
    fn delete_snippets(self: &Rc<Self>, ids: &[Uuid]) {
        if ids.is_empty() {
            return;
        }
        let mut removed: Vec<Snippet> = Vec::new();
        let mut error = None;
        {
            let mut lib = self.ctx.library.borrow_mut();
            for id in ids {
                let Some(s) = lib.snippet(Some(*id)).cloned() else {
                    continue;
                };
                match lib.delete(*id) {
                    Ok(()) => removed.push(s),
                    Err(e) => {
                        error = Some(keyloom_appmodel::user_message::UserMessage::text(
                            e.as_ref(),
                        ));
                        break;
                    }
                }
            }
        }
        let editing = self.editor.borrow().as_ref().map(|e| e.model().draft.id);
        if editing.is_some_and(|id| removed.iter().any(|s| s.id == id)) {
            *self.editor.borrow_mut() = None;
            self.show_welcome();
        }
        self.selected.borrow_mut().retain(|id| !ids.contains(id));
        self.ctx.notify();
        if let Some(e) = error {
            self.alert(&e);
        }
        if removed.is_empty() {
            return;
        }
        let title = match removed.as_slice() {
            [one] => format!("Deleted “{}”", one.name),
            many => format!("Deleted {}", style::counted(many.len(), "snippet")),
        };
        let toast = adw::Toast::builder()
            .title(glib::markup_escape_text(&title))
            .button_label("Undo")
            .priority(adw::ToastPriority::High)
            .build();
        let weak = self.weak();
        let removed = RefCell::new(Some(removed));
        toast.connect_button_clicked(move |_| {
            let (Some(w), Some(removed)) = (weak.upgrade(), removed.take()) else {
                return;
            };
            let mut failed = None;
            {
                let mut lib = w.ctx.library.borrow_mut();
                for s in &removed {
                    let mut copy =
                        Snippet::new(s.name.clone(), s.shortcut.clone(), s.content.clone());
                    copy.description = s.description.clone();
                    copy.folder_id = s.folder_id.filter(|f| lib.folder(Some(*f)).is_some());
                    copy.is_template = s.is_template;
                    copy.trigger = s.trigger;
                    copy.enabled = s.enabled;
                    if let Err(e) = lib.save(&copy, true) {
                        failed = Some(keyloom_appmodel::user_message::UserMessage::text(
                            e.as_ref(),
                        ));
                    }
                }
            }
            w.ctx.notify();
            if let Some(e) = failed {
                w.alert(&format!("Some snippets couldn't be restored: {e}"));
            }
        });
        self.toasts.add_toast(toast);
    }

    // MARK: folders

    fn folder_name_dialog(self: &Rc<Self>, folder: Option<keyloom_core::Folder>) {
        let rename = folder.is_some();
        let dialog = adw::AlertDialog::new(
            Some(if rename {
                "Rename Folder"
            } else {
                "New Folder"
            }),
            None,
        );
        let entry = gtk::Entry::builder()
            .placeholder_text("Folder name")
            .activates_default(true)
            .text(folder.as_ref().map(|f| f.name.as_str()).unwrap_or(""))
            .build();
        entry.update_property(&[gtk::accessible::Property::Label("Folder name")]);
        let error = gtk::Label::new(None);
        error.add_css_class("error");
        error.add_css_class("caption");
        error.set_wrap(true);
        error.set_xalign(0.0);
        error.set_visible(false);
        let column = gtk::Box::new(gtk::Orientation::Vertical, spacing::SMALL);
        column.append(&entry);
        column.append(&error);
        dialog.set_extra_child(Some(&column));
        let ok = if rename { "rename" } else { "create" };
        dialog.add_responses(&[
            ("cancel", "Cancel"),
            (ok, if rename { "Rename" } else { "Create" }),
        ]);
        dialog.set_response_appearance(ok, adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some(ok));
        dialog.set_close_response("cancel");
        let own_id = folder.as_ref().map(|f| f.id);
        let validate = {
            let (dialog, error, ctx) = (dialog.clone(), error.clone(), self.ctx.clone());
            move |text: &str| {
                let name = text.trim();
                let problem = if name.is_empty() {
                    None
                } else if let Some(p) = rules::folder_name_problem(name) {
                    Some(keyloom_appmodel::user_message::UserMessage::sentence(&p))
                } else {
                    ctx.library
                        .borrow()
                        .folders()
                        .iter()
                        .any(|f| {
                            Some(f.id) != own_id && f.name.to_lowercase() == name.to_lowercase()
                        })
                        .then(|| format!("A folder named “{name}” already exists."))
                };
                error.set_text(problem.as_deref().unwrap_or(""));
                error.set_visible(problem.is_some());
                dialog.set_response_enabled(ok, !name.is_empty() && problem.is_none());
            }
        };
        validate(&entry.text());
        entry.connect_changed(move |e| validate(&e.text()));
        let weak = self.weak();
        let e2 = entry.clone();
        dialog.connect_response(None, move |_, r| {
            let Some(w) = weak.upgrade() else { return };
            if r != ok {
                return;
            }
            let name = e2.text().to_string();
            let result = {
                let mut lib = w.ctx.library.borrow_mut();
                match own_id {
                    Some(id) => lib.rename_folder(id, &name),
                    None => lib.create_folder(&name).map(|_| ()),
                }
            };
            match result {
                Ok(()) => w.ctx.notify(),
                Err(e) => w.alert(&keyloom_appmodel::user_message::UserMessage::text(
                    e.as_ref(),
                )),
            }
        });
        dialog.present(Some(&self.window));
        entry.grab_focus();
    }

    fn confirm_delete_folder(self: &Rc<Self>, folder: keyloom_core::Folder) {
        let dialog = adw::AlertDialog::new(
            Some(&format!("Delete folder “{}”?", folder.name)),
            Some("Its snippets are kept and moved to Unfiled."),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("delete", "Delete Folder")]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        dialog.set_close_response("cancel");
        let weak = self.weak();
        dialog.connect_response(None, move |_, r| {
            let Some(w) = weak.upgrade() else { return };
            if r != "delete" {
                return;
            }
            let touching = w
                .editor
                .borrow()
                .as_ref()
                .filter(|e| e.model().original().folder_id == Some(folder.id))
                .map(|e| e.model().draft.id);
            if w.attempt(touching, |lib| lib.delete_folder(folder.id)) {
                let editor = w.editor.borrow().clone();
                if let Some(e) = editor {
                    e.folder_deleted(folder.id);
                }
            }
        });
        dialog.present(Some(&self.window));
    }
}

fn parse(s: &str) -> Option<Uuid> {
    Uuid::parse_str(s.trim()).ok()
}

/// "Move to" items: Unfiled, then every folder; the current location is disabled.
fn move_menu(
    ids: &str,
    current: Option<Option<Uuid>>,
    folders: &[keyloom_core::Folder],
) -> gio::Menu {
    let menu = gio::Menu::new();
    let top = gio::Menu::new();
    let item = |label: &str, folder: Option<Uuid>| {
        let target = format!(
            "{ids}|{}",
            folder.map(|f| f.to_string()).unwrap_or_default()
        );
        let i = gio::MenuItem::new(Some(label), None);
        if current != Some(folder) {
            i.set_action_and_target_value(Some("main.snippet-move"), Some(&target.to_variant()));
        }
        i
    };
    top.append_item(&item("Unfiled", None));
    menu.append_section(None, &top);
    let rest = gio::Menu::new();
    for f in folders {
        rest.append_item(&item(&f.name, Some(f.id)));
    }
    menu.append_section(None, &rest);
    menu
}

/// Right-click (and long-press) shows `menu` at the pointer; Shift+F10 / the Menu key show it at the widget. The
/// popover exists only while shown, so rebuilt rows leave nothing parented behind.
fn attach_context_menu(widget: &impl IsA<gtk::Widget>, menu: &gio::Menu) {
    let widget = widget.as_ref();
    let show = {
        let (widget, menu) = (widget.downgrade(), menu.clone());
        move |at: Option<(f64, f64)>| {
            let Some(widget) = widget.upgrade() else {
                return;
            };
            let popover = gtk::PopoverMenu::from_model(Some(&menu));
            popover.set_parent(&widget);
            popover.set_has_arrow(false);
            popover.set_halign(gtk::Align::Start);
            if let Some((x, y)) = at {
                popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            }
            popover.connect_closed(|p| {
                let p = p.clone();
                // After the activated item's action ran.
                glib::idle_add_local_once(move || p.unparent());
            });
            popover.popup();
        }
    };
    let click = gtk::GestureClick::builder()
        .button(gdk::BUTTON_SECONDARY)
        .build();
    let s = show.clone();
    click.connect_pressed(move |_, _, x, y| s(Some((x, y))));
    widget.add_controller(click);
    let press = gtk::GestureLongPress::new();
    let s = show.clone();
    press.connect_pressed(move |_, x, y| s(Some((x, y))));
    widget.add_controller(press);
    let key = gtk::EventControllerKey::new();
    key.connect_key_pressed(move |_, keyval, _, state| {
        if keyval == gdk::Key::Menu
            || (keyval == gdk::Key::F10 && state.contains(gdk::ModifierType::SHIFT_MASK))
        {
            show(None);
            return glib::Propagation::Stop;
        }
        glib::Propagation::Proceed
    });
    widget.add_controller(key);
}

fn set_app_action_enabled(ctx: &Ctx, name: &str, on: bool) {
    if let Some(a) = ctx
        .app
        .lookup_action(name)
        .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
    {
        a.set_enabled(on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status(running: bool, paused: bool) -> AgentStatus {
        AgentStatus {
            pid: if running { 42 } else { 0 },
            running,
            paused,
            ..AgentStatus::default()
        }
    }

    #[test]
    fn interface_status_follows_the_agent() {
        let running = AgentState::Running { pid: Some(42) };
        assert_eq!(
            InterfaceStatus::new(&status(true, false), &running),
            InterfaceStatus::Active
        );
        assert_eq!(
            InterfaceStatus::new(&status(true, true), &running),
            InterfaceStatus::Paused
        );
        assert_eq!(
            InterfaceStatus::new(&status(false, false), &AgentState::Stopped),
            InterfaceStatus::Stopped
        );
        assert_eq!(
            InterfaceStatus::new(&status(false, false), &running),
            InterfaceStatus::Checking
        );
        let mut crashed = status(false, false);
        crashed.crash_loop = true;
        assert_eq!(
            InterfaceStatus::new(&crashed, &AgentState::Stopped),
            InterfaceStatus::Error
        );
        assert_eq!(
            InterfaceStatus::new(&status(false, false), &AgentState::PermissionDenied),
            InterfaceStatus::ServiceUnavailable
        );
    }

    #[test]
    fn sync_summary_reports_the_most_actionable_problem() {
        let off = SyncSummary::new(false, None, 0, false, false, 0, None, None, false);
        assert_eq!((off.title.as_str(), off.state), ("Local library", "Off"));
        let on = SyncSummary::new(
            true,
            Some("/home/a/Drive/Keyloom".into()),
            2,
            true,
            false,
            0,
            None,
            None,
            false,
        );
        assert_eq!(on.state, "On");
        assert_eq!(on.subtitle, "Keyloom · 2 other devices");
        let no_key = SyncSummary::new(true, None, 0, false, false, 3, None, None, false);
        assert_eq!(no_key.state, "Attention");
        assert_eq!(
            no_key.detail.as_deref(),
            Some("The sync key isn't on this computer.")
        );
        let conflicts = SyncSummary::new(true, None, 0, true, true, 1, None, None, false);
        assert_eq!(conflicts.detail.as_deref(), Some("1 conflict to resolve"));
        let password = SyncSummary::new(
            true,
            None,
            0,
            false,
            false,
            0,
            Some("x".into()),
            Some("y".into()),
            true,
        );
        assert_eq!(
            (password.state, password.detail.as_deref()),
            (
                "Attention",
                Some("The sync password was changed on another device.")
            )
        );
        let syncing = SyncSummary::new(
            true,
            Some("Google Drive (a@example.com)".into()),
            0,
            true,
            true,
            0,
            None,
            None,
            false,
        );
        assert_eq!(
            (syncing.state, syncing.subtitle.as_str()),
            ("Syncing", "Google Drive (a@example.com)")
        );
    }

    #[test]
    fn rows_describe_snippets() {
        let mut s = Snippet::new("Signature", ";sig", "Best,\nAnn");
        s.is_template = true;
        s.enabled = false;
        assert_eq!(
            row_accessible_label(&s),
            "Signature, shortcut ;sig, template, disabled"
        );
        assert_eq!(row_preview("a\nb"), "a ⏎ b");
        assert_eq!(
            list_title(SidebarItem::Folder(Uuid::nil()), Some("Work")),
            "Work"
        );
        assert_eq!(list_title(SidebarItem::All, None), "All Snippets");
    }
}
