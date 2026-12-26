//! The "What's New in Keyloom X" window (port of `WhatsNewWindow.swift`): after an update and from Settings → About /
//! the Help menu (`present`: the running version's saved notes; without notes it links to the release page).

use std::cell::RefCell;

use adw::prelude::*;
use gtk::glib;
use keyloom_appmodel::whats_new::{Entry, WhatsNew};

use crate::settings::{APP_ICON, button, open_uri};
use crate::shared::Ctx;

thread_local! {
    static OPEN: RefCell<Option<adw::Window>> = const { RefCell::new(None) };
}

fn running_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn build_entry(ctx: &Ctx, parent: Option<&gtk::Window>, entry: &Entry) -> adw::Window {
    let window = adw::Window::builder()
        .title("What's New")
        .default_width(520)
        .default_height(
            if entry.notes.as_deref().is_some_and(|n| !n.trim().is_empty()) {
                480
            } else {
                260
            },
        )
        .width_request(360)
        .resizable(true)
        .build();
    window.set_application(Some(&ctx.app));
    if let Some(p) = parent {
        window.set_transient_for(Some(p));
    }
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_title(false);
    view.add_top_bar(&header);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
    content.set_margin_start(24);
    content.set_margin_end(24);
    content.set_margin_bottom(6);
    let hero = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let icon = gtk::Image::from_icon_name(APP_ICON);
    icon.set_pixel_size(48);
    icon.set_accessible_role(gtk::AccessibleRole::Presentation);
    icon.set_valign(gtk::Align::Start);
    let texts = gtk::Box::new(gtk::Orientation::Vertical, 4);
    let title = gtk::Label::new(Some(&format!("What's New in Keyloom {}", entry.version)));
    title.add_css_class("title-2");
    title.set_xalign(0.0);
    title.set_wrap(true);
    title.set_accessible_role(gtk::AccessibleRole::Heading);
    let subtitle =
        crate::settings::text("Keyloom was updated. Your snippets and settings were kept.");
    subtitle.add_css_class("dim-label");
    texts.append(&title);
    texts.append(&subtitle);
    hero.append(&icon);
    hero.append(&texts);
    content.append(&hero);

    match entry.notes.as_deref().filter(|n| !n.trim().is_empty()) {
        Some(notes) => {
            let label = gtk::Label::new(None);
            label.set_markup(&render(notes));
            label.set_wrap(true);
            label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            label.set_xalign(0.0);
            label.set_yalign(0.0);
            label.set_selectable(true);
            label.set_margin_top(12);
            label.set_margin_bottom(12);
            label.set_margin_start(12);
            label.set_margin_end(12);
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .min_content_height(160)
                .vexpand(true)
                .child(&label)
                .build();
            let frame = gtk::Frame::new(None);
            frame.add_css_class("view");
            frame.set_child(Some(&scroll));
            content.append(&frame);
        }
        None => {
            let l = crate::settings::text("See the release page for the full list of changes.");
            l.add_css_class("dim-label");
            content.append(&l);
        }
    }
    view.set_content(Some(&content));

    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bar.set_margin_top(12);
    bar.set_margin_bottom(18);
    bar.set_margin_start(24);
    bar.set_margin_end(24);
    let release = button("View Full Release _Notes", None);
    let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    spacer.set_hexpand(true);
    let done = button("_Continue", Some("suggested-action"));
    bar.append(&release);
    bar.append(&spacer);
    bar.append(&done);
    view.add_bottom_bar(&bar);
    window.set_content(Some(&view));
    window.set_default_widget(Some(&done));

    let page = WhatsNew::release_page(&entry.version);
    release.connect_clicked(glib::clone!(
        #[weak]
        window,
        move |_| open_uri(Some(window.upcast_ref()), &page)
    ));
    done.connect_clicked(glib::clone!(
        #[weak]
        window,
        move |_| window.close()
    ));
    let keys = gtk::ShortcutController::new();
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("Escape"),
        Some(gtk::NamedAction::new("window.close")),
    ));
    window.add_controller(keys);
    done.grab_focus();
    window
}

