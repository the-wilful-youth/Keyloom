//! First-run guide (port of `OnboardingView.swift` + `PermissionsView.swift`), Linux version. macOS asks for two
//! permissions; on Linux the install already set everything up, so step 3 checks the pieces instead
//! (`AgentMonitor::onboarding_rows`): the keyboard service (keyloom-inputd), the expansion agent, the keyboard layout
//! it detected and whether focused-app detection works here. One button turns expansion on
//! (`systemctl --user enable --now`, `AgentMonitor::turn_on`). Nothing runs without a click.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Instant;

use adw::prelude::*;
use gtk::glib;
use keyloom_appmodel::agent_monitor::{AgentMonitor, CheckState, OnboardingCheck, OnboardingRow};
use keyloom_service::InputdState;

use crate::settings::{APP_ICON, Page, Tone, button, chip, feedback_row, text};
use crate::shared::Ctx;

pub const TITLES: [&str; 3] = ["Welcome to Keyloom", "Background agent", "Check setup"];
/// The command that starts the keyboard service, offered for copying when it isn't running.
pub const INPUTD_COMMAND: &str = "sudo systemctl enable --now keyloom-inputd";

pub fn step_label(step: usize) -> String {
    format!("Step {} of 3", step.min(2) + 1)
}

pub fn advance_title(step: usize, agent_running: bool) -> &'static str {
    if step == 1 && !agent_running {
        "_Start Expansion and Continue"
    } else {
        "_Continue"
    }
}

pub fn check_title(check: OnboardingCheck) -> &'static str {
    match check {
        OnboardingCheck::InputDaemon => "Keyboard service",
        OnboardingCheck::Agent => "Expansion agent",
        OnboardingCheck::Layout => "Keyboard layout",
        OnboardingCheck::FocusDetection => "Focused-app detection",
    }
}

/// The state in words, never colour alone.
pub fn state_chip(state: CheckState) -> (&'static str, &'static str, Tone) {
    match state {
        CheckState::Ok => ("Ready", "emblem-ok-symbolic", Tone::Success),
        CheckState::Checking => ("Checking…", "content-loading-symbolic", Tone::Neutral),
        CheckState::Problem => ("Needs action", "dialog-error-symbolic", Tone::Error),
        CheckState::Warning => ("Limited", "dialog-warning-symbolic", Tone::Warning),
    }
}

/// `code` spans in a check's detail (the commands to run) as Pango monospace; everything else escaped.
pub fn detail_markup(detail: &str) -> String {
    detail
        .split('`')
        .enumerate()
        .map(|(i, part)| {
            let escaped = glib::markup_escape_text(part);
            if i % 2 == 1 {
                format!("<tt>{escaped}</tt>")
            } else {
                escaped.to_string()
            }
        })
        .collect()
}

/// What step 3 shows (live, or a fixture for screenshots).
#[derive(Debug, Clone, PartialEq)]
pub struct Checks {
    pub rows: Vec<OnboardingRow>,
    pub running: bool,
    pub can_start_now: bool,
    pub get_started: bool,
    pub typing_available: Option<bool>,
    pub crash_loop: bool,
    pub needs_check_again: bool,
    pub error: Option<String>,
}

impl Checks {
    pub fn read(ctx: &Ctx) -> Self {
        let m = ctx.model.borrow();
        let a = &m.agent;
        Checks {
            rows: a.onboarding_rows(),
            running: a.is_running(),
            can_start_now: !m.is_replacing_local_data(),
            get_started: AgentMonitor::get_started_enabled(a.inputd(), a.status()),
            typing_available: a.typing_available(),
            crash_loop: a.status().crash_loop,
            needs_check_again: AgentMonitor::check_again_restarts(a.status()),
            error: a.last_error.clone(),
        }
    }

