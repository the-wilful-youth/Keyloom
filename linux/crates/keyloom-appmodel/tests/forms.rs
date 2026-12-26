//! FormSession and FormCoordinator: ports of the WorkflowAndDataTests form tests, with a fake transport (no agent).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Utc};
use keyloom_appmodel::editor::{EditorModel, TemplatePreview};
use keyloom_appmodel::forms::{
    FormCoordinator, FormReply, FormSession, FormTransport, Phase, PreviewSources, SubmitStep,
};
use keyloom_appmodel::library::SnippetLibrary;
use keyloom_core::Snippet;
use keyloom_ipc::agent::{FormOutcome, FormRequest};
use keyloom_storage::SnippetStore;
use keyloom_templates::{TemplateCompiler, TemplateFieldValue};
use tempfile::TempDir;

#[derive(Default)]
struct State {
    pending: Option<FormRequest>,
    reply: Option<FormReply>,
    submitted: Vec<(String, serde_json::Value)>,
    cancelled: Vec<String>,
}

#[derive(Default)]
struct FakeTransport(Mutex<State>);

impl FakeTransport {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }
}

impl FormTransport for FakeTransport {
    fn pending_form(&self) -> Option<FormRequest> {
        self.state().pending.clone()
    }
    fn submit_form(&self, id: &str, values: serde_json::Value) -> Option<FormReply> {
        let mut s = self.state();
        s.submitted.push((id.into(), values));
        s.reply.clone()
    }
    fn cancel_form(&self, id: &str) -> Option<bool> {
        let mut s = self.state();
        s.cancelled.push(id.into());
        if s.pending.as_ref().is_some_and(|p| p.id == id) {
            s.pending = None; // the agent drops it
        }
        Some(true)
    }
}

const FORM_SOURCE: &str = "Hi {field:name|label=Name|required}{if:{checkbox:more|label=More}| {field:extra|label=Extra|if={value:more}|requiredif={value:more}}|} #{counter:n} {clipboard}";

fn request_with(source: &str, id: &str, expires: DateTime<Utc>) -> FormRequest {
    let t = TemplateCompiler::compile(source).unwrap();
    FormRequest {
        id: id.into(),
        shortcut: ";hi".into(),
        title: ";hi".into(),
        template_source: source.into(),
        fields: serde_json::to_value(&t.fields).unwrap(),
        created_at: Utc::now(),
        expires_at: expires,
    }
}

fn request(id: &str) -> FormRequest {
    request_with(FORM_SOURCE, id, Utc::now() + Duration::seconds(120))
}

fn session(req: &FormRequest) -> FormSession {
    FormSession::from_request(req, Utc::now(), PreviewSources::default()).unwrap()
}

fn text(s: &str) -> Option<TemplateFieldValue> {
    Some(TemplateFieldValue::Text(s.into()))
}

fn new_store() -> (TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keyloom.db");
    drop(SnippetStore::open(&path).unwrap());
    (dir, path)
}

fn coordinator(t: &Arc<FakeTransport>, store: &std::path::Path) -> FormCoordinator {
    let t = t.clone();
    FormCoordinator::new(move || Some(t.clone() as Arc<dyn FormTransport>), store)
}

fn names(fields: &[keyloom_templates::TemplateField]) -> Vec<String> {
    fields.iter().map(|f| f.name.clone()).collect()
}

#[test]
fn form_session_visibility_validation_and_preview() {
    let sources = PreviewSources {
        peek: Arc::new(|_| 7),
        ..PreviewSources::default()
    };
    let mut s = FormSession::from_request(&request("r1"), Utc::now(), sources).unwrap();
    assert_eq!(names(&s.visible_fields()), ["name", "more"]); // extra hidden until "more" is ticked
    assert!(s.error("name").is_none()); // untouched: no inline error yet
    let reads = RefCell::new(0);
    let clipboard = || {
        *reads.borrow_mut() += 1;
        Some("secret".to_owned())
    };
    let preview = s.preview(&clipboard, Utc::now()).unwrap();
    assert_eq!(
        preview.text,
        format!("Hi ‹Name› #7 {}", TemplatePreview::SAMPLE_CLIPBOARD)
    ); // placeholders, peeked counter, sample clipboard
    assert_eq!(*reads.borrow(), 0);
    s.set("more", Some(TemplateFieldValue::Bool(true)));
    assert_eq!(names(&s.visible_fields()), ["name", "more", "extra"]);
    let extra = s.fields[2].clone();
    assert!(s.is_required(&extra));
    let t = FakeTransport::default();
    assert_eq!(s.submit(Some(&t), Utc::now()), Phase::Editing); // local validation: nothing sent
    assert!(t.state().submitted.is_empty());
    assert!(s.error("name").is_some() && s.message.is_some());
    s.live_values = true;
    let _ = s.preview(&clipboard, Utc::now());
    assert_eq!(*reads.borrow(), 1);
}

