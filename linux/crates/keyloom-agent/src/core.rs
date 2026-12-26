//! The agent's state and logic (port of main.swift's tap callback, expansion, reload and app commands): one thread
//! owns everything here and handles [`Event`]s in order, as the macOS agent does on its main queue, so no locks.
//!
//! Every outside dependency is injected ([`Deps`]): keyloom-inputd, the keyboard layout, the focused app, the
//! clipboard and app activation, so the whole path is tested with fakes. Idle blocks in `recv()`: timers exist only
//! while something waits (a debounce, a form's focus check, a clipboard restore).
//!
//! The macOS `PendingKeys` guard (keys the HID layer counted but the tap hadn't delivered yet) becomes: a match is
//! acted on only once every event already queued for this thread has been handled. Keys still in the kernel's socket
//! buffer between inputd and the agent's reader thread are the remaining (sub-millisecond) gap.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::time::{Duration, Instant};

use keyloom_core::counter::{self, CounterTransaction};
use keyloom_core::{
    AgentStateFile, AgentStatus, AppExclusions, FormCompletion, FormInputTargets, InsertionContext,
    KeyEffect, KeystrokeEngine, Match, PendingForm, terminal, text,
};
use keyloom_input::{FocusBackend, FocusProvider};
use keyloom_ipc::agent::{
    APP_ACTIVATION_TIMEOUT, FORM_TIMEOUT, FormOutcome, FormRequest, MAX_PAYLOAD_BYTES,
    PROTOCOL_VERSION, Reply, Request, StatusReply,
};
use keyloom_ipc::inputd::{self, ServerMessage};
use keyloom_storage::{FileStamp, OpenMode, SnippetStore, StoreError, StoreOptions};
use keyloom_templates::{
    CompiledTemplate, MissingFieldBehavior, TemplateContext, TemplateEngine, TemplateError,
    TemplateFieldValue, TemplateOutput, TemplateSnippetSource,
};

use crate::keyboard::Keyboard;
use crate::snapshot::{self, Snapshot};
use crate::typing::{self, Action};

/// Clipboard text larger than this is treated as empty (the template's fallback applies, else it fails): no
/// multi-MB decode (S-03).
pub const CLIPBOARD_BYTE_LIMIT: usize = 1 << 20;
/// The user's clipboard is put back this long after the paste chord was typed.
pub const CLIPBOARD_RESTORE_DELAY: Duration = Duration::from_millis(500);
/// Store and settings changes are coalesced for this long.
pub const DEBOUNCE: Duration = Duration::from_millis(150);
/// Microseconds between typed steps. shortcut: unpaced like the macOS CGEvent loop; add pacing only if the manual
/// matrix shows dropped keys.
pub const TYPE_DELAY_US: u32 = 0;
/// Seconds after a form submission at which focus is checked: the app closes its form and the compositor refocuses
/// the previous window, which takes a moment. After the last one the text is offered for copying.
pub const FOCUS_CHECKS: [f64; 7] = [0.0, 0.05, 0.15, 0.3, 0.6, 1.0, 1.5];
/// Linux, focus backend unknown (GNOME Wayland): the original app can't be verified, so the agent waits this long for
/// the form window to close and focus to return, and relies on the form generation alone.
pub const UNKNOWN_FOCUS_SETTLE: Duration = Duration::from_millis(300);
/// Counter reservations wait at most this long for another writer.
const COUNTER_BUSY_TIMEOUT_MS: i64 = 200;

/// The clipboard, as the agent uses it (keyloom-input's `Clipboard` in production).
pub trait ClipboardAccess: Send {
    fn get(&self) -> Option<String>;
    fn set(&self, text: &str) -> io::Result<()>;
}

/// The write side of the keyloom-inputd connection.
pub trait InputdLink: Send {
    fn send(&self, request: &inputd::Request) -> io::Result<()>;
}

/// Starts or raises keyloom-app for a waiting form (D-Bus `ActivateAction("show-forms")`). Must not block.
pub trait AppActivator: Send {
    fn activate(&self);
}

/// Detects the layout again: (keyboard, where the layout came from). `setting` is `settings.json` → `keyboardLayout`.
pub type Relayout = Box<dyn Fn(Option<&str>) -> Option<(Box<dyn Keyboard>, String)> + Send>;

/// What the app writes in `settings.json` that the agent reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Settings {
    pub keyboard_layout: Option<String>,
    pub additional_terminals: Vec<String>,
    /// `pauseShortcut`: the chord that pauses and resumes expansion.
    pub pause_shortcut: Option<Chord>,
}

/// A GTK accelerator (`<Control><Alt>p`) as the agent matches it in its own key stream: no compositor can grab a
/// global shortcut for us on every desktop, but every key already passes through the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chord {
    /// `KeyEffect::MASK_{SHIFT,CONTROL,ALT,SUPER}` bits that must be held, exactly.
    pub mask: u64,
    /// Keysym name, compared without ASCII case (`<Shift>` turns `p` into `P`).
    pub key: String,
}

impl Chord {
    const MODIFIERS: u64 = KeyEffect::MASK_SHIFT
        | KeyEffect::MASK_CONTROL
        | KeyEffect::MASK_ALT
        | KeyEffect::MASK_SUPER;

    /// The app's accelerator rules (keyloom-appmodel `is_valid_accelerator`): known modifiers, at least one that
    /// isn't Shift, and a key name. Anything else is None (no shortcut).
    pub fn parse(accelerator: &str) -> Option<Chord> {
        let mut rest = accelerator.trim();
        let mut mask = 0;
        while let Some(stripped) = rest.strip_prefix('<') {
            let end = stripped.find('>')?;
            mask |= match stripped[..end].to_ascii_lowercase().as_str() {
                "control" | "ctrl" | "primary" => KeyEffect::MASK_CONTROL,
                "alt" | "meta" => KeyEffect::MASK_ALT,
                "super" => KeyEffect::MASK_SUPER,
                "shift" => KeyEffect::MASK_SHIFT,
                _ => return None,
            };
            rest = &stripped[end + 1..];
        }
        let valid = !rest.is_empty()
            && !rest.contains(['<', '>', ' '])
            && mask & !KeyEffect::MASK_SHIFT != 0;
        valid.then(|| Chord {
            mask,
            key: rest.to_owned(),
        })
    }

