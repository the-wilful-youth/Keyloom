//! The tray icon (port of `MenuBarContent.swift`): a StatusNotifierItem (KDE Plasma, Xfce, Cinnamon, GNOME with the
//! AppIndicator extension) with the macOS menu bar menu's items. The menu is rebuilt from a [`TrayState`] snapshot
//! whenever the model changes (no polling). ksni serves D-Bus on its own thread; menu clicks come back to the GTK main
//! loop through an async channel and run there. Without a session bus or tray host it does nothing: the app then
//! behaves as on a Mac with the menu bar icon hidden.

use std::cell::RefCell;

use gtk::glib;
use gtk::prelude::*;
use keyloom_appmodel::agent_monitor::AgentMonitor;
use keyloom_appmodel::app::PendingAction;

use crate::application::{update_action_enabled, update_action_title};
use crate::shared::Ctx;

/// What a menu item does, run on the GTK main loop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrayAction {
    TogglePause,
    Start,
    Stop,
    NewSnippet,
    Search,
    Open,
    Settings,
    CheckForUpdates,
    Quit,
}

/// Everything the menu shows, read from the model in one borrow. `Send`, for the D-Bus thread.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct TrayState {
    pub status_line: String,
    pub icon_name: String,
    pub running: bool,
    pub paused: bool,
    pub can_control: bool,
    pub replacing: bool,
    pub multiline_blocked: bool,
    pub update_title: String,
    pub update_enabled: bool,
}

impl TrayState {
    pub fn read(ctx: &Ctx) -> Self {
        let m = ctx.model.borrow();
        let a = &m.agent;
        TrayState {
            status_line: AgentMonitor::summary_for(a.status()).into(),
            icon_name: a.tray_icon_name().into(),
            running: a.is_running(),
            paused: a.is_paused(),
            can_control: a.can_control(),
            replacing: m.is_replacing_local_data(),
            multiline_blocked: a.status().multiline_blocked,
            update_title: update_action_title(m.updates.state()).into(),
            update_enabled: update_action_enabled(m.updates.state()),
        }
    }
}

/// One menu line: a label, whether it can be clicked, and what it does (None: a status line). `None` entries in the
/// list are separators.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub label: String,
    pub enabled: bool,
    pub action: Option<TrayAction>,
}

fn item(label: &str, enabled: bool, action: TrayAction) -> Option<Entry> {
    Some(Entry {
        label: label.into(),
        enabled,
        action: Some(action),
    })
}

fn info(label: &str) -> Option<Entry> {
    Some(Entry {
        label: label.into(),
        enabled: false,
        action: None,
    })
}

/// The agent can keep running with expansion paused or blocked.
pub fn quit_footnote(agent_running: bool) -> Option<&'static str> {
    agent_running.then_some("The expansion agent stays running after quitting")
}

/// The menu, top to bottom (macOS `MenuBarContent.body`).
pub fn menu_entries(s: &TrayState) -> Vec<Option<Entry>> {
    let mut v = vec![info(&s.status_line)];
    if s.running && s.multiline_blocked {
        // Terminal safety: in a terminal a line break acts as Return, and control characters as shell commands.
        v.push(info(
            "A snippet with line breaks or control characters wasn't typed into a terminal",
        ));
        v.push(info(
            "The terminal could run it as a command. Copy it from Keyloom and paste it instead.",
        ));
    }
    if s.running {
        v.push(item(
            if s.paused {
                "Resume Expansion"
            } else {
                "Pause Expansion"
            },
            s.can_control,
            TrayAction::TogglePause,
        ));
        v.push(item("Stop Expansion Agent…", true, TrayAction::Stop));
    } else {
        v.push(item(
            "Start Expansion Agent",
            !s.replacing,
            TrayAction::Start,
        ));
    }
    v.push(None);
    v.push(item("New Snippet", true, TrayAction::NewSnippet));
    v.push(item("Search Snippets…", true, TrayAction::Search));
    v.push(item("Open Keyloom", true, TrayAction::Open));
    v.push(None);
    v.push(item("Settings…", true, TrayAction::Settings));
    v.push(item(
        &s.update_title,
        s.update_enabled,
        TrayAction::CheckForUpdates,
    ));
    v.push(None);
    v.push(item("Quit Keyloom", true, TrayAction::Quit));
    if let Some(f) = quit_footnote(s.running) {
        v.push(info(f));
    }
    v
}

/// The StatusNotifierItem: state for the D-Bus thread, actions back to GTK.
struct Item {
    state: TrayState,
    actions: async_channel::Sender<TrayAction>,
}

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "io.github.the_wilful_youth.Keyloom".into()
    }

    fn title(&self) -> String {
        "Keyloom".into()
    }

    fn icon_name(&self) -> String {
        self.state.icon_name.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: "Keyloom".into(),
            description: self.state.status_line.clone(),
            ..Default::default()
        }
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    /// A left click opens the main window.
    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.actions.send_blocking(TrayAction::Open);
    }

    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        menu_entries(&self.state)
            .into_iter()
            .map(|e| match e {
                None => ksni::MenuItem::Separator,
                Some(e) => {
                    let action = e.action;
                    ksni::MenuItem::Standard(ksni::menu::StandardItem {
                        label: e.label,
                        enabled: e.enabled,
                        activate: Box::new(move |t: &mut Self| {
                            if let Some(a) = action {
                                let _ = t.actions.send_blocking(a);
                            }
                        }),
                        ..Default::default()
                    })
                }
            })
            .collect()
    }
}

