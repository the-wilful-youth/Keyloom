//! Espanso match files (https://espanso.org/docs/matches/basics/), port of `Espanso.swift`. A match is converted to a
//! Keyloom template only when every `{{variable}}` has an exact equivalent; otherwise its `replace` text is imported as
//! plain text, unchanged, with a warning that keeps the original YAML.

use crate::yaml::{Node, YamlSubset};
use crate::{Candidate, ImportError, ImportWarning, is_space};
use keyloom_core::{Snippet, Trigger};
use keyloom_templates::{TemplateCompiler, TemplateLimits, TemplateNames};
use std::collections::{HashMap, HashSet};
use unicode_segmentation::UnicodeSegmentation;

/// (content, is_template, problem). With a problem, content is the original text and is_template is false.
type Conversion = (String, bool, Option<String>);

pub(crate) fn candidates(
    text: &str,
    warnings: &mut Vec<ImportWarning>,
) -> Result<Vec<Candidate>, ImportError> {
    let (root, lines) = YamlSubset::parse(text)?;
    let top = root.map().ok_or_else(|| {
        ImportError::new("an Espanso match file is a mapping with a “matches:” list")
    })?;
    let source = |n: &Node| {
        let end = n.lines.end.min(lines.len());
        lines[n.lines.start.min(end)..end].join("\n")
    };

    let mut globals: HashMap<String, &Node> = HashMap::new();
    for (key, value) in top {
        match key.as_str() {
            "matches" => continue,
            "global_vars" => {
                for v in value.list().unwrap_or_default() {
                    if let Some(name) = v.get("name").and_then(Node::string) {
                        globals.insert(name.to_string(), v);
                    }
                }
            }
            "imports" => warnings.push(ImportWarning {
                line: Some(value.line()),
                message: "“imports” aren't followed; import each file separately".into(),
                ..Default::default()
            }),
            _ => warnings.push(ImportWarning {
                line: Some(value.line()),
                message: format!("ignored top-level key “{key}”"),
                ..Default::default()
            }),
        }
    }
    let matches = top
        .iter()
        .find(|(k, _)| k == "matches")
        .and_then(|(_, v)| v.list())
        .ok_or_else(|| ImportError::new("no “matches:” list found"))?;

    let mut out = Vec::new();
    for (n, m) in matches.iter().enumerate() {
        let src = source(m);
        let mut warn = |msg: String, rejected: bool| {
            warnings.push(ImportWarning {
                record: Some(n + 1),
                line: Some(m.line()),
                message: msg,
                source: Some(src.clone()),
                rejected,
            })
        };
        let Some(entries) = m.map() else {
            warn("a match must be a mapping".into(), true);
            continue;
        };
        let mut triggers: Vec<String> = Vec::new();
        if let Some(t) = m.get("trigger") {
            let Some(s) = t.string() else {
                warn("trigger must be text".into(), true);
                continue;
            };
            triggers.push(s.to_string());
        }
        if let Some(t) = m.get("triggers") {
            let all: Option<Vec<String>> = t
                .list()
                .and_then(|l| l.iter().map(|x| x.string().map(str::to_string)).collect());
            let Some(all) = all else {
                warn("triggers must be a list of text".into(), true);
                continue;
            };
            triggers.extend(all);
        }
        if triggers.is_empty() {
            let msg = if m.get("regex").is_some() {
                "regex triggers have no Keyloom equivalent"
            } else {
                "match has no trigger"
            };
            warn(msg.into(), true);
            continue;
        }
        if m.get("image_path").is_some() {
            warn(
                "“image_path” matches have no Keyloom equivalent".into(),
                true,
            );
            continue;
        }
        let mut form: Option<Conversion> = None;
        if let Some(f) = m.get("form") {
            let Some(text) = f.string() else {
                warn("form must be text".into(), true);
                continue;
            };
            let converted = convert_form(text, m.get("form_fields"));
            if let Some(p) = &converted.2 {
                warn(format!("form can't be converted faithfully: {p}"), true);
                continue;
            }
            form = Some(converted);
        } else if m.get("form_fields").is_some() {
            warn("form_fields without form".into(), true);
            continue;
        }
        let mut replace: Option<String> = form
            .as_ref()
            .map(|f| f.0.clone())
            .or_else(|| m.get("replace").and_then(Node::string).map(str::to_string));
        if replace.is_none() {
            if let Some(k) = ["markdown", "html"]
                .into_iter()
                .find(|k| m.get(k).and_then(Node::string).is_some())
            {
                replace = m.get(k).and_then(Node::string).map(str::to_string);
                warn(
                    format!(
                        "{k} formatting isn't supported; the {k} source is imported as literal text"
                    ),
                    false,
                );
            }
        }
        let Some(replace) = replace else {
            warn("match has no replace text".into(), true);
            continue;
        };

        let mut trigger = Trigger::Immediate;
        if let Some(w) = m.get("word") {
            let Some(b) = bool_value(w) else {
                warn("word must be true or false".into(), true);
                continue;
            };
            if b {
                trigger = Trigger::Delimiter;
            }
        }
        if let Some(k) = ["left_word", "right_word"]
            .into_iter()
            .find(|k| m.get(k).and_then(bool_value) == Some(true))
        {
            trigger = Trigger::Delimiter;
            warn(
                format!(
                    "{k} is approximated by Keyloom's delimiter trigger (expands at a word boundary, after a delimiter)"
                ),
                false,
            );
        }
        const HANDLED: [&str; 12] = [
            "trigger",
            "triggers",
            "replace",
            "label",
            "word",
            "vars",
            "left_word",
            "right_word",
            "markdown",
            "html",
            "form",
            "form_fields",
        ];
        for (k, _) in entries {
            if !HANDLED.contains(&k.as_str()) {
                warn(format!("“{k}” isn't supported and was ignored"), false);
            }
        }

        let mut vars = globals.clone();
        for v in m.get("vars").and_then(Node::list).unwrap_or_default() {
            if let Some(name) = v.get("name").and_then(Node::string) {
                vars.insert(name.to_string(), v);
            }
        }
        let (content, is_template, problem) = form.unwrap_or_else(|| convert(&replace, &vars));
        if let Some(p) = problem {
            warn(
                format!(
                    "imported as plain text (typed exactly as written, {{{{…}}}} included): {p}"
                ),
                false,
            );
        }

        let label = m.get("label").and_then(Node::string);
        for t in &triggers {
            let name = match label {
                Some(l) if triggers.len() > 1 => format!("{l} ({t})"),
                Some(l) => l.to_string(),
                None => t.clone(),
            };
            let mut s = Snippet::new(name, t.as_str(), content.as_str());
            s.is_template = is_template;
            s.trigger = trigger;
            out.push(Candidate {
                snippet: s,
                record: n + 1,
                line: Some(m.line()),
                source: Some(src.clone()),
            });
        }
    }
    Ok(out)
}

