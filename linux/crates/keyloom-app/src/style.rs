//! The design system (port of `macos/Sources/KeyloomApp/DesignSystem`): spacing and radius tokens, tints, density,
//! appearance, inline feedback and small shared widgets. Colours live in `resources/style.css` on top of libadwaita's
//! named colours, so light, dark and high contrast follow the system.

use gtk::prelude::*;
use keyloom_appmodel::settings::{AppAppearance, InterfaceDensity};

/// `DesignSpacing`.
pub mod spacing {
    pub const EXTRA_SMALL: i32 = 4;
    pub const SMALL: i32 = 8;
    pub const MEDIUM: i32 = 12;
    pub const STANDARD: i32 = 16;
    pub const LARGE: i32 = 24;
}

const CSS: &str = include_str!("../resources/style.css");

/// Loads the app's stylesheet once per display (application startup and the screenshot harness).
pub fn load() {
    let Some(display) = gtk::gdk::Display::default() else {
        return;
    };
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}

/// Settings → Appearance on top of the system preference (`AppAppearance.apply`).
pub fn apply_appearance(appearance: AppAppearance) {
    adw::StyleManager::default().set_color_scheme(match appearance {
        AppAppearance::System => adw::ColorScheme::Default,
        AppAppearance::Light => adw::ColorScheme::ForceLight,
        AppAppearance::Dark => adw::ColorScheme::ForceDark,
    });
}

/// Density as a CSS class on a window (`density-compact` / `density-spacious`; balanced is the default look).
pub fn apply_density(widget: &impl IsA<gtk::Widget>, density: InterfaceDensity) {
    let w = widget.as_ref();
    w.remove_css_class("density-compact");
    w.remove_css_class("density-spacious");
    match density {
        InterfaceDensity::Compact => w.add_css_class("density-compact"),
        InterfaceDensity::Spacious => w.add_css_class("density-spacious"),
        InterfaceDensity::Balanced => {}
    }
}

/// Vertical spacing between content groups for a density (`InterfaceDensity.contentSpacing`).
pub fn content_spacing(density: InterfaceDensity) -> i32 {
    match density {
        InterfaceDensity::Compact => 8,
        InterfaceDensity::Balanced => 12,
        InterfaceDensity::Spacious => 16,
    }
}

/// Folder hues, cycling (`MainWindow.folderPalette`).
pub const FOLDER_TINTS: [&str; 5] = [
    "tint-blue",
    "tint-teal",
    "tint-indigo",
    "tint-purple",
    "tint-mint",
];

pub fn folder_tint(index: usize) -> &'static str {
    FOLDER_TINTS[index % FOLDER_TINTS.len()]
}

/// A small tinted icon badge (`SidebarGlassIcon`).
pub fn badge(icon: &str, tint: &str) -> gtk::Image {
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class("sidebar-badge");
    image.add_css_class(tint);
    image.set_accessible_role(gtk::AccessibleRole::Presentation);
    image
}

/// Small all-caps group label (`GroupLabel`).
pub fn group_label(title: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(&title.to_uppercase()));
    label.add_css_class("group-label");
    label.set_xalign(0.0);
    label.set_accessible_role(gtk::AccessibleRole::Heading);
    label
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Information,
    Warning,
    Error,
}

/// Inline feedback (`InlineFeedback`): icon + wrapping, selectable text on a pale tinted surface.
pub fn feedback(message: &str, tone: Tone) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
    row.add_css_class("feedback");
    let (class, icon, role) = match tone {
        Tone::Information => ("info", "dialog-information-symbolic", "Note"),
        Tone::Warning => ("warning", "dialog-warning-symbolic", "Warning"),
        Tone::Error => ("error", "dialog-error-symbolic", "Error"),
    };
    row.add_css_class(class);
    let image = gtk::Image::from_icon_name(icon);
    image.set_valign(gtk::Align::Start);
    image.set_accessible_role(gtk::AccessibleRole::Presentation);
    let label = gtk::Label::new(Some(message));
    label.set_wrap(true);
    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    label.set_xalign(0.0);
    label.set_hexpand(true);
    label.set_selectable(true);
    row.append(&image);
    row.append(&label);
    row.update_property(&[gtk::accessible::Property::Label(&format!(
        "{role}: {message}"
    ))]);
    row
}

/// Syntax colours for template spans (`TemplateTokenStyle`): names purple, braces and separators blue, escapes dim.
pub fn syntax_colors(dark: bool) -> (&'static str, &'static str, &'static str) {
    if dark {
        ("#c061cb", "#78aeed", "#9a9996")
    } else {
        ("#813d9c", "#1c71d8", "#77767b")
    }
}

/// "1 snippet", "3 snippets" (`ArchiveTransfer.counted`).
pub fn counted(n: usize, singular: &str) -> String {
    if n == 1 {
        format!("1 {singular}")
    } else {
        format!("{n} {singular}s")
    }
}

/// A heading followed by one "• item" per line, capped at `limit` with a "(+N more)" line.
pub fn bulleted(heading: &str, items: &[String], limit: usize) -> String {
    let mut lines = vec![heading.to_owned()];
    lines.extend(items.iter().take(limit).map(|i| format!("• {i}")));
    if items.len() > limit {
        lines.push(format!("(+{} more)", items.len() - limit));
    }
    lines.join("\n")
}

/// Removes every child of a box.
pub fn clear(container: &gtk::Box) {
    while let Some(child) = container.first_child() {
        container.remove(&child);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counted_pluralises() {
        assert_eq!(counted(1, "snippet"), "1 snippet");
        assert_eq!(counted(0, "snippet"), "0 snippets");
        assert_eq!(counted(3, "folder"), "3 folders");
    }

    #[test]
    fn bulleted_caps_items() {
        let items: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(bulleted("H:", &items, 2), "H:\n• a\n• b\n(+1 more)");
        assert_eq!(bulleted("H:", &items, 10), "H:\n• a\n• b\n• c");
    }

    #[test]
    fn folder_tints_cycle() {
        assert_eq!(folder_tint(0), folder_tint(5));
        assert_ne!(folder_tint(0), folder_tint(1));
    }
}