thread_local! {
    static TRAY: RefCell<Option<Running>> = const { RefCell::new(None) };
    static INSTALLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct Running {
    handle: ksni::Handle<Item>,
    shown: TrayState,
}

/// Starts the tray icon when "Show Keyloom in the tray" is on, and follows that setting and the model from then on.
/// Call once at startup; later calls do nothing.
pub fn install(ctx: &Ctx) {
    if INSTALLED.with(|i| i.replace(true)) {
        return;
    }
    let (tx, rx) = async_channel::unbounded::<TrayAction>();
    let c = ctx.clone();
    glib::spawn_future_local(async move {
        while let Ok(action) = rx.recv().await {
            run(&c, action);
        }
    });
    let c = ctx.clone();
    let sync = move || {
        let wanted = c.model.borrow().settings.show_menu_bar_icon();
        let state = TrayState::read(&c);
        TRAY.with(|t| {
            let mut t = t.borrow_mut();
            match (wanted, t.as_mut()) {
                (false, Some(_)) => {
                    if let Some(r) = t.take() {
                        r.handle.shutdown();
                    }
                }
                (true, None) => *t = start(state, tx.clone()),
                (true, Some(r)) if r.shown != state => {
                    r.shown = state.clone();
                    r.handle.update(move |item| item.state = state);
                }
                _ => {}
            }
        });
    };
    sync();
    ctx.observe(sync);
}

fn start(state: TrayState, actions: async_channel::Sender<TrayAction>) -> Option<Running> {
    let service = ksni::TrayService::new(Item {
        state: state.clone(),
        actions,
    });
    let handle = service.handle();
    // No session bus: the thread ends and the tray stays absent (`TrayService::spawn` would panic instead).
    std::thread::Builder::new()
        .name("keyloom-tray".into())
        .spawn(move || {
            let _ = service.run();
        })
        .ok()?;
    Some(Running {
        handle,
        shown: state,
    })
}

fn run(ctx: &Ctx, action: TrayAction) {
    match action {
        TrayAction::TogglePause => {
            let paused = ctx.model.borrow().agent.is_paused();
            ctx.model.borrow_mut().agent.set_paused(!paused);
            ctx.notify();
        }
        TrayAction::Start => {
            ctx.model.borrow_mut().agent.start();
            ctx.notify();
        }
        TrayAction::Stop => crate::settings::confirm_stop_agent(ctx, None),
        TrayAction::NewSnippet | TrayAction::Search => {
            ctx.model.borrow_mut().pending_action = Some(if action == TrayAction::NewSnippet {
                PendingAction::NewSnippet
            } else {
                PendingAction::Search
            });
            crate::main_window::present(ctx, None);
            ctx.notify();
        }
        TrayAction::Open => crate::main_window::present(ctx, None),
        TrayAction::Settings => crate::settings::present(ctx, None),
        TrayAction::CheckForUpdates => crate::application::run_update_check(ctx),
        TrayAction::Quit => match ctx.app.lookup_action("quit") {
            // The application's quit asks first when an edit would be lost.
            Some(a) => a.activate(None),
            None => ctx.app.quit(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(s: &TrayState) -> Vec<String> {
        menu_entries(s)
            .into_iter()
            .map(|e| e.map_or("—".into(), |e| e.label))
            .collect()
    }

    fn running() -> TrayState {
        TrayState {
            status_line: "Expansion active".into(),
            running: true,
            can_control: true,
            update_title: "Check for Updates…".into(),
            update_enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn running_menu_matches_the_mac_menu() {
        assert_eq!(
            labels(&running()),
            [
                "Expansion active",
                "Pause Expansion",
                "Stop Expansion Agent…",
                "—",
                "New Snippet",
                "Search Snippets…",
                "Open Keyloom",
                "—",
                "Settings…",
                "Check for Updates…",
                "—",
                "Quit Keyloom",
                "The expansion agent stays running after quitting",
            ]
        );
    }

    #[test]
    fn a_stopped_agent_offers_start_and_no_footnote() {
        let s = TrayState {
            status_line: "Expansion agent not running".into(),
            update_title: "Checking for Updates…".into(),
            ..Default::default()
        };
        let entries = menu_entries(&s);
        let start = entries[1].as_ref().unwrap();
        assert_eq!(
            (start.label.as_str(), start.action),
            ("Start Expansion Agent", Some(TrayAction::Start))
        );
        assert!(start.enabled);
        assert!(
            !labels(&s)
                .iter()
                .any(|l| l.contains("Stop") || l.contains("stays running"))
        );
        let update = entries
            .iter()
            .flatten()
            .find(|e| e.action == Some(TrayAction::CheckForUpdates))
            .unwrap();
        assert!(!update.enabled);
        // While local data is replaced the agent can't be started.
        let busy = TrayState {
            replacing: true,
            ..s
        };
        assert!(!menu_entries(&busy)[1].as_ref().unwrap().enabled);
    }

    #[test]
    fn paused_and_terminal_states_read_correctly() {
        let mut s = running();
        s.paused = true;
        s.multiline_blocked = true;
        let l = labels(&s);
        assert_eq!(
            l[1],
            "A snippet with line breaks or control characters wasn't typed into a terminal"
        );
        assert_eq!(l[3], "Resume Expansion");
        // Status lines are not clickable.
        assert!(
            menu_entries(&s)[0]
                .as_ref()
                .is_some_and(|e| !e.enabled && e.action.is_none())
        );
    }
}
