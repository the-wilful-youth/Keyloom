//! Interactive forms requested by the agent (port of `FormSession.swift`): one form's values, visibility, validation,
//! preview and submit/cancel lifecycle ([`FormSession`]), and the coordinator that keeps at most one form open
//! ([`FormCoordinator`]). The view only binds to them. A trial session (the editor's "Try form") has no transport and
//! never leaves the app.
//!
//! Threading: sessions and the coordinator live on the GTK main loop. Talking to the agent blocks (a socket round trip,
//! up to `FORM_SUBMIT_TIMEOUT`), so every agent exchange is split in two:
//! 1. a `begin_*` call on the main thread validates and returns what to send (plus a token);
//! 2. the GTK layer runs the [`FormTransport`] call on a worker thread (the transport is `Send + Sync`) and passes the
//!    result back to the main loop (e.g. `glib::MainContext::channel` / `spawn_future_local`);
//! 3. the matching `finish_*` call applies it, re-checking that the form shown is still the one the call was for.
//!
//! The blocking conveniences (`submit`, `cancel_via`, `check_pending`, `close`) chain the three steps on the calling
//! thread, for tests and the CLI. Agent events (`Reply::PresentForm`) go to [`FormCoordinator::present`]. Expiry is a
//! one-shot timer: schedule it for [`FormCoordinator::next_expiry`] and call [`FormCoordinator::tick`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use keyloom_core::{Snippet, ValidationError};
use keyloom_ipc::agent::{
    AgentClient, FORM_SUBMIT_TIMEOUT, FormOutcome, FormRequest, MAX_PAYLOAD_BYTES, REQUEST_TIMEOUT,
    Reply, Request,
};
use keyloom_storage::{OpenMode, SnippetStore};
use keyloom_templates::{
    FieldKind, TemplateCompiler, TemplateEngine, TemplateError, TemplateField, TemplateFieldValue,
    TemplateNames, TemplateOutput,
};

use crate::editor::{PreviewMode, TemplatePreview};
use crate::library::{DataOperationLock, SnippetLibrary};

/// The agent's answer to `submit_form`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormReply {
    pub outcome: FormOutcome,
    pub message: Option<String>,
    pub text: Option<String>,
}

impl FormReply {
    pub fn new(outcome: FormOutcome) -> Self {
        FormReply {
            outcome,
            message: None,
            text: None,
        }
    }
}

/// The app side of the form protocol, injectable so the state machine is tested without an agent. Blocking: call it
/// off the main thread.
pub trait FormTransport: Send + Sync {
    /// The waiting request, or None (none, or the agent is unreachable).
    fn pending_form(&self) -> Option<FormRequest>;
    /// None: no answer (agent gone, timeout).
    fn submit_form(&self, id: &str, values: serde_json::Value) -> Option<FormReply>;
    fn cancel_form(&self, id: &str) -> Option<bool>;
}

/// The real transport: one short connection to the agent socket per call (`Paths::agent_socket()`).
#[derive(Debug, Clone)]
pub struct AgentFormTransport {
    pub socket: PathBuf,
}

impl AgentFormTransport {
    pub fn new(socket: impl Into<PathBuf>) -> Self {
        AgentFormTransport {
            socket: socket.into(),
        }
    }

    fn call(&self, request: &Request, timeout: std::time::Duration) -> Option<Reply> {
        let mut client = AgentClient::connect(&self.socket).ok()?;
        client.call(request, timeout).ok()
    }
}

impl FormTransport for AgentFormTransport {
    fn pending_form(&self) -> Option<FormRequest> {
        match self.call(&Request::PendingForm, REQUEST_TIMEOUT)? {
            Reply::Form { request } => request,
            _ => None,
        }
    }

    fn submit_form(&self, id: &str, values: serde_json::Value) -> Option<FormReply> {
        let request = Request::SubmitForm {
            id: id.to_owned(),
            values,
        };
        match self.call(&request, FORM_SUBMIT_TIMEOUT)? {
            Reply::FormResult {
                outcome,
                message,
                text,
            } => Some(FormReply {
                outcome,
                message,
                text,
            }),
            _ => None,
        }
    }

    fn cancel_form(&self, id: &str) -> Option<bool> {
        match self.call(&Request::CancelForm { id: id.to_owned() }, REQUEST_TIMEOUT)? {
            Reply::Cancelled { cancelled } => Some(cancelled),
            _ => None,
        }
    }
}

