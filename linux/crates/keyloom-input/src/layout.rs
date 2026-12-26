//! Which XKB layout the user types with (DESIGN.md "keyloom-agent", layout detection). First hit wins:
//! the app's `keyboardLayout` setting, GNOME (gsettings), KDE (`kxkbrc`), X11 (`setxkbmap -query`),
//! `XKB_DEFAULT_*`, then `us`. Everything external goes through [`SystemProbe`] so the chain is testable.

use std::path::{Path, PathBuf};
use std::process::Stdio;

/// XKB rule names (rules, model, layout, variant, options). Layout and variant are comma-separated lists, the
/// active layout first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rmlvo {
    pub rules: String,
    pub model: String,
    pub layout: String,
    pub variant: String,
    pub options: String,
}

impl Default for Rmlvo {
    fn default() -> Self {
        Rmlvo {
            rules: "evdev".into(),
            model: "pc105".into(),
            layout: "us".into(),
            variant: String::new(),
            options: String::new(),
        }
    }
}

/// Where the detected layout came from (shown in onboarding / status).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayoutSource {
    Setting,
    Gnome,
    Kde,
    X11,
    Environment,
    Default,
}

/// The outside world, as layout detection sees it.
pub trait SystemProbe {
    /// Stdout of a successful run, None if the program is missing or fails.
    fn run(&self, program: &str, args: &[&str]) -> Option<String>;
    fn read(&self, path: &Path) -> Option<String>;
    fn var(&self, name: &str) -> Option<String>;
}

/// The real system: processes, files and the environment of this process.
pub struct RealSystem;

impl SystemProbe for RealSystem {
    fn run(&self, program: &str, args: &[&str]) -> Option<String> {
        let out = crate::tool_command(program)
            .args(args)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        out.status
            .success()
            .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }
    fn read(&self, path: &Path) -> Option<String> {
        std::fs::read_to_string(path).ok()
    }
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok().filter(|v| !v.is_empty())
    }
}

/// Runs the detection chain. `setting` is the app's `keyboardLayout` value (None or empty = automatic).
pub fn detect(setting: Option<&str>, sys: &dyn SystemProbe) -> (Rmlvo, LayoutSource) {
    if let Some(r) = setting.and_then(from_setting) {
        return (r, LayoutSource::Setting);
    }
    let desktop = sys.var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    // gsettings may be installed outside GNOME with stale values; never let it override Plasma's own config.
    if !desktop.to_ascii_uppercase().contains("KDE") {
        if let Some(r) = gnome(sys) {
            return (r, LayoutSource::Gnome);
        }
    }
    if let Some(r) = kde(sys) {
        return (r, LayoutSource::Kde);
    }
    if sys.var("DISPLAY").is_some() {
        if let Some(r) = sys
            .run("setxkbmap", &["-query"])
            .and_then(|o| parse_setxkbmap(&o))
        {
            return (r, LayoutSource::X11);
        }
    }
    if let Some(layout) = sys.var("XKB_DEFAULT_LAYOUT") {
        let d = Rmlvo::default();
        return (
            Rmlvo {
                rules: sys.var("XKB_DEFAULT_RULES").unwrap_or(d.rules),
                model: sys.var("XKB_DEFAULT_MODEL").unwrap_or(d.model),
                layout,
                variant: sys.var("XKB_DEFAULT_VARIANT").unwrap_or_default(),
                options: sys.var("XKB_DEFAULT_OPTIONS").unwrap_or_default(),
            },
            LayoutSource::Environment,
        );
    }
    (Rmlvo::default(), LayoutSource::Default)
}

/// `de`, `de(nodeadkeys)`, `de+nodeadkeys`, or a comma-separated list of those.
fn from_setting(value: &str) -> Option<Rmlvo> {
    let items: Vec<&str> = value
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    layouts(&items, "")
}

