//! Form fields: definitions, validation, visibility and effective values (port of `TemplateFields.swift`).

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::ast::{
    CompiledTemplate, TemplateCall, TemplateError, TemplateLimits, TemplateNames, TemplateNode,
    literal,
};
use crate::evaluator::{Evaluator, TemplateEngine, too_long};
use crate::parser::TemplateParser;
use crate::text::{char_count, graphemes, swift_eq};
use crate::values::{TemplateNumber, Value};

/// A form field declared by a template (`{field:…}`, `{select:…}`, …). See docs/user-guide/templates.md, "Forms".
/// The JSON shape is the one Swift's `Codable` produces for `TemplateField`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateField {
    pub name: String,
    pub kind: FieldKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placeholder: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// Choices for select, radio and multiselect, in source order.
    pub options: Vec<String>,
    /// `Text` for text-like kinds (dates `yyyy-MM-dd`, times `HH:mm`), `List` for multiselect, `Bool` for checkbox.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_value: Option<TemplateFieldValue>,
    pub required: bool,
    /// Source of the `if=` condition: the field is shown, and its value used, only while this is true.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visible_if: Option<String>,
    /// Source of the `requiredif=` condition: the field is required while this is true (and it is visible).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub required_if: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    Text,
    Multiline,
    Number,
    Select,
    Radio,
    Checkbox,
    Multiselect,
    Date,
    Time,
}

impl FieldKind {
    pub const ALL: [FieldKind; 9] = [
        FieldKind::Text,
        FieldKind::Multiline,
        FieldKind::Number,
        FieldKind::Select,
        FieldKind::Radio,
        FieldKind::Checkbox,
        FieldKind::Multiselect,
        FieldKind::Date,
        FieldKind::Time,
    ];

    /// The Swift raw value (`text`, `multiline`, …).
    pub fn raw_value(self) -> &'static str {
        match self {
            FieldKind::Text => "text",
            FieldKind::Multiline => "multiline",
            FieldKind::Number => "number",
            FieldKind::Select => "select",
            FieldKind::Radio => "radio",
            FieldKind::Checkbox => "checkbox",
            FieldKind::Multiselect => "multiselect",
            FieldKind::Date => "date",
            FieldKind::Time => "time",
        }
    }
}

impl TemplateField {
    pub fn new(name: impl Into<String>, kind: FieldKind) -> Self {
        TemplateField {
            name: name.into(),
            kind,
            label: None,
            placeholder: None,
            help: None,
            options: Vec::new(),
            default_value: None,
            required: false,
            visible_if: None,
            required_if: None,
        }
    }
}

/// A value entered in a form: text for text, multiline, number, select, radio, date and time; a list for multiselect;
/// a boolean for checkbox. Serialized like Swift's `Codable` enum: `{"text":{"_0":"…"}}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateFieldValue {
    Text(String),
    List(Vec<String>),
    Bool(bool),
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum FieldValueRepr<T> {
    Text {
        #[serde(rename = "_0")]
        v: T,
    },
    List {
        #[serde(rename = "_0")]
        v: Vec<String>,
    },
    Bool {
        #[serde(rename = "_0")]
        v: bool,
    },
}

impl Serialize for TemplateFieldValue {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            TemplateFieldValue::Text(t) => FieldValueRepr::Text { v: t.as_str() },
            TemplateFieldValue::List(l) => FieldValueRepr::List { v: l.clone() },
            TemplateFieldValue::Bool(b) => FieldValueRepr::Bool { v: *b },
        }
        .serialize(s)
    }
}

impl<'de> Deserialize<'de> for TemplateFieldValue {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match FieldValueRepr::<String>::deserialize(d)? {
            FieldValueRepr::Text { v } => TemplateFieldValue::Text(v),
            FieldValueRepr::List { v } => TemplateFieldValue::List(v),
            FieldValueRepr::Bool { v } => TemplateFieldValue::Bool(v),
        })
    }
}

impl TemplateEngine {
    /// The fields a form should show for these values, in template order (`if=` conditions applied).
    pub fn visible_fields(
        template: &CompiledTemplate,
        values: &HashMap<String, TemplateFieldValue>,
    ) -> Vec<TemplateField> {
        Self::visible_fields_of(&template.fields, values)
    }

