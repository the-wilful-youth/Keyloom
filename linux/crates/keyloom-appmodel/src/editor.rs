//! Draft of one snippet (port of `EditorModel.swift`) and side-effect-free template previews (`TemplatePreview`).
//! Validation, conflicts, template compilation and previews come from keyloom-core / keyloom-templates against the
//! library's current data, so the editor shows the same verdict the store will give on save.
//!
//! Threading: plain state on the GTK main loop; every method is synchronous and cheap (one compile per text change,
//! cached; saving is one SQLite transaction).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use keyloom_core::filter::ExpansionPreview;
use keyloom_core::{ShortcutTable, Snippet, Trigger, rules};
use keyloom_storage::StoreError;
use keyloom_templates::{
    CompiledTemplate, MissingFieldBehavior, TemplateCompiler, TemplateContext, TemplateEngine,
    TemplateError, TemplateField, TemplateFieldValue, TemplateOutput, TemplateSnippetSource,
};
use uuid::Uuid;

use crate::forms::{FormSession, PreviewSources};
use crate::library::SnippetLibrary;
use crate::user_message::UserMessage;

type Compiled = Result<Arc<CompiledTemplate>, TemplateError>;

pub struct EditorModel {
    is_new: bool,
    original: Snippet,
    pub draft: Snippet,
    /// The edited snippet's id (`draft.id` changes only when a snippet deleted elsewhere becomes a new one on save).
    snippet_id: Uuid,
    pub save_error: Option<String>,
    /// Preview with live values (real clipboard, real randomness) instead of samples; set only by an explicit user
    /// action.
    pub live_preview: bool,
    /// A duplicate is already unsaved work before its initial fields are edited.
    is_duplicate: bool,
    /// The last compile of `draft.content`, replaced whenever the text changes.
    compile_cache: RefCell<Option<(String, Compiled)>>,
}

impl std::fmt::Debug for EditorModel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditorModel")
            .field("snippet_id", &self.snippet_id)
            .field("is_new", &self.is_new)
            .field("is_dirty", &self.is_dirty())
            .finish_non_exhaustive()
    }
}

/// A fresh copy of `s` (new id, new dates) with the user-editable fields only.
fn copy_fields(s: &Snippet) -> Snippet {
    let mut c = Snippet::new(s.name.clone(), s.shortcut.clone(), s.content.clone());
    c.description = s.description.clone();
    c.folder_id = s.folder_id;
    c.is_template = s.is_template;
    c.trigger = s.trigger;
    c.enabled = s.enabled;
    c
}

impl EditorModel {
    pub fn new(snippet: Snippet, is_new: bool) -> Self {
        EditorModel {
            is_new,
            snippet_id: snippet.id,
            original: snippet.clone(),
            draft: snippet,
            save_error: None,
            live_preview: false,
            is_duplicate: false,
            compile_cache: RefCell::new(None),
        }
    }

    pub fn new_snippet(folder_id: Option<Uuid>, trigger: Trigger) -> Self {
        let mut s = Snippet::new("", "", "");
        s.folder_id = folder_id;
        s.trigger = trigger;
        Self::new(s, true)
    }

    /// An unsaved copy: same content and folder, new identity, no shortcut. The user must choose one, because any
    /// automatic variant of an immediate shortcut (e.g. "/sig2") would conflict with the original.
    pub fn duplicate(of: &Snippet) -> Self {
        let mut copy = copy_fields(of);
        copy.name = format!("{} copy", of.name);
        copy.shortcut = String::new();
        let mut model = Self::new(copy, true);
        model.is_duplicate = true;
        model
    }

    pub fn is_new(&self) -> bool {
        self.is_new
    }
    pub fn original(&self) -> &Snippet {
        &self.original
    }
    pub fn snippet_id(&self) -> Uuid {
        self.snippet_id
    }

    pub fn is_dirty(&self) -> bool {
        self.can_revert() || (self.is_new && self.is_duplicate)
    }