/// Read-only data a preview may use: snippets for `{snippet}`, variables, and counters that are only peeked.
#[derive(Clone)]
pub struct PreviewSources {
    pub snippets: Vec<Snippet>,
    pub variables: BTreeMap<String, String>,
    pub peek: Arc<dyn Fn(&str) -> i64 + Send + Sync>,
}

impl Default for PreviewSources {
    fn default() -> Self {
        PreviewSources {
            snippets: Vec::new(),
            variables: BTreeMap::new(),
            peek: Arc::new(|_| 1),
        }
    }
}

impl PreviewSources {
    fn with_counters(
        snippets: Vec<Snippet>,
        variables: BTreeMap<String, String>,
        counters: HashMap<String, i64>,
    ) -> Self {
        PreviewSources {
            snippets,
            variables,
            peek: Arc::new(move |name| counters.get(name).copied().unwrap_or(0) + 1),
        }
    }

    pub fn from_library(library: &SnippetLibrary) -> Self {
        Self::with_counters(
            library.snippets().to_vec(),
            library.variables().clone(),
            library.counters().clone(),
        )
    }

    /// One read-only read of the database; empty sources if it can't be opened (the preview then shows a
    /// missing-variable error).
    pub fn load(store: &Path) -> Self {
        let Ok(mut s) = SnippetStore::open_mode(store, OpenMode::ReadOnly) else {
            return Self::default();
        };
        let counters = s.counters().unwrap_or_default().into_iter().collect();
        let sources = Self::with_counters(
            s.all().unwrap_or_default(),
            s.variables().unwrap_or_default(),
            counters,
        );
        s.close();
        sources
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Phase {
    Editing,
    Submitting,
    Inserted,
    Cancelled,
    /// The request is unknown to the agent or past its expiry.
    Expired,
    Failed(String),
    /// Evaluated but not typed: the text is offered for an explicit copy.
    ContextLost(String),
    /// The agent didn't answer in time; it may still type, so nothing is offered for copying (a copy could duplicate
    /// a counter number).
    NoReply,
}

impl Phase {
    pub fn is_open(&self) -> bool {
        matches!(self, Phase::Editing | Phase::Submitting)
    }
}

/// What `begin_submit` decided.
#[derive(Debug, Clone, PartialEq)]
pub enum SubmitStep {
    /// Nothing to send; the phase as it now is (still `Editing` after a local validation error, with `message` set).
    Done(Phase),
    /// Send these visible values to the agent, then call `finish_submit` with its reply.
    Send {
        id: String,
        values: serde_json::Value,
    },
}

pub struct FormSession {
    pub id: String,
    pub shortcut: String,
    pub title: String,
    pub template_source: String,
    pub fields: Vec<TemplateField>,
    /// `{note:…}` texts from the template, shown above the fields.
    pub notes: Vec<String>,
    pub expires_at: DateTime<Utc>,
    values: HashMap<String, TemplateFieldValue>,
    phase: Phase,
    /// The agent's (or our) explanation of the last rejected submit.
    pub message: Option<String>,
    /// Preview with the real clipboard; set only by an explicit user action.
    pub live_values: bool,
    sources: PreviewSources,
    touched: HashSet<String>,
    attempted: bool,
}

impl std::fmt::Debug for FormSession {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Values are user input: never printed.
        f.debug_struct("FormSession")
            .field("id", &self.id)
            .field("shortcut", &self.shortcut)
            .field("phase", &self.phase)
            .finish_non_exhaustive()
    }
}

impl FormSession {
    /// The agent waits (bounded) for focus to return to the original app before typing, so submit gets longer than 2 s.
    pub const SUBMIT_TIMEOUT: std::time::Duration = FORM_SUBMIT_TIMEOUT;
    /// Shown for `NoReply`: a timeout says nothing about whether the agent still types.
    pub const NO_REPLY_MESSAGE: &'static str = "No reply from Keyloom's agent in time; the text may still be typed — check before retrying.";
    /// A trial's expiry: never.
    pub const DISTANT_FUTURE: DateTime<Utc> = DateTime::<Utc>::MAX_UTC;