/// Splits `layout(variant)` / `layout+variant` items into RMLVO lists.
fn layouts(items: &[&str], options: &str) -> Option<Rmlvo> {
    let mut ls = Vec::new();
    let mut vs = Vec::new();
    for item in items {
        let (l, v) = match item.split_once('+') {
            Some((l, v)) => (l, v),
            None => match item.split_once('(') {
                Some((l, v)) => (l, v.trim_end_matches(')')),
                None => (*item, ""),
            },
        };
        if !valid_name(l) || !(v.is_empty() || valid_name(v)) {
            return None;
        }
        ls.push(l);
        vs.push(v);
    }
    if ls.is_empty() {
        return None;
    }
    let variant = if vs.iter().all(|v| v.is_empty()) {
        String::new()
    } else {
        vs.join(",")
    };
    Some(Rmlvo {
        layout: ls.join(","),
        variant,
        options: options.into(),
        ..Rmlvo::default()
    })
}

/// XKB names are short ASCII identifiers; anything else is a parse error, not a layout.
fn valid_name(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':'))
}

/// Single-quoted strings of a GVariant text value, in order (`[('xkb', 'us')]` → `xkb`, `us`).
fn quoted(s: &str) -> Vec<&str> {
    s.split('\'').skip(1).step_by(2).collect()
}

/// `xkb` entries of an `a(ss)` input-source list.
fn xkb_sources(s: &str) -> Vec<&str> {
    quoted(s)
        .chunks_exact(2)
        .filter(|p| p[0] == "xkb")
        .map(|p| p[1])
        .collect()
}

fn gnome(sys: &dyn SystemProbe) -> Option<Rmlvo> {
    const SCHEMA: &str = "org.gnome.desktop.input-sources";
    let sources_text = sys.run("gsettings", &["get", SCHEMA, "sources"])?;
    let sources = xkb_sources(&sources_text);
    let mru = sys
        .run("gsettings", &["get", SCHEMA, "mru-sources"])
        .unwrap_or_default();
    // The most recently used source is the active one: put it first, keep the rest in configured order. An input
    // method on top of the MRU list leaves the configured order.
    let mut ordered: Vec<&str> = quoted(&mru)
        .chunks_exact(2)
        .next()
        .filter(|p| p[0] == "xkb" && sources.contains(&p[1]))
        .map(|p| vec![p[1]])
        .unwrap_or_default();
    for s in &sources {
        if !ordered.contains(s) {
            ordered.push(s);
        }
    }
    let options = sys
        .run("gsettings", &["get", SCHEMA, "xkb-options"])
        .map(|o| quoted(&o).join(","))
        .unwrap_or_default();
    layouts(&ordered, &options)
}

fn kde(sys: &dyn SystemProbe) -> Option<Rmlvo> {
    let config = sys
        .var("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| sys.var("HOME").map(|h| Path::new(&h).join(".config")))?;
    parse_kxkbrc(&sys.read(&config.join("kxkbrc"))?)
}

/// `[Layout]` section of `~/.config/kxkbrc`; only when Plasma manages layouts (`Use=true`).
pub(crate) fn parse_kxkbrc(text: &str) -> Option<Rmlvo> {
    let mut in_layout = false;
    let (mut used, mut list, mut variants, mut options, mut model) = (false, "", "", "", "");
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_layout = line == "[Layout]";
            continue;
        }
        let Some((k, v)) = line.split_once('=').filter(|_| in_layout) else {
            continue;
        };
        match k.trim() {
            "Use" => used = v.trim() == "true",
            "LayoutList" => list = v.trim(),
            "VariantList" => variants = v.trim(),
            "Options" => options = v.trim(),
            "Model" => model = v.trim(),
            _ => {}
        }
    }
    if !used {
        return None;
    }
    let ls: Vec<&str> = list.split(',').filter(|s| !s.is_empty()).collect();
    let vs: Vec<&str> = variants.split(',').collect();
    let items: Vec<String> = ls
        .iter()
        .enumerate()
        .map(|(i, l)| match vs.get(i).filter(|v| !v.is_empty()) {
            Some(v) => format!("{l}+{v}"),
            None => l.to_string(),
        })
        .collect();
    let mut r = layouts(
        &items.iter().map(String::as_str).collect::<Vec<_>>(),
        options,
    )?;
    if valid_name(model) {
        r.model = model.into();
    }
    Some(r)
}

