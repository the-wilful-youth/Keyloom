//! The agent's logic with fakes: keyboard (US QWERTY), focus, clipboard, app activation, and keyloom-inputd as either
//! a recording link (direct tests) or a real socket pair through the inputd client (end-to-end).

use super::*;
use crate::inputd_client;
use crate::keyboard::fake::{self, FakeKeyboard};
use keyloom_core::{Snippet, Trigger};
use keyloom_input::FocusedApp;
use keyloom_ipc::agent::{AgentClient, FORM_SUBMIT_TIMEOUT};
use keyloom_ipc::inputd::{KeyValue, Step, VERSION, read_message, write_message};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, mpsc};

type Shared<T> = Arc<Mutex<T>>;

struct FakeFocus(Shared<Option<String>>, FocusBackend);

impl FocusProvider for FakeFocus {
    fn focused(&self) -> Option<FocusedApp> {
        self.0
            .lock()
            .unwrap()
            .clone()
            .map(|app_id| FocusedApp { app_id, pid: None })
    }
    fn backend(&self) -> FocusBackend {
        self.1
    }
}

#[derive(Default)]
struct Clip {
    content: Option<String>,
    sets: Vec<String>,
}

struct FakeClipboard(Shared<Clip>);

impl ClipboardAccess for FakeClipboard {
    fn get(&self) -> Option<String> {
        self.0.lock().unwrap().content.clone()
    }
    fn set(&self, text: &str) -> io::Result<()> {
        let mut c = self.0.lock().unwrap();
        c.content = Some(text.to_owned());
        c.sets.push(text.to_owned());
        Ok(())
    }
}

struct RecLink(Shared<Vec<inputd::Request>>);

impl InputdLink for RecLink {
    fn send(&self, request: &inputd::Request) -> io::Result<()> {
        self.0.lock().unwrap().push(request.clone());
        Ok(())
    }
}

struct Activations(Arc<AtomicUsize>);