    /// Everything working, as a fixture.
    pub fn fixture_ready() -> Self {
        let status = keyloom_core::agent_status::AgentStatus {
            running: true,
            pid: 4242,
            ..Default::default()
        };
        let details = keyloom_appmodel::agent_monitor::Details {
            snippet_count: 12,
            generation: 1,
            listen: true,
            post: true,
            paused: false,
            agent_version: env!("CARGO_PKG_VERSION").into(),
            layout: "us".into(),
            layout_source: "gnome".into(),
            focus_backend: "unknown".into(),
            paste_available: true,
        };
        Checks {
            rows: AgentMonitor::onboarding_rows_for(
                Some(&InputdState::Active),
                &status,
                Some(&details),
            ),
            running: true,
            can_start_now: true,
            get_started: true,
            typing_available: Some(true),
            crash_loop: false,
            needs_check_again: false,
            error: None,
        }
    }

    /// The keyboard service is down and the agent isn't running, as a fixture.
    pub fn fixture_problem() -> Self {
        let status = keyloom_core::agent_status::AgentStatus::default();
        Checks {
            rows: AgentMonitor::onboarding_rows_for(
                Some(&InputdState::Inactive("inactive".into())),
                &status,
                None,
            ),
            running: false,
            can_start_now: true,
            get_started: false,
            typing_available: None,
            crash_loop: false,
            needs_check_again: false,
            error: None,
        }
    }
}

/// What a step was last rendered from.
type Shown = (usize, Checks, Option<String>, bool);

struct Guide {
    ctx: Ctx,
    window: adw::Window,
    step: Cell<usize>,
    start_at_login: Cell<bool>,
    /// Why the last start from this guide didn't produce a running agent.
    start_message: RefCell<Option<String>>,
    starting: Cell<bool>,
    fixture: Option<Checks>,
    shown: RefCell<Option<Shown>>,
    content: gtk::Box,
    back: gtk::Button,
    secondary: gtk::Button,
    primary: gtk::Button,
    checking_since: Cell<Option<Instant>>,
}

thread_local! {
    static OPEN: RefCell<Option<adw::Window>> = const { RefCell::new(None) };
}

pub fn build(ctx: &Ctx, parent: Option<&gtk::Window>) -> adw::Window {
    build_step(ctx, parent, 0, None)
}

/// The guide on `step` (0-based); `fixture` replaces the live checks (screenshots).
pub fn build_step(
    ctx: &Ctx,
    parent: Option<&gtk::Window>,
    step: usize,
    fixture: Option<Checks>,
) -> adw::Window {
    let window = adw::Window::builder()
        .title("Welcome to Keyloom")
        .default_width(560)
        .default_height(660)
        .width_request(360)
        .height_request(400)
        .build();
    window.set_application(Some(&ctx.app));
    if let Some(p) = parent {
        window.set_transient_for(Some(p));
    }
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_title(false);
    view.add_top_bar(&header);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(12);
    content.set_margin_bottom(24);
    content.set_margin_start(24);
    content.set_margin_end(24);
    let clamp = adw::Clamp::builder()
        .maximum_size(560)
        .child(&content)
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vexpand(true)
        .child(&clamp)
        .build();
    view.set_content(Some(&scroll));

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bar.set_margin_top(12);
    bar.set_margin_bottom(12);
    bar.set_margin_start(18);
    bar.set_margin_end(18);
    let back = button("_Back", None);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let secondary = button("Continue in _Limited Mode", None);
    let primary = button("_Continue", Some("suggested-action"));
    bar.append(&back);
    bar.append(&spacer);
    bar.append(&secondary);
    bar.append(&primary);
    view.add_bottom_bar(&bar);
    window.set_content(Some(&view));

    let guide = Rc::new(Guide {
        ctx: ctx.clone(),
        window: window.clone(),
        step: Cell::new(step.min(2)),
        start_at_login: Cell::new(true),
        start_message: RefCell::new(None),
        starting: Cell::new(false),
        fixture,
        shown: RefCell::new(None),
        content,
        back: back.clone(),
        secondary: secondary.clone(),
        primary: primary.clone(),
        checking_since: Cell::new(None),
    });
    back.connect_clicked(glib::clone!(
        #[weak]
        guide,
        move |_| {
            guide.step.set(guide.step.get().saturating_sub(1));
            guide.render(true);
        }
    ));
    primary.connect_clicked(glib::clone!(
        #[weak]
        guide,
        move |_| guide.advance()
    ));
    secondary.connect_clicked(glib::clone!(
        #[weak]
        guide,
        move |_| guide.finish()
    ));
    let weak = Rc::downgrade(&guide);
    ctx.observe(move || {
        if let Some(g) = weak.upgrade() {
            if g.window.is_visible() {
                g.render(false);
            }
        }
    });
    // The guide lives as long as its window.
    let keep = RefCell::new(Some(guide.clone()));
    window.connect_close_request(move |_| {
        keep.borrow_mut().take();
        glib::Propagation::Proceed
    });
    let close = gtk::ShortcutController::new();
    close.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("Escape"),
        Some(gtk::NamedAction::new("window.close")),
    ));
    window.add_controller(close);
    guide.render(true);
    window
}

