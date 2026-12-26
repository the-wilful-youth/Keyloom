//! Template parser, validator and evaluator (port of KeyloomTemplates; docs/user-guide/templates.md).
//!
//! `TemplateCompiler::compile` parses and validates a snippet body at save time; `TemplateEngine::evaluate` expands
//! it with an injected `TemplateContext` (clock, locale, time zone, clipboard, counters, nested snippets, form
//! values), all or nothing. Forms use `TemplateEngine::visible_fields` and `validate_fields`; the editor highlights
//! with `TemplateSyntax::spans`.

mod ast;
mod compiler;
mod dates;
mod decimal;
mod evaluator;
mod examples;
mod fields;
mod locale;
mod parser;
mod text;
mod values;

pub use ast::{
    CompiledTemplate, TemplateCall, TemplateError, TemplateLimits, TemplateNames, TemplateNode,
};
pub use compiler::TemplateCompiler;
pub use dates::current_time_zone;
pub use evaluator::{
    CounterReserve, MissingFieldBehavior, SnippetLookup, TemplateContext, TemplateEngine,
    TemplateOutput, TemplateSnippetSource, monotonic_nanos,
};
pub use examples::{TemplateExample, TemplateExamples};
pub use fields::{FieldKind, TemplateField, TemplateFieldValue};
pub use locale::Locale;
pub use parser::{Span, SpanKind, TemplateSyntax};

/// Re-exported so callers can build a `TemplateContext` without depending on chrono-tz themselves.
pub use chrono_tz::Tz;

/// Internals for this crate's integration tests (the fuzzers use the registry, as the Swift tests do).
#[doc(hidden)]
pub mod testing {
    pub use crate::compiler::FUNCTION_NAMES;

    /// (min, max, literal argument indices) of a built-in function.
    pub fn arity(name: &str) -> Option<(usize, usize, &'static [usize])> {
        crate::compiler::TemplateFunctions::spec(name)
            .map(|s| (s.min_arguments, s.max_arguments, s.literal_arguments))
    }

    pub fn shortcut_problem(s: &str) -> Option<String> {
        keyloom_core::rules::shortcut_problem(s)
    }
}