    pub fn new(
        id: &str,
        shortcut: &str,
        title: &str,
        template_source: &str,
        fields: Vec<TemplateField>,
        expires_at: DateTime<Utc>,
        sources: PreviewSources,
    ) -> Self {
        let notes = TemplateCompiler::compile(template_source)
            .map(|t| t.notes)
            .unwrap_or_default();
        // Defaults are shown, not hidden.
        let values = fields
            .iter()
            .filter_map(|f| f.default_value.clone().map(|d| (f.name.clone(), d)))
            .collect();
        FormSession {
            id: id.into(),
            shortcut: shortcut.into(),
            title: title.into(),
            template_source: template_source.into(),
            fields,
            notes,
            expires_at,
            values,
            phase: Phase::Editing,
            message: None,
            live_values: false,
            sources,
            touched: HashSet::new(),
            attempted: false,
        }
    }

    /// The editor's "Try form": never expires, never sent.
    pub fn trial(
        shortcut: &str,
        title: &str,
        template_source: &str,
        fields: Vec<TemplateField>,
        sources: PreviewSources,
    ) -> Self {
        Self::new(
            "trial",
            shortcut,
            title,
            template_source,
            fields,
            Self::DISTANT_FUTURE,
            sources,
        )
    }

    /// Decodes and checks a request from the agent. Fails for malformed or already expired requests.
    pub fn decode(
        data: &[u8],
        now: DateTime<Utc>,
        sources: PreviewSources,
    ) -> Result<Self, ValidationError> {
        let request = FormRequest::decode(data).map_err(|e| ValidationError(e.to_string()))?;
        Self::from_request(&request, now, sources)
    }