    pub fn matches(&self, flags: u64, key: &str) -> bool {
        flags & Self::MODIFIERS == self.mask && key.eq_ignore_ascii_case(&self.key)
    }
}

pub struct Config {
    pub db_path: PathBuf,
    pub state_file: PathBuf,
    pub paused_file: PathBuf,
    pub agent_version: String,
    /// Reads `settings.json`.
    pub settings: Box<dyn Fn() -> Settings + Send>,
}

pub struct Deps {
    pub keyboard: Box<dyn Keyboard>,
    pub layout_source: String,
    pub relayout: Relayout,
    pub focus: Box<dyn FocusProvider>,
    pub clipboard: Option<Box<dyn ClipboardAccess>>,
    pub inputd: Box<dyn InputdLink>,
    pub activator: Box<dyn AppActivator>,
}

/// Writes one event line to a subscribed connection.
pub type Sink = Box<dyn FnMut(&Reply) -> io::Result<()> + Send>;

pub enum Event {
    InputdConnected,
    InputdDisconnected,
    /// inputd stayed missing or kept refusing this agent (`inputd_client::GIVE_UP_AFTER`): exit 77.
    InputdGaveUp(String),
    Inputd(ServerMessage),
    Command {
        request: Request,
        reply: Sender<Reply>,
    },
    Subscribe {
        conn: u64,
        sink: Sink,
    },
    Unsubscribe {
        conn: u64,
    },
    /// Something in the database directory changed (inotify).
    StoreChanged,
    /// `settings.json` or a desktop layout source changed.
    ConfigChanged,
    Reloaded {
        result: Option<Result<Box<Snapshot>, StoreError>>,
        stamp: Option<FileStamp>,
        ms: f64,
    },
    /// SIGTERM, SIGINT, SIGHUP.
    Shutdown,
}

#[derive(Clone)]
struct FormJob {
    template: Arc<CompiledTemplate>,
    hit: Match,
    /// Focused app that received the shortcut's keys; 0 = unknown.
    target: i64,
    /// `form_generation` when the form opened.
    generation: u64,
    request: FormRequest,
}

struct FocusWait {
    job: FormJob,
    out: TemplateOutput,
    reply: Sender<Reply>,
    start: Instant,
}

enum Job {
    Plain {
        hit: Match,
        matched: InsertionContext,
        target: i64,
    },
    Template {
        hit: Match,
        template: Arc<CompiledTemplate>,
        matched: InsertionContext,
        target: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Timer {
    StoreDebounce,
    ConfigDebounce,
    FocusCheck(String, usize),
    AppWait(String),
    ClipboardRestore,
}

/// The open counter transaction of a store (`CounterExposure` / `FormCompletion` rules in keyloom-core).
struct StoreTx(SnippetStore);

impl CounterTransaction for StoreTx {
    fn commit(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        self.0
            .commit()
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error>)
    }
    fn rollback(&mut self) {
        self.0.rollback();
    }
    fn close(&mut self) {
        self.0.close();
    }
}

fn tx_ref(tx: &mut Option<StoreTx>) -> Option<&mut dyn CounterTransaction> {
    tx.as_mut().map(|t| t as &mut dyn CounterTransaction)
}

fn monotonic_ns() -> u64 {
    keyloom_templates::monotonic_nanos()
}

pub struct Agent {
    config: Config,
    deps: Deps,
    rx: Receiver<Event>,
    tx: Sender<Event>,
    exit: Option<i32>,

    engine: KeystrokeEngine,
    paused: bool,
    /// Bumped by every user keystroke and context reset; a result is typed only if it hasn't changed since the match.
    typing_generation: u64,
    /// Bumped by input that can change the original app's text while a form is open (see Forms.swift).
    form_generation: u64,
    exclusions: AppExclusions,
    templates: HashMap<String, Arc<CompiledTemplate>>,
    sources: HashMap<String, TemplateSnippetSource>,
    variables: HashMap<String, String>,
    settings: Settings,

    /// App ids seen, as small integer ids (the Linux stand-in for target pids): id = index + 1.
    apps: Vec<String>,

    inputd_connected: bool,
    inputd_unavailable: bool,
    session_active: bool,
    typing_failed: bool,
    /// Type requests sent and not yet answered: a user key arriving meanwhile lands between typed steps.
    outstanding: usize,
    multiline_blocked: bool,
    last_status: Option<AgentStatus>,

    generation: u64,
    integrity_checked: bool,
    last_stamp: Option<FileStamp>,
    reloading: bool,
    reload_pending: bool,
    reload_waiters: Vec<Sender<Reply>>,
    next_reload_waiters: Vec<Sender<Reply>>,

    pending_form: PendingForm<FormJob>,
    form_targets: FormInputTargets,
    focus_waits: HashMap<String, FocusWait>,

    /// `Some(saved)` while a paste expansion's clipboard is to be restored.
    clipboard_saved: Option<Option<String>>,

    subscribers: Vec<(u64, Sink)>,
    jobs: VecDeque<Job>,
    timers: Vec<(Instant, Timer)>,
}

impl Agent {
    pub fn new(
        config: Config,
        deps: Deps,
        rx: Receiver<Event>,
        tx: Sender<Event>,
        paused: bool,
    ) -> Self {
        let settings = (config.settings)();
        Agent {
            config,
            deps,
            rx,
            tx,
            exit: None,
            engine: KeystrokeEngine::default(),
            paused,
            typing_generation: 0,
            form_generation: 0,
            exclusions: AppExclusions::default(),
            templates: HashMap::new(),
            sources: HashMap::new(),
            variables: HashMap::new(),
            settings,
            apps: Vec::new(),
            inputd_connected: false,
            inputd_unavailable: false,
            session_active: false,
            typing_failed: false,
            outstanding: 0,
            multiline_blocked: false,
            last_status: None,
            generation: 0,
            integrity_checked: false,
            last_stamp: None,
            reloading: false,
            reload_pending: false,
            reload_waiters: Vec::new(),
            next_reload_waiters: Vec::new(),
            pending_form: PendingForm::new(),
            form_targets: FormInputTargets::new(),
            focus_waits: HashMap::new(),
            clipboard_saved: None,
            subscribers: Vec::new(),
            jobs: VecDeque::new(),
            timers: Vec::new(),
        }
    }