    /// Same as above, for a field list received without its template (e.g. over IPC).
    pub fn visible_fields_of(
        fields: &[TemplateField],
        values: &HashMap<String, TemplateFieldValue>,
    ) -> Vec<TemplateField> {
        let mut resolver = FieldResolver::new(fields, values, false);
        fields
            .iter()
            .filter(|f| resolver.state(&f.name).map(|s| s.visible).unwrap_or(true))
            .cloned()
            .collect()
    }

    /// Field name → problem, for visible fields only: required values (including `requiredif=`), numbers, option
    /// membership, date (`yyyy-MM-dd`) and time (`HH:mm`) formats, and the value's type. Empty when all is well.
    pub fn validate_fields(
        values: &HashMap<String, TemplateFieldValue>,
        template: &CompiledTemplate,
    ) -> HashMap<String, String> {
        Self::validate_fields_of(values, &template.fields)
    }

    pub fn validate_fields_of(
        values: &HashMap<String, TemplateFieldValue>,
        fields: &[TemplateField],
    ) -> HashMap<String, String> {
        let mut resolver = FieldResolver::new(fields, values, false);
        let mut errors = HashMap::new();
        for field in fields {
            let Some(state) = resolver.state(&field.name) else {
                continue;
            };
            if !state.visible {
                continue;
            }
            if let Some(problem) = values
                .get(&field.name)
                .and_then(|v| TemplateFields::problem(field, v))
            {
                errors.insert(field.name.clone(), problem);
            } else if state.required
                && if field.kind == FieldKind::Checkbox {
                    state.value != Value::Bool(true)
                } else {
                    state.value.is_empty()
                }
            {
                let message = if field.kind == FieldKind::Checkbox {
                    "must be checked"
                } else {
                    "a value is required"
                };
                errors.insert(field.name.clone(), message.to_string());
            }
        }
        errors
    }
}

pub(crate) struct TemplateFields;

pub(crate) struct Definition {
    pub(crate) field: TemplateField,
    pub(crate) visible_if: Option<Vec<TemplateNode>>,
    pub(crate) required_if: Option<Vec<TemplateNode>>,
}

const ATTRIBUTES: [&str; 7] = [
    "label",
    "placeholder",
    "help",
    "default",
    "required",
    "if",
    "requiredif",
];

impl TemplateFields {
    /// Function name → field kind.
    pub(crate) fn kind(function: &str) -> Option<FieldKind> {
        Some(match function {
            "field" => FieldKind::Text,
            "textarea" => FieldKind::Multiline,
            "number" => FieldKind::Number,
            "select" => FieldKind::Select,
            "radio" => FieldKind::Radio,
            "checkbox" => FieldKind::Checkbox,
            "multiselect" => FieldKind::Multiselect,
            "datefield" => FieldKind::Date,
            "timefield" => FieldKind::Time,
            _ => return None,
        })
    }

