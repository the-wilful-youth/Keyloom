//! Parsing plus semantic validation against the built-in function registry (port of `TemplateCompiler.swift`).

use std::collections::{HashMap, HashSet};
use std::str::FromStr;

use chrono_tz::Tz;

use crate::ast::{
    CompiledTemplate, TemplateCall, TemplateError, TemplateLimits, TemplateNames, TemplateNode,
};
use crate::fields::{FieldKind, TemplateField, TemplateFields};
use crate::locale;
use crate::parser::TemplateParser;
use crate::text::is_whitespace_no_newline;
use keyloom_core::rules::shortcut_problem;

/// Everything that can be checked without evaluation (arity, literal-only arguments, names, offsets, time zones,
/// cursor placement) fails here, at save time.
pub struct TemplateCompiler;

#[derive(Default)]
pub(crate) struct Info {
    references: HashSet<String>,
    clipboard: bool,
    counters: bool,
    cursors: usize,
    second_cursor: Option<usize>,
    fields: Vec<TemplateField>,
    notes: Vec<String>,
    field_index: HashMap<String, usize>,
    field_positions: HashMap<String, usize>,
    value_references: Vec<(String, usize)>,
    /// Field → fields its `if=` / `requiredif=` conditions read.
    dependencies: HashMap<String, HashSet<String>>,
}

#[derive(Clone, Default)]
struct Scope {
    in_argument: bool,
    /// Inside the body of `{each}`, where `{item}` is defined.
    in_each: bool,
    /// Inside the `if=` / `requiredif=` condition of this field.
    condition_of: Option<String>,
}

impl TemplateCompiler {
    pub fn compile(source: &str) -> Result<CompiledTemplate, TemplateError> {
        let nodes = TemplateParser::parse(source)?;
        let mut info = Info::default();
        validate(&nodes, &Scope::default(), &mut info)?;
        if info.cursors > 1 {
            return Err(TemplateError::at(
                "{cursor} can be used only once",
                info.second_cursor,
            ));
        }
        for (name, position) in &info.value_references {
            if !info.field_index.contains_key(name) {
                return Err(TemplateError::at(
                    format!(
                        "there is no field named “{name}”; define it with {{field:{name}}} or another field function"
                    ),
                    Some(*position),
                ));
            }
        }
        check_condition_cycles(&info)?;
        Ok(CompiledTemplate {
            source: source.to_string(),
            nodes,
            snippet_references: info.references,
            uses_clipboard: info.clipboard,
            uses_counters: info.counters,
            has_cursor: info.cursors == 1,
            fields: info.fields,
            notes: info.notes,
        })
    }
}

/// Positionless errors get the call's position.
fn positioned(e: TemplateError, call: &TemplateCall) -> TemplateError {
    if e.position.is_none() {
        TemplateError::at(e.message, Some(call.position))
    } else {
        e
    }
}