fn attribute_like(s: &str) -> bool {
    if s == "required" {
        return true;
    }
    let letters = s.bytes().take_while(u8::is_ascii_lowercase).count();
    letters > 0 && s.as_bytes().get(letters) == Some(&b'=')
}

/// Shorthand `form:` (https://espanso.org/docs/matches/forms/): the text is both layout and output, `[[name]]` is a
/// field. First use → its definition ({field}/{textarea}/{select}/{multiselect}), later uses → {value:name}.
/// The longer `vars: type: form` syntax still imports as plain text (see `variable`).
pub(crate) fn convert_form(form: &str, fields: Option<&Node>) -> Conversion {
    let fail = |p: String| (form.to_string(), false, Some(p));
    if form.contains("{{") || form.contains("$|$") {
        return fail("{{…}} variables or $|$ inside a form".into());
    }
    if fields.is_some_and(|f| f.map().is_none()) {
        return fail("form_fields must be a mapping".into());
    }
    let mut out = String::new();
    let mut seen: HashSet<&str> = HashSet::new();
    let mut rest = form;
    while let Some(open) = rest.find("[[") {
        out += &escape_text(&rest[..open]);
        let after = &rest[open + 2..];
        let Some(close) = after.find("]]") else {
            return fail("unclosed [[".into());
        };
        let name = &after[..close];
        rest = &after[close + 2..];
        if !TemplateNames::is_valid(name) {
            return fail(format!(
                "field name “{name}” isn't a valid Keyloom field name"
            ));
        }
        if !seen.insert(name) {
            out += &format!("{{value:{name}}}");
            continue;
        }
        let def = fields.and_then(|f| f.get(name));
        const ALLOWED: [&str; 6] = [
            "type",
            "multiline",
            "default",
            "values",
            "trim_string_values",
            "separator",
        ];
        if let Some((k, _)) = def
            .and_then(Node::map)
            .and_then(|m| m.iter().find(|(k, _)| !ALLOWED.contains(&k.as_str())))
        {
            return fail(format!(
                "field “{name}” uses “{k}”, which has no equivalent"
            ));
        }
        let field = |k: &str| def.and_then(|d| d.get(k));
        let default_value = field("default").and_then(Node::string);
        if let Some(d) = default_value.filter(|d| attribute_like(d)) {
            return fail(format!("default “{d}” would read as a Keyloom attribute"));
        }
        match field("type").and_then(Node::string).unwrap_or("text") {
            "text" => {
                if field("values").is_some() || field("separator").is_some() {
                    return fail(format!("field “{name}”: values on a text field"));
                }
                let mut multiline = false;
                if let Some(m) = field("multiline") {
                    let Some(b) = bool_value(m) else {
                        return fail(format!("field “{name}”: multiline must be true or false"));
                    };
                    multiline = b;
                }
                out += &format!(
                    "{{{}:{name}{}}}",
                    if multiline { "textarea" } else { "field" },
                    default_value
                        .map(|d| format!("|{}", escape_arg(d)))
                        .unwrap_or_default()
                );
            }
            kind @ ("choice" | "list") => {
                if kind == "list" {
                    if let Some(sep) = field("separator")
                        .and_then(Node::string)
                        .filter(|s| *s != ", ")
                    {
                        return fail(format!(
                            "field “{name}”: separator “{sep}” (Keyloom joins with “, ”)"
                        ));
                    }
                }
                if kind == "choice" && field("separator").is_some() {
                    return fail(format!("field “{name}”: separator on a choice"));
                }
                let values = field("values");
                let options: Vec<String> = if let Some(l) = values.and_then(Node::list) {
                    let Some(o) = l
                        .iter()
                        .map(|x| x.string().map(str::to_string))
                        .collect::<Option<Vec<_>>>()
                    else {
                        return fail(format!("field “{name}”: values must be text"));
                    };
                    o
                } else if let Some(s) = values.and_then(Node::string) {
                    if !field("trim_string_values")
                        .and_then(bool_value)
                        .unwrap_or(true)
                    {
                        return fail(format!("field “{name}”: untrimmed values"));
                    }
                    s.split('\n')
                        .map(|o| o.trim_matches(is_space).to_string())
                        .filter(|o| !o.is_empty())
                        .collect()
                } else {
                    return fail(format!("field “{name}” has no values"));
                };
                if !(1..=TemplateLimits::RANDOM_CHOICES).contains(&options.len())
                    || options.iter().any(|o| attribute_like(o))
                {
                    return fail(format!(
                        "field “{name}”: 1–100 options, none looking like a Keyloom attribute"
                    ));
                }
                if default_value.is_some_and(|d| !options.iter().any(|o| o == d)) {
                    return fail(format!("field “{name}”: default isn't one of the values"));
                }
                let mut args: Vec<String> = options.iter().map(|o| escape_arg(o)).collect();
                if let Some(d) = default_value {
                    args.push(format!("default={}", escape_arg(d)));
                }
                out += &format!(
                    "{{{}:{name}|{}}}",
                    if kind == "choice" {
                        "select"
                    } else {
                        "multiselect"
                    },
                    args.join("|")
                );
            }
            other => return fail(format!("field “{name}” has type “{other}”")),
        }
    }
    out += &escape_text(rest);
    if seen.is_empty() {
        return (form.to_string(), false, None); // no fields: plain text, exactly as written
    }
    if let Err(e) = TemplateCompiler::compile(&out) {
        return fail(format!("the converted template is invalid: {e}"));
    }
    (out, true, None)
}

