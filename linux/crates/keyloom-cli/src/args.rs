//! Argument parsing and output helpers (port of the top of `KeyloomCLI/main.swift`).

use std::collections::{BTreeMap, BTreeSet};

use keyloom_core::{Snippet, Trigger};
use unicode_segmentation::UnicodeSegmentation;

use crate::{ExitCode, Failure};

/// Parsed `--name value`, `--name=value`, flags, positionals and `--name V1 V2 …` lists.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Args {
    pub options: BTreeMap<String, String>,
    pub flags: BTreeSet<String>,
    pub positional: Vec<String>,
    /// `--name V1 V2 …`: values up to the next `--option`.
    pub lists: BTreeMap<String, Vec<String>>,
}

impl Args {
    pub fn parse(raw: &[String], valued: &[&str]) -> Result<Self, Failure> {
        Self::parse_with(raw, valued, &[], &[])
    }

    pub fn parse_with(
        raw: &[String],
        valued: &[&str],
        allowed_flags: &[&str],
        multi: &[&str],
    ) -> Result<Self, Failure> {
        let mut a = Args::default();
        let mut i = 0;
        while i < raw.len() {
            let arg = &raw[i];
            i += 1;
            if !arg.starts_with("--") || arg == "--" {
                a.positional.push(arg.clone());
                continue;
            }
            let mut name = arg[2..].to_string();
            let mut value = None;
            if let Some(eq) = name.find('=') {
                value = Some(name[eq + 1..].to_string());
                name.truncate(eq);
            }
            if multi.contains(&name.as_str()) && value.is_none() {
                let values: Vec<String> = raw[i..]
                    .iter()
                    .take_while(|v| !v.starts_with("--"))
                    .cloned()
                    .collect();
                if values.is_empty() {
                    return Err(Failure::new(
                        ExitCode::Usage,
                        format!("--{name} needs at least one value"),
                    ));
                }
                i += values.len();
                a.lists.entry(name).or_default().extend(values);
            } else if valued.contains(&name.as_str()) {
                let v = match value {
                    Some(v) => v,
                    None if i < raw.len() => {
                        i += 1;
                        raw[i - 1].clone()
                    }
                    None => {
                        return Err(Failure::new(
                            ExitCode::Usage,
                            format!("--{name} needs a value"),
                        ));
                    }
                };
                a.options.insert(name, v);
            } else if allowed_flags.contains(&name.as_str()) && value.is_none() {
                a.flags.insert(name);
            } else {
                return Err(Failure::new(
                    ExitCode::Usage,
                    format!("unknown option --{name}"),
                ));
            }
        }
        Ok(a)
    }

    pub fn one(&self, what: &str) -> Result<String, Failure> {
        if self.positional.len() != 1 {
            return Err(Failure::new(
                ExitCode::Usage,
                format!("expected exactly one {what}"),
            ));
        }
        Ok(self.positional[0].clone())
    }

    pub fn flag(&self, name: &str) -> bool {
        self.flags.contains(name)
    }

    pub fn option(&self, name: &str) -> Option<&str> {
        self.options.get(name).map(String::as_str)
    }

    pub fn no_positional(&self) -> Result<(), Failure> {
        match self.positional.first() {
            Some(p) => Err(Failure::new(
                ExitCode::Usage,
                format!("unexpected argument {p}"),
            )),
            None => Ok(()),
        }
    }
}

/// Shells can't easily pass real newlines: in --content, \n is a newline, \t a tab and \\ one backslash (read left
/// to right); any other backslash is kept as typed.
pub fn decode_escapes(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut escaped = false;
    for c in s.chars() {
        if escaped {
            match c {
                'n' => out.push('\n'),
                't' => out.push('\t'),
                '\\' => out.push('\\'),
                other => {
                    out.push('\\');
                    out.push(other);
                }
            }
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else {
            out.push(c);
        }
    }
    if escaped {
        out.push('\\');
    }
    out
}

pub fn trigger(a: &Args) -> Result<Option<Trigger>, Failure> {
    match a.option("trigger") {
        None => Ok(None),
        Some("immediate") => Ok(Some(Trigger::Immediate)),
        Some("delimiter") => Ok(Some(Trigger::Delimiter)),
        Some(_) => Err(Failure::new(
            ExitCode::Usage,
            "--trigger must be immediate or delimiter",
        )),
    }
}

pub fn trigger_name(t: Trigger) -> &'static str {
    match t {
        Trigger::Immediate => "immediate",
        Trigger::Delimiter => "delimiter",
    }
}

/// Swift `String.count`: extended grapheme clusters.
pub fn count(s: &str) -> usize {
    s.graphemes(true).count()
}

pub fn short_id(s: &Snippet) -> String {
    lower_id(&s.id)[..8].to_string()
}

pub fn lower_id(id: &uuid::Uuid) -> String {
    id.hyphenated().to_string()
}

pub fn preview(text: &str, n: usize) -> String {
    let line = text.replace('\n', "⏎").replace('\t', "⇥");
    if count(&line) > n {
        let mut s: String = line.graphemes(true).take(n - 1).collect();
        s.push('…');
        s
    } else {
        line
    }
}