/// Shows the guide (first launch, Settings → Background Agent → Show Welcome Guide), reusing an open one.
pub fn present(ctx: &Ctx, parent: Option<&gtk::Window>) {
    if let Some(w) = OPEN.with(|o| o.borrow().clone()) {
        w.present();
        return;
    }
    let window = build(ctx, parent);
    window.connect_destroy(|_| OPEN.with(|o| *o.borrow_mut() = None));
    OPEN.with(|o| *o.borrow_mut() = Some(window.clone()));
    window.present();
}

impl Guide {
    fn checks(&self) -> Checks {
        self.fixture
            .clone()
            .unwrap_or_else(|| Checks::read(&self.ctx))
    }

    fn running(&self) -> bool {
        self.fixture
            .as_ref()
            .map_or_else(|| self.ctx.model.borrow().agent.is_running(), |f| f.running)
    }

    /// Rebuilds the step when something it shows changed (or `force`), so focus isn't lost on unrelated updates.
    fn render(self: &Rc<Self>, force: bool) {
        let step = self.step.get();
        let checks = self.checks();
        let key = (
            step,
            checks.clone(),
            self.start_message.borrow().clone(),
            self.starting.get(),
        );
        if !force && self.shown.borrow().as_ref() == Some(&key) {
            return;
        }
        *self.shown.borrow_mut() = Some(key);
        while let Some(c) = self.content.first_child() {
            self.content.remove(&c);
        }
        if step == 0 {
            let icon = gtk::Image::from_icon_name(APP_ICON);
            icon.set_pixel_size(80);
            icon.set_halign(gtk::Align::Start);
            icon.set_accessible_role(gtk::AccessibleRole::Presentation);
            self.content.append(&icon);
        }
        let label = gtk::Label::new(Some(&step_label(step)));
        label.add_css_class("dim-label");
        label.add_css_class("caption");
        label.set_xalign(0.0);
        let title = gtk::Label::new(Some(TITLES[step.min(2)]));
        title.add_css_class("title-1");
        title.set_xalign(0.0);
        title.set_wrap(true);
        title.set_accessible_role(gtk::AccessibleRole::Heading);
        let heading = gtk::Box::new(gtk::Orientation::Vertical, 2);
        heading.append(&label);
        heading.append(&title);
        self.content.append(&heading);
        match step {
            0 => self.welcome(),
            1 => self.agent_step(),
            _ => self.checks_step(&checks),
        }

        self.back.set_visible(step > 0);
        let running = self.running();
        if step < 2 {
            self.secondary.set_visible(false);
            self.primary.set_label(advance_title(step, running));
            self.primary.set_sensitive(!self.starting.get());
            self.window.set_default_widget(Some(&self.primary));
        } else {
            self.primary.set_label("_Get Started");
            self.primary.set_sensitive(checks.get_started);
            self.secondary.set_visible(!checks.get_started);
            self.window.set_default_widget(Some(if checks.get_started {
                &self.primary
            } else {
                &self.secondary
            }));
            self.schedule_recheck(&checks);
        }
        if force {
            self.primary.grab_focus();
        }
    }