    pub fn can_revert(&self) -> bool {
        self.draft != self.original
    }

    fn compiled(&self) -> Compiled {
        if let Some((source, result)) = self.compile_cache.borrow().as_ref() {
            if *source == self.draft.content {
                return result.clone();
            }
        }
        let result = TemplateCompiler::compile(&self.draft.content).map(Arc::new);
        *self.compile_cache.borrow_mut() = Some((self.draft.content.clone(), result.clone()));
        result
    }

    /// Trimmed name (blank: the shortcut); blank description stored as None. The folder is referenced by id.
    pub fn normalized(&self) -> Snippet {
        let mut s = self.draft.clone();
        s.name = s.name.trim().to_owned();
        if s.name.is_empty() {
            s.name = s.shortcut.clone();
        }
        s.folder = None;
        s.description = s.description.filter(|d| !d.is_empty());
        s
    }

    pub fn template_error(&self) -> Option<String> {
        if !self.draft.is_template {
            return None;
        }
        self.compiled()
            .err()
            .map(|e| e.located(&self.draft.content))
    }

    pub fn validation_message(&self) -> Option<String> {
        if let Err(e) = rules::validate(&self.normalized()) {
            return Some(UserMessage::text(&e));
        }
        self.template_error()
    }

    pub fn conflict_message_among(&self, snippets: &[Snippet]) -> Option<String> {
        let others: Vec<Snippet> = snippets
            .iter()
            .filter(|s| s.id != self.draft.id)
            .cloned()
            .collect();
        self.conflict_message(&ShortcutTable::from_snippets(&others), None)
    }

    /// Same verdict as `conflict_message_among(library.snippets())`, from the library's per-revision shortcut table.
    pub fn conflict_message_in(&self, library: &SnippetLibrary) -> Option<String> {
        let excluding = library
            .snippet(Some(self.draft.id))
            .map(|s| (s.shortcut.clone(), s.trigger));
        self.conflict_message(
            &library.shortcut_table(),
            excluding.as_ref().map(|(s, t)| (s.as_str(), *t)),
        )
    }

    fn conflict_message(
        &self,
        table: &ShortcutTable,
        excluding: Option<(&str, Trigger)>,
    ) -> Option<String> {
        let s = self.normalized();
        if rules::shortcut_problem(&s.shortcut).is_some() {
            return None;
        }
        rules::conflicts_for(&s.shortcut, s.trigger, table, excluding)
            .first()
            .map(|c| c.to_string())
    }

    /// Template references to snippets that don't exist (a warning: they may be created later; expansion fails until
    /// then).
    pub fn missing_references_among(&self, snippets: &[Snippet]) -> Vec<String> {
        self.missing_references(&ShortcutTable::from_snippets(snippets).counts)
    }

    pub fn missing_references_in(&self, library: &SnippetLibrary) -> Vec<String> {
        self.missing_references(&library.shortcut_table().counts)
    }

    fn missing_references(&self, known: &HashMap<String, usize>) -> Vec<String> {
        if !self.draft.is_template {
            return Vec::new();
        }
        let Ok(t) = self.compiled() else {
            return Vec::new();
        };
        let mut missing: Vec<String> = t
            .snippet_references
            .iter()
            .filter(|r| !known.contains_key(*r))
            .cloned()
            .collect();
        missing.sort();
        missing
    }

    pub fn plain_preview(&self) -> Option<ExpansionPreview> {
        if self.draft.is_template {
            return None;
        }
        ExpansionPreview::new(&self.normalized(), " ")
    }

    /// Template preview: sample values unless `live_preview`; counters are peeked, never incremented.
    pub fn template_preview(
        &self,
        library: &SnippetLibrary,
        clipboard: &dyn Fn() -> Option<String>,
    ) -> Option<Result<TemplateOutput, TemplateError>> {
        if !self.draft.is_template {
            return None;
        }
        Some(match self.compiled() {
            Err(e) => Err(e),
            Ok(template) => TemplatePreview::evaluate_compiled(
                &template,
                &self.normalized().shortcut,
                library.snippets(),
                library.variables(),
                &|name| library.peek_counter(name),
                if self.live_preview {
                    PreviewMode::Live(clipboard)
                } else {
                    PreviewMode::Sample
                },
                Utc::now(),
                &HashMap::new(),
            ),
        })
    }