pub fn pad(s: &str, n: usize) -> String {
    let c = count(s);
    if c >= n {
        s.to_string()
    } else {
        format!("{s}{}", " ".repeat(n - c))
    }
}

/// Swift's `"\(double)"`: whole numbers keep one decimal (`5.0`), others print their shortest form.
pub fn swift_double(v: f64) -> String {
    if v.fract() == 0.0 && v.abs() < 1e16 {
        format!("{v:.1}")
    } else {
        format!("{v}")
    }
}

pub fn table(rows: &[Snippet]) -> String {
    if rows.is_empty() {
        return "(no snippets)".into();
    }
    let w = rows
        .iter()
        .map(|s| count(&s.shortcut))
        .max()
        .unwrap_or(8)
        .clamp(8, 24);
    let mut out = format!(
        "{}  {}  ON  TRIGGER    {}  NAME / CONTENT",
        pad("ID", 8),
        pad("SHORTCUT", w),
        pad("FOLDER", 12)
    );
    for s in rows {
        out.push_str(&format!(
            "\n{}  {}  {}  {}  {}  {} — {}",
            short_id(s),
            pad(&s.shortcut, w),
            if s.enabled { "✓ " } else { "– " },
            pad(trigger_name(s.trigger), 9),
            pad(&preview(s.folder.as_deref().unwrap_or(""), 12), 12),
            preview(&s.name, 24),
            preview(&s.content, 40)
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn escapes_decode_left_to_right() {
        assert_eq!(decode_escapes(r"Best,\nAnu"), "Best,\nAnu");
        assert_eq!(
            decode_escapes(r"C:\\new\\tools\q|a\tb"),
            "C:\\new\\tools\\q|a\tb"
        );
        assert_eq!(decode_escapes(r"end\"), "end\\");
        assert_eq!(decode_escapes(r"\\n"), "\\n");
        assert_eq!(decode_escapes("☕️ plain"), "☕️ plain");
    }

    #[test]
    fn parses_options_flags_lists_and_positionals() {
        let a = Args::parse_with(
            &v(&[
                "f.json",
                "--format=csv",
                "--snippets",
                "a",
                "b",
                "--counters",
                "--variables",
                "x",
            ]),
            &["format"],
            &["counters"],
            &["snippets", "variables"],
        )
        .unwrap();
        assert_eq!(a.positional, v(&["f.json"]));
        assert_eq!(a.option("format"), Some("csv"));
        assert!(a.flag("counters"));
        assert_eq!(a.lists["snippets"], v(&["a", "b"]));
        assert_eq!(a.lists["variables"], v(&["x"]));
        // `--` and a lone `-` are positional.
        let b = Args::parse(&v(&["--", "-"]), &[]).unwrap();
        assert_eq!(b.positional, v(&["--", "-"]));
    }

    #[test]
    fn parse_errors_are_usage_errors() {
        let e = Args::parse(&v(&["--bogus"]), &[]).unwrap_err();
        assert_eq!(
            (e.code, e.message.as_str()),
            (ExitCode::Usage, "unknown option --bogus")
        );
        let e = Args::parse(&v(&["--name"]), &["name"]).unwrap_err();
        assert_eq!(e.message, "--name needs a value");
        let e = Args::parse_with(&v(&["--snippets", "--x"]), &[], &[], &["snippets"]).unwrap_err();
        assert_eq!(e.message, "--snippets needs at least one value");
        // A flag doesn't take `=value`.
        assert!(Args::parse_with(&v(&["--yes=1"]), &[], &["yes"], &[]).is_err());
        let e = Args::parse(&v(&["a", "b"]), &[])
            .unwrap()
            .one("file")
            .unwrap_err();
        assert_eq!(e.message, "expected exactly one file");
    }

    #[test]
    fn previews_count_graphemes() {
        assert_eq!(preview("a\nb\tc", 40), "a⏎b⇥c");
        assert_eq!(preview("abcdef", 4), "abc…");
        assert_eq!(preview("👍🏽👍🏽👍🏽", 3), "👍🏽👍🏽👍🏽");
        assert_eq!(pad("é", 3), "é  ");
        assert_eq!(pad("long", 2), "long");
    }

    #[test]
    fn doubles_print_like_swift() {
        assert_eq!(swift_double(5.0), "5.0");
        assert_eq!(swift_double(2.5), "2.5");
        assert_eq!(swift_double(0.25), "0.25");
    }

    #[test]
    fn table_layout() {
        assert_eq!(table(&[]), "(no snippets)");
        let mut s = Snippet::new("Signature", "/sig", "Best,\nAnu");
        s.folder = Some("Work".into());
        let t = table(&[s.clone()]);
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(
            lines[0],
            "ID        SHORTCUT  ON  TRIGGER    FOLDER        NAME / CONTENT"
        );
        assert_eq!(
            lines[1],
            format!(
                "{}  /sig      ✓   immediate  Work          Signature — Best,⏎Anu",
                short_id(&s)
            )
        );
    }
}