#[test]
fn form_session_outcomes() {
    let filled = |reply: Option<FormReply>| -> (FormSession, FakeTransport) {
        let mut s = session(&request("r1"));
        s.set("name", text("Anu"));
        s.set("extra", text("hidden value"));
        let t = FakeTransport::default();
        t.state().reply = reply;
        s.submit(Some(&t), Utc::now());
        (s, t)
    };
    let (inserted, t1) = filled(Some(FormReply::new(FormOutcome::Inserted)));
    assert_eq!(*inserted.phase(), Phase::Inserted);
    let (id, values) = t1.state().submitted[0].clone();
    assert_eq!(id, "r1");
    assert!(values.get("extra").is_none()); // hidden fields aren't sent
    assert_eq!(values["name"], serde_json::json!({"text": {"_0": "Anu"}}));
    let (invalid, _) = filled(Some(FormReply {
        message: Some("bad".into()),
        ..FormReply::new(FormOutcome::Invalid)
    }));
    assert_eq!(*invalid.phase(), Phase::Editing);
    assert_eq!(invalid.message.as_deref(), Some("bad"));
    let (lost, _) = filled(Some(FormReply {
        text: Some("Hi Anu".into()),
        ..FormReply::new(FormOutcome::ContextLost)
    }));
    assert_eq!(*lost.phase(), Phase::ContextLost("Hi Anu".into()));
    let (lost_without_text, _) = filled(Some(FormReply::new(FormOutcome::ContextLost)));
    assert!(matches!(lost_without_text.phase(), Phase::Failed(_)));
    assert_eq!(
        *filled(Some(FormReply::new(FormOutcome::UnknownRequest)))
            .0
            .phase(),
        Phase::Expired
    );
    assert_eq!(*filled(None).0.phase(), Phase::NoReply); // no answer: never "inserted", never "nothing typed"
    assert!(FormSession::NO_REPLY_MESSAGE.contains("may still be typed"));
    assert!(!FormSession::NO_REPLY_MESSAGE.contains("Nothing was typed"));
    assert!(matches!(
        filled(Some(FormReply::new(FormOutcome::Failed))).0.phase(),
        Phase::Failed(_)
    ));
    assert_eq!(
        *filled(Some(FormReply::new(FormOutcome::Cancelled)))
            .0
            .phase(),
        Phase::Cancelled
    );

    let mut s = session(&request("r1"));
    let t = FakeTransport::default();
    s.cancel_via(Some(&t));
    assert_eq!(*s.phase(), Phase::Cancelled);
    assert_eq!(t.state().cancelled, ["r1"]);
    s.set("name", text("late"));
    assert!(s.value("name").is_none()); // closed sessions ignore edits

    // No agent: nothing is sent and the form says why.
    let mut offline = session(&request("r2"));
    offline.set("name", text("Anu"));
    assert_eq!(
        offline.submit(None, Utc::now()),
        Phase::Failed("The expansion agent isn't running.".into())
    );
}

