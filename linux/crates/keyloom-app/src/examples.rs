//! The examples gallery (port of `ExamplesGallery.swift`): `TemplateExamples` by category, each with its template, a
//! sample preview and the shortcut to use. "Add Snippet" creates a new, disabled snippet; nothing is enabled
//! automatically.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

use adw::prelude::*;
use chrono::Utc;
use gtk::glib;
use keyloom_appmodel::editor::{PreviewMode, TemplatePreview};
use keyloom_appmodel::user_message::UserMessage;
use keyloom_core::{Trigger, rules};
use keyloom_templates::{TemplateCompiler, TemplateExample, TemplateExamples};
use uuid::Uuid;

use crate::shared::Ctx;
use crate::style::{self, Tone};

/// One line about an example from its data: the category and the labels of the fields it asks for.
pub fn summary(example: &TemplateExample) -> String {
    let fields = TemplateCompiler::compile(example.source)
        .map(|t| t.fields)
        .unwrap_or_default();
    if fields.is_empty() {
        return example.category.to_owned();
    }
    let labels: Vec<&str> = fields
        .iter()
        .map(|f| f.label.as_deref().unwrap_or(&f.name))
        .collect();
    format!("{} · Asks for {}", example.category, labels.join(", "))
}

/// Same rule as the editor and the store: duplicates, and immediate shortcuts that fire inside another one.
pub fn shortcut_problem(shortcut: &str, existing: &[(String, Trigger)]) -> Option<String> {
    let s = shortcut.trim();
    if s.is_empty() {
        return Some("Choose a shortcut.".into());
    }
    if let Some(p) = rules::shortcut_problem(s) {
        return Some(p);
    }
    let mut entries: Vec<(String, Trigger)> = existing.to_vec();
    entries.push((s.to_owned(), Trigger::Immediate));
    let focus = HashSet::from([s.to_owned()]);
    rules::conflicts(&entries, Some(&focus))
        .first()
        .map(|c| format!("{c}."))
}

/// Categories in alphabetical order, examples in catalogue order.
fn grouped() -> Vec<(&'static str, Vec<&'static TemplateExample>)> {
    let mut groups: Vec<(&str, Vec<&TemplateExample>)> = Vec::new();
    for e in TemplateExamples::ALL.iter() {
        match groups.iter_mut().find(|(c, _)| *c == e.category) {
            Some((_, v)) => v.push(e),
            None => groups.push((e.category, vec![e])),
        }
    }
    groups.sort_by_key(|(c, _)| *c);
    groups
}