    pub fn snippet_count(&self) -> usize {
        self.engine.index().count()
    }

    pub fn status(&self) -> AgentStatus {
        AgentStatus {
            pid: std::process::id() as i32,
            running: true,
            paused: self.paused,
            input_monitoring_denied: self.inputd_unavailable,
            post_event_denied: self.typing_failed,
            crash_loop: false,
            secure_input_active: false,
            multiline_blocked: self.multiline_blocked,
        }
    }

    /// Writes the status file and tells subscribers, when it changed.
    pub fn publish_status(&mut self) {
        let s = self.status();
        if self.last_status == Some(s) {
            return;
        }
        self.last_status = Some(s);
        if !s.publish(&self.config.state_file) {
            log::warn!("can't write {}", self.config.state_file.display());
        }
        self.push_event(&Reply::StatusChanged { status: s });
    }

    fn push_event(&mut self, event: &Reply) {
        self.subscribers.retain_mut(|(_, sink)| sink(event).is_ok());
    }

    // MARK: loop

    /// Runs until shutdown; returns the exit code.
    pub fn run(&mut self) -> i32 {
        loop {
            if let Some(code) = self.exit {
                return code;
            }
            match self.rx.try_recv() {
                Ok(ev) => {
                    self.handle(ev);
                    continue;
                }
                Err(TryRecvError::Disconnected) => return 0,
                Err(TryRecvError::Empty) => {}
            }
            // Caught up with every queued event: act on one match.
            if let Some(job) = self.jobs.pop_front() {
                self.run_job(job);
                continue;
            }
            if self.fire_due_timer() {
                continue;
            }
            let ev = match self.timers.iter().map(|t| t.0).min() {
                Some(deadline) => {
                    match self
                        .rx
                        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                    {
                        Ok(ev) => ev,
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => return 0,
                    }
                }
                None => match self.rx.recv() {
                    Ok(ev) => ev,
                    Err(_) => return 0,
                },
            };
            self.handle(ev);
        }
    }

    /// Handles every event already queued (keys typed after a match, so the rejection check sees them).
    fn catch_up(&mut self) {
        while self.exit.is_none() {
            match self.rx.try_recv() {
                Ok(ev) => self.handle(ev),
                Err(_) => return,
            }
        }
    }

    fn schedule(&mut self, after: Duration, timer: Timer) {
        self.timers.retain(|(_, t)| *t != timer);
        self.timers.push((Instant::now() + after, timer));
    }

    fn schedule_at(&mut self, at: Instant, timer: Timer) {
        self.timers.retain(|(_, t)| *t != timer);
        self.timers.push((at, timer));
    }

    fn fire_due_timer(&mut self) -> bool {
        let now = Instant::now();
        let Some(i) = self
            .timers
            .iter()
            .enumerate()
            .filter(|(_, (at, _))| *at <= now)
            .min_by_key(|(_, (at, _))| *at)
            .map(|(i, _)| i)
        else {
            return false;
        };
        let (_, timer) = self.timers.swap_remove(i);
        match timer {
            Timer::StoreDebounce => self.request_reload(),
            Timer::ConfigDebounce => self.reload_config(),
            Timer::FocusCheck(id, step) => self.check_focus(&id, step),
            Timer::AppWait(id) => self.app_wait_expired(&id),
            Timer::ClipboardRestore => self.restore_clipboard(),
        }
        true
    }

    pub fn handle(&mut self, ev: Event) {
        match ev {
            Event::InputdConnected => {
                self.inputd_connected = true;
                self.inputd_unavailable = false;
                self.typing_failed = false;
                self.session_active = false; // inputd says Active/Inactive right after the hello
                self.outstanding = 0;
                self.reset_context();
                log::info!("connected to keyloom-inputd");
                self.publish_status();
            }
            Event::InputdDisconnected => {
                if self.inputd_connected {
                    log::warn!("keyloom-inputd connection lost");
                }
                self.inputd_connected = false;
                self.inputd_unavailable = true;
                self.session_active = false;
                self.outstanding = 0;
                self.reset_context();
                self.restore_clipboard();
                self.publish_status();
            }
            Event::Inputd(m) => self.inputd_message(m),
            Event::Command { request, reply } => self.command(request, reply),
            Event::Subscribe { conn, mut sink } => {
                self.timers.retain(|(_, t)| !matches!(t, Timer::AppWait(_)));
                let now = monotonic_ns();
                let form = self.pending_form.pending(now).map(|j| j.request.clone());
                let ok = sink(&Reply::StatusChanged {
                    status: self.status(),
                })
                .is_ok()
                    && form.is_none_or(|request| sink(&Reply::PresentForm { request }).is_ok());
                if ok {
                    self.subscribers.push((conn, sink));
                }
            }
            Event::Unsubscribe { conn } => self.subscribers.retain(|(c, _)| *c != conn),
            Event::StoreChanged => self.schedule(DEBOUNCE, Timer::StoreDebounce),
            Event::ConfigChanged => self.schedule(DEBOUNCE, Timer::ConfigDebounce),
            Event::Reloaded { result, stamp, ms } => self.reloaded(result, stamp, ms),
            Event::Shutdown => {
                log::info!("shutting down on signal");
                self.exit = Some(0);
            }
            Event::InputdGaveUp(reason) => {
                log::error!(
                    "keyloom-inputd: {reason}; giving up (is keyloom-inputd installed and running?)"
                );
                self.exit = Some(crate::inputd_client::EXIT_NO_INPUTD);
            }
        }
    }

    /// Caret or focus may have moved, keys were missed, or the layout changed: drop what was typed and invalidate
    /// pending results.
    fn reset_context(&mut self) {
        self.deps.keyboard.reset();
        self.engine.reset();
        self.typing_generation = self.typing_generation.wrapping_add(1);
        self.form_generation = self.form_generation.wrapping_add(1);
    }