    /// `key=…` (lowercase ASCII key) or the bare word `required`; None for a positional argument.
    fn attribute(argument: &[TemplateNode]) -> Option<(String, Vec<TemplateNode>)> {
        let Some(TemplateNode::Text(t)) = argument.first() else {
            return None;
        };
        if argument.len() == 1 && t == "required" {
            return Some(("required".to_string(), Vec::new()));
        }
        // Characters (graphemes), as in Swift: "=" followed by a combining mark isn't "=".
        let mut key = String::new();
        let mut rest = None;
        for (i, g) in t.grapheme_indices_compat() {
            if g == "=" {
                rest = Some(&t[i + 1..]);
                break;
            }
            key.push_str(g);
        }
        let rest = rest?;
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_lowercase()) {
            return None;
        }
        let mut value = if rest.is_empty() {
            Vec::new()
        } else {
            vec![TemplateNode::Text(rest.to_string())]
        };
        value.extend(argument[1..].iter().cloned());
        Some((key, value))
    }

    /// Parses `{kind:name|positional…|key=value…}`. Errors carry no position; the compiler adds the call's.
    pub(crate) fn definition(
        call: &TemplateCall,
        kind: FieldKind,
    ) -> Result<Definition, TemplateError> {
        let func = format!("{{{}}}", call.name);
        let name = call.literal(0).unwrap_or_default();
        if !TemplateNames::is_valid(&name) {
            return Err(TemplateError::new(format!(
                "“{name}” isn't a valid field name"
            )));
        }
        let mut def = Definition {
            field: TemplateField::new(name.clone(), kind),
            visible_if: None,
            required_if: None,
        };
        let mut positional: Vec<String> = Vec::new();
        let mut defaults: Vec<String> = Vec::new();
        let mut seen: HashSet<String> = HashSet::new();
        for (index, argument) in call.arguments.iter().enumerate().skip(1) {
            let Some((key, value)) = Self::attribute(argument) else {
                let Some(text) = literal(argument) else {
                    return Err(TemplateError::new(format!(
                        "argument {} of {func} must be plain text, not an expression",
                        index + 1
                    )));
                };
                positional.push(text);
                continue;
            };
            if !ATTRIBUTES.contains(&key.as_str()) {
                return Err(TemplateError::new(format!(
                    "unknown field attribute “{key}”; use label=, placeholder=, help=, default=, required, if= or requiredif="
                )));
            }
            if !(seen.insert(key.clone()) || (key == "default" && kind == FieldKind::Multiselect)) {
                let what = if key == "required" {
                    "required".to_string()
                } else {
                    format!("{key}=")
                };
                return Err(TemplateError::new(format!(
                    "{func} “{name}” has {what} twice"
                )));
            }
            match key.as_str() {
                "required" => {
                    if !value.is_empty() {
                        return Err(TemplateError::new(
                            "required takes no value; use requiredif=… for a condition",
                        ));
                    }
                    def.field.required = true;
                }
                "if" | "requiredif" => {
                    if value.is_empty() {
                        return Err(TemplateError::new(format!(
                            "{key}= needs a condition, e.g. {key}={{value:other}}"
                        )));
                    }
                    let source = source(&value);
                    if key == "if" {
                        def.visible_if = Some(value);
                        def.field.visible_if = Some(source);
                    } else {
                        def.required_if = Some(value);
                        def.field.required_if = Some(source);
                    }
                }
                _ => {
                    let Some(text) = literal(&value) else {
                        return Err(TemplateError::new(format!(
                            "{key}= of {func} must be plain text, not an expression"
                        )));
                    };
                    match key.as_str() {
                        "label" => def.field.label = Some(text),
                        "placeholder" => def.field.placeholder = Some(text),
                        "help" => def.field.help = Some(text),
                        _ => defaults.push(text),
                    }
                }
            }
        }
        match kind {
            FieldKind::Select | FieldKind::Radio | FieldKind::Multiselect => {
                if positional.is_empty() {
                    return Err(TemplateError::new(format!(
                        "{func} needs at least one option: {{{}:{name}|A|B}}",
                        call.name
                    )));
                }
                if positional.len() > TemplateLimits::FIELD_OPTIONS {
                    return Err(TemplateError::new(format!(
                        "{func} has more than {} options",
                        TemplateLimits::FIELD_OPTIONS
                    )));
                }
                if positional.iter().any(String::is_empty) {
                    return Err(TemplateError::new(format!("{func} has an empty option")));
                }
                let distinct = positional
                    .iter()
                    .enumerate()
                    .all(|(i, a)| !positional[..i].iter().any(|b| swift_eq(a, b)));
                if !distinct {
                    return Err(TemplateError::new(format!("{func} lists an option twice")));
                }
                def.field.options = positional;
            }
            FieldKind::Checkbox => {
                if !positional.is_empty() {
                    return Err(TemplateError::new(
                        "{checkbox} takes no options; use label=… for its text",
                    ));
                }
            }
            _ => {
                if positional.len() > 1 {
                    return Err(TemplateError::new(format!(
                        "{func} takes a name and an optional default value"
                    )));
                }
                if let Some(p) = positional.first().filter(|p| !p.is_empty()) {
                    if !defaults.is_empty() {
                        return Err(TemplateError::new(format!(
                            "{func} “{name}” has two default values"
                        )));
                    }
                    defaults = vec![p.clone()];
                }
            }
        }
        def.field.default_value = Self::default_value(&defaults, &def.field)?;
        Ok(def)
    }

    fn default_value(
        defaults: &[String],
        field: &TemplateField,
    ) -> Result<Option<TemplateFieldValue>, TemplateError> {
        let Some(first) = defaults.first() else {
            return Ok(None);
        };
        let value = match field.kind {
            FieldKind::Multiselect => TemplateFieldValue::List(defaults.to_vec()),
            FieldKind::Checkbox => match first.as_str() {
                "true" | "yes" => TemplateFieldValue::Bool(true),
                "false" | "no" => TemplateFieldValue::Bool(false),
                _ => {
                    return Err(TemplateError::new(
                        "a checkbox default must be true or false",
                    ));
                }
            },
            _ => TemplateFieldValue::Text(first.clone()),
        };
        if let Some(problem) = Self::problem(field, &value) {
            return Err(TemplateError::new(format!(
                "default “{}”: {problem}",
                defaults.join(", ")
            )));
        }
        Ok(Some(value))
    }

    fn has_option(field: &TemplateField, s: &str) -> bool {
        field.options.iter().any(|o| swift_eq(o, s))
    }

    /// Type and format problems of a submitted value (not requiredness). Empty text is always well-formed.
    pub(crate) fn problem(field: &TemplateField, value: &TemplateFieldValue) -> Option<String> {
        use FieldKind as K;
        use TemplateFieldValue as V;
        if Self::oversized(value) {
            return Some("the value is too long".to_string());
        }
        match (field.kind, value) {
            (K::Text, V::Text(_)) | (K::Multiline, V::Text(_)) | (K::Checkbox, V::Bool(_)) => None,
            (K::Number, V::Text(s)) => (!s.is_empty() && TemplateNumber::parse(s).is_none())
                .then(|| format!("“{s}” isn't a number (use digits and an optional “.”)")),
            (K::Select, V::Text(s)) | (K::Radio, V::Text(s)) => (!s.is_empty()
                && !Self::has_option(field, s))
            .then(|| format!("“{s}” isn't one of the options")),
            (K::Multiselect, V::List(l)) => l
                .iter()
                .find(|x| !Self::has_option(field, x))
                .map(|x| format!("“{x}” isn't one of the options")),
            (K::Date, V::Text(s)) => (!s.is_empty() && !Self::is_date(s))
                .then(|| format!("“{s}” isn't a date; use YYYY-MM-DD")),
            (K::Time, V::Text(s)) => (!s.is_empty() && !Self::is_time(s))
                .then(|| format!("“{s}” isn't a time; use 24-hour HH:MM")),
            (K::Multiselect, _) => Some("expected a list of options".to_string()),
            (K::Checkbox, _) => Some("expected true or false".to_string()),
            _ => Some("expected text".to_string()),
        }
    }

    /// More list items than options allowed, or a text over the output caps (characters or UTF-16, S-02).
    pub(crate) fn oversized(value: &TemplateFieldValue) -> bool {
        match value {
            TemplateFieldValue::Text(s) => too_long(s),
            TemplateFieldValue::List(l) => {
                l.len() > TemplateLimits::FIELD_OPTIONS || l.iter().any(|s| too_long(s))
            }
            TemplateFieldValue::Bool(_) => false,
        }
    }

    fn digits(s: &str) -> Option<i64> {
        if s.chars().all(|c| c.is_ascii_digit()) {
            s.parse().ok()
        } else {
            None
        }
    }

    pub(crate) fn is_date(s: &str) -> bool {
        let parts: Vec<&str> = s.split('-').collect();
        if char_count(s) != 10
            || parts.len() != 3
            || parts[0].len() != 4
            || parts[1].len() != 2
            || parts[2].len() != 2
        {
            return false;
        }
        let (Some(y), Some(m), Some(d)) = (
            Self::digits(parts[0]),
            Self::digits(parts[1]),
            Self::digits(parts[2]),
        ) else {
            return false;
        };
        chrono::NaiveDate::from_ymd_opt(y as i32, m as u32, d as u32).is_some()
    }

    pub(crate) fn is_time(s: &str) -> bool {
        let parts: Vec<&str> = s.split(':').collect();
        if char_count(s) != 5 || parts.len() != 2 || parts[0].len() != 2 || parts[1].len() != 2 {
            return false;
        }
        matches!((Self::digits(parts[0]), Self::digits(parts[1])), (Some(h), Some(m)) if h < 24 && m < 60)
    }

    /// Repeated definitions share one value: kind and options must match; other attributes may be omitted, but
    /// two different values for the same attribute are an error.
    pub(crate) fn merge(
        a: &TemplateField,
        b: &TemplateField,
    ) -> Result<TemplateField, TemplateError> {
        if a.kind != b.kind {
            return Err(TemplateError::new(format!(
                "field “{}” is defined twice with different kinds ({} and {}); use {{value:{}}} to repeat it",
                a.name,
                a.kind.raw_value(),
                b.kind.raw_value(),
                a.name
            )));
        }
        if a.options != b.options {
            return Err(TemplateError::new(format!(
                "field “{}” is defined twice with different options",
                a.name
            )));
        }
        fn pick<T: PartialEq + Clone>(
            name: &str,
            x: &Option<T>,
            y: &Option<T>,
            attr: &str,
        ) -> Result<Option<T>, TemplateError> {
            if matches!((x, y), (Some(x), Some(y)) if x != y) {
                return Err(TemplateError::new(format!(
                    "field “{name}” is defined twice with different {attr}= values"
                )));
            }
            Ok(x.clone().or_else(|| y.clone()))
        }
        let mut m = a.clone();
        m.label = pick(&a.name, &a.label, &b.label, "label")?;
        m.placeholder = pick(&a.name, &a.placeholder, &b.placeholder, "placeholder")?;
        m.help = pick(&a.name, &a.help, &b.help, "help")?;
        m.default_value = pick(&a.name, &a.default_value, &b.default_value, "default")?;
        m.visible_if = pick(&a.name, &a.visible_if, &b.visible_if, "if")?;
        m.required_if = pick(&a.name, &a.required_if, &b.required_if, "requiredif")?;
        m.required = a.required || b.required;
        Ok(m)
    }

    pub(crate) fn empty_value(kind: FieldKind) -> Value {
        match kind {
            FieldKind::Checkbox => Value::Bool(false),
            FieldKind::Multiselect => Value::List(Vec::new()),
            _ => Value::Text(String::new()),
        }
    }
}

