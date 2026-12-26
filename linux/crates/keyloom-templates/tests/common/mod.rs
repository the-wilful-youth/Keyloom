#![allow(dead_code)]

use std::collections::HashMap;

use chrono::{DateTime, TimeZone, Utc};
use keyloom_templates::*;
use uuid::Uuid;

/// 2026-01-31 10:15:00 UTC, a Saturday and a month end, for calendar arithmetic.
pub fn fixed_now() -> DateTime<Utc> {
    Utc.timestamp_opt(1_769_854_500, 0).unwrap()
}

pub fn tz(id: &str) -> Tz {
    id.parse().unwrap()
}

/// The Swift tests' base context: fixed clock, en_US_POSIX, UTC, first random choice, a fixed UUID.
pub fn context<'a>() -> TemplateContext<'a> {
    TemplateContext {
        now: fixed_now(),
        locale: Locale::new("en_US_POSIX"),
        time_zone: Tz::UTC,
        random_index: Box::new(|_| 0),
        uuid: Box::new(|| Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap()),
        ..TemplateContext::default()
    }
}

pub fn with_values<'a>(values: &[(&str, TemplateFieldValue)]) -> TemplateContext<'a> {
    TemplateContext {
        field_values: values_map(values),
        ..context()
    }
}

pub fn values_map(values: &[(&str, TemplateFieldValue)]) -> HashMap<String, TemplateFieldValue> {
    values
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect()
}

pub fn t(s: &str) -> TemplateFieldValue {
    TemplateFieldValue::Text(s.to_string())
}

pub fn list(items: &[&str]) -> TemplateFieldValue {
    TemplateFieldValue::List(items.iter().map(|s| s.to_string()).collect())
}

pub fn eval(source: &str, ctx: &TemplateContext<'_>) -> Result<TemplateOutput, TemplateError> {
    TemplateEngine::evaluate(
        &TemplateCompiler::compile(source)?,
        None,
        ctx,
        MissingFieldBehavior::Fail,
    )
}

pub fn run(source: &str) -> String {
    eval(source, &context())
        .unwrap_or_else(|e| panic!("{source}: {e}"))
        .text
}

pub fn run_with(source: &str, ctx: &TemplateContext<'_>) -> String {
    eval(source, ctx)
        .unwrap_or_else(|e| panic!("{source}: {e}"))
        .text
}

pub fn eval_error(source: &str, ctx: &TemplateContext<'_>) -> Option<String> {
    eval(source, ctx).err().map(|e| e.message)
}

pub fn compile_error(source: &str) -> Option<String> {
    TemplateCompiler::compile(source).err().map(|e| e.message)
}

pub fn has(s: Option<String>, needle: &str) -> bool {
    s.is_some_and(|s| s.contains(needle))
}

pub fn chars(s: &str) -> usize {
    use unicode_segmentation::UnicodeSegmentation;
    s.graphemes(true).count()
}

pub fn utf16(s: &str) -> usize {
    s.encode_utf16().count()
}

pub fn within_caps(s: &str) -> bool {
    chars(s) <= TemplateLimits::OUTPUT_LENGTH && utf16(s) <= TemplateLimits::OUTPUT_UTF16
}