    fn inputd_message(&mut self, m: ServerMessage) {
        match m {
            ServerMessage::Key { code, value, .. } => {
                if self.session_active {
                    self.key(code, value);
                }
            }
            ServerMessage::Active => {
                self.session_active = true;
                self.reset_context();
                self.publish_status();
            }
            ServerMessage::Inactive => {
                self.session_active = false;
                self.reset_context();
                self.publish_status();
            }
            ServerMessage::DevicesChanged => self.reset_context(),
            ServerMessage::Typed => {
                self.outstanding = self.outstanding.saturating_sub(1);
                if self.typing_failed {
                    self.typing_failed = false;
                    self.publish_status();
                }
                if self.outstanding == 0 && self.clipboard_saved.is_some() {
                    self.schedule(CLIPBOARD_RESTORE_DELAY, Timer::ClipboardRestore);
                }
            }
            ServerMessage::Error(e) => {
                self.outstanding = self.outstanding.saturating_sub(1);
                self.engine.reset();
                log::warn!("keyloom-inputd didn't type: {e}"); // inputd's own message: never content
                if e.starts_with("typing failed") && !self.typing_failed {
                    self.typing_failed = true;
                    self.publish_status();
                }
                if self.outstanding == 0 && self.clipboard_saved.is_some() {
                    self.schedule(CLIPBOARD_RESTORE_DELAY, Timer::ClipboardRestore);
                }
            }
            ServerMessage::Hello { .. } | ServerMessage::Pong => {}
        }
    }

    // MARK: focus

    fn intern(&mut self, app_id: String) -> i64 {
        match self.apps.iter().position(|a| *a == app_id) {
            Some(i) => i as i64 + 1,
            None => {
                self.apps.push(app_id);
                self.apps.len() as i64
            }
        }
    }

    /// The focused app as a small id; 0 = unknown.
    fn focus_id(&mut self) -> i64 {
        match self.deps.focus.focused() {
            Some(app) if !app.app_id.is_empty() => self.intern(app.app_id),
            _ => 0,
        }
    }

    fn app_id(&self, id: i64) -> Option<&str> {
        usize::try_from(id - 1)
            .ok()
            .and_then(|i| self.apps.get(i))
            .map(String::as_str)
    }

    fn front_pid(&mut self) -> Option<i32> {
        let id = self.focus_id();
        (id != 0).then_some(id as i32)
    }

    fn focus_unknown(&self) -> bool {
        self.deps.focus.backend() == FocusBackend::Unknown
    }

    // MARK: keys (handleKeyDown)

    fn key(&mut self, code: u16, value: inputd::KeyValue) {
        let Some(press) = self.deps.keyboard.feed(code, value) else {
            return; // releases only update the layout's state
        };
        // Modifiers and locks on their own: macOS reports them as flagsChanged, which never reaches the matcher.
        if KeyEffect::classify(code, 0, "") == KeyEffect::Ignore {
            return;
        }
        // The pause shortcut is the agent's, never text: swallowed (repeats too), toggled once per press.
        let chord = self.settings.pause_shortcut.as_ref();
        if chord.is_some_and(|c| c.matches(press.flags, &press.key)) {
            if value == inputd::KeyValue::Down {
                self.set_paused(!self.paused);
            }
            return;
        }
        // Typed while our own steps were still going out: the key sits between them in the field, not after the
        // expansion. Reset, or a later match would erase the wrong characters.
        if self.outstanding > 0 {
            self.engine.reset();
        }
        self.typing_generation = self.typing_generation.wrapping_add(1);
        let target = self.focus_id();
        self.note_form_input(target);
        if self.paused {
            return; // nothing is matched or buffered while paused; resume starts from an empty buffer
        }
        self.engine.target(target);
        let apps = &self.apps;
        let excluded = self.exclusions.is_excluded(target, |id| {
            usize::try_from(id - 1)
                .ok()
                .and_then(|i| apps.get(i))
                .cloned()
        });
        if excluded {
            self.engine.reset();
            return;
        }
        let Some(hit) = self.engine.key(code, press.flags, &press.text) else {
            return;
        };
        let front = (target != 0).then_some(target as i32);
        let matched = InsertionContext::new(
            self.typing_generation,
            InsertionContext::focus_pid(target, front),
            self.engine.index().body(&hit.shortcut),
        );
        if !hit.is_template {
            self.jobs.push_back(Job::Plain {
                hit,
                matched,
                target,
            });
            return;
        }
        let Some(template) = self.templates.get(&hit.shortcut).cloned() else {
            return;
        };
        if template.is_interactive() {
            self.open_form(template, hit, target);
        } else {
            self.jobs.push_back(Job::Template {
                hit,
                template,
                matched,
                target,
            });
        }
    }

    fn current_context(&mut self, shortcut: &str) -> InsertionContext {
        let front = self.front_pid();
        InsertionContext::new(
            self.typing_generation,
            front,
            self.engine.index().body(shortcut),
        )
    }

    fn rejection(&mut self, matched: &InsertionContext, shortcut: &str) -> Option<&'static str> {
        let now = self.current_context(shortcut);
        matched
            .rejection(&now, self.paused, false)
            .map(|r| r.as_str())
    }

    fn run_job(&mut self, job: Job) {
        match job {
            Job::Plain {
                hit,
                matched,
                target,
            } => {
                if let Some(reason) = self.rejection(&matched, &hit.shortcut) {
                    log::info!("plain expansion dropped: {reason}");
                    return;
                }
                let text = format!("{}{}", hit.expansion, hit.trailing);
                self.expand(hit.delete_count, &text, 0, target);
            }
            Job::Template {
                hit,
                template,
                matched,
                target,
            } => self.expand_template(hit, &template, matched, target),
        }
    }