/// Grapheme iteration with byte offsets.
trait GraphemeIndices {
    fn grapheme_indices_compat(&self) -> Vec<(usize, &str)>;
}

impl GraphemeIndices for String {
    fn grapheme_indices_compat(&self) -> Vec<(usize, &str)> {
        let mut out = Vec::new();
        let mut offset = 0;
        for g in graphemes(self) {
            out.push((offset, g));
            offset += g.len();
        }
        out
    }
}

/// Resolves visibility, requiredness and the effective value of each field. Conditions are evaluated from their
/// source with a side-effect-free context, in dependency order (the compiler rejects cycles; a cycle in an untrusted
/// field list is broken by treating the inner reference as empty).
pub(crate) struct FieldResolver<'f> {
    by_name: HashMap<&'f str, &'f TemplateField>,
    order: Vec<&'f str>,
    values: &'f HashMap<String, TemplateFieldValue>,
    placeholders: bool,
    memo: HashMap<String, State>,
    visiting: HashSet<String>,
    /// Expressions evaluated by all conditions together: an untrusted field list can't multiply the limit by its size.
    steps: usize,
}

#[derive(Debug, Clone)]
pub(crate) struct State {
    pub(crate) visible: bool,
    pub(crate) required: bool,
    pub(crate) value: Value,
}