struct Gallery {
    ctx: Ctx,
    folder: Option<Uuid>,
    dialog: adw::Dialog,
    detail: adw::Bin,
    add: gtk::Button,
    rows: RefCell<Vec<(gtk::ListBoxRow, &'static TemplateExample)>>,
    selected: Cell<Option<&'static TemplateExample>>,
    shortcut: RefCell<String>,
    error: RefCell<Option<String>>,
    feedback: RefCell<Option<gtk::Box>>,
    on_added: Box<dyn Fn(Uuid)>,
}

/// The gallery as a dialog; `select` picks an example at once (screenshots).
pub fn build_dialog(
    ctx: &Ctx,
    folder: Option<Uuid>,
    select: Option<usize>,
    on_added: impl Fn(Uuid) + 'static,
) -> adw::Dialog {
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    list.update_property(&[gtk::accessible::Property::Label("Examples")]);
    let mut rows = Vec::new();
    for (category, examples) in grouped() {
        let header = gtk::Label::new(Some(category));
        header.add_css_class("sidebar-section-title");
        header.set_xalign(0.0);
        header.set_margin_top(spacing_top(rows.is_empty()));
        header.set_margin_start(6);
        header.set_accessible_role(gtk::AccessibleRole::Heading);
        list.append(
            &gtk::ListBoxRow::builder()
                .child(&header)
                .selectable(false)
                .activatable(false)
                .build(),
        );
        for e in examples {
            let label = gtk::Label::new(Some(e.title));
            label.set_xalign(0.0);
            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
            let row = gtk::ListBoxRow::builder().child(&label).build();
            list.append(&row);
            rows.push((row, e));
        }
    }
    let sidebar = gtk::ScrolledWindow::builder()
        .child(&list)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .width_request(220)
        .build();
    let detail = adw::Bin::new();
    detail.set_hexpand(true);
    let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    body.append(&sidebar);
    body.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    body.append(&detail);

    let cancel = gtk::Button::with_label("Cancel");
    let add = gtk::Button::with_label("Add Snippet");
    add.add_css_class("suggested-action");
    let header = adw::HeaderBar::builder()
        .show_end_title_buttons(false)
        .show_start_title_buttons(false)
        .build();
    header.pack_start(&cancel);
    header.pack_end(&add);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&body));
    let dialog = adw::Dialog::builder()
        .title("Examples")
        .content_width(800)
        .content_height(560)
        .child(&toolbar)
        .build();
    dialog.set_default_widget(Some(&add));

    let gallery = Rc::new(Gallery {
        ctx: ctx.clone(),
        folder,
        dialog: dialog.clone(),
        detail,
        add: add.clone(),
        rows: RefCell::new(rows),
        selected: Cell::new(None),
        shortcut: RefCell::default(),
        error: RefCell::default(),
        feedback: RefCell::default(),
        on_added: Box::new(on_added),
    });
    {
        let d = dialog.clone();
        cancel.connect_clicked(move |_| {
            d.close();
        });
    }
    let g = Rc::downgrade(&gallery);
    add.connect_clicked(move |_| {
        if let Some(g) = g.upgrade() {
            g.add();
        }
    });
    let g = Rc::downgrade(&gallery);
    list.connect_row_selected(move |_, row| {
        let (Some(g), Some(row)) = (g.upgrade(), row) else {
            return;
        };
        let example = g
            .rows
            .borrow()
            .iter()
            .find(|(r, _)| r == row)
            .map(|(_, e)| *e);
        g.selected.set(example);
        *g.shortcut.borrow_mut() = example.map(|e| e.shortcut.to_owned()).unwrap_or_default();
        *g.error.borrow_mut() = None;
        g.show_detail();
    });
    gallery.show_detail();
    if let Some(i) = select {
        if let Some((row, _)) = gallery.rows.borrow().get(i) {
            list.select_row(Some(row));
        }
    }
    // The gallery lives as long as its dialog.
    let keep = RefCell::new(Some(gallery));
    dialog.connect_closed(move |_| {
        keep.borrow_mut().take();
    });
    dialog
}

fn spacing_top(first: bool) -> i32 {
    if first { 6 } else { 14 }
}

/// Opens the gallery over `parent`; `on_added` gets the new snippet's id.
pub fn present_for(
    ctx: &Ctx,
    parent: Option<&gtk::Window>,
    folder: Option<Uuid>,
    on_added: impl Fn(Uuid) + 'static,
) {
    build_dialog(ctx, folder, None, on_added).present(parent);
}

impl Gallery {
    fn existing(&self) -> Vec<(String, Trigger)> {
        self.ctx
            .library
            .borrow()
            .snippets()
            .iter()
            .map(|s| (s.shortcut.clone(), s.trigger))
            .collect()
    }

    fn problem(&self) -> Option<String> {
        self.selected.get()?;
        shortcut_problem(&self.shortcut.borrow(), &self.existing())
    }

    fn update_feedback(&self) {
        let problem = self.problem();
        self.add
            .set_sensitive(self.selected.get().is_some() && problem.is_none());
        let Some(holder) = self.feedback.borrow().clone() else {
            return;
        };
        style::clear(&holder);
        let error = self.error.borrow().clone();
        if let Some(message) = error.clone().or(problem) {
            holder.append(&style::feedback(
                &message,
                if error.is_some() {
                    Tone::Error
                } else {
                    Tone::Warning
                },
            ));
        }
    }