/// Shows `entry` (after an update), replacing an open What's New window.
pub fn show(ctx: &Ctx, parent: Option<&gtk::Window>, entry: &Entry) {
    if let Some(w) = OPEN.with(|o| o.borrow_mut().take()) {
        w.close();
    }
    let window = build_entry(ctx, parent, entry);
    window.connect_destroy(|_| OPEN.with(|o| *o.borrow_mut() = None));
    OPEN.with(|o| *o.borrow_mut() = Some(window.clone()));
    window.present();
}

/// The running version's notes (after an update, Help → What's New, Settings → About). Without saved notes (a
/// package-manager update) the window points to the release page, so launching never opens a browser by itself.
pub fn present(ctx: &Ctx, parent: Option<&gtk::Window>) {
    let version = running_version();
    let notes = WhatsNew::notes(version, ctx.model.borrow().settings.defaults());
    show(
        ctx,
        parent,
        &Entry {
            version: version.into(),
            notes,
        },
    );
}

/// Release notes (Markdown) as Pango markup: links, **bold** and `code` render (single-`*` emphasis stays as typed: it can't nest safely with bold in Pango markup); line breaks (lists,
/// headings) are kept as written, as on macOS (`inlineOnlyPreservingWhitespace`). Only http(s) links become links.
pub fn render(notes: &str) -> String {
    let mut out = String::new();
    let chars: Vec<char> = notes.chars().collect();
    let mut i = 0;
    let mut bold = false;
    let push_text = |out: &mut String, s: &str| out.push_str(&glib::markup_escape_text(s));
    while i < chars.len() {
        let rest: String = chars[i..].iter().collect();
        if let Some(stripped) = rest.strip_prefix('`') {
            if let Some(end) = stripped.find('`') {
                out.push_str("<tt>");
                push_text(&mut out, &stripped[..end]);
                out.push_str("</tt>");
                i += 2 + stripped[..end].chars().count();
                continue;
            }
        }
        if rest.starts_with("**") {
            out.push_str(if bold { "</b>" } else { "<b>" });
            bold = !bold;
            i += 2;
            continue;
        }
        if let Some(stripped) = rest.strip_prefix('[') {
            if let Some((text, url, used)) = link(stripped) {
                if url.starts_with("https://") || url.starts_with("http://") {
                    out.push_str(&format!("<a href=\"{}\">", glib::markup_escape_text(&url)));
                    push_text(&mut out, &text);
                    out.push_str("</a>");
                } else {
                    push_text(&mut out, &text);
                }
                i += 1 + used;
                continue;
            }
        }
        push_text(&mut out, &chars[i].to_string());
        i += 1;
    }
    // Unbalanced markers would make the markup invalid.
    if bold {
        out.push_str("</b>");
    }
    out
}

/// `text](url)` after a `[`: the text, the URL and the characters consumed.
fn link(s: &str) -> Option<(String, String, usize)> {
    let close = s.find("](")?;
    let text = &s[..close];
    if text.contains(['\n', '[']) {
        return None;
    }
    let after = &s[close + 2..];
    let end = after.find(')')?;
    let url = &after[..end];
    if url.contains(char::is_whitespace) {
        return None;
    }
    Some((
        text.into(),
        url.into(),
        text.chars().count() + 2 + url.chars().count() + 1,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_renders_inline_and_keeps_line_breaks() {
        assert_eq!(
            render(
                "## Fixes\n- **Faster** `sync` & <more>\n- new [notes](https://example.com/a?b=1&c=2)"
            ),
            "## Fixes\n- <b>Faster</b> <tt>sync</tt> &amp; &lt;more&gt;\n- new <a href=\"https://example.com/a?b=1&amp;c=2\">notes</a>"
        );
    }

    #[test]
    fn unsafe_links_and_unbalanced_markers_stay_harmless() {
        assert_eq!(render("[x](javascript:alert(1))"), "x)");
        assert_eq!(render("**open"), "<b>open</b>");
        assert_eq!(render("2 * 3 = 6"), "2 * 3 = 6");
        assert_eq!(render("`unclosed"), "`unclosed");
        assert_eq!(render("[no link] here"), "[no link] here");
        // The output always parses as Pango markup (links are a GtkLabel extension, checked above).
        for s in ["**a *b", "*a **b* c**", "`c` <d> & **e"] {
            assert!(gtk::pango::parse_markup(&render(s), '\0').is_ok(), "{s}");
        }
    }
}