impl<'f> FieldResolver<'f> {
    pub(crate) fn new(
        fields: &'f [TemplateField],
        values: &'f HashMap<String, TemplateFieldValue>,
        placeholders: bool,
    ) -> Self {
        let mut by_name = HashMap::new();
        let mut order = Vec::new();
        for f in fields {
            if !by_name.contains_key(f.name.as_str()) {
                by_name.insert(f.name.as_str(), f);
                order.push(f.name.as_str());
            }
        }
        FieldResolver {
            by_name,
            order,
            values,
            placeholders,
            memo: HashMap::new(),
            visiting: HashSet::new(),
            steps: 0,
        }
    }

    pub(crate) fn state(&mut self, name: &str) -> Option<State> {
        if let Some(s) = self.memo.get(name) {
            return Some(s.clone());
        }
        // Deeper chains only come from untrusted lists (the compiler rejects them): treated like a cycle, no stack overflow.
        let field = *self.by_name.get(name)?;
        if self.visiting.len() >= TemplateLimits::FIELD_CONDITION_DEPTH
            || !self.visiting.insert(name.to_string())
        {
            return None;
        }
        let visible = field
            .visible_if
            .as_deref()
            .map(|c| self.condition(c))
            .unwrap_or(true);
        let required = visible
            && (field.required
                || field
                    .required_if
                    .as_deref()
                    .map(|c| self.condition(c))
                    .unwrap_or(false));
        let value = if visible {
            self.effective_value(field)
        } else {
            TemplateFields::empty_value(field.kind)
        };
        self.visiting.remove(name);
        let s = State {
            visible,
            required,
            value,
        };
        self.memo.insert(name.to_string(), s.clone());
        Some(s)
    }