    fn welcome(&self) {
        let tagline = gtk::Label::new(Some("A few keys. Endless possibilities."));
        tagline.add_css_class("title-3");
        tagline.add_css_class("dim-label");
        tagline.set_xalign(0.0);
        self.content.append(&tagline);
        self.content.append(&text(
            "Type a short abbreviation like ;sig anywhere, and Keyloom replaces it with your text.",
        ));
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        for (icon, line) in [
            (
                "view-reveal-symbolic",
                "A small background agent watches typing for your shortcuts. It keeps at most the last 66 characters, in memory only, and clears them constantly.",
            ),
            (
                "system-lock-screen-symbolic",
                "Typed text is never saved, logged or sent anywhere. The expansion agent has no networking code.",
            ),
            (
                "drive-harddisk-symbolic",
                "Your snippet library is stored in a local database on this computer.",
            ),
        ] {
            let row = adw::ActionRow::builder()
                .title(line)
                .activatable(false)
                .build();
            row.set_title_lines(0);
            let i = gtk::Image::from_icon_name(icon);
            i.set_accessible_role(gtk::AccessibleRole::Presentation);
            row.add_prefix(&i);
            list.append(&row);
        }
        list.set_margin_top(6);
        self.content.append(&list);
    }

    fn agent_step(self: &Rc<Self>) {
        self.content.append(&text("Expansion is handled by the Keyloom expansion agent, a separate lightweight process. It keeps working when this window or the Keyloom app is closed."));
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        let at_login = adw::SwitchRow::builder()
            .title("Start expansion automatically at login")
            .active(self.start_at_login.get())
            .build();
        at_login.connect_active_notify(glib::clone!(
            #[weak(rename_to = guide)]
            self,
            move |r| guide.start_at_login.set(r.is_active())
        ));
        list.append(&at_login);
        list.set_margin_top(6);
        self.content.append(&list);
        let note = text(
            "You can change this anytime in Settings → Background Agent. Either way you can start, stop and pause expansion from the tray or Settings.",
        );
        note.add_css_class("dim-label");
        note.add_css_class("caption");
        self.content.append(&note);
        if let Some(m) = self.start_message.borrow().as_deref() {
            let l = gtk::ListBox::new();
            l.add_css_class("boxed-list");
            l.append(&feedback_row(m, Tone::Warning));
            self.content.append(&l);
        }
    }

    fn checks_step(self: &Rc<Self>, checks: &Checks) {
        self.content.append(&text(
            "Keyloom checks the pieces expansion needs. The install set them up; nothing here asks for a password.",
        ));
        if !checks.get_started {
            let reason = if checks.crash_loop {
                "Expansion stopped after repeated crashes. Click Start Expansion to try again, or open Settings → Background Agent."
            } else {
                AgentMonitor::limited_mode_note(checks.typing_available)
                    .unwrap_or("Expansion is still unavailable. Check the agent in Settings → Background Agent.")
            };
            let l = gtk::ListBox::new();
            l.add_css_class("boxed-list");
            l.append(&feedback_row(reason, Tone::Neutral));
            self.content.append(&l);
        }
        if let Some(e) = checks
            .error
            .as_ref()
            .or(self.start_message.borrow().as_ref())
        {
            let l = gtk::ListBox::new();
            l.add_css_class("boxed-list");
            l.append(&feedback_row(
                &format!("{e} Check the agent in Settings → Background Agent, or continue in Limited Mode."),
                Tone::Error,
            ));
            self.content.append(&l);
        }
        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        list.set_margin_top(6);
        for row in &checks.rows {
            let r = adw::ActionRow::builder()
                .title(check_title(row.check))
                .subtitle(detail_markup(&row.detail))
                .activatable(false)
                .build();
            r.set_subtitle_lines(0);
            let (word, icon, tone) = state_chip(row.state);
            // Status then button, side by side on one line like the other rows.
            let suffix = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            suffix.set_valign(gtk::Align::Center);
            let action = self.row_action(row, checks);
            if row.state == CheckState::Checking {
                let spinner = gtk::Spinner::new();
                spinner.set_spinning(true);
                spinner.update_property(&[gtk::accessible::Property::Label("Checking")]);
                suffix.append(&spinner);
            } else if !(row.state == CheckState::Problem && action.is_some()) {
                // A problem's fix button stands in for its chip, so long explanations keep their width.
                let c = chip(word, icon, tone);
                c.set_valign(gtk::Align::Center);
                suffix.append(&c);
            }
            if let Some(action) = action {
                action.set_valign(gtk::Align::Center);
                suffix.append(&action);
            }
            r.add_suffix(&suffix);
            r.update_property(&[gtk::accessible::Property::Label(&format!(
                "{}, {word}",
                check_title(row.check)
            ))]);
            list.append(&r);
        }
        self.content.append(&list);
        if !checks.get_started {
            let again = button("Check _Again", Some("flat"));
            again.set_halign(gtk::Align::Start);
            again.set_tooltip_text(Some(
                "Ask the keyboard service and the agent for their current state",
            ));
            again.connect_clicked(glib::clone!(
                #[weak(rename_to = guide)]
                self,
                move |_| guide.check_again()
            ));
            self.content.append(&again);
        }
    }