    pub fn from_request(
        request: &FormRequest,
        now: DateTime<Utc>,
        sources: PreviewSources,
    ) -> Result<Self, ValidationError> {
        let fields: Vec<TemplateField> = serde_json::from_value(request.fields.clone())
            .map_err(|_| ValidationError("the form request has invalid fields".into()))?;
        let names: HashSet<&str> = fields.iter().map(|f| f.name.as_str()).collect();
        if fields.is_empty()
            || fields.len() > 200
            || names.len() != fields.len()
            || !fields.iter().all(|f| TemplateNames::is_valid(&f.name))
        {
            return Err(ValidationError(
                "the form request has invalid fields".into(),
            ));
        }
        if request.expires_at <= now {
            return Err(ValidationError("the form request has expired".into()));
        }
        Ok(Self::new(
            &request.id,
            &request.shortcut,
            &request.title,
            &request.template_source,
            fields,
            request.expires_at,
            sources,
        ))
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn is_trial(&self) -> bool {
        self.expires_at == Self::DISTANT_FUTURE
    }

    pub fn visible_fields(&self) -> Vec<TemplateField> {
        TemplateEngine::visible_fields_of(&self.fields, &self.values)
    }

    pub fn errors(&self) -> HashMap<String, String> {
        TemplateEngine::validate_fields_of(&self.values, &self.fields)
    }

    pub fn has_errors(&self) -> bool {
        !self.errors().is_empty()
    }

    /// Inline errors appear once a field was edited, and for every field after a submit attempt.
    pub fn error(&self, name: &str) -> Option<String> {
        if self.attempted || self.touched.contains(name) {
            self.errors().remove(name)
        } else {
            None
        }
    }

    /// Required now: always, or while its `requiredif=` holds (probed by validating it as empty, without its default).
    pub fn is_required(&self, field: &TemplateField) -> bool {
        if field.required {
            return true;
        }
        if field.required_if.is_none() {
            return false;
        }
        let mut probe = self.values.clone();
        probe.insert(
            field.name.clone(),
            match field.kind {
                FieldKind::Checkbox => TemplateFieldValue::Bool(false),
                FieldKind::Multiselect => TemplateFieldValue::List(Vec::new()),
                _ => TemplateFieldValue::Text(String::new()),
            },
        );
        let stripped: Vec<TemplateField> = self
            .fields
            .iter()
            .map(|f| {
                let mut f = f.clone();
                if f.name == field.name {
                    f.default_value = None;
                }
                f
            })
            .collect();
        TemplateEngine::validate_fields_of(&probe, &stripped).contains_key(&field.name)
    }

    pub fn value(&self, name: &str) -> Option<&TemplateFieldValue> {
        self.values.get(name)
    }

    pub fn set(&mut self, name: &str, value: Option<TemplateFieldValue>) {
        if self.phase != Phase::Editing {
            return;
        }
        match value {
            Some(v) => self.values.insert(name.to_owned(), v),
            None => self.values.remove(name),
        };
        self.touched.insert(name.to_owned());
        self.message = None;
    }

    /// Sample-safe by default: no clipboard read unless `live_values`, fixed random picks, counters peeked.
    pub fn preview(
        &self,
        clipboard: &dyn Fn() -> Option<String>,
        now: DateTime<Utc>,
    ) -> Result<TemplateOutput, TemplateError> {
        let peek = self.sources.peek.clone();
        TemplatePreview::evaluate(
            &self.template_source,
            &self.shortcut,
            &self.sources.snippets,
            &self.sources.variables,
            &move |n| peek(n),
            if self.live_values {
                PreviewMode::Live(clipboard)
            } else {
                PreviewMode::Sample
            },
            now,
            &self.values,
        )
    }

    /// Validates locally and decides what to send. `transport_available`: false when the agent isn't reachable.
    pub fn begin_submit(&mut self, transport_available: bool, now: DateTime<Utc>) -> SubmitStep {
        if self.phase != Phase::Editing || self.is_trial() {
            return SubmitStep::Done(self.phase.clone());
        }
        if now >= self.expires_at {
            self.phase = Phase::Expired;
            return SubmitStep::Done(self.phase.clone());
        }
        self.attempted = true;
        let errors = self.errors();
        let visible = self.visible_fields();
        if let Some(first) = visible.iter().find(|f| errors.contains_key(&f.name)) {
            self.message = Some(format!(
                "{}: {}",
                first.label.as_deref().unwrap_or(&first.name),
                errors[&first.name]
            ));
            return SubmitStep::Done(self.phase.clone());
        }
        if !transport_available {
            self.phase = Phase::Failed("The expansion agent isn't running.".into());
            return SubmitStep::Done(self.phase.clone());
        }
        let names: HashSet<&str> = visible.iter().map(|f| f.name.as_str()).collect();
        let sent: BTreeMap<&String, &TemplateFieldValue> = self
            .values
            .iter()
            .filter(|(k, _)| names.contains(k.as_str()))
            .collect();
        let values = serde_json::to_value(&sent).ok();
        let size = values
            .as_ref()
            .and_then(|v| serde_json::to_vec(v).ok())
            .map(|d| d.len());
        let (Some(values), Some(size)) = (values, size) else {
            self.message = Some("The values are too large to send.".into());
            return SubmitStep::Done(self.phase.clone());
        };
        if size > MAX_PAYLOAD_BYTES {
            self.message = Some("The values are too large to send.".into());
            return SubmitStep::Done(self.phase.clone());
        }
        self.phase = Phase::Submitting;
        SubmitStep::Send {
            id: self.id.clone(),
            values,
        }
    }

    /// Applies the agent's answer (None: no answer in time). Ignored if the session expired or was cancelled meanwhile.
    pub fn finish_submit(&mut self, reply: Option<FormReply>) -> Phase {
        if self.phase != Phase::Submitting {
            return self.phase.clone();
        }
        self.phase = match reply {
            None => Phase::NoReply, // a timeout doesn't mean the agent won't still type (I-5)
            Some(r) => match r.outcome {
                FormOutcome::Inserted => Phase::Inserted,
                FormOutcome::UnknownRequest => Phase::Expired,
                FormOutcome::Invalid => {
                    self.message = Some(
                        r.message
                            .unwrap_or_else(|| "The agent rejected these values.".into()),
                    );
                    Phase::Editing
                }
                FormOutcome::Failed => Phase::Failed(
                    r.message
                        .unwrap_or_else(|| "The expansion failed. Nothing was typed.".into()),
                ),
                FormOutcome::ContextLost => match r.text {
                    Some(text) => Phase::ContextLost(text),
                    None => Phase::Failed(
                        "The original app couldn't be verified. Nothing was typed.".into(),
                    ),
                },
                FormOutcome::Cancelled => Phase::Cancelled,
            },
        };
        self.phase.clone()
    }

    /// Validates, hands the visible values to the agent and returns the resulting phase. Blocking.
    pub fn submit(&mut self, transport: Option<&dyn FormTransport>, now: DateTime<Utc>) -> Phase {
        match self.begin_submit(transport.is_some(), now) {
            SubmitStep::Done(p) => p,
            SubmitStep::Send { id, values } => {
                let reply = transport.and_then(|t| t.submit_form(&id, values));
                self.finish_submit(reply)
            }
        }
    }

    /// Closes the form as cancelled. Returns the id the agent must be told about (None for a trial or a closed form).
    pub fn cancel(&mut self) -> Option<String> {
        if !self.phase.is_open() {
            return None;
        }
        self.phase = Phase::Cancelled;
        (!self.is_trial()).then(|| self.id.clone())
    }

    /// `cancel`, telling the agent. Blocking.
    pub fn cancel_via(&mut self, transport: Option<&dyn FormTransport>) {
        if let (Some(id), Some(t)) = (self.cancel(), transport) {
            let _ = t.cancel_form(&id);
        }
    }

    /// The agent replaced this request with a newer one: its id is stale, so it can no longer be submitted.
    pub(crate) fn mark_replaced(&mut self) {
        if self.phase == Phase::Editing {
            self.phase = Phase::Expired;
        }
    }

    /// One-shot expiry (scheduled by the coordinator), or a local check.
    pub fn expire(&mut self, now: DateTime<Utc>) {
        if self.phase == Phase::Editing && now >= self.expires_at {
            self.phase = Phase::Expired;
        }
    }
}

/// Identifies the form shown when an agent exchange began; `finish_*` calls compare it with the current one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token(u64);

/// What `finish_submit` produced, and whether the GTK layer should check for a newer request now (the submit found
/// ours replaced).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmitOutcome {
    pub phase: Phase,
    pub recheck: bool,
}

type TransportFactory = Box<dyn Fn() -> Option<Arc<dyn FormTransport>>>;
/// Shows a newly presented session.
pub type PresentCallback = Box<dyn FnMut(&FormSession)>;

/// Keeps at most one form open; shows newer requests in place of stale ones.
pub struct FormCoordinator {
    session: Option<FormSession>,
    /// Bumped whenever `session` is replaced or released.
    generation: u64,
    /// Called when a new session should be shown (the app opens its window).
    pub on_present: Option<PresentCallback>,
    transport: TransportFactory,
    store_path: PathBuf,
}

impl FormCoordinator {
    /// `transport`: the agent link, None while the agent isn't running.
    pub fn new(
        transport: impl Fn() -> Option<Arc<dyn FormTransport>> + 'static,
        store_path: impl Into<PathBuf>,
    ) -> Self {
        FormCoordinator {
            session: None,
            generation: 0,
            on_present: None,
            transport: Box::new(transport),
            store_path: store_path.into(),
        }
    }