#[test]
fn form_requests_expire_and_are_rejected_when_malformed() {
    let expired = request_with(FORM_SOURCE, "r1", Utc::now() - Duration::seconds(1));
    assert!(FormSession::from_request(&expired, Utc::now(), PreviewSources::default()).is_err());
    assert!(FormSession::decode(b"{}", Utc::now(), PreviewSources::default()).is_err());
    let mut no_fields = request("r1");
    no_fields.fields = serde_json::json!([]);
    assert!(FormSession::from_request(&no_fields, Utc::now(), PreviewSources::default()).is_err());
    let encoded = request("r1").encoded().unwrap();
    assert!(FormSession::decode(&encoded, Utc::now(), PreviewSources::default()).is_ok());

    let soon = request_with(FORM_SOURCE, "r1", Utc::now() + Duration::seconds(5));
    let mut s = session(&soon);
    s.expire(Utc::now() + Duration::seconds(10));
    assert_eq!(*s.phase(), Phase::Expired);
    let mut late = session(&soon);
    late.set("name", text("A"));
    let t = FakeTransport::default();
    assert_eq!(
        late.submit(Some(&t), Utc::now() + Duration::seconds(10)),
        Phase::Expired
    );
    assert!(t.state().submitted.is_empty());
}

#[test]
fn coordinator_keeps_one_form_at_a_time() {
    let (_d, store) = new_store();
    let t = Arc::new(FakeTransport::default());
    let mut c = coordinator(&t, &store);
    let presented = Rc::new(RefCell::new(0));
    let p = presented.clone();
    c.on_present = Some(Box::new(move |_| *p.borrow_mut() += 1));
    t.state().pending = Some(request("a"));
    c.check_pending(Utc::now(), false);
    c.check_pending(Utc::now(), false);
    assert_eq!(c.session().unwrap().id, "a");
    assert_eq!(*presented.borrow(), 1); // same request: not shown twice
    c.session_mut().unwrap().set("name", text("Anu"));
    t.state().pending = Some(request("b")); // the agent replaced a with b (I-3)
    c.check_pending(Utc::now(), false);
    assert_eq!(c.session().unwrap().id, "b");
    assert_eq!(*presented.borrow(), 2);
    assert!(c.session().unwrap().message.is_some());
    c.submit(Some("a"), Utc::now()); // the stale window's submit
    assert!(t.state().submitted.is_empty()); // never sent to a's (or b's) id
    assert_eq!(*c.session().unwrap().phase(), Phase::Editing);
    c.close(Utc::now());
    assert_eq!(t.state().cancelled, ["b"]);
    assert!(c.session().is_none());
    assert_eq!(*presented.borrow(), 2);
}

#[test]
fn a_request_replaced_during_submit_is_shown_afterwards() {
    let (_d, store) = new_store();
    let t = Arc::new(FakeTransport::default());
    let mut c = coordinator(&t, &store);
    let presented = Rc::new(RefCell::new(Vec::<String>::new()));
    let p = presented.clone();
    c.on_present = Some(Box::new(move |s| p.borrow_mut().push(s.id.clone())));
    t.state().pending = Some(request("a"));
    c.check_pending(Utc::now(), false);
    c.session_mut().unwrap().set("name", text("Anu"));
    t.state().pending = Some(request("b")); // replaced while a was being submitted
    t.state().reply = Some(FormReply::new(FormOutcome::UnknownRequest));
    c.submit(Some("a"), Utc::now());
    assert_eq!(*presented.borrow(), ["a", "b"]);
    assert_eq!(c.session().unwrap().id, "b");
    assert!(c.session().unwrap().message.is_some());

    // An insert finishes a; b arrived meanwhile and is shown once the window closes.
    let t2 = Arc::new(FakeTransport::default());
    let mut c2 = coordinator(&t2, &store);
    let shown = Rc::new(RefCell::new(Vec::<String>::new()));
    let sh = shown.clone();
    c2.on_present = Some(Box::new(move |s| sh.borrow_mut().push(s.id.clone())));
    t2.state().pending = Some(request("a"));
    c2.check_pending(Utc::now(), false);
    c2.session_mut().unwrap().set("name", text("Anu"));
    t2.state().reply = Some(FormReply::new(FormOutcome::Inserted));
    t2.state().pending = Some(request("b"));
    c2.submit(Some("a"), Utc::now());
    assert_eq!(c2.session().unwrap().id, "a");
    assert_eq!(*c2.session().unwrap().phase(), Phase::Inserted);
    c2.close(Utc::now());
    assert_eq!(*shown.borrow(), ["a", "b"]);
    assert_eq!(c2.session().unwrap().id, "b");
    assert!(t2.state().cancelled.is_empty());
}