fn validate(nodes: &[TemplateNode], scope: &Scope, info: &mut Info) -> Result<(), TemplateError> {
    for node in nodes {
        let TemplateNode::Call(call) = node else {
            continue;
        };
        let Some(spec) = TemplateFunctions::spec(&call.name) else {
            return Err(TemplateError::at(
                format!("unknown function “{}”", call.name),
                Some(call.position),
            ));
        };
        if scope.condition_of.is_some() && !TemplateFunctions::is_condition_function(&call.name) {
            return Err(TemplateError::at(
                format!(
                    "field conditions can use only {{value}}, comparisons, logic, calculations, trim, lower and upper, not {{{}}}",
                    call.name
                ),
                Some(call.position),
            ));
        }
        let n = call.arguments.len();
        if n < spec.min_arguments || n > spec.max_arguments {
            return Err(TemplateError::at(
                format!("{{{}}} {}", call.name, spec.arity_description()),
                Some(call.position),
            ));
        }
        for &index in spec.literal_arguments {
            if index < n && call.literal(index).is_none() {
                return Err(TemplateError::at(
                    format!(
                        "argument {} of {{{}}} must be plain text, not an expression",
                        index + 1,
                        call.name
                    ),
                    Some(call.position),
                ));
            }
        }
        match call.name.as_str() {
            "cursor" => {
                if scope.in_argument {
                    return Err(TemplateError::at(
                        "{cursor} can't be inside another function",
                        Some(call.position),
                    ));
                }
                info.cursors += 1;
                if info.cursors == 2 {
                    info.second_cursor = Some(call.position);
                }
            }
            "item" => {
                if !scope.in_each {
                    return Err(TemplateError::at(
                        "{item} can be used only inside the body of {each}",
                        Some(call.position),
                    ));
                }
            }
            "value" => {
                let name = call.literal(0).unwrap_or_default();
                info.value_references.push((name.clone(), call.position));
                if let Some(owner) = &scope.condition_of {
                    info.dependencies
                        .entry(owner.clone())
                        .or_default()
                        .insert(name);
                }
            }
            _ => {}
        }
        (spec.check)(call, info).map_err(|e| positioned(e, call))?;
        if let Some(kind) = TemplateFields::kind(&call.name) {
            define_field(call, kind, info)?;
            continue;
        }
        for (i, argument) in call.arguments.iter().enumerate() {
            let mut inner = scope.clone();
            inner.in_argument = true;
            if (call.name == "each" || call.name == "repeat") && i == 1 {
                inner.in_each = true;
            }
            validate(argument, &inner, info)?;
        }
    }
    Ok(())
}

fn define_field(
    call: &TemplateCall,
    kind: FieldKind,
    info: &mut Info,
) -> Result<(), TemplateError> {
    let result = (|| {
        let def = TemplateFields::definition(call, kind)?;
        let name = def.field.name.clone();
        for condition in [&def.visible_if, &def.required_if].into_iter().flatten() {
            let scope = Scope {
                in_argument: true,
                in_each: false,
                condition_of: Some(name.clone()),
            };
            validate(condition, &scope, info)?;
        }
        if let Some(&i) = info.field_index.get(&name) {
            info.fields[i] = TemplateFields::merge(&info.fields[i], &def.field)?;
        } else {
            info.field_index.insert(name.clone(), info.fields.len());
            info.field_positions.insert(name, call.position);
            info.fields.push(def.field);
        }
        Ok(())
    })();
    result.map_err(|e| positioned(e, call))
}

/// A field whose visibility or requirement depends (directly or indirectly) on itself can't be resolved.
fn check_condition_cycles(info: &Info) -> Result<(), TemplateError> {
    fn visit(
        name: &str,
        path: &mut Vec<String>,
        done: &mut HashSet<String>,
        info: &Info,
    ) -> Result<(), TemplateError> {
        if done.contains(name) {
            return Ok(());
        }
        if path.len() >= TemplateLimits::FIELD_CONDITION_DEPTH {
            return Err(TemplateError::at(
                format!(
                    "field conditions are chained more than {} fields deep",
                    TemplateLimits::FIELD_CONDITION_DEPTH
                ),
                info.field_positions.get(&path[0]).copied(),
            ));
        }
        if let Some(start) = path.iter().position(|p| p == name) {
            let mut cycle = path[start..].to_vec();
            cycle.push(name.to_string());
            return Err(TemplateError::at(
                format!("circular field conditions: {}", cycle.join(" → ")),
                info.field_positions.get(&path[start]).copied(),
            ));
        }
        let mut next: Vec<&String> = info
            .dependencies
            .get(name)
            .map(|d| d.iter().collect())
            .unwrap_or_default();
        next.sort();
        path.push(name.to_string());
        for n in next {
            visit(n, path, done, info)?;
        }
        path.pop();
        done.insert(name.to_string());
        Ok(())
    }
    let mut done = HashSet::new();
    for field in &info.fields {
        visit(&field.name, &mut Vec::new(), &mut done, info)?;
    }
    Ok(())
}

type Check = fn(&TemplateCall, &mut Info) -> Result<(), TemplateError>;

/// One built-in function's arity, literal-only arguments and compile-time check.
pub(crate) struct Spec {
    pub(crate) min_arguments: usize,
    pub(crate) max_arguments: usize,
    pub(crate) literal_arguments: &'static [usize],
    check: Check,
}