    /// Templates, as one transaction: evaluate (counters reserved in a still-open transaction) → verify the context
    /// → commit → verify again → type. A failed first check rolls the counters back and erases nothing; committing
    /// before typing means every number that can reach the screen is durable first (a gap is possible, a duplicate
    /// never).
    fn expand_template(
        &mut self,
        hit: Match,
        template: &CompiledTemplate,
        matched: InsertionContext,
        target: i64,
    ) {
        let (result, store) = self.evaluate(template, &hit.shortcut, HashMap::new());
        let mut tx = store.map(StoreTx);
        self.catch_up();
        if self.exit.is_some() {
            counter::discard(tx_ref(&mut tx));
            return;
        }
        if let Some(reason) = self.rejection(&matched, &hit.shortcut) {
            counter::discard(tx_ref(&mut tx)); // nothing exposed: no gap
            log::info!("template expansion dropped before commit: {reason}");
            return;
        }
        let out = match result {
            Ok(o) => o,
            Err(_) => {
                // evaluate already rolled back; the message can quote clipboard or field text (S10-04): not logged.
                log::error!("template expansion failed");
                return;
            }
        };
        let text = format!("{}{}", out.text, hit.trailing);
        // Refused before the counter commit, so a blocked expansion leaves no counter gap.
        if self.blocked_in_terminal(&text, target) {
            counter::discard(tx_ref(&mut tx));
            return;
        }
        if tx.is_some() {
            if !counter::commit(tx_ref(&mut tx)) {
                log::error!("counter commit failed; template expansion dropped");
                return;
            }
            self.catch_up();
            if self.exit.is_some() {
                return;
            }
            if let Some(reason) = self.rejection(&matched, &hit.shortcut) {
                log::info!("template expansion dropped after commit (counter gap): {reason}");
                return;
            }
        }
        let left = out
            .cursor_from_end
            .map_or(0, |c| c + text::count(&hit.trailing));
        self.expand(hit.delete_count, &text, left, target);
    }

    /// One evaluation with real dependencies. Counters are reserved in one short transaction (200 ms busy timeout).
    /// On success the store is returned with the transaction still open: the caller commits before exposing any
    /// value, or rolls back. On failure it is rolled back here. The clipboard is read only if the template asks.
    fn evaluate(
        &self,
        template: &CompiledTemplate,
        shortcut: &str,
        field_values: HashMap<String, TemplateFieldValue>,
    ) -> (Result<TemplateOutput, TemplateError>, Option<SnippetStore>) {
        let store: std::cell::RefCell<Option<SnippetStore>> = Default::default();
        let db = &self.config.db_path;
        let clipboard = self.deps.clipboard.as_deref();
        let sources = &self.sources;
        let context = TemplateContext {
            variables: self.variables.clone(),
            field_values,
            clipboard: Box::new(move || {
                clipboard
                    .and_then(|c| c.get())
                    .filter(|t| t.len() <= CLIPBOARD_BYTE_LIMIT)
            }),
            snippet: Box::new(move |s| sources.get(s).cloned()),
            counter: Box::new(|name| {
                let mut slot = store.borrow_mut();
                if slot.is_none() {
                    let opened = SnippetStore::open_with(
                        db,
                        StoreOptions {
                            mode: OpenMode::ReadWrite,
                            check_integrity: false,
                            busy_timeout_ms: COUNTER_BUSY_TIMEOUT_MS,
                            coordinated: true,
                        },
                    )
                    .map_err(|e| TemplateError::new(e.to_string()))?;
                    opened
                        .begin_transaction()
                        .map_err(|e| TemplateError::new(e.to_string()))?;
                    *slot = Some(opened);
                }
                slot.as_ref()
                    .map(|s| s.reserve_counter(name))
                    .unwrap_or_else(|| Ok(0))
                    .map_err(|e| TemplateError::new(e.to_string()))
            }),
            ..Default::default()
        };
        let result = TemplateEngine::evaluate(
            template,
            Some(shortcut),
            &context,
            MissingFieldBehavior::Fail,
        );
        drop(context);
        let store = store.into_inner();
        match result {
            Ok(out) => (Ok(out), store),
            Err(e) => {
                if let Some(mut s) = store {
                    s.rollback();
                    s.close();
                }
                (Err(e), None)
            }
        }
    }

    // MARK: insertion

    /// TerminalSafety, checked before anything is erased: text with a line break or another control character is
    /// refused in a terminal, with the published flag (the app explains it). `target` 0 falls back to the focus now.
    fn blocked_in_terminal(&mut self, text: &str, target: i64) -> bool {
        if !terminal::has_command_character(text) {
            return false; // single-line text (almost every expansion) costs one scan and no lookup
        }
        let target = if target > 0 { target } else { self.focus_id() };
        if !terminal::blocks(
            text,
            self.app_id(target),
            &self.settings.additional_terminals,
        ) {
            return false;
        }
        self.engine.reset();
        // Never log the shortcut or body. (macOS also plays the alert sound; Linux has no portable one.)
        log::warn!(
            "expansion with a line break or control character not typed: the target is a terminal"
        );
        if !self.multiline_blocked {
            self.multiline_blocked = true;
            self.publish_status();
        }
        true
    }

    /// Erase `deleting` characters, insert `text`, then press Left `cursor_left` times. Returns whether it was typed.
    fn expand(&mut self, deleting: usize, text: &str, cursor_left: usize, target: i64) -> bool {
        if self.blocked_in_terminal(text, target) {
            return false;
        }
        if !(self.inputd_connected && self.session_active) {
            log::info!("match detected; keyloom-inputd unavailable, expansion skipped");
            return false;
        }
        let terminal = self
            .app_id(target)
            .is_some_and(|a| terminal::is_terminal(a, &self.settings.additional_terminals));
        let held = self.deps.keyboard.held_modifiers();
        let paste = self.deps.clipboard.is_some();
        let Ok(actions) = typing::plan(
            self.deps.keyboard.as_mut(),
            deleting,
            text,
            cursor_left,
            &held,
            terminal,
            paste,
        ) else {
            self.engine.reset();
            log::error!(
                "expansion skipped: the text can't be typed with this layout; nothing was erased"
            );
            return false;
        };
        for action in actions {
            let sent = match action {
                Action::Type(steps) if steps.is_empty() => Ok(()),
                Action::Type(steps) => self.send_steps(steps),
                Action::Paste(text) => self.paste(&text, terminal),
            };
            if let Err(e) = sent {
                self.engine.reset();
                log::error!("expansion interrupted: {e}");
                return false;
            }
        }
        log::debug!("expansion performed"); // never log shortcut or body
        if self.multiline_blocked {
            self.multiline_blocked = false;
            self.publish_status();
        }
        true
    }