    /// The one action a check offers, if any.
    fn row_action(self: &Rc<Self>, row: &OnboardingRow, checks: &Checks) -> Option<gtk::Button> {
        match (row.check, row.state) {
            (OnboardingCheck::InputDaemon, CheckState::Problem) => {
                let b = button("Copy Command", None);
                b.set_tooltip_text(Some(INPUTD_COMMAND));
                b.connect_clicked(glib::clone!(
                    #[weak(rename_to = guide)]
                    self,
                    move |b| {
                        b.clipboard().set_text(INPUTD_COMMAND);
                        b.set_label("Copied");
                        gtk::prelude::GtkWindowExt::set_focus(&guide.window, Some(b));
                    }
                ));
                Some(b)
            }
            (OnboardingCheck::Agent, CheckState::Problem) if !checks.running => {
                let b = button(
                    if self.starting.get() {
                        "Starting…"
                    } else {
                        "_Start Expansion"
                    },
                    Some("suggested-action"),
                );
                b.set_sensitive(!self.starting.get() && checks.can_start_now);
                b.set_tooltip_text(Some("Starts the expansion agent now and at every login"));
                b.connect_clicked(glib::clone!(
                    #[weak(rename_to = guide)]
                    self,
                    move |_| guide.turn_on()
                ));
                Some(b)
            }
            (OnboardingCheck::Agent, CheckState::Problem) if checks.needs_check_again => {
                let b = button("Check _Again", None);
                b.connect_clicked(glib::clone!(
                    #[weak(rename_to = guide)]
                    self,
                    move |_| guide.check_again()
                ));
                Some(b)
            }
            (OnboardingCheck::Layout, CheckState::Ok | CheckState::Warning) => {
                let b = button("Change…", None);
                b.update_property(&[gtk::accessible::Property::Label("Change keyboard layout…")]);
                b.connect_clicked(glib::clone!(
                    #[weak(rename_to = guide)]
                    self,
                    move |_| crate::settings::present_page(
                        &guide.ctx,
                        Some(guide.window.upcast_ref()),
                        Page::Keyboard
                    )
                ));
                Some(b)
            }
            _ => None,
        }
    }

    fn advance(self: &Rc<Self>) {
        match self.step.get() {
            0 => {
                self.step.set(1);
                self.render(true);
            }
            1 => {
                if self.fixture.is_none() {
                    // The user's choice about login. Either way the agent is started now if it isn't running.
                    let (running, on) = (self.running(), self.start_at_login.get());
                    if on && !running {
                        self.turn_on();
                    } else {
                        self.ctx.model.borrow_mut().agent.set_start_at_login(on);
                        if !running {
                            self.start();
                        }
                    }
                }
                self.step.set(2);
                self.begin_checking();
                self.render(true);
            }
            _ => self.finish(),
        }
    }

    fn started(
        self: &Rc<Self>,
    ) -> impl FnOnce(&mut AgentMonitor, Option<keyloom_appmodel::agent_monitor::StartOutcome>) + 'static
    {
        let weak = Rc::downgrade(self);
        move |_, outcome| {
            let message = outcome.map(|o| o.short_message().to_string());
            // Called from the model's pump: update the window once it returns.
            glib::idle_add_local_once(move || {
                if let Some(g) = weak.upgrade() {
                    g.starting.set(false);
                    *g.start_message.borrow_mut() = message;
                    g.render(false);
                }
            });
        }
    }

    /// `systemctl --user enable --now`: start at login on, then start and wait until it runs.
    fn turn_on(self: &Rc<Self>) {
        if self.fixture.is_some() || self.starting.get() {
            return;
        }
        self.starting.set(true);
        *self.start_message.borrow_mut() = None;
        let done = self.started();
        self.ctx.model.borrow_mut().agent.turn_on(done);
        self.ctx.notify();
        self.render(false);
    }