    /// Fields the template declares (for the Fields panel); empty for plain text or a template that doesn't compile.
    pub fn fields(&self) -> Vec<TemplateField> {
        if !self.draft.is_template {
            return Vec::new();
        }
        self.compiled()
            .map(|t| t.fields.clone())
            .unwrap_or_default()
    }

    /// "Try form": the same form the agent would show, with nothing sent anywhere and no counters or variables changed.
    pub fn trial_form(&self, library: &SnippetLibrary) -> Option<FormSession> {
        if !self.draft.is_template {
            return None;
        }
        let t = self.compiled().ok()?;
        if !t.is_interactive() {
            return None;
        }
        let normalized = self.normalized();
        Some(FormSession::trial(
            &normalized.shortcut,
            &normalized.name,
            &self.draft.content,
            t.fields.clone(),
            PreviewSources::from_library(library),
        ))
    }

    pub fn can_save_among(&self, snippets: &[Snippet]) -> bool {
        self.is_dirty()
            && self.validation_message().is_none()
            && self.conflict_message_among(snippets).is_none()
    }

    pub fn can_save_in(&self, library: &SnippetLibrary) -> bool {
        self.is_dirty()
            && self.validation_message().is_none()
            && self.conflict_message_in(library).is_none()
    }

    /// Returns true on success. A revision conflict (edited elsewhere meanwhile) is reported, not overwritten.
    pub fn save(&mut self, library: &mut SnippetLibrary) -> bool {
        match library.save(&self.normalized(), self.is_new) {
            Ok(saved) => {
                self.original = saved.clone();
                self.draft = saved;
                self.is_new = false;
                self.save_error = None;
                true
            }
            Err(e)
                if !self.is_new
                    && matches!(
                        e.downcast_ref::<StoreError>(),
                        Some(StoreError::NotFound(_))
                    ) =>
            {
                // Deleted elsewhere (CLI, sync, restore): keep the work as a new snippet. A new id, because the
                // tombstone keeps the old one.
                let copy = copy_fields(&self.draft);
                self.original = copy.clone();
                self.snippet_id = copy.id;
                self.draft = copy;
                self.is_new = true;
                self.is_duplicate = true; // unsaved work, so it stays dirty and savable
                self.save_error = Some(
                    "This snippet was deleted elsewhere. Save again to recreate it with your changes."
                        .into(),
                );
                false
            }
            Err(e) => {
                self.save_error = Some(UserMessage::text(e.as_ref())); // a revision conflict says "changed elsewhere … Revert"
                false
            }
        }
    }

    /// After this window itself changed the edited snippet (move, enable/disable, folder deleted) while the draft has
    /// unsaved edits: take the stored version and keep the user's edits on the fields they changed, so saving doesn't
    /// report a revision conflict for our own write. Never used for changes made elsewhere (those must conflict).
    pub fn rebase(&mut self, current: &Snippet) {
        if self.is_new || current.id != self.draft.id {
            return;
        }
        let (d, o) = (&self.draft, &self.original);
        let mut merged = current.clone();
        if d.name != o.name {
            merged.name = d.name.clone();
        }
        if d.shortcut != o.shortcut {
            merged.shortcut = d.shortcut.clone();
        }
        if d.content != o.content {
            merged.content = d.content.clone();
        }
        if d.description != o.description {
            merged.description = d.description.clone();
        }
        if d.folder_id != o.folder_id {
            merged.folder_id = d.folder_id;
        }
        if d.is_template != o.is_template {
            merged.is_template = d.is_template;
        }
        if d.trigger != o.trigger {
            merged.trigger = d.trigger;
        }
        if d.enabled != o.enabled {
            merged.enabled = d.enabled;
        }
        self.original = current.clone();
        self.draft = merged;
    }