    fn send_steps(&mut self, steps: Vec<inputd::Step>) -> io::Result<()> {
        self.deps.inputd.send(&inputd::Request::Type {
            steps,
            delay_us: TYPE_DELAY_US,
        })?;
        self.outstanding += 1;
        Ok(())
    }

    /// The paste path: save the clipboard (only the first of overlapping pastes saves: that is the user's), set the
    /// text, send the paste chord; the clipboard is restored `CLIPBOARD_RESTORE_DELAY` after the keys were typed.
    fn paste(&mut self, text: &str, terminal: bool) -> io::Result<()> {
        let Some(clipboard) = self.deps.clipboard.as_deref() else {
            return Err(io::Error::other("no clipboard tool"));
        };
        if self.clipboard_saved.is_none() {
            self.clipboard_saved = Some(clipboard.get());
        }
        self.timers.retain(|(_, t)| *t != Timer::ClipboardRestore);
        clipboard.set(text)?;
        let chord = typing::paste_chord(self.deps.keyboard.as_mut(), terminal);
        self.send_steps(chord)
    }

    fn restore_clipboard(&mut self) {
        self.timers.retain(|(_, t)| *t != Timer::ClipboardRestore);
        let Some(saved) = self.clipboard_saved.take() else {
            return;
        };
        if let Some(c) = self.deps.clipboard.as_deref() {
            // Nothing was saved (empty, or not text): clear rather than leave the expansion on the clipboard.
            if let Err(e) = c.set(saved.as_deref().unwrap_or("")) {
                log::warn!("couldn't restore the clipboard: {e}");
            }
        }
    }

    // MARK: forms (Forms.swift)

    fn note_form_input(&mut self, target: i64) {
        // Unknown focus (GNOME Wayland): keys typed into the form can't be told from keys typed into the original app,
        // and counting them would make every form "context lost"; the form takes focus, so they are skipped.
        if self.focus_unknown() {
            return;
        }
        if self.form_targets.counts_input(target, monotonic_ns) {
            self.form_generation = self.form_generation.wrapping_add(1);
        }
    }

    /// A match of an interactive template: nothing is erased, the shortcut stays typed while the form is open. A new
    /// match replaces an older waiting request (only one form at a time; the old id then answers `unknownRequest`).
    fn open_form(&mut self, template: Arc<CompiledTemplate>, hit: Match, target: i64) {
        let Ok(fields) = serde_json::to_value(&template.fields) else {
            return;
        };
        let now = keyloom_core::model::now();
        let id = uuid::Uuid::new_v4().hyphenated().to_string().to_uppercase();
        let request = FormRequest {
            id: id.clone(),
            shortcut: hit.shortcut.clone(),
            title: hit.shortcut.clone(),
            template_source: hit.expansion.clone(),
            fields,
            created_at: now,
            expires_at: now + chrono::Duration::seconds(FORM_TIMEOUT.as_secs() as i64),
        };
        if request.encoded().is_err() {
            log::error!("form request too large; not shown");
            return;
        }
        let opened = monotonic_ns();
        let timeout = FORM_TIMEOUT.as_nanos() as u64;
        self.pending_form.open(
            &id,
            FormJob {
                template,
                hit,
                target,
                generation: self.form_generation,
                request: request.clone(),
            },
            opened,
            timeout,
        );
        self.form_targets
            .opened(target, opened.wrapping_add(timeout));
        if self.subscribers.is_empty() {
            // Activation starts the app if needed and raises it otherwise; it subscribes and gets the form.
            self.deps.activator.activate();
            self.schedule(APP_ACTIVATION_TIMEOUT, Timer::AppWait(id));
        } else {
            self.push_event(&Reply::PresentForm { request });
        }
        log::info!("form request opened");
    }

    fn app_wait_expired(&mut self, id: &str) {
        if !self.subscribers.is_empty() {
            return;
        }
        if self.pending_form.cancel(id, monotonic_ns()) {
            self.form_targets.closed();
            log::warn!("Keyloom didn't connect within 5 s; form request dropped");
        }
    }

    fn cancel_form(&mut self, id: &str) -> bool {
        let cancelled = self.pending_form.cancel(id, monotonic_ns());
        if cancelled {
            self.form_targets.closed();
        }
        cancelled
    }

    /// submit → claim (duplicates rejected from here on) → decode + validate (invalid: request reopens) → evaluate →
    /// commit any counters at once (the text is exposed either way) → wait (bounded) for focus to return → verify →
    /// type, or reply `contextLost` with the committed text. A failed commit replies `failed` with no text.
    fn submit_form(&mut self, id: &str, values: serde_json::Value, reply: Sender<Reply>) {
        let result = |outcome, message: Option<String>, text: Option<String>| Reply::FormResult {
            outcome,
            message,
            text,
        };
        let size = serde_json::to_vec(&values).map_or(usize::MAX, |v| v.len());
        if size > MAX_PAYLOAD_BYTES {
            let _ = reply.send(result(
                FormOutcome::Invalid,
                Some("the form values are too large".into()),
                None,
            ));
            return;
        }
        let Some(job) = self.pending_form.claim(id, monotonic_ns()) else {
            let _ = reply.send(result(FormOutcome::UnknownRequest, None, None));
            return;
        };
        let Ok(field_values) =
            serde_json::from_value::<HashMap<String, TemplateFieldValue>>(values)
        else {
            self.pending_form.reopen(id);
            let _ = reply.send(result(
                FormOutcome::Invalid,
                Some("the form values could not be read".into()),
                None,
            ));
            return;
        };
        let errors = TemplateEngine::validate_fields(&field_values, &job.template);
        if let Some(field) = job
            .template
            .fields
            .iter()
            .find(|f| errors.contains_key(&f.name))
        {
            self.pending_form.reopen(id);
            let message = format!(
                "{}: {}",
                field.label.as_deref().unwrap_or(&field.name),
                errors[&field.name]
            );
            let _ = reply.send(result(FormOutcome::Invalid, Some(message), None));
            return;
        }
        self.form_targets.submitted(job.target);
        let (evaluated, store) = self.evaluate(&job.template, &job.hit.shortcut, field_values);
        let mut tx = store.map(StoreTx);
        let settled = FormCompletion::<TemplateOutput>::settle(evaluated, tx_ref(&mut tx), |e| {
            e.message.clone()
        });
        match settled {
            Err(failure) => {
                log::error!("form expansion failed"); // the message goes to the app only: it can quote field text
                self.finish_form(
                    &job,
                    &reply,
                    FormOutcome::Failed,
                    Some(failure.message),
                    None,
                );
            }
            Ok(out) => {
                let id = job.request.id.clone();
                self.focus_waits.insert(
                    id.clone(),
                    FocusWait {
                        job,
                        out,
                        reply,
                        start: Instant::now(),
                    },
                );
                // As a timer, so events already queued are handled before the first check.
                self.schedule(Duration::ZERO, Timer::FocusCheck(id, 0));
            }
        }
    }