impl Spec {
    pub(crate) fn arity_description(&self) -> String {
        if self.max_arguments == 0 {
            return "takes no arguments".to_string();
        }
        if self.min_arguments == self.max_arguments {
            let s = if self.min_arguments == 1 { "" } else { "s" };
            return format!("takes exactly {} argument{s}", self.min_arguments);
        }
        format!(
            "takes {}–{} arguments",
            self.min_arguments, self.max_arguments
        )
    }
}

/// The built-in functions. Adding one = one registry entry plus an evaluation case; unknown names are rejected.
pub(crate) struct TemplateFunctions;

const MANY: usize = 100;

fn none(_: &TemplateCall, _: &mut Info) -> Result<(), TemplateError> {
    Ok(())
}

const fn spec(min: usize, max: usize, literal: &'static [usize], check: Check) -> Spec {
    Spec {
        min_arguments: min,
        max_arguments: max,
        literal_arguments: literal,
        check,
    }
}

/// Every registered name, sorted.
pub const FUNCTION_NAMES: [&str; 51] = [
    "add",
    "and",
    "checkbox",
    "clipboard",
    "contains",
    "counter",
    "cursor",
    "date",
    "datefield",
    "div",
    "each",
    "empty",
    "endswith",
    "eq",
    "error",
    "field",
    "format",
    "gt",
    "gte",
    "if",
    "item",
    "lower",
    "lt",
    "lte",
    "max",
    "min",
    "mul",
    "multiselect",
    "neq",
    "not",
    "note",
    "num",
    "number",
    "or",
    "radio",
    "random",
    "repeat",
    "round",
    "select",
    "snippet",
    "startswith",
    "sub",
    "textarea",
    "time",
    "timefield",
    "title",
    "trim",
    "upper",
    "uuid",
    "value",
    "var",
];

impl TemplateFunctions {
    /// Pure functions allowed inside field conditions (`if=`, `requiredif=`).
    pub(crate) fn is_condition_function(name: &str) -> bool {
        matches!(
            name,
            "value"
                | "if"
                | "eq"
                | "neq"
                | "gt"
                | "gte"
                | "lt"
                | "lte"
                | "contains"
                | "startswith"
                | "endswith"
                | "empty"
                | "and"
                | "or"
                | "not"
                | "add"
                | "sub"
                | "mul"
                | "div"
                | "round"
                | "min"
                | "max"
                | "num"
                | "trim"
                | "lower"
                | "upper"
        )
    }