    pub fn session(&self) -> Option<&FormSession> {
        self.session.as_ref()
    }

    pub fn session_mut(&mut self) -> Option<&mut FormSession> {
        self.session.as_mut()
    }

    pub fn transport(&self) -> Option<Arc<dyn FormTransport>> {
        (self.transport)()
    }

    fn token(&self) -> Token {
        Token(self.generation)
    }

    /// Whether a pending-request check may start now (not during a data operation or a submit). The token goes to
    /// `finish_check` with the request fetched meanwhile.
    pub fn begin_check(&self) -> Option<Token> {
        if DataOperationLock::is_busy(&self.store_path)
            || self.session.as_ref().map(|s| s.phase()) == Some(&Phase::Submitting)
        {
            return None;
        }
        Some(self.token())
    }

    /// The agent keeps one request: a different id means ours was replaced, so the open form is swapped for the new
    /// one (I-3). Returns whether a new session was presented.
    pub fn finish_check(
        &mut self,
        token: Token,
        request: Option<FormRequest>,
        now: DateTime<Utc>,
        after_stale_submit: bool,
    ) -> bool {
        let Some(request) = request else {
            return false;
        };
        if DataOperationLock::is_busy(&self.store_path)
            || token != self.token()
            || self.session.as_ref().map(|s| s.phase()) == Some(&Phase::Submitting)
        {
            return false;
        }
        let Ok(mut next) =
            FormSession::from_request(&request, now, PreviewSources::load(&self.store_path))
        else {
            return false;
        };
        if self.session.as_ref().map(|s| s.id.as_str()) == Some(next.id.as_str()) {
            return false;
        }
        if let Some(shown) = self.session.as_mut() {
            if shown.phase == Phase::Editing || after_stale_submit {
                shown.mark_replaced();
                next.message = Some(format!(
                    "A newer request replaced the form for {}; nothing was typed from it.",
                    shown.shortcut
                ));
            }
        }
        self.session = Some(next);
        self.generation += 1;
        if let (Some(present), Some(s)) = (self.on_present.as_mut(), self.session.as_ref()) {
            present(s);
        }
        true
    }