pub(crate) fn bool_value(n: &Node) -> Option<bool> {
    match n.string()? {
        "true" | "True" | "TRUE" => Some(true),
        "false" | "False" | "FALSE" => Some(false),
        _ => None,
    }
}

pub(crate) fn convert(replace: &str, vars: &HashMap<String, &Node>) -> Conversion {
    let cursor_count = replace.matches("$|$").count();
    if !replace.contains("{{") && cursor_count == 0 {
        return (replace.to_string(), false, None);
    }
    let fail = |p: String| (replace.to_string(), false, Some(p));
    if cursor_count > 1 {
        return fail("more than one $|$ cursor marker".into());
    }
    let mut out = String::new();
    let mut rest = replace;
    while !rest.is_empty() {
        let open = rest.find("{{");
        let cursor = rest.find("$|$");
        let next = match (open, cursor) {
            (Some(o), Some(c)) => o.min(c),
            (Some(o), None) => o,
            (None, Some(c)) => c,
            (None, None) => {
                out += &escape_text(rest);
                break;
            }
        };
        out += &escape_text(&rest[..next]);
        if Some(next) == cursor {
            out += "{cursor}";
            rest = &rest[next + 3..];
            continue;
        }
        let after = &rest[next + 2..];
        let Some(close) = after.find("}}") else {
            return fail("unclosed {{".into());
        };
        let name = after[..close].trim_matches(is_space);
        rest = &after[close + 2..];
        match variable(name, vars) {
            Ok(t) => out += &t,
            Err(e) => return fail(e.0),
        }
    }
    if let Err(e) = TemplateCompiler::compile(&out) {
        return fail(format!("the converted template is invalid: {e}"));
    }
    (out, true, None)
}