    pub(crate) fn spec(name: &str) -> Option<Spec> {
        const FIELD: Spec = spec(1, 1 + TemplateLimits::FIELD_OPTIONS + 20, &[0], none); // attributes: TemplateFields
        Some(match name {
            "date" | "time" => spec(0, 3, &[0, 1, 2], check_date),
            "clipboard" => spec(0, 1, &[], |_, info| {
                info.clipboard = true;
                Ok(())
            }),
            "cursor" | "uuid" => spec(0, 0, &[], none),
            "var" => spec(1, 2, &[0], |call, _| {
                let name = call.literal(0).unwrap_or_default();
                if TemplateNames::is_valid(&name) {
                    Ok(())
                } else {
                    Err(TemplateError::new(format!(
                        "“{name}” isn't a valid variable name"
                    )))
                }
            }),
            "random" => spec(1, TemplateLimits::RANDOM_CHOICES, &[], none),
            "upper" | "lower" | "title" | "trim" => spec(1, 1, &[], none),
            "snippet" => spec(1, 1, &[0], |call, info| {
                let shortcut = call.literal(0).unwrap_or_default();
                if let Some(problem) = shortcut_problem(&shortcut) {
                    return Err(TemplateError::new(format!(
                        "{{snippet:{shortcut}}}: {problem}"
                    )));
                }
                info.references.insert(shortcut);
                Ok(())
            }),
            "counter" => spec(1, 2, &[0, 1], |call, info| {
                let name = call.literal(0).unwrap_or_default();
                if !TemplateNames::is_valid(&name) {
                    return Err(TemplateError::new(format!(
                        "“{name}” isn't a valid counter name"
                    )));
                }
                if let Some(width) = call.literal(1).filter(|w| !w.is_empty()) {
                    let ok = swift_int(&width)
                        .is_some_and(|w| (1..=TemplateLimits::COUNTER_WIDTH as i64).contains(&w));
                    if !ok {
                        return Err(TemplateError::new(format!(
                            "counter width must be a number from 1 to {}",
                            TemplateLimits::COUNTER_WIDTH
                        )));
                    }
                }
                info.counters = true;
                Ok(())
            }),
            "value" => spec(1, 1, &[0], |call, _| {
                let name = call.literal(0).unwrap_or_default();
                if TemplateNames::is_valid(&name) {
                    Ok(())
                } else {
                    Err(TemplateError::new(format!(
                        "“{name}” isn't a valid field name"
                    )))
                }
            }),
            "field" | "textarea" | "number" | "select" | "radio" | "checkbox" | "multiselect"
            | "datefield" | "timefield" => FIELD,
            // Conditionals
            "if" => spec(2, 3, &[], none),
            "eq" | "neq" | "gt" | "gte" | "lt" | "lte" | "contains" | "startswith" | "endswith" => {
                spec(2, 2, &[], none)
            }
            "empty" | "not" => spec(1, 1, &[], none),
            "and" | "or" => spec(1, MANY, &[], none),
            // Calculations
            "add" | "mul" | "min" | "max" => spec(1, MANY, &[], none),
            "sub" | "div" => spec(2, 2, &[], none),
            "num" => spec(1, 1, &[], none),
            "round" => spec(1, 2, &[1], |call, _| check_places(call, "{round}")),
            // Iteration
            "each" | "repeat" => spec(2, 3, &[], none),
            "item" => spec(0, 0, &[], none),
            // Text Blaze parity (docs/development/text-blaze-gap-analysis.md: C1, C2, C4)
            "note" => spec(1, 1, &[0], |call, info| {
                info.notes.push(call.literal(0).unwrap_or_default());
                Ok(())
            }),
            "error" => spec(1, 1, &[], none),
            "format" => spec(1, 3, &[1, 2], |call, _| {
                check_places(call, "{format}")?;
                let code = call.literal(2).unwrap_or_default();
                if !code.is_empty() && !locale::is_common_currency_code(&code.to_uppercase()) {
                    return Err(TemplateError::new(format!(
                        "“{code}” isn't a currency code; use e.g. USD, EUR, INR"
                    )));
                }
                Ok(())
            }),
            _ => return None,
        })
    }
}

fn check_places(call: &TemplateCall, function: &str) -> Result<(), TemplateError> {
    if let Some(raw) = call.literal(1).filter(|r| !r.is_empty()) {
        let ok =
            swift_int(&raw).is_some_and(|p| (0..=TemplateLimits::ROUND_PLACES as i64).contains(&p));
        if !ok {
            return Err(TemplateError::new(format!(
                "{function} places must be a number from 0 to {}",
                TemplateLimits::ROUND_PLACES
            )));
        }
    }
    Ok(())
}

fn check_date(call: &TemplateCall, _: &mut Info) -> Result<(), TemplateError> {
    DateArguments::new(
        &(0..call.arguments.len())
            .map(|i| call.literal(i).unwrap_or_default())
            .collect::<Vec<_>>(),
    )
    .map(|_| ())
}

/// Swift `Int(String)`: optional sign and ASCII digits only, no spaces.
pub(crate) fn swift_int(s: &str) -> Option<i64> {
    let digits = s.strip_prefix(['+', '-']).unwrap_or(s);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok()
}

/// A calendar unit of a date offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Component {
    Year,
    Month,
    WeekOfYear,
    Day,
    Hour,
    Minute,
}

/// One step of a date offset: `+7d`, `<M` (start of month), `>w` (end of week), `>mon` (next Monday).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DateShift {
    Add(Component, i64),
    Start(Component),
    End(Component),
    /// Weekday 1 (Sunday)…7; `next` is strictly after today, otherwise strictly before.
    Weekday(u32, bool),
}