    /// An agent event (`Reply::PresentForm`).
    pub fn present(&mut self, request: FormRequest, now: DateTime<Utc>) -> bool {
        match self.begin_check() {
            Some(token) => self.finish_check(token, Some(request), now, false),
            None => false,
        }
    }

    /// Fetches and shows the waiting request (at launch, after a stale submit, when the window closes). Blocking.
    pub fn check_pending(&mut self, now: DateTime<Utc>, after_stale_submit: bool) -> bool {
        let Some(token) = self.begin_check() else {
            return false;
        };
        let Some(transport) = self.transport() else {
            return false;
        };
        let request = transport.pending_form();
        self.finish_check(token, request, now, after_stale_submit)
    }

    /// When the open session expires (schedule a one-shot timer), None without an open session.
    pub fn next_expiry(&self) -> Option<DateTime<Utc>> {
        self.session
            .as_ref()
            .filter(|s| *s.phase() == Phase::Editing && !s.is_trial())
            .map(|s| s.expires_at)
    }

    pub fn tick(&mut self, now: DateTime<Utc>) {
        if let Some(s) = self.session.as_mut() {
            s.expire(now);
        }
    }

    /// `id`: the form the user submitted; nothing is sent if it was replaced meanwhile. Returns the step and the token
    /// for `finish_submit`.
    pub fn begin_submit(
        &mut self,
        id: Option<&str>,
        transport_available: bool,
        now: DateTime<Utc>,
    ) -> Option<(SubmitStep, Token)> {
        let token = self.token();
        let s = self.session.as_mut()?;
        if id.is_some_and(|id| id != s.id) {
            return None;
        }
        Some((s.begin_submit(transport_available, now), token))
    }

    pub fn finish_submit(
        &mut self,
        token: Token,
        reply: Option<FormReply>,
    ) -> Option<SubmitOutcome> {
        if token != self.token() {
            return None;
        }
        let phase = self.session.as_mut()?.finish_submit(reply);
        Some(SubmitOutcome {
            recheck: phase == Phase::Expired,
            phase,
        })
    }

    /// Blocking `begin_submit` + transport + `finish_submit` (+ the re-check after a stale submit).
    pub fn submit(&mut self, id: Option<&str>, now: DateTime<Utc>) {
        let transport = self.transport();
        let Some((step, token)) = self.begin_submit(id, transport.is_some(), now) else {
            return;
        };
        let expired = match step {
            SubmitStep::Done(p) => p == Phase::Expired,
            SubmitStep::Send { id, values } => {
                let reply = transport.as_ref().and_then(|t| t.submit_form(&id, values));
                self.finish_submit(token, reply).is_some_and(|o| o.recheck)
            }
        };
        if expired && token == self.token() {
            self.check_pending(now, true);
        }
    }

    /// Cancels the open session; returns the id to tell the agent (send it with the transport off the main thread).
    pub fn cancel(&mut self) -> Option<String> {
        self.session.as_mut()?.cancel()
    }

    /// The window closes: an open request is cancelled. Returns the id to tell the agent and the token for
    /// `finish_close`.
    pub fn begin_close(&mut self) -> (Option<String>, Token) {
        let id = self.session.as_mut().and_then(|s| s.cancel());
        (id, self.token())
    }

    /// Releases the session (and its values) unless a new request appeared while the cancellation was in flight.
    /// Returns whether it was released; then check for a request that arrived meanwhile.
    pub fn finish_close(&mut self, token: Token) -> bool {
        if token != self.token() {
            return false;
        }
        self.session = None;
        self.generation += 1;
        true
    }

    /// Blocking `begin_close` + cancel + `finish_close` + `check_pending`.
    pub fn close(&mut self, now: DateTime<Utc>) {
        let (id, token) = self.begin_close();
        if let (Some(id), Some(t)) = (id, self.transport()) {
            let _ = t.cancel_form(&id);
        }
        if self.finish_close(token) {
            self.check_pending(now, false);
        }
    }
}