pub(crate) fn variable(name: &str, vars: &HashMap<String, &Node>) -> Result<String, ImportError> {
    let Some(def) = vars.get(name) else {
        return Err(ImportError(format!(
            "{{{{{name}}}}} isn't defined in this file (a form field, or a global variable from another file?)"
        )));
    };
    let kind = def.get("type").and_then(Node::string).unwrap_or("?");
    let params = def.get("params");
    if let Some((k, _)) = def.map().and_then(|m| {
        m.iter()
            .find(|(k, _)| !["name", "type", "params"].contains(&k.as_str()))
    }) {
        return Err(ImportError(format!(
            "{{{{{name}}}}} uses “{k}”, which has no equivalent"
        )));
    }
    fn scalars<'a>(n: Option<&'a Node>, out: &mut Vec<&'a str>) {
        let Some(n) = n else { return };
        if let Some(s) = n.string() {
            out.push(s);
            return;
        }
        for x in n.list().unwrap_or_default() {
            scalars(Some(x), out);
        }
        for (_, v) in n.map().unwrap_or_default() {
            scalars(Some(v), out);
        }
    }
    let mut all = Vec::new();
    scalars(params, &mut all);
    if all.iter().any(|s| s.contains("{{")) {
        return Err(ImportError(format!(
            "{{{{{name}}}}} refers to other variables"
        )));
    }
    let unsupported = || {
        ImportError(format!(
            "{{{{{name}}}}} is an Espanso “{kind}” variable, which has no exact Keyloom equivalent"
        ))
    };
    let param = |k: &str| params.and_then(|p| p.get(k));
    match kind {
        "echo" => param("echo")
            .and_then(Node::string)
            .map(escape_text)
            .ok_or_else(unsupported),
        "clipboard" => Ok("{clipboard}".into()),
        "random" => {
            let l = param("choices")
                .and_then(Node::list)
                .ok_or_else(unsupported)?;
            if !(1..=TemplateLimits::RANDOM_CHOICES).contains(&l.len()) {
                return Err(unsupported());
            }
            let choices = l
                .iter()
                .map(|x| x.string().map(escape_arg))
                .collect::<Option<Vec<_>>>()
                .ok_or_else(unsupported)?;
            Ok(format!("{{random:{}}}", choices.join("|")))
        }
        "date" => {
            let format_text = param("format").and_then(Node::string);
            let (Some(p), Some(format)) = (params, format_text.and_then(strftime_to_icu)) else {
                let shown = format_text
                    .map(|f| format!("“{f}”"))
                    .unwrap_or_else(|| "missing".into());
                return Err(ImportError(format!(
                    "{{{{{name}}}}}: date format {shown} has no exact Keyloom equivalent"
                )));
            };
            if p.get("locale").is_some() {
                return Err(ImportError(format!(
                    "{{{{{name}}}}}: a per-variable locale has no Keyloom equivalent"
                )));
            }
            if let Some((k, _)) = p.map().and_then(|m| {
                m.iter()
                    .find(|(k, _)| !["format", "offset", "tz"].contains(&k.as_str()))
            }) {
                return Err(ImportError(format!(
                    "{{{{{name}}}}}: date parameter “{k}” has no equivalent"
                )));
            }
            let mut offset = String::new();
            if let Some(o) = p.get("offset").and_then(Node::string) {
                let Ok(secs) = o.parse::<i64>() else {
                    return Err(ImportError(format!(
                        "{{{{{name}}}}}: offset “{o}” isn't a number of seconds"
                    )));
                };
                if secs != 0 {
                    // Espanso adds exact seconds, so never calendar days: +1d would be an hour off across a DST change.
                    let unit = [(3_600i64, "h"), (60, "m")]
                        .into_iter()
                        .find(|(u, _)| secs % u == 0);
                    let Some((u, suffix)) =
                        unit.filter(|(u, _)| (secs / u).unsigned_abs() <= 999_999)
                    else {
                        return Err(ImportError(format!(
                            "{{{{{name}}}}}: offset {secs} s isn't a whole number of minutes"
                        )));
                    };
                    offset = format!(
                        "{}{}{suffix}",
                        if secs < 0 { "-" } else { "+" },
                        (secs / u).unsigned_abs()
                    );
                }
            }
            let mut tz = String::new();
            if let Some(z) = p.get("tz").and_then(Node::string) {
                if z.parse::<chrono_tz::Tz>().is_err() {
                    return Err(ImportError(format!(
                        "{{{{{name}}}}}: unknown time zone “{z}”"
                    )));
                }
                tz = z.to_string();
            }
            let args = [escape_arg(&format), offset.clone(), tz.clone()];
            let count = if tz.is_empty() {
                if offset.is_empty() { 1 } else { 2 }
            } else {
                3
            };
            Ok(format!("{{date:{}}}", args[..count].join("|")))
        }
        _ => Err(unsupported()),
    }
}