    fn finish_form(
        &mut self,
        job: &FormJob,
        reply: &Sender<Reply>,
        outcome: FormOutcome,
        message: Option<String>,
        text: Option<String>,
    ) {
        self.pending_form.finish(&job.request.id);
        let pending = self.pending_form.pending(monotonic_ns()).is_some();
        self.form_targets.finished(job.target, pending);
        let _ = reply.send(Reply::FormResult {
            outcome,
            message,
            text,
        });
    }

    /// One-shot checks at `FOCUS_CHECKS`, stopping at the first success: nothing is scheduled while idle.
    fn check_focus(&mut self, id: &str, step: usize) {
        let Some((target, start)) = self.focus_waits.get(id).map(|w| (w.job.target, w.start))
        else {
            return;
        };
        if self.focus_unknown() {
            if step == 0 {
                self.schedule_at(
                    start + UNKNOWN_FOCUS_SETTLE,
                    Timer::FocusCheck(id.into(), 1),
                );
            } else {
                self.deliver_form(id);
            }
            return;
        }
        if target == 0 || self.focus_id() == target || step + 1 == FOCUS_CHECKS.len() {
            self.deliver_form(id);
        } else {
            let at = start + Duration::from_secs_f64(FOCUS_CHECKS[step + 1]);
            self.schedule_at(at, Timer::FocusCheck(id.into(), step + 1));
        }
    }

    fn deliver_form(&mut self, id: &str) {
        let Some(w) = self.focus_waits.remove(id) else {
            return;
        };
        let reason = self.form_rejection(&w.job);
        match FormCompletion::deliver(w.out, reason) {
            FormCompletion::Inserted(out) => {
                let left = out
                    .cursor_from_end
                    .map_or(0, |c| c + text::count(&w.job.hit.trailing));
                let text = format!("{}{}", out.text, w.job.hit.trailing);
                if self.expand(w.job.hit.delete_count, &text, left, w.job.target) {
                    log::info!("form expansion inserted");
                    self.finish_form(&w.job, &w.reply, FormOutcome::Inserted, None, None);
                } else {
                    // Refused in a terminal or inputd unavailable: nothing erased, so offer the text for pasting.
                    log::info!("form expansion not typed, offered for copying");
                    self.finish_form(
                        &w.job,
                        &w.reply,
                        FormOutcome::ContextLost,
                        None,
                        Some(out.text),
                    );
                }
            }
            FormCompletion::ContextLost(out) => {
                log::info!(
                    "form expansion not inserted, offered for copying (counters committed): {}",
                    reason.unwrap_or_default()
                );
                self.finish_form(
                    &w.job,
                    &w.reply,
                    FormOutcome::ContextLost,
                    None,
                    Some(out.text),
                );
            }
            FormCompletion::Failed(message) => {
                self.finish_form(&w.job, &w.reply, FormOutcome::Failed, Some(message), None);
            }
        }
    }