    /// Effective values of all fields, for evaluation.
    pub(crate) fn all_values(&mut self) -> HashMap<String, Value> {
        let mut result = HashMap::new();
        for name in self.order.clone() {
            if let Some(s) = self.state(name) {
                result.insert(name.to_string(), s.value);
            }
        }
        result
    }

    /// The submitted value unless it is empty or over the size caps (validation reports those), then the default, then
    /// empty (or a placeholder in preview mode).
    fn effective_value(&self, field: &TemplateField) -> Value {
        if let Some(raw) = self
            .values
            .get(&field.name)
            .filter(|raw| !TemplateFields::oversized(raw))
        {
            let v = Value::from(raw);
            if !v.is_empty() {
                return v;
            }
        }
        if let Some(d) = &field.default_value {
            return Value::from(d);
        }
        if self.placeholders {
            Value::Missing(field.label.clone().unwrap_or_else(|| field.name.clone()))
        } else {
            TemplateFields::empty_value(field.kind)
        }
    }

    /// A condition that fails to parse or evaluate (e.g. comparing a non-number) is false.
    fn condition(&mut self, source: &str) -> bool {
        if self.steps >= TemplateLimits::EVALUATED_EXPRESSIONS {
            return false;
        }
        let Ok(nodes) = TemplateParser::parse(source) else {
            return false;
        };
        let mut refs = HashSet::new();
        collect_value_references(&nodes, &mut refs);
        let mut field_values = HashMap::new();
        for r in refs {
            let v = self
                .state(&r)
                .map(|s| s.value)
                .unwrap_or(Value::Text(String::new()));
            field_values.insert(r, v);
        }
        let context = Evaluator::pure_context();
        let mut evaluator = Evaluator::new(&context, field_values, false, true);
        evaluator.steps = self.steps;
        let result = evaluator
            .value(&nodes)
            .map(|v| v.is_truthy())
            .unwrap_or(false);
        self.steps = evaluator.steps;
        result
    }
}

/// Source text that parses back to `nodes` (used for condition sources).
pub(crate) fn source(nodes: &[TemplateNode]) -> String {
    let mut s = String::new();
    for node in nodes {
        match node {
            TemplateNode::Text(t) => {
                for c in t.chars() {
                    // per scalar, as the parser reads them
                    if "{}|\\".contains(c) {
                        s.push('\\');
                    }
                    s.push(c);
                }
            }
            TemplateNode::Call(call) => {
                s.push('{');
                s.push_str(&call.name);
                if !call.arguments.is_empty() {
                    s.push(':');
                    s.push_str(
                        &call
                            .arguments
                            .iter()
                            .map(|a| source(a))
                            .collect::<Vec<_>>()
                            .join("|"),
                    );
                }
                s.push('}');
            }
        }
    }
    s
}

fn collect_value_references(nodes: &[TemplateNode], refs: &mut HashSet<String>) {
    for node in nodes {
        if let TemplateNode::Call(call) = node {
            if call.name == "value" {
                refs.extend(call.literal(0));
            }
            for argument in &call.arguments {
                collect_value_references(argument, refs);
            }
        }
    }
}