const WEEKDAYS: [&str; 7] = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"];

/// `FORMAT | OFFSET | TIMEZONE` for date/time, with the single-offset shorthand (`{date:+7d}`).
#[derive(Debug, Clone, Default)]
pub(crate) struct DateArguments {
    pub(crate) format: String,
    pub(crate) offsets: Vec<DateShift>,
    pub(crate) time_zone: Option<Tz>,
}

impl DateArguments {
    pub(crate) fn new(raw: &[String]) -> Result<Self, TemplateError> {
        let mut args = raw.to_vec();
        if args.len() == 1 && Self::offsets(&args[0]).is_some_and(|p| !p.is_empty()) {
            args = vec![String::new(), args[0].clone()];
        }
        let mut result = DateArguments::default();
        if let Some(f) = args.first() {
            result.format = f.clone();
        }
        if let Some(o) = args.get(1).filter(|o| !o.is_empty()) {
            result.offsets = Self::offsets(o).ok_or_else(|| {
                TemplateError::new(format!(
                    "“{o}” isn't a date offset; use e.g. +7d, -1M, +1y-2d, +90m, <M (start of month), >w (end of week), >mon (next Monday)"
                ))
            })?;
        }
        if let Some(z) = args.get(2).filter(|z| !z.is_empty()) {
            result.time_zone = Some(
                parse_time_zone(z)
                    .ok_or_else(|| TemplateError::new(format!("unknown time zone “{z}”")))?,
            );
        }
        Ok(result)
    }

    /// Steps, applied left to right: `(+|-)digits unit` (units y M w d h m), `<unit`/`>unit` start/end of that period
    /// (y M w d h), `>mon`…`>sun` next weekday, `<mon`…`<sun` previous weekday. None if malformed.
    pub(crate) fn offsets(s: &str) -> Option<Vec<DateShift>> {
        let mut result = Vec::new();
        // Swift iterates Characters; offsets are ASCII, so a non-ASCII cluster simply fails to match.
        let chars: Vec<&str> = crate::text::graphemes(s).collect();
        let mut i = 0;
        while i < chars.len() {
            let sign = chars[i];
            i += 1;
            if sign == "<" || sign == ">" {
                let rest: String = chars[i..].concat().to_lowercase();
                if let Some(day) = WEEKDAYS.iter().position(|d| rest.starts_with(d)) {
                    result.push(DateShift::Weekday(day as u32 + 1, sign == ">"));
                    i += 3;
                    continue;
                }
                let component = match chars.get(i).copied()? {
                    "y" => Component::Year,
                    "M" => Component::Month,
                    "w" => Component::WeekOfYear,
                    "d" => Component::Day,
                    "h" => Component::Hour,
                    _ => return None,
                };
                i += 1;
                result.push(if sign == "<" {
                    DateShift::Start(component)
                } else {
                    DateShift::End(component)
                });
                continue;
            }
            if sign != "+" && sign != "-" {
                return None;
            }
            let digits: String = chars[i..]
                .iter()
                .take_while(|c| c.len() == 1 && c.as_bytes()[0].is_ascii_digit())
                .copied()
                .collect();
            if digits.is_empty() || digits.len() > 6 {
                return None;
            }
            let value: i64 = digits.parse().ok()?;
            i += digits.len();
            let component = match chars.get(i).copied()? {
                "y" => Component::Year,
                "M" => Component::Month,
                "w" => Component::WeekOfYear,
                "d" => Component::Day,
                "h" => Component::Hour,
                "m" => Component::Minute,
                _ => return None,
            };
            i += 1;
            result.push(DateShift::Add(
                component,
                if sign == "-" { -value } else { value },
            ));
        }
        Some(result)
    }
}

/// `TimeZone(identifier:)`: IANA identifiers (`UTC`, `Asia/Kolkata`), plus `GMT`.
pub(crate) fn parse_time_zone(id: &str) -> Option<Tz> {
    if id
        .chars()
        .any(|c| is_whitespace_no_newline(c) || c.is_control())
    {
        return None;
    }
    Tz::from_str(id).ok()
}