impl AppActivator for Activations {
    fn activate(&self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

fn snippet(shortcut: &str, content: &str) -> Snippet {
    Snippet::new(format!("n {shortcut}"), shortcut, content)
}

fn template(shortcut: &str, content: &str) -> Snippet {
    let mut s = snippet(shortcut, content);
    s.is_template = true;
    s
}

/// Steps as readable text: ⌫ BackSpace, ← Left, [^v] Ctrl+v, [^V] Ctrl+Shift+v, characters otherwise.
fn decode(steps: &[Step]) -> String {
    let (mut shift, mut ctrl, mut out) = (false, false, String::new());
    for s in steps {
        match (s.code, s.down) {
            (42 | 54, d) => shift = d,
            (29 | 97, d) => ctrl = d,
            (_, false) => {}
            (14, true) => out.push('⌫'),
            (105, true) => out.push('←'),
            (code, true) => {
                let c = fake::char_for(code, shift).unwrap_or('?');
                if ctrl {
                    out.push_str(&format!("[^{c}]"));
                } else {
                    out.push(c);
                }
            }
        }
    }
    out
}

struct Parts {
    deps: Deps,
    focus: Shared<Option<String>>,
    clip: Shared<Clip>,
    activations: Arc<AtomicUsize>,
}

fn parts(inputd: Box<dyn InputdLink>, backend: FocusBackend, clipboard: bool) -> Parts {
    let focus = Arc::new(Mutex::new(Some("org.gnome.TextEditor".to_string())));
    let clip: Shared<Clip> = Default::default();
    let activations = Arc::new(AtomicUsize::new(0));
    let deps = Deps {
        keyboard: Box::new(FakeKeyboard::default()),
        layout_source: "default".into(),
        relayout: Box::new(|_| {
            Some((
                Box::new(FakeKeyboard::default()) as Box<dyn Keyboard>,
                "setting".into(),
            ))
        }),
        focus: Box::new(FakeFocus(focus.clone(), backend)),
        clipboard: clipboard
            .then(|| Box::new(FakeClipboard(clip.clone())) as Box<dyn ClipboardAccess>),
        inputd,
        activator: Box::new(Activations(activations.clone())),
    };
    Parts {
        deps,
        focus,
        clip,
        activations,
    }
}

fn store(dir: &tempfile::TempDir, snippets: &[Snippet]) -> PathBuf {
    let db = dir.path().join("keyloom.db");
    let s = SnippetStore::open(&db).unwrap();
    for sn in snippets {
        s.insert(sn).unwrap();
    }
    db
}

fn config(dir: &tempfile::TempDir, db: PathBuf, settings: Settings) -> Config {
    Config {
        db_path: db,
        state_file: dir.path().join("agent-state.json"),
        paused_file: dir.path().join("agent-paused"),
        agent_version: "test".into(),
        settings: Box::new(move || settings.clone()),
    }
}

/// Direct driving: events handled on the test thread, Type requests recorded and answered by hand.
struct Rig {
    agent: Agent,
    sent: Shared<Vec<inputd::Request>>,
    focus: Shared<Option<String>>,
    clip: Shared<Clip>,
    activations: Arc<AtomicUsize>,
    tx: Sender<Event>,
    db: PathBuf,
    dir: tempfile::TempDir,
}

impl Rig {
    fn new(snippets: &[Snippet]) -> Rig {
        Self::with(snippets, FocusBackend::Wlroots, true, Settings::default())
    }

    fn with(
        snippets: &[Snippet],
        backend: FocusBackend,
        clipboard: bool,
        settings: Settings,
    ) -> Rig {
        let dir = tempfile::tempdir().unwrap();
        let db = store(&dir, snippets);
        let sent: Shared<Vec<inputd::Request>> = Default::default();
        let p = parts(Box::new(RecLink(sent.clone())), backend, clipboard);
        let (tx, rx) = mpsc::channel();
        let mut agent = Agent::new(
            config(&dir, db.clone(), settings),
            p.deps,
            rx,
            tx.clone(),
            false,
        );
        agent.initial_load();
        agent.handle(Event::InputdConnected);
        agent.handle(Event::Inputd(ServerMessage::Active));
        Rig {
            agent,
            sent,
            focus: p.focus,
            clip: p.clip,
            activations: p.activations,
            tx,
            db,
            dir,
        }
    }

    fn key(&mut self, code: u16, value: KeyValue) {
        self.agent.handle(Event::Inputd(ServerMessage::Key {
            code,
            value,
            device: 0,
        }));
    }

    fn keys(&mut self, text: &str) {
        for (code, value) in fake::presses(text) {
            self.key(code, value);
        }
    }

    fn focus(&self, app: Option<&str>) {
        *self.focus.lock().unwrap() = app.map(str::to_owned);
    }

    /// Requests sent since the last call; each Type is answered with Typed.
    fn sent(&mut self) -> Vec<inputd::Request> {
        self.agent.drain();
        let sent: Vec<_> = std::mem::take(&mut *self.sent.lock().unwrap());
        for r in &sent {
            if matches!(r, inputd::Request::Type { .. }) {
                self.agent.handle(Event::Inputd(ServerMessage::Typed));
            }
        }
        sent
    }

    /// Everything typed since the last call, decoded.
    fn typed(&mut self) -> String {
        self.sent()
            .iter()
            .map(|r| match r {
                inputd::Request::Type { steps, .. } => decode(steps),
                other => panic!("unexpected {other:?}"),
            })
            .collect()
    }

    fn command(&mut self, request: Request) -> Reply {
        let (tx, rx) = mpsc::channel();
        self.agent.handle(Event::Command { request, reply: tx });
        self.agent.drain();
        rx.try_recv().expect("an answer")
    }
}

// MARK: plain expansions

#[test]
fn immediate_snippet_erases_the_shortcut_and_types_the_body() {
    let mut r = Rig::new(&[snippet("/sig", "Best, Ada")]);
    r.keys("/sig");
    assert_eq!(r.typed(), "⌫⌫⌫⌫Best, Ada");
    // The buffer was cleared: typing more doesn't re-trigger.
    r.keys("x");
    assert_eq!(r.typed(), "");
}

#[test]
fn delimiter_snippet_retypes_the_delimiter() {
    let mut s = snippet("brb", "be right back");
    s.trigger = Trigger::Delimiter;
    let mut r = Rig::new(&[s]);
    r.keys("brb");
    assert_eq!(r.typed(), "");
    r.keys(" ");
    assert_eq!(r.typed(), "⌫⌫⌫⌫be right back ");
    r.keys("xbrb.");
    assert_eq!(r.typed(), ""); // not at a word boundary
}

#[test]
fn shifted_characters_and_held_modifiers() {
    let mut r = Rig::new(&[snippet("/H", "Hi!")]);
    // Shift still held when the shortcut completes: released before typing, so it can't turn keys into capitals.
    r.keys("/");
    r.key(42, KeyValue::Down);
    r.key(35, KeyValue::Down); // H (Shift held)
    let sent = r.sent();
    let inputd::Request::Type { steps, .. } = &sent[0] else {
        panic!()
    };
    assert_eq!(
        steps[0],
        Step {
            code: 42,
            down: false
        }
    );
    assert_eq!(decode(steps), "⌫⌫Hi!");
}

#[test]
fn chords_backspace_and_reset_keys() {
    let mut r = Rig::new(&[snippet("/ok", "fine")]);
    r.keys("/oo");
    r.key(14, KeyValue::Down); // BackSpace
    r.key(14, KeyValue::Up);
    r.keys("k");
    assert_eq!(r.typed(), "⌫⌫⌫fine");
    // Ctrl+A in the middle resets.
    r.keys("/o");
    r.key(29, KeyValue::Down);
    r.keys("a");
    r.key(29, KeyValue::Up);
    r.keys("k");
    assert_eq!(r.typed(), "");
    // Arrow keys reset.
    r.keys("/o");
    r.key(105, KeyValue::Down);
    r.keys("k");
    assert_eq!(r.typed(), "");
    // Autorepeat counts as typing.
    r.keys("/o");
    r.key(37, KeyValue::Down);
    r.key(37, KeyValue::Repeat);
    assert_eq!(r.typed(), "");
}

#[test]
fn keys_typed_after_the_match_drop_it() {
    let mut r = Rig::new(&[snippet("/sig", "Best")]);
    r.keys("/sig");
    r.keys("x"); // before the agent caught up: the field changed
    assert_eq!(r.typed(), "");
}

#[test]
fn focus_change_before_insertion_drops_it_and_focus_change_resets_the_buffer() {
    let mut r = Rig::new(&[snippet("/sig", "Best")]);
    r.keys("/sig");
    r.focus(Some("firefox"));
    assert_eq!(r.typed(), "");
    // Half typed in one app, finished in another: no match.
    r.keys("/si");
    r.focus(Some("org.gnome.TextEditor"));
    r.keys("g");
    assert_eq!(r.typed(), "");
}

#[test]
fn unknown_focus_relies_on_the_typing_generation() {
    let mut r = Rig::with(
        &[snippet("/sig", "Best")],
        FocusBackend::Unknown,
        true,
        Settings::default(),
    );
    r.focus(None);
    r.keys("/sig");
    assert_eq!(r.typed(), "⌫⌫⌫⌫Best");
}

#[test]
fn paused_and_excluded_apps_expand_nothing() {
    let mut r = Rig::new(&[snippet("/sig", "Best")]);
    assert_eq!(r.command(Request::Pause), Reply::Paused { paused: true });
    assert!(AgentStateFile::exists(&r.dir.path().join("agent-paused")));
    r.keys("/sig");
    assert_eq!(r.typed(), "");
    assert!(r.agent.status().paused);
    assert_eq!(r.command(Request::Resume), Reply::Paused { paused: false });
    assert!(!r.dir.path().join("agent-paused").exists());
    // Keyloom's own window is always excluded.
    r.focus(Some(keyloom_core::paths::APP_ID));
    r.keys("/sig");
    assert_eq!(r.typed(), "");
    // So is a password manager from the default list.
    r.focus(Some("org.keepassxc.KeePassXC"));
    r.keys("/sig");
    assert_eq!(r.typed(), "");
    r.focus(Some("firefox"));
    r.keys("/sig");
    assert_eq!(r.typed(), "⌫⌫⌫⌫Best");
}

#[test]
fn the_pause_shortcut_toggles_expansion_and_publishes_status() {
    let settings = Settings {
        pause_shortcut: Chord::parse("<Control><Alt>p"),
        ..Settings::default()
    };
    let mut r = Rig::with(
        &[snippet("/sig", "Best")],
        FocusBackend::Wlroots,
        true,
        settings,
    );
    let (tx, rx) = mpsc::channel();
    r.agent.handle(Event::Subscribe {
        conn: 1,
        sink: Box::new(move |reply: &Reply| tx.send(reply.clone()).map_err(io::Error::other)),
    });
    let paused_events = |rx: &mpsc::Receiver<Reply>| -> Vec<bool> {
        rx.try_iter()
            .filter_map(|e| match e {
                Reply::StatusChanged { status } => Some(status.paused),
                _ => None,
            })
            .collect()
    };
    paused_events(&rx);
    // Ctrl+Alt+P, held long enough to repeat: one toggle.
    let chord = |r: &mut Rig, extra: &[u16]| {
        for &m in extra {
            r.key(m, KeyValue::Down);
        }
        r.key(25, KeyValue::Down);
        r.key(25, KeyValue::Repeat);
        r.key(25, KeyValue::Up);
        for &m in extra.iter().rev() {
            r.key(m, KeyValue::Up);
        }
    };
    r.keys("/si");
    chord(&mut r, &[29, 56]);
    assert!(r.agent.status().paused);
    assert!(AgentStateFile::exists(&r.dir.path().join("agent-paused")));
    assert_eq!(paused_events(&rx), [true]);
    r.keys("g/sig");
    assert_eq!(
        r.typed(),
        "",
        "nothing expands while paused, and the chord typed nothing"
    );
    chord(&mut r, &[29, 56]);
    assert!(!r.agent.status().paused);
    assert_eq!(paused_events(&rx), [false]);
    r.keys("/sig");
    assert_eq!(r.typed(), "⌫⌫⌫⌫Best");
    // Other modifiers on the same key aren't the chord: Ctrl+P, Ctrl+Alt+Shift+P.
    chord(&mut r, &[29]);
    chord(&mut r, &[29, 56, 42]);
    assert!(!r.agent.status().paused);
    assert_eq!(paused_events(&rx), Vec::<bool>::new());
    // The app changes the shortcut: the agent rereads settings.json and the old chord stops working.
    r.agent.config.settings = Box::new(Settings::default);
    r.agent.handle(Event::ConfigChanged);
    std::thread::sleep(DEBOUNCE + Duration::from_millis(20));
    r.agent.drain();
    chord(&mut r, &[29, 56]);
    assert!(!r.agent.status().paused);
}

#[test]
fn a_key_typed_while_our_steps_are_in_flight_resets_the_buffer() {
    let mut r = Rig::new(&[snippet("/a", "x"), snippet("/b", "y")]);
    r.keys("/a");
    r.agent.drain(); // Type sent, not yet answered
    r.keys("/b"); // lands between our steps
    r.agent.drain();
    let sent = std::mem::take(&mut *r.sent.lock().unwrap());
    assert_eq!(sent.len(), 1);
}

#[test]
fn inactive_session_and_disconnects_stop_expansion() {
    let mut r = Rig::new(&[snippet("/sig", "Best")]);
    r.agent.handle(Event::Inputd(ServerMessage::Inactive));
    r.keys("/sig");
    assert_eq!(r.typed(), "");
    r.agent.handle(Event::Inputd(ServerMessage::Active));
    r.keys("/si");
    r.agent.handle(Event::Inputd(ServerMessage::DevicesChanged));
    r.keys("g");
    assert_eq!(r.typed(), "");
    r.agent.handle(Event::InputdDisconnected);
    assert!(r.agent.status().input_monitoring_denied);
    assert!(!r.agent.status_reply().listen);
    r.agent.handle(Event::InputdConnected);
    r.agent.handle(Event::Inputd(ServerMessage::Active));
    assert!(r.agent.status_reply().listen);
    r.keys("/sig");
    assert_eq!(r.typed(), "⌫⌫⌫⌫Best");
}

#[test]
fn typing_failures_are_published() {
    let mut r = Rig::new(&[snippet("/sig", "Best")]);
    r.agent.handle(Event::Inputd(ServerMessage::Error(
        "typing failed: uinput gone".into(),
    )));
    assert!(r.agent.status().post_event_denied);
    assert!(!r.agent.status_reply().post);
    r.agent.handle(Event::Inputd(ServerMessage::Typed));
    assert!(!r.agent.status().post_event_denied);
    let published = AgentStatus::load(&r.dir.path().join("agent-state.json")).unwrap();
    assert!(published.running);
    assert_eq!(published.pid, std::process::id() as i32);
}

// MARK: terminals and the paste path

#[test]
fn multiline_text_is_refused_in_terminals_and_typed_elsewhere() {
    let mut r = Rig::new(&[snippet("/ml", "a\nb")]);
    r.focus(Some("org.gnome.Terminal"));
    r.keys("/ml");
    assert_eq!(r.typed(), "");
    assert!(r.agent.status().multiline_blocked);
    r.focus(Some("org.gnome.TextEditor"));
    r.keys("/ml");
    assert_eq!(r.typed(), "⌫⌫⌫a\nb");
    assert!(!r.agent.status().multiline_blocked);
}

#[test]
fn opted_in_terminals_count_too() {
    let settings = Settings {
        additional_terminals: vec!["Code".into()],
        ..Default::default()
    };
    let mut r = Rig::with(&[snippet("/ml", "a\nb")], FocusBackend::X11, true, settings);
    r.focus(Some("code"));
    r.keys("/ml");
    assert_eq!(r.typed(), "");
}

#[test]
fn unmappable_text_is_pasted_and_the_clipboard_restored() {
    let mut r = Rig::new(&[snippet("/cafe", "café")]);
    r.clip.lock().unwrap().content = Some("user's".into());
    r.keys("/cafe");
    assert_eq!(r.typed(), "⌫⌫⌫⌫⌫[^v]");
    assert_eq!(r.clip.lock().unwrap().content.as_deref(), Some("café"));
    assert!(r.agent.has_timers());
    std::thread::sleep(CLIPBOARD_RESTORE_DELAY + Duration::from_millis(50));
    r.agent.drain();
    let c = r.clip.lock().unwrap();
    assert_eq!(c.content.as_deref(), Some("user's"));
    assert_eq!(c.sets, ["café", "user's"]);
}

#[test]
fn long_terminal_text_is_pasted_with_ctrl_shift_v() {
    let long = "x".repeat(typing::TERMINAL_PASTE_THRESHOLD + 1);
    let mut r = Rig::new(&[snippet("/long", &long)]);
    r.focus(Some("kitty"));
    r.keys("/long");
    assert_eq!(r.typed(), "⌫⌫⌫⌫⌫[^V]");
    assert_eq!(
        r.clip.lock().unwrap().content.as_deref(),
        Some(long.as_str())
    );
    // Disconnecting restores at once (nothing saved: cleared).
    r.agent.handle(Event::InputdDisconnected);
    assert_eq!(r.clip.lock().unwrap().content.as_deref(), Some(""));
}

#[test]
fn without_a_clipboard_unicode_entry_is_used() {
    let mut r = Rig::with(
        &[snippet("/e", "é")],
        FocusBackend::Wlroots,
        false,
        Settings::default(),
    );
    r.keys("/e");
    assert_eq!(r.typed(), "⌫⌫[^U]e9 ");
    assert!(!r.agent.status_reply().paste_available);
}

// MARK: templates

#[test]
fn templates_place_the_cursor_and_commit_counters() {
    let mut r = Rig::new(&[template("/t", "#{counter:n} x{cursor}yz")]);
    r.keys("/t");
    assert_eq!(r.typed(), "⌫⌫#1 xyz←←");
    r.keys("/t");
    assert_eq!(r.typed(), "⌫⌫#2 xyz←←");
    let s = SnippetStore::open(&r.db).unwrap();
    assert_eq!(s.counter_value("n").unwrap(), 2);
}

#[test]
fn a_dropped_template_rolls_its_counter_back() {
    let mut r = Rig::new(&[template("/t", "#{counter:n}")]);
    r.keys("/t");
    r.keys("x"); // typing continued
    assert_eq!(r.typed(), "");
    let s = SnippetStore::open(&r.db).unwrap();
    assert_eq!(s.counter_value("n").unwrap(), 0); // no gap
    drop(s);
    r.keys("/t");
    assert_eq!(r.typed(), "⌫⌫#1");
}

#[test]
fn templates_read_variables_snippets_and_the_clipboard() {
    let mut r = Rig::new(&[
        template("/t", "{var:who}/{snippet:/p}/{clipboard}"),
        snippet("/p", "plain"),
    ]);
    SnippetStore::open(&r.db)
        .unwrap()
        .set_variable("who", Some("ada"))
        .unwrap();
    r.agent.handle(Event::Command {
        request: Request::Reload,
        reply: mpsc::channel().0,
    });
    // The reload runs on a thread: wait for its result.
    let deadline = Instant::now() + Duration::from_secs(5);
    while r.agent.generation < 2 && Instant::now() < deadline {
        r.agent.drain();
        std::thread::sleep(Duration::from_millis(5));
    }
    r.clip.lock().unwrap().content = Some("clip".into());
    r.keys("/t");
    assert_eq!(r.typed(), "⌫⌫ada/plain/clip");
}

#[test]
fn failing_and_multiline_templates_type_nothing() {
    let mut r = Rig::new(&[
        template("/f", "{clipboard}"),
        template("/m", "{counter:m}\n"),
    ]);
    r.keys("/f"); // empty clipboard, no fallback: evaluation fails
    assert_eq!(r.typed(), "");
    r.focus(Some("konsole"));
    r.keys("/m");
    assert_eq!(r.typed(), "");
    // Refused before the commit: no counter gap.
    assert_eq!(
        SnippetStore::open(&r.db)
            .unwrap()
            .counter_value("m")
            .unwrap(),
        0
    );
}

// MARK: forms

fn form_rig() -> Rig {
    Rig::new(&[template("/f", "Hi {field:name|required}!")])
}

fn pending(r: &mut Rig) -> FormRequest {
    match r.command(Request::PendingForm) {
        Reply::Form { request: Some(f) } => f,
        other => panic!("{other:?}"),
    }
}

fn submit(r: &mut Rig, id: &str, values: serde_json::Value) -> Reply {
    let (tx, rx) = mpsc::channel();
    r.agent.handle(Event::Command {
        request: Request::SubmitForm {
            id: id.into(),
            values,
        },
        reply: tx,
    });
    let deadline = Instant::now() + FORM_SUBMIT_TIMEOUT;
    loop {
        r.agent.drain();
        if let Ok(reply) = rx.try_recv() {
            return reply;
        }
        assert!(Instant::now() < deadline, "no answer");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn name(v: &str) -> serde_json::Value {
    serde_json::json!({"name": {"text": {"_0": v}}})
}

#[test]
fn a_form_opens_without_erasing_and_activates_the_app() {
    let mut r = form_rig();
    r.keys("/f");
    assert_eq!(r.typed(), "");
    assert_eq!(r.activations.load(Ordering::SeqCst), 1);
    let f = pending(&mut r);
    assert_eq!(f.shortcut, "/f");
    assert_eq!(f.template_source, "Hi {field:name|required}!");
    assert_eq!(f.fields[0]["name"], "name");
    assert_eq!(f.id.len(), 36);
    assert_eq!(f.id, f.id.to_uppercase());
    // A subscribing app gets it at once.
    let (tx, rx) = mpsc::channel();
    r.agent.handle(Event::Subscribe {
        conn: 1,
        sink: Box::new(move |reply: &Reply| tx.send(reply.clone()).map_err(io::Error::other)),
    });
    assert!(matches!(
        rx.try_recv().unwrap(),
        Reply::StatusChanged { .. }
    ));
    assert_eq!(rx.try_recv().unwrap(), Reply::PresentForm { request: f });
    // The next form goes to subscribers without activating.
    r.keys("/f");
    assert!(matches!(rx.try_recv().unwrap(), Reply::PresentForm { .. }));
    assert_eq!(r.activations.load(Ordering::SeqCst), 1);
}

#[test]
fn submitted_values_are_validated_then_inserted() {
    let mut r = form_rig();
    r.keys("/f");
    let f = pending(&mut r);
    assert_eq!(
        submit(&mut r, &f.id, serde_json::json!({"name": 5})),
        Reply::FormResult {
            outcome: FormOutcome::Invalid,
            message: Some("the form values could not be read".into()),
            text: None
        }
    );
    assert!(matches!(
        submit(&mut r, &f.id, serde_json::json!({})),
        Reply::FormResult { outcome: FormOutcome::Invalid, message: Some(m), .. } if m.starts_with("name: ")
    ));
    assert_eq!(
        submit(&mut r, "nope", name("Ada")),
        Reply::FormResult {
            outcome: FormOutcome::UnknownRequest,
            message: None,
            text: None
        }
    );
    let big = serde_json::json!({"name": {"text": {"_0": "x".repeat(MAX_PAYLOAD_BYTES)}}});
    assert!(matches!(
        submit(&mut r, &f.id, big),
        Reply::FormResult { outcome: FormOutcome::Invalid, message: Some(m), .. } if m.contains("too large")
    ));
    // Typing into the form (Keyloom's window) doesn't invalidate it.
    r.focus(Some(keyloom_core::paths::APP_ID));
    r.keys("ada");
    r.focus(Some("org.gnome.TextEditor"));
    assert_eq!(
        submit(&mut r, &f.id, name("Ada")),
        Reply::FormResult {
            outcome: FormOutcome::Inserted,
            message: None,
            text: None
        }
    );
    assert_eq!(r.typed(), "⌫⌫Hi Ada!");
    // Answered: a duplicate is unknown.
    assert!(matches!(
        submit(&mut r, &f.id, name("Ada")),
        Reply::FormResult {
            outcome: FormOutcome::UnknownRequest,
            ..
        }
    ));
    assert_eq!(
        r.command(Request::PendingForm),
        Reply::Form { request: None }
    );
}

#[test]
fn cancelled_forms_and_replaced_requests() {
    let mut r = form_rig();
    r.keys("/f");
    let first = pending(&mut r);
    r.keys("/f");
    let second = pending(&mut r);
    assert_ne!(first.id, second.id);
    assert_eq!(
        r.command(Request::CancelForm {
            id: first.id.clone()
        }),
        Reply::Cancelled { cancelled: false }
    );
    assert_eq!(
        r.command(Request::CancelForm {
            id: second.id.clone()
        }),
        Reply::Cancelled { cancelled: true }
    );
    assert!(matches!(
        submit(&mut r, &second.id, name("x")),
        Reply::FormResult {
            outcome: FormOutcome::UnknownRequest,
            ..
        }
    ));
}

#[test]
fn context_lost_returns_the_text_with_counters_committed() {
    let mut r = Rig::new(&[template("/f", "{counter:c} {field:name}")]);
    r.keys("/f");
    let f = pending(&mut r);
    r.focus(Some("firefox")); // focus never returns to the original app
    let reply = submit(&mut r, &f.id, name("Ada"));
    assert_eq!(
        reply,
        Reply::FormResult {
            outcome: FormOutcome::ContextLost,
            message: None,
            text: Some("1 Ada".into())
        }
    );
    assert_eq!(r.typed(), "");
    assert_eq!(
        SnippetStore::open(&r.db)
            .unwrap()
            .counter_value("c")
            .unwrap(),
        1
    );
}

#[test]
fn typing_into_the_original_app_while_the_form_is_open_loses_the_context() {
    let mut r = form_rig();
    r.keys("/f");
    let f = pending(&mut r);
    r.keys("q"); // still in the original app: its text changed
    assert!(matches!(
        submit(&mut r, &f.id, name("Ada")),
        Reply::FormResult { outcome: FormOutcome::ContextLost, text: Some(t), .. } if t == "Hi Ada!"
    ));
}

#[test]
fn unknown_focus_forms_insert_after_settling() {
    let mut r = Rig::with(
        &[template("/f", "Hi {field:name}")],
        FocusBackend::Unknown,
        true,
        Settings::default(),
    );
    r.focus(None);
    r.keys("/f");
    let f = pending(&mut r);
    r.keys("ada"); // typed into the form: not counted when focus is unknown
    let start = Instant::now();
    assert!(matches!(
        submit(&mut r, &f.id, name("Ada")),
        Reply::FormResult {
            outcome: FormOutcome::Inserted,
            ..
        }
    ));
    assert!(start.elapsed() >= UNKNOWN_FOCUS_SETTLE);
    assert_eq!(r.typed(), "⌫⌫Hi Ada");
}

#[test]
fn failed_form_evaluation_rolls_back() {
    let mut r = Rig::new(&[template("/f", "{counter:c}{field:name} {clipboard}")]);
    r.keys("/f");
    let f = pending(&mut r);
    assert!(matches!(
        submit(&mut r, &f.id, name("Ada")),
        Reply::FormResult {
            outcome: FormOutcome::Failed,
            message: Some(_),
            text: None
        }
    ));
    assert_eq!(
        SnippetStore::open(&r.db)
            .unwrap()
            .counter_value("c")
            .unwrap(),
        0
    );
}

// MARK: commands, config

#[test]
fn status_and_hello() {
    let mut r = Rig::new(&[snippet("/a", "x"), snippet("/b", "y")]);
    let Reply::Status(s) = r.command(Request::Status) else {
        panic!()
    };
    assert_eq!(s.snippet_count, 2);
    assert_eq!(s.generation, 1);
    assert!(s.listen && s.post && !s.paused);
    assert_eq!(
        (s.layout.as_str(), s.layout_source.as_str()),
        ("us", "default")
    );
    assert_eq!(s.focus_backend, "wlroots");
    assert!(s.paste_available);
    assert_eq!(
        r.command(Request::Hello { version: 2 }),
        Reply::Hello {
            version: PROTOCOL_VERSION,
            agent_version: "test".into()
        }
    );
    assert_eq!(r.command(Request::Shutdown), Reply::Ok);
    assert_eq!(r.agent.run(), 0);
}

#[test]
fn config_changes_relayout_after_the_debounce() {
    let mut r = Rig::new(&[snippet("/sig", "Best")]);
    r.keys("/si");
    r.agent.handle(Event::ConfigChanged);
    r.agent.drain();
    assert!(r.agent.has_timers());
    std::thread::sleep(DEBOUNCE + Duration::from_millis(20));
    r.agent.drain();
    assert_eq!(r.agent.status_reply().layout_source, "setting");
    r.keys("g"); // the buffer was dropped with the layout change
    assert_eq!(r.typed(), "");
    let _ = &r.tx;
}

// MARK: end to end (run loop, inputd socket pair, agent socket)

struct Live {
    tx: Sender<Event>,
    inputd: UnixStream,
    agent: std::thread::JoinHandle<i32>,
    db: PathBuf,
    _dir: tempfile::TempDir,
}

impl Live {
    fn start(snippets: &[Snippet]) -> Live {
        let dir = tempfile::tempdir().unwrap();
        let db = store(&dir, snippets);
        let link = inputd_client::Link::default();
        let (tx, rx) = mpsc::channel();
        let (cfg_dir, cfg_db, agent_link, agent_tx) =
            (dir.path().to_owned(), db.clone(), link.clone(), tx.clone());
        // Built on its own thread: the agent's state (XKB handles in production) isn't Send.
        let handle = std::thread::spawn(move || {
            let p = parts(Box::new(agent_link), FocusBackend::Wlroots, true);
            let config = Config {
                db_path: cfg_db,
                state_file: cfg_dir.join("agent-state.json"),
                paused_file: cfg_dir.join("agent-paused"),
                agent_version: "test".into(),
                settings: Box::new(Settings::default),
            };
            let mut agent = Agent::new(config, p.deps, rx, agent_tx, false);
            agent.initial_load();
            agent.run()
        });
        let (client, mut server) = UnixStream::pair().unwrap();
        let mut once = Some(client);
        inputd_client::spawn(
            Box::new(move || {
                once.take()
                    .ok_or_else(|| io::ErrorKind::ConnectionRefused.into())
            }),
            link,
            tx.clone(),
            never_give_up(),
        )
        .unwrap();
        server
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        write_message(&mut server, &ServerMessage::Hello { version: VERSION }).unwrap();
        assert_eq!(
            read_message::<inputd::Request>(&mut server).unwrap(),
            inputd::Request::Hello { version: VERSION }
        );
        write_message(&mut server, &ServerMessage::Active).unwrap();
        Live {
            tx,
            inputd: server,
            agent: handle,
            db,
            _dir: dir,
        }
    }

    fn keys(&mut self, text: &str) {
        for (code, value) in fake::presses(text) {
            write_message(
                &mut self.inputd,
                &ServerMessage::Key {
                    code,
                    value,
                    device: 3,
                },
            )
            .unwrap();
        }
    }

    /// The next Type request, answered with Typed.
    fn typed(&mut self) -> String {
        match read_message::<inputd::Request>(&mut self.inputd).unwrap() {
            inputd::Request::Type { steps, delay_us } => {
                assert_eq!(delay_us, TYPE_DELAY_US);
                write_message(&mut self.inputd, &ServerMessage::Typed).unwrap();
                decode(&steps)
            }
            other => panic!("{other:?}"),
        }
    }

    fn client(&self) -> AgentClient {
        let (a, b) = UnixStream::pair().unwrap();
        let tx = self.tx.clone();
        std::thread::spawn(move || crate::server::serve(b, 7, &tx, "test"));
        AgentClient::handshake(a).unwrap()
    }

    fn stop(self) {
        self.tx.send(Event::Shutdown).unwrap();
        assert_eq!(self.agent.join().unwrap(), 0);
    }
}

#[test]
fn end_to_end_key_events_in_type_steps_out() {
    let mut s = snippet("addr", "1 Main St");
    s.trigger = Trigger::Delimiter;
    let mut live = Live::start(&[
        snippet("/sig", "Best, Ada"),
        s,
        template("/c", "[{cursor}]"),
    ]);
    live.keys("/sig");
    assert_eq!(live.typed(), "⌫⌫⌫⌫Best, Ada");
    live.keys("my addr,");
    assert_eq!(live.typed(), "⌫⌫⌫⌫⌫1 Main St,");
    live.keys("/c");
    assert_eq!(live.typed(), "⌫⌫[]←");
    live.stop();
}

#[test]
fn end_to_end_agent_socket_commands_and_reload() {
    let mut live = Live::start(&[snippet("/a", "alpha")]);
    let mut c = live.client();
    let timeout = keyloom_ipc::agent::REQUEST_TIMEOUT;
    let Reply::Status(s) = c.call(&Request::Status, timeout).unwrap() else {
        panic!()
    };
    assert_eq!(s.snippet_count, 1);
    // A writer adds a snippet and asks for a reload; the reply comes once it is installed.
    SnippetStore::open(&live.db)
        .unwrap()
        .insert(&snippet("/b", "beta"))
        .unwrap();
    assert_eq!(
        c.call(&Request::Reload, keyloom_ipc::agent::RELOAD_TIMEOUT)
            .unwrap(),
        Reply::Reloaded {
            generation: 2,
            snippet_count: 2
        }
    );
    live.keys("/b");
    assert_eq!(live.typed(), "⌫⌫beta");
    // An unchanged file is not re-read, but the request still counts.
    assert_eq!(
        c.call(&Request::Reload, keyloom_ipc::agent::RELOAD_TIMEOUT)
            .unwrap(),
        Reply::Reloaded {
            generation: 3,
            snippet_count: 2
        }
    );
    // inotify's StoreChanged (debounced) reloads too.
    SnippetStore::open(&live.db)
        .unwrap()
        .insert(&snippet("/c", "gamma"))
        .unwrap();
    live.tx.send(Event::StoreChanged).unwrap();
    live.tx.send(Event::StoreChanged).unwrap();
    std::thread::sleep(DEBOUNCE * 3);
    live.keys("/c");
    assert_eq!(live.typed(), "⌫⌫gamma");
    assert_eq!(
        c.call(&Request::Pause, timeout).unwrap(),
        Reply::Paused { paused: true }
    );
    // Garbage gets an error, and the connection stays usable.
    let (a, b) = UnixStream::pair().unwrap();
    let tx = live.tx.clone();
    std::thread::spawn(move || crate::server::serve(b, 8, &tx, "test"));
    let mut raw = a.try_clone().unwrap();
    std::io::Write::write_all(&mut raw, b"{\"type\":\"nope\"}\n{\"type\":\"status\"}\n").unwrap();
    let mut reader = keyloom_ipc::agent::LineReader::new(a);
    assert_eq!(
        reader.read_message::<Reply>().unwrap(),
        Some(Reply::Error {
            message: "invalid request".into()
        })
    );
    assert!(matches!(reader.read_message::<Reply>().unwrap(), Some(Reply::Status(s)) if s.paused));
    // Subscribers hear about status changes.
    let mut sub = live.client();
    assert_eq!(sub.call(&Request::Subscribe, timeout).unwrap(), Reply::Ok);
    assert!(
        matches!(sub.next_event().unwrap(), Some(Reply::StatusChanged { status }) if status.paused)
    );
    c.call(&Request::Resume, timeout).unwrap();
    assert!(
        matches!(sub.next_event().unwrap(), Some(Reply::StatusChanged { status }) if !status.paused)
    );
    live.stop();
}

#[test]
fn end_to_end_reconnects_after_inputd_drops() {
    let mut live = Live::start(&[snippet("/a", "alpha")]);
    live.keys("/a");
    assert_eq!(live.typed(), "⌫⌫alpha");
    // inputd goes away; the client retries (its connect now fails) and the agent says so.
    let mut c = live.client();
    live.inputd.shutdown(std::net::Shutdown::Both).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let Reply::Status(s) = c
            .call(&Request::Status, keyloom_ipc::agent::REQUEST_TIMEOUT)
            .unwrap()
        else {
            panic!()
        };
        if s.agent_status.input_monitoring_denied {
            assert!(!s.listen);
            break;
        }
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    live.stop();
}

fn never_give_up() -> inputd_client::GiveUp {
    inputd_client::GiveUp {
        after: Duration::MAX,
        session_active: Box::new(|| true),
    }
}

#[test]
fn a_refusing_inputd_is_reported() {
    let (tx, rx) = mpsc::channel();
    let link = inputd_client::Link::default();
    let mut once = true;
    inputd_client::spawn(
        Box::new(move || {
            if !once {
                return Err(io::ErrorKind::ConnectionRefused.into());
            }
            once = false;
            let (a, b) = UnixStream::pair()?;
            drop(b); // refused: closed before any hello
            Ok(a)
        }),
        link.clone(),
        tx,
        never_give_up(),
    )
    .unwrap();
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(5)).unwrap(),
        Event::InputdDisconnected
    ));
    assert!(link.send(&inputd::Request::Ping).is_err());
}
