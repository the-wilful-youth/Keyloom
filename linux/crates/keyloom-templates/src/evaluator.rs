//! Evaluation of compiled templates (port of `TemplateEvaluator.swift`).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::time::Instant;

use chrono::{DateTime, Utc};
use chrono_tz::Tz;
use uuid::Uuid;

use crate::ast::{CompiledTemplate, TemplateCall, TemplateError, TemplateLimits, TemplateNode};
use crate::compiler::{DateArguments, TemplateFunctions};
use crate::dates;
use crate::decimal::Decimal;
use crate::fields::{FieldResolver, TemplateFieldValue};
use crate::locale::Locale;
use crate::text::{char_count, graphemes, is_newline, trim_whitespace_and_newlines, utf16_len};
use crate::values::{TemplateNumber, Value};

/// Looks up a nested snippet by shortcut.
pub type SnippetLookup<'a> = Box<dyn Fn(&str) -> Option<TemplateSnippetSource> + 'a>;
/// Reserves the next value of a named counter.
pub type CounterReserve<'a> = Box<dyn Fn(&str) -> Result<i64, TemplateError> + 'a>;

/// Everything a template may observe or change, injected so evaluation is deterministic in tests and side-effect free
/// in the editor preview. Closures are called only when the template needs them (the clipboard at most once).
pub struct TemplateContext<'a> {
    pub now: DateTime<Utc>,
    pub locale: Locale,
    pub time_zone: Tz,
    pub variables: HashMap<String, String>,
    /// The clipboard's text (the agent provides it); None when it has none.
    pub clipboard: Box<dyn Fn() -> Option<String> + 'a>,
    pub snippet: SnippetLookup<'a>,
    /// Reserves the next value of a counter. The agent wraps this in a database transaction it commits only after the
    /// whole evaluation succeeds; the preview returns the would-be value without writing.
    pub counter: CounterReserve<'a>,
    /// A uniformly random index in 0..<n.
    pub random_index: Box<dyn Fn(usize) -> usize + 'a>,
    pub uuid: Box<dyn Fn() -> Uuid + 'a>,
    /// Monotonic nanoseconds, for the evaluation time limit.
    pub clock: Box<dyn Fn() -> u64 + 'a>,
    /// Values entered in the template's form, by field name.
    pub field_values: HashMap<String, TemplateFieldValue>,
}

/// Monotonic nanoseconds since the first call.
pub fn monotonic_nanos() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
}