    fn show_detail(self: &Rc<Self>) {
        let Some(example) = self.selected.get() else {
            let empty = adw::StatusPage::builder()
                .icon_name("view-grid-symbolic")
                .title("Choose an example")
                .build();
            self.detail.set_child(Some(&empty));
            *self.feedback.borrow_mut() = None;
            self.update_feedback();
            return;
        };
        let page = adw::PreferencesPage::new();
        let head = adw::PreferencesGroup::builder()
            .title(glib::markup_escape_text(example.title))
            .description(glib::markup_escape_text(&format!(
                "{} · {}",
                example.shortcut,
                summary(example)
            )))
            .build();
        page.add(&head);

        let template = gtk::Label::new(Some(example.source));
        template.add_css_class("code-block");
        template.set_xalign(0.0);
        template.set_wrap(true);
        template.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        template.set_selectable(true);
        let template_group = adw::PreferencesGroup::builder().title("Template").build();
        // Long templates scroll in place, so the shortcut field stays in reach.
        let template_scroll = gtk::ScrolledWindow::builder()
            .child(&template)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .min_content_height(160)
            .max_content_height(220)
            .build();
        template_group.add(&template_scroll);
        page.add(&template_group);

        // Sample mode: fixed clipboard text and choices, counters only peeked; nothing is read or written.
        let preview_group = adw::PreferencesGroup::builder()
            .title("Sample preview")
            .build();
        let result = {
            let lib = self.ctx.library.borrow();
            TemplatePreview::evaluate(
                example.source,
                example.shortcut,
                lib.snippets(),
                lib.variables(),
                &|n| lib.peek_counter(n),
                PreviewMode::Sample,
                Utc::now(),
                &Default::default(),
            )
        };
        match result {
            Ok(out) => {
                let label = gtk::Label::new(Some(&out.text));
                label.add_css_class("code-block");
                label.set_xalign(0.0);
                label.set_wrap(true);
                label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                label.set_selectable(true);
                label.set_lines(12);
                label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                label.update_property(&[gtk::accessible::Property::Label(&format!(
                    "Preview: {}",
                    out.text
                ))]);
                preview_group.add(&label);
            }
            Err(e) => preview_group.add(&style::feedback(&e.message, Tone::Warning)),
        }
        page.add(&preview_group);

        let shortcut_group = adw::PreferencesGroup::builder()
            .description("Added disabled: enable it in the editor when you're ready.")
            .build();
        let entry = adw::EntryRow::builder()
            .title("Shortcut")
            .text(self.shortcut.borrow().as_str())
            .build();
        entry.add_css_class("shortcut-entry");
        let weak = Rc::downgrade(self);
        entry.connect_changed(move |e| {
            if let Some(g) = weak.upgrade() {
                *g.shortcut.borrow_mut() = e.text().to_string();
                *g.error.borrow_mut() = None;
                g.update_feedback();
            }
        });
        let weak = Rc::downgrade(self);
        entry.connect_entry_activated(move |_| {
            if let Some(g) = weak.upgrade() {
                g.add();
            }
        });
        shortcut_group.add(&entry);
        let feedback = gtk::Box::new(gtk::Orientation::Vertical, 0);
        feedback.set_margin_top(6);
        shortcut_group.add(&feedback);
        page.add(&shortcut_group);
        *self.feedback.borrow_mut() = Some(feedback);
        self.detail.set_child(Some(&page));
        self.update_feedback();
    }

    fn add(&self) {
        let Some(example) = self.selected.get() else {
            return;
        };
        if self.problem().is_some() {
            return;
        }
        let shortcut = self.shortcut.borrow().clone();
        let result = self
            .ctx
            .library
            .borrow_mut()
            .add_example(example, &shortcut, self.folder);
        match result {
            Ok(saved) => {
                self.dialog.close();
                self.ctx.notify();
                (self.on_added)(saved.id);
            }
            Err(e) => {
                *self.error.borrow_mut() = Some(UserMessage::text(e.as_ref()));
                self.update_feedback();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summaries_list_field_labels() {
        let reply = TemplateExamples::ALL
            .iter()
            .find(|e| e.title == "Email reply")
            .expect("example");
        let s = summary(reply);
        assert!(s.starts_with("Email · Asks for "), "{s}");
        assert!(s.contains("First name"), "{s}");
    }

    #[test]
    fn shortcut_rules() {
        let existing = vec![(";sig".to_owned(), Trigger::Immediate)];
        assert_eq!(
            shortcut_problem("  ", &existing).as_deref(),
            Some("Choose a shortcut.")
        );
        assert!(shortcut_problem(";sig", &existing).is_some());
        assert!(
            shortcut_problem(";signature", &existing).is_some(),
            "fires inside"
        );
        assert_eq!(shortcut_problem(";reply", &existing), None);
    }

    #[test]
    fn categories_are_sorted_and_complete() {
        let groups = grouped();
        let names: Vec<&str> = groups.iter().map(|(c, _)| *c).collect();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        let total: usize = groups.iter().map(|(_, v)| v.len()).sum();
        assert_eq!(total, TemplateExamples::ALL.len());
    }
}