/// The split API the GTK layer uses: a request presented while the old one's cancellation is in flight survives the
/// close, values included.
#[test]
fn closing_old_form_preserves_the_replacement_presented_during_cancellation() {
    let (_d, store) = new_store();
    let t = Arc::new(FakeTransport::default());
    let mut c = coordinator(&t, &store);
    let presented = Rc::new(RefCell::new(Vec::<String>::new()));
    let p = presented.clone();
    c.on_present = Some(Box::new(move |s| p.borrow_mut().push(s.id.clone())));
    t.state().pending = Some(request("old"));
    c.check_pending(Utc::now(), false);
    let (id, token) = c.begin_close();
    // On the worker: the agent cancels "old"; meanwhile it presents "new" (an event the main loop handles first).
    t.cancel_form(&id.unwrap());
    c.present(request("new"), Utc::now());
    c.session_mut()
        .unwrap()
        .set("name", text("Already entering a value"));
    assert!(!c.finish_close(token)); // stale token: the replacement stays
    assert_eq!(t.state().cancelled, ["old"]);
    assert_eq!(*presented.borrow(), ["old", "new"]);
    assert_eq!(c.session().unwrap().id, "new");
    assert_eq!(
        c.session().unwrap().value("name"),
        text("Already entering a value").as_ref()
    );
}

#[test]
fn split_submit_ignores_a_reply_for_a_replaced_form() {
    let (_d, store) = new_store();
    let t = Arc::new(FakeTransport::default());
    let mut c = coordinator(&t, &store);
    c.present(request("a"), Utc::now());
    c.session_mut().unwrap().set("name", text("Anu"));
    let (step, token) = c.begin_submit(Some("a"), true, Utc::now()).unwrap();
    assert!(matches!(step, SubmitStep::Send { ref id, .. } if id == "a"));
    assert!(c.begin_check().is_none()); // no swap while submitting
    assert_eq!(c.next_expiry(), None); // submitting: no expiry timer
    let outcome = c
        .finish_submit(token, Some(FormReply::new(FormOutcome::Inserted)))
        .unwrap();
    assert_eq!(outcome.phase, Phase::Inserted);
    assert!(!outcome.recheck);
    // A token from before a swap is refused.
    c.present(request("b"), Utc::now());
    assert!(c.finish_submit(token, None).is_none());
    assert!(c.next_expiry().is_some());
    c.tick(Utc::now() + Duration::seconds(500));
    assert_eq!(*c.session().unwrap().phase(), Phase::Expired);
}

#[test]
fn trial_form_never_leaves_the_app() {
    let (_d, store) = new_store();
    SnippetStore::open(&store)
        .unwrap()
        .set_counter("n", Some(3))
        .unwrap();
    let mut lib = SnippetLibrary::new(&store, false);
    lib.open();
    let mut s = Snippet::new("T", ";t", FORM_SOURCE);
    s.is_template = true;
    let e = EditorModel::new(s, true);
    assert_eq!(names(&e.fields()), ["name", "more", "extra"]);
    let mut trial = e.trial_form(&lib).unwrap();
    trial.set("name", text("Anu"));
    assert!(
        trial
            .preview(&|| None, Utc::now())
            .unwrap()
            .text
            .starts_with("Hi Anu #4")
    );
    let t = FakeTransport::default();
    assert_eq!(trial.submit(Some(&t), Utc::now()), Phase::Editing);
    assert!(trial.is_trial() && t.state().submitted.is_empty());
    assert_eq!(trial.cancel(), None); // nothing to tell the agent
    assert_eq!(
        SnippetStore::open(&store)
            .unwrap()
            .counter_value("n")
            .unwrap(),
        3
    );
}

#[test]
fn preview_sources_load_reads_without_writing() {
    let (_d, store) = new_store();
    let s = SnippetStore::open(&store).unwrap();
    s.set_counter("inv", Some(9)).unwrap();
    s.set_variable("name", Some("Anu")).unwrap();
    drop(s);
    let sources = PreviewSources::load(&store);
    assert_eq!((sources.peek)("inv"), 10);
    assert_eq!(
        sources.variables.get("name").map(String::as_str),
        Some("Anu")
    );
    let missing = PreviewSources::load(std::path::Path::new("/dev/null/nope.db"));
    assert!(missing.snippets.is_empty() && (missing.peek)("x") == 1);
}