impl Default for TemplateContext<'_> {
    fn default() -> Self {
        TemplateContext {
            now: Utc::now(),
            locale: Locale::current(),
            time_zone: dates::current_time_zone(),
            variables: HashMap::new(),
            clipboard: Box::new(|| None),
            snippet: Box::new(|_| None),
            counter: Box::new(|_| Err(TemplateError::new("counters are not available here"))),
            random_index: Box::new(|n| (Uuid::new_v4().as_u128() % n.max(1) as u128) as usize),
            uuid: Box::new(Uuid::new_v4),
            clock: Box::new(monotonic_nanos),
            field_values: HashMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateSnippetSource {
    Plain(String),
    Template(Arc<CompiledTemplate>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateOutput {
    pub text: String,
    /// Characters (grapheme clusters) between `{cursor}` and the end of `text`; None without a cursor.
    pub cursor_from_end: Option<usize>,
}

/// What evaluation does with a field that has no value and no default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MissingFieldBehavior {
    /// Validate all fields first (`validate_fields`); any problem, such as a missing required value, is an error.
    /// Optional fields without a value are empty.
    #[default]
    Fail,
    /// For previews: no validation; fields without a value or default render as `‹label›`.
    Placeholder,
}

pub struct TemplateEngine;

impl TemplateEngine {
    /// Evaluates a compiled template, all or nothing: either the full output or an error, never a partial result.
    pub fn evaluate(
        template: &CompiledTemplate,
        shortcut: Option<&str>,
        context: &TemplateContext<'_>,
        missing_fields: MissingFieldBehavior,
    ) -> Result<TemplateOutput, TemplateError> {
        let mut fields = HashMap::new();
        let placeholders = missing_fields == MissingFieldBehavior::Placeholder;
        if template.is_interactive() {
            if missing_fields == MissingFieldBehavior::Fail {
                let errors = Self::validate_fields_of(&context.field_values, &template.fields);
                if let Some(field) = template
                    .fields
                    .iter()
                    .find(|f| errors.contains_key(&f.name))
                {
                    return Err(TemplateError::new(format!(
                        "field “{}”: {}",
                        field.label.as_deref().unwrap_or(&field.name),
                        errors[&field.name]
                    )));
                }
            }
            fields = FieldResolver::new(&template.fields, &context.field_values, placeholders)
                .all_values();
        }
        let mut evaluator = Evaluator::new(context, fields, placeholders, false);
        if let Some(shortcut) = shortcut {
            evaluator.stack = vec![shortcut.to_string()];
        }
        let (text, cursor) = evaluator.sequence(&template.nodes, true)?;
        let cursor_from_end = cursor.map(|c| characters_after(c, &text));
        Ok(TemplateOutput {
            text,
            cursor_from_end,
        })
    }
}

/// Characters from a UTF-16 offset to the end; an offset inside a character (pieces that merged into one grapheme,
/// such as two flag halves) counts that whole character, so the cursor lands before it.
pub(crate) fn characters_after(utf16_offset: usize, text: &str) -> usize {
    let mut end = 0;
    let mut n = 0;
    for g in graphemes(text) {
        end += utf16_len(g);
        if end > utf16_offset {
            n += 1;
        }
    }
    n
}

/// Longer than the output limits in characters or UTF-16 units (S-02).
pub(crate) fn too_long(s: &str) -> bool {
    utf16_len(s) > TemplateLimits::OUTPUT_UTF16 || char_count(s) > TemplateLimits::OUTPUT_LENGTH
}

fn too_long_error() -> TemplateError {
    TemplateError::new(format!(
        "the expansion would be longer than {} characters",
        TemplateLimits::OUTPUT_LENGTH
    ))
}

pub(crate) struct Evaluator<'c, 'a> {
    context: &'c TemplateContext<'a>,
    /// Effective field values (visibility and defaults applied) of the template being evaluated.
    fields: HashMap<String, Value>,
    placeholders: bool,
    /// Field conditions: only pure functions may run (re-checked here because condition sources may come over IPC).
    condition_mode: bool,
    stack: Vec<String>,
    items: Vec<String>,
    pub(crate) steps: usize,
    deadline: u64,
    clipboard_read: bool,
    clipboard_value: Option<String>,
}

type Piece = (Value, Option<usize>);

impl<'c, 'a> Evaluator<'c, 'a> {
    /// For field conditions: no clipboard, counters, snippets or locale-dependent behaviour.
    pub(crate) fn pure_context() -> TemplateContext<'static> {
        TemplateContext {
            now: DateTime::<Utc>::UNIX_EPOCH,
            locale: Locale::new("en_US_POSIX"),
            time_zone: Tz::UTC,
            random_index: Box::new(|_| 0),
            uuid: Box::new(Uuid::nil),
            clock: Box::new(|| 0),
            ..TemplateContext::default()
        }
    }

    pub(crate) fn new(
        context: &'c TemplateContext<'a>,
        fields: HashMap<String, Value>,
        placeholders: bool,
        condition_mode: bool,
    ) -> Self {
        let deadline = (context.clock)() + (TemplateLimits::EVALUATION_SECONDS * 1e9) as u64;
        Evaluator {
            context,
            fields,
            placeholders,
            condition_mode,
            stack: Vec::new(),
            items: Vec::new(),
            steps: 0,
            deadline,
            clipboard_read: false,
            clipboard_value: None,
        }
    }

    /// Evaluates a node sequence. Returns the text and, if `{cursor}` occurred (only where allowed), its UTF-16 offset
    /// (pieces may merge into one grapheme when joined, so character counts of the pieces don't add up).
    pub(crate) fn sequence(
        &mut self,
        nodes: &[TemplateNode],
        cursor_allowed: bool,
    ) -> Result<(String, Option<usize>), TemplateError> {
        let mut out = String::new();
        let (mut count, mut units) = (0usize, 0usize);
        let mut cursor: Option<usize> = None;
        let mut append =
            |out: &mut String, s: &str, units: &mut usize| -> Result<(), TemplateError> {
                count += char_count(s);
                *units += utf16_len(s);
                if count > TemplateLimits::OUTPUT_LENGTH || *units > TemplateLimits::OUTPUT_UTF16 {
                    return Err(too_long_error());
                }
                out.push_str(s);
                Ok(())
            };
        for node in nodes {
            match node {
                TemplateNode::Text(t) => append(&mut out, t, &mut units)?,
                TemplateNode::Call(call) if call.name == "cursor" => {
                    if !cursor_allowed {
                        return Err(TemplateError::at(
                            "{cursor} can't be inside another function",
                            Some(call.position),
                        ));
                    }
                    if cursor.is_some() {
                        return Err(TemplateError::at(
                            "{cursor} can be used only once",
                            Some(call.position),
                        ));
                    }
                    cursor = Some(units);
                }
                TemplateNode::Call(call) => {
                    let (value, nested_cursor) =
                        self.evaluate(call, cursor_allowed && cursor.is_none())?;
                    if let Some(nested) = nested_cursor {
                        if cursor.is_some() {
                            return Err(TemplateError::at(
                                "{cursor} can be used only once",
                                Some(call.position),
                            ));
                        }
                        cursor = Some(units + nested);
                    }
                    append(&mut out, &value.text(), &mut units)?;
                }
            }
        }
        Ok((out, cursor))
    }

    /// A node sequence as a value: exactly one expression keeps its type; anything else is text.
    pub(crate) fn value(&mut self, nodes: &[TemplateNode]) -> Result<Value, TemplateError> {
        if let [TemplateNode::Call(call)] = nodes {
            if call.name != "cursor" {
                return Ok(self.evaluate(call, false)?.0);
            }
        }
        Ok(Value::Text(self.sequence(nodes, false)?.0))
    }

    fn argument(&mut self, call: &TemplateCall, i: usize) -> Result<String, TemplateError> {
        Ok(self.sequence(&call.arguments[i], false)?.0)
    }

    fn arg_value(&mut self, call: &TemplateCall, i: usize) -> Result<Value, TemplateError> {
        self.value(&call.arguments[i])
    }

    fn evaluate(
        &mut self,
        call: &TemplateCall,
        cursor_allowed: bool,
    ) -> Result<Piece, TemplateError> {
        self.steps += 1;
        if self.steps > TemplateLimits::EVALUATED_EXPRESSIONS {
            return Err(TemplateError::new(format!(
                "the template evaluates more than {} expressions",
                TemplateLimits::EVALUATED_EXPRESSIONS
            )));
        }
        if self.steps % 32 == 0 && (self.context.clock)() > self.deadline {
            return Err(TemplateError::new(format!(
                "the template took longer than {} ms to evaluate",
                (TemplateLimits::EVALUATION_SECONDS * 1000.0) as i64
            )));
        }
        if self.condition_mode && !TemplateFunctions::is_condition_function(&call.name) {
            return Err(TemplateError::at(
                format!("{{{}}} can't be used in a field condition", call.name),
                Some(call.position),
            ));
        }
        // Condition sources may be uncompiled (IPC), so the arity compile() enforces is re-checked before indexing arguments.
        if self.condition_mode {
            if let Some(spec) = TemplateFunctions::spec(&call.name) {
                if !(spec.min_arguments..=spec.max_arguments).contains(&call.arguments.len()) {
                    let message = format!("{{{}}} {}", call.name, spec.arity_description());
                    return Err(TemplateError::at(message, Some(call.position)));
                }
            }
        }
        let text = |s: String| -> Result<Piece, TemplateError> { Ok((Value::Text(s), None)) };
        let locale = &self.context.locale;
        match call.name.as_str() {
            "date" | "time" => text(self.format_date(call, call.name == "time")?),
            "clipboard" => {
                if !self.clipboard_read {
                    self.clipboard_value = (self.context.clipboard)();
                    self.clipboard_read = true;
                    if self.clipboard_value.as_deref().is_some_and(too_long) {
                        return Err(TemplateError::at(
                            "the clipboard text is longer than the expansion limit",
                            Some(call.position),
                        ));
                    }
                }
                if let Some(value) = self.clipboard_value.clone().filter(|v| !v.is_empty()) {
                    return text(value);
                }
                if !call.arguments.is_empty() {
                    return text(self.argument(call, 0)?);
                }
                Err(TemplateError::at(
                    "the clipboard has no text",
                    Some(call.position),
                ))
            }
            "var" => {
                let name = call.literal(0).unwrap_or_default();
                if let Some(value) = self.context.variables.get(&name) {
                    if too_long(value) {
                        return Err(TemplateError::at(
                            format!("variable “{name}” is longer than the expansion limit"),
                            Some(call.position),
                        ));
                    }
                    return text(value.clone());
                }
                if call.arguments.len() > 1 {
                    return text(self.argument(call, 1)?);
                }
                Err(TemplateError::at(
                    format!("variable “{name}” isn't set and has no default"),
                    Some(call.position),
                ))
            }
            "uuid" => text(
                (self.context.uuid)()
                    .hyphenated()
                    .encode_upper(&mut Uuid::encode_buffer())
                    .to_string(),
            ),
            "random" => {
                let n = call.arguments.len();
                let index = (self.context.random_index)(n).min(n - 1);
                Ok((self.arg_value(call, index)?, None))
            }
            "upper" => {
                let s = self.argument(call, 0)?;
                text(locale.uppercase(&s))
            }
            "lower" => {
                let s = self.argument(call, 0)?;
                text(locale.lowercase(&s))
            }
            "title" => {
                let s = self.argument(call, 0)?;
                text(locale.capitalized(&s))
            }
            "trim" => {
                let s = self.argument(call, 0)?;
                text(trim_whitespace_and_newlines(&s).to_string())
            }
            "snippet" => {
                let (s, cursor) = self.nested_snippet(call, cursor_allowed)?;
                Ok((Value::Text(s), cursor))
            }
            "counter" => {
                let value = (self.context.counter)(&call.literal(0).unwrap_or_default())?;
                let width = call
                    .literal(1)
                    .and_then(|w| crate::compiler::swift_int(&w))
                    .unwrap_or(0)
                    .max(0) as usize;
                let digits = value.unsigned_abs().to_string();
                let padded = "0".repeat(width.saturating_sub(digits.len())) + &digits;
                text(if value < 0 {
                    format!("-{padded}")
                } else {
                    padded
                })
            }
            "value" | "field" | "textarea" | "number" | "select" | "radio" | "checkbox"
            | "multiselect" | "datefield" | "timefield" => Ok((self.field_value(call)?, None)),
            "item" => match self.items.last() {
                Some(item) => text(item.clone()),
                None => Err(TemplateError::at(
                    "{item} can be used only inside {each}",
                    Some(call.position),
                )),
            },
            "each" => text(self.each(call)?),
            "repeat" => text(self.repeat_body(call)?),
            "note" => text(String::new()),
            "error" => {
                // stops the whole expansion with the author's message (e.g. inside {if}: validation)
                let message = self.argument(call, 0)?;
                let message = trim_whitespace_and_newlines(&message);
                let message = if message.is_empty() {
                    "the snippet stopped with an error"
                } else {
                    message
                };
                Err(TemplateError::at(message, Some(call.position)))
            }
            "format" => text(self.format_number(call)?),
            _ => {
                if let Some(result) = self.logic(call)? {
                    return Ok((Value::Bool(result), None));
                }
                Ok((self.arithmetic(call)?, None))
            }
        }
    }

    /// Field functions insert the field's effective value; `{value}` reads it without declaring the field.
    fn field_value(&mut self, call: &TemplateCall) -> Result<Value, TemplateError> {
        let name = call.literal(0).unwrap_or_default();
        if let Some(value) = self.fields.get(&name) {
            return Ok(value.clone());
        }
        if self.condition_mode {
            return Ok(Value::Text(String::new()));
        }
        // Not a field of the template being evaluated: a field used inside a nested snippet.
        if let Some(value) = self
            .context
            .field_values
            .get(&name)
            .map(Value::from)
            .filter(|v| !v.is_empty())
        {
            return Ok(value);
        }
        if self.placeholders {
            return Ok(Value::Missing(name));
        }
        Err(TemplateError::at(
            format!(
                "field “{name}” has no value; fields used in nested snippets must also be defined in the main template"
            ),
            Some(call.position),
        ))
    }

    /// Conditionals that return a boolean; None when `call` isn't one. Arguments are evaluated lazily, left to right.
    fn logic(&mut self, call: &TemplateCall) -> Result<Option<bool>, TemplateError> {
        use crate::text::{contains, has_prefix, has_suffix, swift_eq};
        Ok(Some(match call.name.as_str() {
            "eq" | "neq" => {
                let (a, b) = (self.arg_value(call, 0)?, self.arg_value(call, 1)?);
                let equal = match (a.number(), b.number()) {
                    (Some(x), Some(y)) => x == y,
                    _ => swift_eq(&a.operand(), &b.operand()),
                };
                if call.name == "eq" { equal } else { !equal }
            }
            "gt" | "gte" | "lt" | "lte" => {
                let (a, b) = (self.arg_value(call, 0)?, self.arg_value(call, 1)?);
                if a.is_missing() || b.is_missing() {
                    return Ok(Some(false));
                }
                let (x, y) = (number(&a, call)?, number(&b, call)?);
                match call.name.as_str() {
                    "gt" => x > y,
                    "gte" => x >= y,
                    "lt" => x < y,
                    _ => x <= y,
                }
            }
            "contains" => {
                let a = self.arg_value(call, 0)?;
                let b = self.arg_value(call, 1)?.operand();
                if let Value::List(l) = &a {
                    l.iter().any(|x| swift_eq(x, &b))
                } else {
                    b.is_empty() || contains(&a.operand(), &b)
                }
            }
            "startswith" => {
                let a = self.arg_value(call, 0)?.operand();
                has_prefix(&a, &self.arg_value(call, 1)?.operand())
            }
            "endswith" => {
                let a = self.arg_value(call, 0)?.operand();
                has_suffix(&a, &self.arg_value(call, 1)?.operand())
            }
            "empty" => self.arg_value(call, 0)?.is_empty(),
            "not" => !self.arg_value(call, 0)?.is_truthy(),
            "and" => {
                for i in 0..call.arguments.len() {
                    if !self.arg_value(call, i)?.is_truthy() {
                        return Ok(Some(false));
                    }
                }
                true
            }
            "or" => {
                for i in 0..call.arguments.len() {
                    if self.arg_value(call, i)?.is_truthy() {
                        return Ok(Some(true));
                    }
                }
                false
            }
            _ => return Ok(None),
        }))
    }

    fn arithmetic(&mut self, call: &TemplateCall) -> Result<Value, TemplateError> {
        if call.name == "if" {
            // lazy: only the chosen branch is evaluated
            if self.arg_value(call, 0)?.is_truthy() {
                return self.arg_value(call, 1);
            }
            return if call.arguments.len() > 2 {
                self.arg_value(call, 2)
            } else {
                Ok(Value::Text(String::new()))
            };
        }
        let mut values = Vec::new();
        for i in 0..call.arguments.len() {
            if call.name != "round" || i == 0 {
                values.push(self.arg_value(call, i)?);
            }
        }
        if let Some(missing) = values.iter().find(|v| v.is_missing()) {
            return Ok(missing.clone());
        }
        let numbers = values
            .iter()
            .map(|v| number(v, call))
            .collect::<Result<Vec<_>, _>>()?;
        let fold = |f: fn(Decimal, Decimal) -> Option<Decimal>| {
            numbers[1..]
                .iter()
                .try_fold(numbers[0], |acc, &x| f(acc, x))
        };
        let result = match call.name.as_str() {
            "add" => fold(Decimal::add),
            "mul" => fold(Decimal::mul),
            "sub" => numbers[0].sub(numbers[1]),
            "div" => {
                if numbers[1].is_zero() {
                    return Err(TemplateError::at(
                        "{div}: division by zero",
                        Some(call.position),
                    ));
                }
                numbers[0].div(numbers[1])
            }
            "min" => numbers.iter().min().copied(),
            "max" => numbers.iter().max().copied(),
            "num" => Some(numbers[0]),
            "round" => {
                let places = call
                    .literal(1)
                    .and_then(|p| crate::compiler::swift_int(&p))
                    .unwrap_or(0) as i32;
                let rounded = numbers[0].rounded(places); // half away from zero
                return Ok(Value::Number(rounded, Some(places)));
            }
            _ => {
                // compile() rejects these first
                return Err(TemplateError::at(
                    format!("unknown function “{}”", call.name),
                    Some(call.position),
                ));
            }
        };
        Ok(Value::Number(TemplateNumber::checked(result, call)?, None))
    }

    /// `{each:LIST|BODY|SEPARATOR}`: BODY once per item (a list, or the non-empty lines of text), `{item}` bound.
    fn each(&mut self, call: &TemplateCall) -> Result<String, TemplateError> {
        let list: Vec<String> = match self.arg_value(call, 0)? {
            Value::List(l) => l,
            // Swift splits Characters with `isNewline` and drops lines whose Characters are all whitespace.
            Value::Text(s) => s
                .split(is_newline)
                .filter(|line| {
                    !graphemes(line).all(|g| g.chars().next().is_some_and(char::is_whitespace))
                })
                .map(str::to_string)
                .collect(),
            Value::Missing(_) => Vec::new(),
            Value::Number(..) | Value::Bool(_) => {
                return Err(TemplateError::at(
                    "{each} needs a list or lines of text",
                    Some(call.position),
                ));
            }
        };
        if list.len() > TemplateLimits::EACH_ITEMS {
            return Err(TemplateError::at(
                format!(
                    "{{each}}: the list has {} items; the limit is {}",
                    list.len(),
                    TemplateLimits::EACH_ITEMS
                ),
                Some(call.position),
            ));
        }
        self.joined(&list, call)
    }

    /// `{repeat:COUNT|BODY|SEPARATOR}`: BODY COUNT times (0…100), `{item}` bound to 1, 2, 3…
    fn repeat_body(&mut self, call: &TemplateCall) -> Result<String, TemplateError> {
        let raw = self.arg_value(call, 0)?;
        if raw.is_missing() {
            return Ok(String::new());
        }
        let count = number(&raw, call)?;
        let n = count
            .to_i64()
            .filter(|n| {
                (0..=TemplateLimits::EACH_ITEMS as i64).contains(n) && count == count.rounded(0)
            })
            .ok_or_else(|| {
                TemplateError::at(
                    format!(
                        "{{repeat}} needs a whole number from 0 to {}",
                        TemplateLimits::EACH_ITEMS
                    ),
                    Some(call.position),
                )
            })?;
        let list: Vec<String> = (1..=n).map(|i| i.to_string()).collect();
        self.joined(&list, call)
    }

    /// BODY (argument 1) once per item with `{item}` bound, joined with SEPARATOR (argument 2), within the output limits.
    fn joined(&mut self, list: &[String], call: &TemplateCall) -> Result<String, TemplateError> {
        let separator = if list.len() > 1 && call.arguments.len() > 2 {
            self.argument(call, 2)?
        } else {
            String::new()
        };
        let mut out = String::new();
        let (mut length, mut units) = (0, 0);
        for (i, item) in list.iter().enumerate() {
            self.items.push(item.clone());
            let body = self.argument(call, 1);
            self.items.pop();
            let part = if i > 0 {
                separator.clone()
            } else {
                String::new()
            } + &body?;
            length += char_count(&part);
            units += utf16_len(&part);
            if length > TemplateLimits::OUTPUT_LENGTH || units > TemplateLimits::OUTPUT_UTF16 {
                return Err(too_long_error());
            }
            out.push_str(&part);
        }
        Ok(out)
    }

    fn nested_snippet(
        &mut self,
        call: &TemplateCall,
        cursor_allowed: bool,
    ) -> Result<(String, Option<usize>), TemplateError> {
        let shortcut = call.literal(0).unwrap_or_default();
        if self.stack.contains(&shortcut) {
            let mut path = self.stack.clone();
            path.push(shortcut);
            return Err(TemplateError::at(
                format!("circular snippet reference: {}", path.join(" → ")),
                Some(call.position),
            ));
        }
        if self.stack.len() >= TemplateLimits::SNIPPET_DEPTH {
            return Err(TemplateError::at(
                format!(
                    "snippets are nested more than {} levels deep",
                    TemplateLimits::SNIPPET_DEPTH
                ),
                Some(call.position),
            ));
        }
        let Some(source) = (self.context.snippet)(&shortcut) else {
            return Err(TemplateError::at(
                format!("snippet “{shortcut}” doesn't exist"),
                Some(call.position),
            ));
        };
        match source {
            TemplateSnippetSource::Plain(text) => Ok((text, None)),
            TemplateSnippetSource::Template(template) => {
                self.stack.push(shortcut.clone());
                let result = self.sequence(&template.nodes, cursor_allowed);
                self.stack.pop();
                result.map_err(|e| {
                    TemplateError::at(format!("in {shortcut}: {}", e.message), Some(call.position))
                })
            }
        }
    }

    /// `{format:NUMBER|PLACES|CURRENCY}`: grouped digits in the user's locale; PLACES fixed (default: the currency's own,
    /// else as many as needed, up to 10); rounding half away from zero, like {round}.
    fn format_number(&mut self, call: &TemplateCall) -> Result<String, TemplateError> {
        let raw = self.arg_value(call, 0)?;
        if raw.is_missing() {
            return Ok(raw.text());
        }
        let value = number(&raw, call)?;
        let places = call
            .literal(1)
            .and_then(|p| crate::compiler::swift_int(&p))
            .map(|p| p as usize);
        let currency = call
            .literal(2)
            .filter(|c| !c.is_empty())
            .map(|c| c.to_uppercase());
        Ok(self
            .context
            .locale
            .format_number(value, places, currency.as_deref()))
    }

    fn format_date(&self, call: &TemplateCall, time: bool) -> Result<String, TemplateError> {
        let raw: Vec<String> = (0..call.arguments.len())
            .map(|i| call.literal(i).unwrap_or_default())
            .collect();
        let args = DateArguments::new(&raw)?;
        let zone = args.time_zone.unwrap_or(self.context.time_zone);
        let calendar = dates::Calendar::new(zone, &self.context.locale);
        let mut date = self.context.now;
        for shift in &args.offsets {
            date = calendar.apply(*shift, date).ok_or_else(|| {
                TemplateError::at("date offset out of range", Some(call.position))
            })?;
        }
        if args.format == "iso" {
            return Ok(dates::iso8601(date, zone, time));
        }
        Ok(dates::format(
            date,
            &calendar,
            &self.context.locale,
            &args.format,
            time,
        ))
    }
}

fn number(value: &Value, call: &TemplateCall) -> Result<Decimal, TemplateError> {
    value.number().ok_or_else(|| {
        TemplateError::at(
            format!("{{{}}}: “{}” isn't a number", call.name, value.operand()),
            Some(call.position),
        )
    })
}