/// Output of `setxkbmap -query` (`rules: evdev`, `layout: us,de`, …).
pub(crate) fn parse_setxkbmap(text: &str) -> Option<Rmlvo> {
    let mut r = Rmlvo {
        layout: String::new(),
        ..Rmlvo::default()
    };
    for line in text.lines() {
        let Some((k, v)) = line.split_once(':') else {
            continue;
        };
        let v = v.trim().to_string();
        match k.trim() {
            "rules" => r.rules = v,
            "model" => r.model = v,
            "layout" => r.layout = v,
            "variant" => r.variant = v,
            "options" => r.options = v,
            _ => {}
        }
    }
    (!r.layout.is_empty()).then_some(r)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[derive(Default)]
    struct Fake {
        runs: HashMap<String, String>,
        files: HashMap<PathBuf, String>,
        vars: HashMap<String, String>,
    }

    impl Fake {
        fn run(mut self, cmd: &str, out: &str) -> Self {
            self.runs.insert(cmd.into(), out.into());
            self
        }
        fn file(mut self, p: &str, s: &str) -> Self {
            self.files.insert(p.into(), s.into());
            self
        }
        fn var(mut self, k: &str, v: &str) -> Self {
            self.vars.insert(k.into(), v.into());
            self
        }
    }

    impl SystemProbe for Fake {
        fn run(&self, program: &str, args: &[&str]) -> Option<String> {
            self.runs
                .get(&format!("{program} {}", args.join(" ")))
                .cloned()
        }
        fn read(&self, path: &Path) -> Option<String> {
            self.files.get(path).cloned()
        }
        fn var(&self, name: &str) -> Option<String> {
            self.vars.get(name).cloned()
        }
    }

    const G: &str = "gsettings get org.gnome.desktop.input-sources";

    fn rm(layout: &str, variant: &str, options: &str) -> Rmlvo {
        Rmlvo {
            layout: layout.into(),
            variant: variant.into(),
            options: options.into(),
            ..Rmlvo::default()
        }
    }

    #[test]
    fn setting_wins_and_accepts_every_spelling() {
        let sys = Fake::default().run(&format!("{G} sources"), "[('xkb', 'fr')]");
        assert_eq!(
            detect(Some("de"), &sys),
            (rm("de", "", ""), LayoutSource::Setting)
        );
        assert_eq!(
            detect(Some("de(nodeadkeys)"), &sys).0,
            rm("de", "nodeadkeys", "")
        );
        assert_eq!(detect(Some("us, de+neo"), &sys).0, rm("us,de", ",neo", ""));
        // Empty or invalid settings mean automatic.
        assert_eq!(detect(Some(""), &sys).1, LayoutSource::Gnome);
        assert_eq!(detect(Some("d e"), &sys).1, LayoutSource::Gnome);
    }

    #[test]
    fn gnome_puts_the_most_recent_source_first_and_skips_input_methods() {
        let sys = Fake::default()
            .run(
                &format!("{G} sources"),
                "[('xkb', 'us'), ('ibus', 'mozc-jp'), ('xkb', 'de+nodeadkeys')]\n",
            )
            .run(
                &format!("{G} mru-sources"),
                "[('xkb', 'de+nodeadkeys'), ('xkb', 'us')]\n",
            )
            .run(
                &format!("{G} xkb-options"),
                "['compose:ralt', 'caps:escape']\n",
            );
        assert_eq!(
            detect(None, &sys),
            (
                rm("de,us", "nodeadkeys,", "compose:ralt,caps:escape"),
                LayoutSource::Gnome
            )
        );
    }

    #[test]
    fn gnome_without_xkb_sources_falls_through() {
        let sys = Fake::default()
            .run(&format!("{G} sources"), "@a(ss) []\n")
            .run(&format!("{G} mru-sources"), "@a(ss) []\n")
            .var("XKB_DEFAULT_LAYOUT", "fr");
        assert_eq!(detect(None, &sys).1, LayoutSource::Environment);
        // An input-method-only MRU entry leaves the configured order.
        let sys = Fake::default()
            .run(&format!("{G} sources"), "[('xkb', 'gb'), ('xkb', 'ru')]")
            .run(
                &format!("{G} mru-sources"),
                "[('ibus', 'anthy'), ('xkb', 'ru')]",
            );
        assert_eq!(detect(None, &sys).0, rm("gb,ru", "", ""));
    }

    const KXKBRC: &str = "[$Version]\nupdate_info=kxkb.upd:remove-empty-lists\n\n[Layout]\nDisplayNames=,\nLayoutList=de,us\nModel=pc104\nOptions=grp:alt_shift_toggle\nResetOldOptions=true\nUse=true\nVariantList=nodeadkeys,\n";

    #[test]
    fn kde_reads_kxkbrc_and_is_preferred_over_gsettings_on_plasma() {
        let sys = Fake::default()
            .var("HOME", "/home/ada")
            .var("XDG_CURRENT_DESKTOP", "KDE")
            .run(&format!("{G} sources"), "[('xkb', 'fr')]")
            .file("/home/ada/.config/kxkbrc", KXKBRC);
        let (r, src) = detect(None, &sys);
        assert_eq!(src, LayoutSource::Kde);
        assert_eq!(
            r,
            Rmlvo {
                model: "pc104".into(),
                ..rm("de,us", "nodeadkeys,", "grp:alt_shift_toggle")
            }
        );
        let custom = Fake::default()
            .var("XDG_CONFIG_HOME", "/cfg")
            .file("/cfg/kxkbrc", KXKBRC);
        assert_eq!(detect(None, &custom).1, LayoutSource::Kde);
    }

    #[test]
    fn kde_not_managing_layouts_is_ignored() {
        assert_eq!(parse_kxkbrc(&KXKBRC.replace("Use=true", "Use=false")), None);
        assert_eq!(parse_kxkbrc("[Other]\nUse=true\nLayoutList=de\n"), None);
        assert_eq!(parse_kxkbrc("[Layout]\nUse=true\n"), None);
    }

    const QUERY: &str = "rules:      evdev\nmodel:      pc105\nlayout:     fr,us\nvariant:    azerty,\noptions:    compose:menu\n";

    #[test]
    fn x11_query_needs_a_display() {
        let sys = Fake::default().run("setxkbmap -query", QUERY);
        assert_eq!(detect(None, &sys).1, LayoutSource::Default);
        let sys = sys.var("DISPLAY", ":0");
        assert_eq!(
            detect(None, &sys),
            (rm("fr,us", "azerty,", "compose:menu"), LayoutSource::X11)
        );
        assert_eq!(parse_setxkbmap("rules: evdev\n"), None);
    }

    #[test]
    fn environment_then_us() {
        let sys = Fake::default()
            .var("XKB_DEFAULT_LAYOUT", "se")
            .var("XKB_DEFAULT_VARIANT", "dvorak")
            .var("XKB_DEFAULT_OPTIONS", "ctrl:nocaps")
            .var("XKB_DEFAULT_MODEL", "pc104");
        assert_eq!(
            detect(None, &sys),
            (
                Rmlvo {
                    model: "pc104".into(),
                    ..rm("se", "dvorak", "ctrl:nocaps")
                },
                LayoutSource::Environment
            )
        );
        assert_eq!(
            detect(None, &Fake::default()),
            (Rmlvo::default(), LayoutSource::Default)
        );
    }
}