/// strftime (Espanso uses chrono) → ICU pattern, only for directives with an exact equivalent; None otherwise.
pub(crate) fn strftime_to_icu(f: &str) -> Option<String> {
    let map = |d: &str| -> Option<&'static str> {
        Some(match d {
            "Y" => "yyyy",
            "y" => "yy",
            "m" => "MM",
            "-m" => "M",
            "d" => "dd",
            "-d" => "d",
            "H" => "HH",
            "-H" => "H",
            "I" => "hh",
            "-I" => "h",
            "M" => "mm",
            "-M" => "m",
            "S" => "ss",
            "-S" => "s",
            "p" => "a",
            "A" => "EEEE",
            "a" => "EEE",
            "B" => "MMMM",
            "b" | "h" => "MMM",
            "j" => "DDD",
            "F" => "yyyy-MM-dd",
            "T" => "HH:mm:ss",
            "R" => "HH:mm",
            "D" => "MM/dd/yy",
            "z" => "xx",
            _ => return None,
        })
    };
    let mut out = String::new();
    let mut literal = String::new();
    let flush = |literal: &mut String, out: &mut String| {
        let q = literal.replace('\'', "''");
        if literal.chars().any(|c| c.is_ascii_alphabetic()) {
            out.push('\'');
            out.push_str(&q);
            out.push('\'');
        } else {
            out.push_str(&q);
        }
        literal.clear();
    };
    let mut it = f.graphemes(true);
    while let Some(c) = it.next() {
        if c != "%" {
            literal.push_str(c);
            continue;
        }
        let mut d = it.next()?.to_string();
        if d == "%" {
            literal.push('%');
            continue;
        }
        if d == "-" {
            d.push_str(it.next()?);
        }
        let icu = map(&d)?;
        flush(&mut literal, &mut out);
        out.push_str(icu);
    }
    flush(&mut literal, &mut out);
    (!out.is_empty()).then_some(out)
}

pub(crate) fn escape_text(s: &str) -> String {
    escape(s, &["\\", "{", "}"])
}

pub(crate) fn escape_arg(s: &str) -> String {
    escape(s, &["\\", "{", "}", "|"])
}

/// Escapes per Swift character, so a brace carrying a combining mark (one character) stays as it is.
fn escape(s: &str, special: &[&str]) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.graphemes(true) {
        if special.contains(&c) {
            o.push('\\');
        }
        o.push_str(c);
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strftime_conversion() {
        assert_eq!(strftime_to_icu("%d/%m/%Y").as_deref(), Some("dd/MM/yyyy"));
        assert_eq!(
            strftime_to_icu("%-d %B, it's %H:%M").as_deref(),
            Some("d MMMM', it''s 'HH:mm")
        );
        assert_eq!(strftime_to_icu("%e"), None);
        assert_eq!(strftime_to_icu("100%%").as_deref(), Some("100%"));
    }

    #[test]
    fn offsets_convert_to_exact_units() {
        let yaml = |offset: &str| {
            format!(
                "matches:\n  - trigger: x\n    replace: \"{{{{t}}}}\"\n    vars:\n      - name: t\n        type: date\n        params:\n          format: \"%H\"\n          offset: {offset}\n"
            )
        };
        let conv = |offset: &str| {
            let mut w = Vec::new();
            let c = candidates(&yaml(offset), &mut w).unwrap();
            (c[0].snippet.content.clone(), w)
        };
        assert_eq!(conv("-5400").0, "{date:HH|-90m}");
        assert_eq!(conv("7200").0, "{date:HH|+2h}");
        assert_eq!(conv("0").0, "{date:HH}");
        let (content, w) = conv("90");
        assert_eq!(content, "{{t}}");
        assert!(
            w[0].message
                .contains("offset 90 s isn't a whole number of minutes")
        );
        let (_, w) = conv("soon");
        assert!(
            w[0].message
                .contains("offset “soon” isn't a number of seconds")
        );
    }
}