    /// Why the result must not be typed now, or None. Same checks as other templates, with `form_generation` for the
    /// typing generation and the original target (required here: the form itself took focus).
    fn form_rejection(&mut self, job: &FormJob) -> Option<&'static str> {
        let unknown = self.focus_unknown();
        if job.target == 0 && !unknown {
            return Some("original app unknown");
        }
        let matched = InsertionContext::new(
            job.generation,
            (job.target != 0).then_some(job.target as i32),
            Some(&job.hit.expansion),
        );
        let front = if unknown { None } else { self.front_pid() };
        let now = InsertionContext::new(
            self.form_generation,
            front,
            self.engine.index().body(&job.hit.shortcut),
        );
        matched
            .rejection(&now, self.paused, false)
            .map(|r| r.as_str())
    }

    // MARK: commands

    fn command(&mut self, request: Request, reply: Sender<Reply>) {
        let answer = match request {
            Request::Hello { .. } => Reply::Hello {
                version: PROTOCOL_VERSION,
                agent_version: self.config.agent_version.clone(),
            },
            Request::Status => Reply::Status(self.status_reply()),
            Request::Pause => {
                self.set_paused(true);
                Reply::Paused {
                    paused: self.paused,
                }
            }
            Request::Resume => {
                self.set_paused(false);
                Reply::Paused {
                    paused: self.paused,
                }
            }
            Request::Reload => {
                self.next_reload_waiters.push(reply);
                if self.reloading {
                    self.reload_pending = true;
                } else {
                    self.request_reload();
                }
                return;
            }
            Request::Shutdown => {
                log::info!("shutting down on request");
                self.exit = Some(0);
                Reply::Ok
            }
            // Handled by the connection (it owns the sink); a stray one here is harmless.
            Request::Subscribe => Reply::Ok,
            Request::PendingForm => Reply::Form {
                request: self
                    .pending_form
                    .pending(monotonic_ns())
                    .map(|j| j.request.clone()),
            },
            Request::SubmitForm { id, values } => {
                self.submit_form(&id, values, reply);
                return;
            }
            Request::CancelForm { id } => Reply::Cancelled {
                cancelled: self.cancel_form(&id),
            },
        };
        let _ = reply.send(answer);
    }

    pub fn status_reply(&self) -> StatusReply {
        let listen = self.inputd_connected && self.session_active;
        StatusReply {
            snippet_count: self.snippet_count(),
            generation: self.generation,
            listen,
            post: listen && !self.typing_failed,
            paused: self.paused,
            agent_version: self.config.agent_version.clone(),
            agent_status: self.status(),
            layout: self.deps.keyboard.layout_name(),
            layout_source: self.deps.layout_source.clone(),
            focus_backend: match self.deps.focus.backend() {
                FocusBackend::X11 => "x11",
                FocusBackend::Wlroots => "wlroots",
                FocusBackend::Kde => "kde",
                FocusBackend::Unknown => "unknown",
            }
            .into(),
            paste_available: self.deps.clipboard.is_some(),
        }
    }

    /// Persisted (`agent-paused`), so a restart keeps the user's choice.
    fn set_paused(&mut self, value: bool) {
        if value == self.paused {
            return;
        }
        self.paused = value;
        if value {
            AgentStateFile::write(&self.config.paused_file, b"");
        } else {
            AgentStateFile::remove(&self.config.paused_file);
        }
        self.engine.reset();
        log::info!("expansion {}", if value { "paused" } else { "resumed" });
        self.publish_status();
    }

    // MARK: reload

    /// Initial load, synchronous so the agent expands as soon as keys arrive. A failure leaves an empty index; a later
    /// reload recovers without a restart.
    pub fn initial_load(&mut self) {
        let start = Instant::now();
        self.last_stamp = SnippetStore::file_stamp(&self.config.db_path);
        match snapshot::load(&self.config.db_path, OpenMode::ReadWrite, true) {
            Ok(s) => {
                self.integrity_checked = true;
                self.install(s, start.elapsed().as_secs_f64() * 1e3);
            }
            Err(e) => {
                if e.is_transient() {
                    self.last_stamp = None; // a CLI restore/repair: the next reload retries
                }
                log::error!("initial snippet load failed, starting with no snippets: {e}");
            }
        }
    }

    /// Coalesced: at most one reload running and one pending, however many notifications arrive.
    fn request_reload(&mut self) {
        if self.reloading {
            self.reload_pending = true;
            return;
        }
        self.reloading = true;
        self.reload_waiters = std::mem::take(&mut self.next_reload_waiters);
        let (db, last, check, tx) = (
            self.config.db_path.clone(),
            self.last_stamp,
            !self.integrity_checked,
            self.tx.clone(),
        );
        let spawned = std::thread::Builder::new()
            .name("reload".into())
            .spawn(move || {
                let start = Instant::now();
                // Notifications are unauthenticated: skip the read when the file is unchanged, so a flood costs one
                // stat per coalesced batch. The stamp is taken before reading, so a racing write reloads again.
                let stamp = SnippetStore::file_stamp(&db);
                let result = (stamp.is_none() || stamp != last)
                    .then(|| snapshot::load(&db, OpenMode::ReadWrite, check).map(Box::new));
                let ms = start.elapsed().as_secs_f64() * 1e3;
                let _ = tx.send(Event::Reloaded { result, stamp, ms });
            });
        if let Err(e) = spawned {
            log::error!("can't start a reload: {e}");
            self.reloading = false;
        }
    }

    fn reloaded(
        &mut self,
        result: Option<Result<Box<Snapshot>, StoreError>>,
        stamp: Option<FileStamp>,
        ms: f64,
    ) {
        self.reloading = false;
        // Also after a failure, so an unchanged corrupt file isn't re-read on every notification; but not after a
        // transient one (a restore/repair holding the maintenance lock), so the next reload reads it again.
        self.last_stamp = match &result {
            Some(Err(e)) if e.is_transient() => None,
            _ => stamp,
        };
        match result {
            None => self.generation += 1, // unchanged: nothing read, nothing swapped
            Some(Ok(s)) => {
                self.integrity_checked = true;
                self.install(*s, ms);
            }
            Some(Err(e)) => {
                log::error!(
                    "reload failed, keeping last index ({} snippet(s)): {e}",
                    self.snippet_count()
                );
            }
        }
        let answer = Reply::Reloaded {
            generation: self.generation,
            snippet_count: self.snippet_count(),
        };
        for w in self.reload_waiters.drain(..) {
            let _ = w.send(answer.clone());
        }
        if self.reload_pending || !self.next_reload_waiters.is_empty() {
            self.reload_pending = false;
            self.request_reload();
        }
    }

    /// Swaps in a new index. The typed characters stay, so a reload never drops a half-typed shortcut.
    fn install(&mut self, s: Snapshot, ms: f64) {
        let rejected = s.index.rejected.len();
        self.engine.install(s.index);
        self.templates = s.templates;
        self.sources = s.sources;
        self.variables = s.variables;
        self.exclusions.set_excluded_ids(s.excluded);
        self.generation += 1;
        if rejected > 0 {
            log::error!("index skipped {rejected} invalid entries");
        }
        log::info!(
            "index #{} loaded: {} snippet(s) in {ms:.1} ms",
            self.generation,
            self.snippet_count()
        );
    }

    /// `settings.json` or a desktop layout source changed: reread the settings and detect the layout again. Like an
    /// input-source change on macOS, it drops what was typed.
    fn reload_config(&mut self) {
        self.settings = (self.config.settings)();
        if let Some((keyboard, source)) =
            (self.deps.relayout)(self.settings.keyboard_layout.as_deref())
        {
            let changed = keyboard.layout_name() != self.deps.keyboard.layout_name()
                || source != self.deps.layout_source;
            self.deps.keyboard = keyboard;
            self.deps.layout_source = source;
            if changed {
                log::info!(
                    "keyboard layout {} ({})",
                    self.deps.keyboard.layout_name(),
                    self.deps.layout_source
                );
            }
        }
        self.reset_context();
    }

    /// Paths the main loop needs after exit.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Tests without the run loop: handles queued events, runs matches and due timers until nothing is left.
    #[cfg(test)]
    pub fn drain(&mut self) {
        loop {
            self.catch_up();
            if let Some(job) = self.jobs.pop_front() {
                self.run_job(job);
            } else if !self.fire_due_timer() {
                return;
            }
        }
    }

    #[cfg(test)]
    pub fn has_timers(&self) -> bool {
        !self.timers.is_empty()
    }
}

#[cfg(test)]
#[path = "core_tests.rs"]
mod tests;