    /// This window deleted folder `id`; the picker can't show it. A new or edited draft leaves it. A clean editor of a
    /// stored snippet is left untouched, so it stays clean and reloads the stored (now unfiled) version.
    pub fn folder_deleted(&mut self, id: Uuid) {
        if self.is_new && self.original.folder_id == Some(id) {
            self.original.folder_id = None;
        }
        if self.draft.folder_id == Some(id) && (self.is_new || self.is_dirty()) {
            self.draft.folder_id = None;
        }
    }

    pub fn revert(&mut self, library: &SnippetLibrary) {
        if !self.is_new {
            if let Some(current) = library.snippet(Some(self.draft.id)) {
                self.original = current.clone();
            }
        }
        self.draft = self.original.clone();
        self.save_error = None;
    }
}

/// Sample mode never reads the clipboard and uses fixed choices; live mode reads the clipboard through the closure
/// given (an explicit user action).
#[derive(Clone, Copy)]
pub enum PreviewMode<'a> {
    Sample,
    Live(&'a dyn Fn() -> Option<String>),
}

/// Side-effect-free template evaluation for the editor and forms. Counters are only peeked.
pub struct TemplatePreview;

impl TemplatePreview {
    pub const SAMPLE_CLIPBOARD: &'static str = "‹clipboard text›";

    #[allow(clippy::too_many_arguments)]
    pub fn evaluate(
        source: &str,
        shortcut: &str,
        snippets: &[Snippet],
        variables: &BTreeMap<String, String>,
        peek_counter: &dyn Fn(&str) -> i64,
        mode: PreviewMode<'_>,
        now: DateTime<Utc>,
        field_values: &HashMap<String, TemplateFieldValue>,
    ) -> Result<TemplateOutput, TemplateError> {
        let template = TemplateCompiler::compile(source)?;
        Self::evaluate_compiled(
            &template,
            shortcut,
            snippets,
            variables,
            peek_counter,
            mode,
            now,
            field_values,
        )
    }

    /// The same evaluation for an already compiled template (the editor's cached compile of its draft).
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_compiled(
        template: &CompiledTemplate,
        shortcut: &str,
        snippets: &[Snippet],
        variables: &BTreeMap<String, String>,
        peek_counter: &dyn Fn(&str) -> i64,
        mode: PreviewMode<'_>,
        now: DateTime<Utc>,
        field_values: &HashMap<String, TemplateFieldValue>,
    ) -> Result<TemplateOutput, TemplateError> {
        let mut by_shortcut: HashMap<&str, &Snippet> = HashMap::new();
        for s in snippets {
            by_shortcut.entry(s.shortcut.as_str()).or_insert(s);
        }
        let mut context = TemplateContext {
            now,
            variables: variables
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect(),
            field_values: field_values.clone(),
            ..TemplateContext::default()
        };
        context.snippet = Box::new(move |name| {
            let s = by_shortcut.get(name)?;
            if !s.is_template {
                return Some(TemplateSnippetSource::Plain(s.content.clone()));
            }
            TemplateCompiler::compile(&s.content)
                .ok()
                .map(|t| TemplateSnippetSource::Template(Arc::new(t)))
        });
        context.counter = Box::new(|name| Ok(peek_counter(name)));
        match mode {
            PreviewMode::Sample => {
                context.clipboard = Box::new(|| Some(Self::SAMPLE_CLIPBOARD.to_owned()));
                context.random_index = Box::new(|_| 0);
                context.uuid = Box::new(Uuid::nil);
            }
            PreviewMode::Live(clipboard) => context.clipboard = Box::new(clipboard),
        }
        // Placeholders: fields without a value preview as ‹label› instead of failing validation.
        TemplateEngine::evaluate(
            template,
            Some(shortcut),
            &context,
            MissingFieldBehavior::Placeholder,
        )
    }
}