    fn start(self: &Rc<Self>) {
        self.starting.set(true);
        *self.start_message.borrow_mut() = None;
        let done = self.started();
        self.ctx.model.borrow_mut().agent.start_and_wait(done);
        self.ctx.notify();
    }

    fn check_again(self: &Rc<Self>) {
        if self.fixture.is_some() {
            return;
        }
        let weak = Rc::downgrade(self);
        {
            let mut m = self.ctx.model.borrow_mut();
            m.agent.refresh_inputd();
            m.agent.check_again(move |_| {
                glib::idle_add_local_once(move || {
                    if let Some(g) = weak.upgrade() {
                        g.render(false);
                    }
                });
            });
        }
        self.begin_checking();
        self.ctx.notify();
    }

    fn begin_checking(&self) {
        if self.fixture.is_some() {
            return;
        }
        {
            let mut m = self.ctx.model.borrow_mut();
            m.agent.refresh_inputd();
            m.agent.recheck();
        }
        self.checking_since.set(Some(Instant::now()));
    }

    /// Re-checks every `CHECK_INTERVAL` for at most `CHECK_LIMIT` while setup isn't complete and the guide is open.
    fn schedule_recheck(self: &Rc<Self>, checks: &Checks) {
        let Some(since) = self.checking_since.get() else {
            return;
        };
        if checks.get_started || since.elapsed() >= AgentMonitor::CHECK_LIMIT {
            self.checking_since.set(None);
            return;
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(AgentMonitor::CHECK_INTERVAL, move || {
            let Some(g) = weak.upgrade() else { return };
            if g.window.is_visible() && g.step.get() == 2 && g.checking_since.get() == Some(since) {
                {
                    let mut m = g.ctx.model.borrow_mut();
                    m.agent.refresh_inputd();
                    m.agent.recheck();
                }
                g.ctx.notify();
            }
        });
    }

    fn finish(&self) {
        if self.fixture.is_none() {
            self.ctx
                .model
                .borrow_mut()
                .settings
                .set_onboarding_completed(true);
            self.ctx.notify();
        }
        self.window.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_are_numbered_out_of_three() {
        assert_eq!(step_label(0), "Step 1 of 3");
        assert_eq!(step_label(2), "Step 3 of 3");
        assert_eq!(step_label(7), "Step 3 of 3");
        assert_eq!(advance_title(1, false), "_Start Expansion and Continue");
        assert_eq!(advance_title(1, true), "_Continue");
        assert_eq!(advance_title(0, false), "_Continue");
    }

    #[test]
    fn commands_in_details_are_monospace_and_the_rest_is_escaped() {
        assert_eq!(
            detail_markup(
                "Run `sudo systemctl enable --now keyloom-inputd`, or <reinstall> & retry."
            ),
            "Run <tt>sudo systemctl enable --now keyloom-inputd</tt>, or &lt;reinstall&gt; &amp; retry."
        );
        assert_eq!(detail_markup("plain"), "plain");
    }

    #[test]
    fn the_inputd_fix_names_the_exact_command() {
        let rows = Checks::fixture_problem().rows;
        assert!(
            rows[0].detail.contains(INPUTD_COMMAND),
            "{}",
            rows[0].detail
        );
        assert_eq!(rows[0].state, CheckState::Problem);
        assert_eq!(rows[1].state, CheckState::Problem);
        assert!(!Checks::fixture_problem().get_started);
    }

    #[test]
    fn the_ready_fixture_warns_about_gnome_wayland_only() {
        let rows = Checks::fixture_ready().rows;
        let states: Vec<CheckState> = rows.iter().map(|r| r.state).collect();
        assert_eq!(
            states,
            [
                CheckState::Ok,
                CheckState::Ok,
                CheckState::Ok,
                CheckState::Warning
            ]
        );
        assert_eq!(state_chip(CheckState::Warning).0, "Limited");
        assert_eq!(
            check_title(OnboardingCheck::FocusDetection),
            "Focused-app detection"
        );
    }
}
