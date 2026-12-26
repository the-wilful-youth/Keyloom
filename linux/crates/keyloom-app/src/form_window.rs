//! The agent's form window (port of `FormWindow.swift`: `FormView`, `FormSections`, `FormPanelController`). All state
//! and rules live in `FormCoordinator` / `FormSession` (`ctx.model.forms`); this module only binds widgets to them.
//!
//! Lifecycle, as on macOS: one window, replaced in place when the agent sends a newer request. Insert hides the
//! window first, so the compositor hands focus back to the app the user was typing in (the agent checks it before
//! typing), then shows it again only to report an outcome. Closing it (Cancel, Escape, the close button) cancels an
//! open request and releases the values. Agent exchanges run on a worker (`gio::spawn_blocking`) and are applied on
//! the main loop with the coordinator's `finish_*` calls, which ignore a form that was replaced meanwhile.
//!
//! "Above other windows": GTK 4 has no keep-above request; `present()` raises and focuses the window where the
//! compositor allows it (X11, KDE, wlroots). GNOME on Wayland may show a "Keyloom is ready" notification instead.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use adw::prelude::*;
use chrono::{Datelike, Local, NaiveDate, NaiveTime, Timelike, Utc};
use gtk::{gdk, glib};
use keyloom_appmodel::forms::{FormSession, Phase, SubmitStep};
use keyloom_templates::{FieldKind, TemplateField, TemplateFieldValue};

use crate::settings::{Tone, button, feedback_row};
use crate::shared::Ctx;

/// The snippet's title, or its shortcut when it has none.
pub fn header_title(title: &str, shortcut: &str) -> String {
    if title.is_empty() { shortcut } else { title }.to_string()
}

/// The first visible text-entry field gets the keyboard focus.
pub fn initial_text_field(fields: &[TemplateField]) -> Option<String> {
    fields
        .iter()
        .find(|f| {
            matches!(
                f.kind,
                FieldKind::Text | FieldKind::Number | FieldKind::Multiline
            )
        })
        .map(|f| f.name.clone())
}

/// The visible label: " *" marks a required field (screen readers get "Required" as a description instead).
pub fn field_label(field: &TemplateField, required: bool) -> String {
    format!(
        "{}{}",
        field.label.as_deref().unwrap_or(&field.name),
        if required { " *" } else { "" }
    )
}

/// Multiselect values keep the options' order, whatever order they were ticked in.
pub fn toggled(options: &[String], chosen: &[String], option: &str, on: bool) -> Vec<String> {
    options
        .iter()
        .filter(|o| {
            if o.as_str() == option {
                on
            } else {
                chosen.contains(o)
            }
        })
        .cloned()
        .collect()
}

pub const PREVIEW_HELP: &str = "Example values: a sample clipboard and fixed choices. Live values: reads your clipboard now. Counters are never changed by previews.";

struct FormWin {
    ctx: Ctx,
    window: adw::Window,
    view: adw::ToolbarView,
    /// The request on screen and the visible field names it was built with.
    shown: RefCell<Option<(String, Vec<String>, bool)>>,
    errors: RefCell<HashMap<String, gtk::Label>>,
    controls: RefCell<HashMap<String, gtk::Widget>>,
    preview: RefCell<Option<gtk::Box>>,
    footer: RefCell<Option<(gtk::Box, gtk::Spinner, gtk::Button)>>,
    bottom: RefCell<Option<gtk::Widget>>,
    /// Read once when Live values is chosen (GTK's clipboard is asynchronous; previews are synchronous).
    clipboard: RefCell<Option<String>>,
    expiry: RefCell<Option<glib::SourceId>>,
    closing: Cell<bool>,
    copied: Cell<bool>,
}

thread_local! {
    static OPEN: RefCell<Option<Rc<FormWin>>> = const { RefCell::new(None) };
}

/// Builds the window for the coordinator's current session (also used by `--screenshot`).
pub fn build(ctx: &Ctx, parent: Option<&gtk::Window>) -> adw::Window {
    let win = form_win(ctx, parent);
    win.render(true);
    win.window.clone()
}

/// Shows the current form request, reusing the open window. Safe to call from `forms.on_present` (inside the
/// model's pump): the work is deferred to the main loop.
pub fn present(ctx: &Ctx, parent: Option<&gtk::Window>) {
    let (ctx, parent) = (ctx.clone(), parent.cloned());
    glib::idle_add_local_once(move || {
        if ctx.model.borrow().forms.session().is_none() {
            return;
        }
        let win = match OPEN.with(|o| o.borrow().clone()) {
            Some(w) => w,
            None => {
                let w = form_win(&ctx, parent.as_ref());
                OPEN.with(|o| *o.borrow_mut() = Some(w.clone()));
                w
            }
        };
        win.render(false);
        win.window.present();
    });
}

fn form_win(ctx: &Ctx, parent: Option<&gtk::Window>) -> Rc<FormWin> {
    let window = adw::Window::builder()
        .title("Keyloom")
        .default_width(480)
        .width_request(360)
        .height_request(320)
        .build();
    window.set_application(Some(&ctx.app));
    if let Some(p) = parent {
        window.set_transient_for(Some(p));
    }
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    window.set_content(Some(&view));
    let win = Rc::new(FormWin {
        ctx: ctx.clone(),
        window: window.clone(),
        view,
        shown: RefCell::new(None),
        errors: RefCell::default(),
        controls: RefCell::default(),
        preview: RefCell::new(None),
        footer: RefCell::new(None),
        bottom: RefCell::new(None),
        clipboard: RefCell::new(None),
        expiry: RefCell::new(None),
        closing: Cell::new(false),
        copied: Cell::new(false),
    });
    let keys = gtk::ShortcutController::new();
    keys.set_scope(gtk::ShortcutScope::Managed);
    let weak = Rc::downgrade(&win);
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>Return|<Control>KP_Enter"),
        Some(gtk::CallbackAction::new(move |_, _| {
            if let Some(w) = weak.upgrade() {
                w.submit();
            }
            glib::Propagation::Stop
        })),
    ));
    keys.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("Escape"),
        Some(gtk::NamedAction::new("window.close")),
    ));
    window.add_controller(keys);
    let weak = Rc::downgrade(&win);
    window.connect_close_request(move |_| {
        if let Some(w) = weak.upgrade() {
            w.close();
        }
        glib::Propagation::Proceed
    });
    let weak = Rc::downgrade(&win);
    ctx.observe(move || {
        if let Some(w) = weak.upgrade() {
            if !w.closing.get() {
                w.render(false);
            }
        }
    });
    win
}

impl FormWin {
    /// Brings the window in line with the session: the fields (rebuilt only when the request or the visible fields
    /// change, so typing keeps its focus), errors, preview and footer; or an outcome page.
    fn render(self: &Rc<Self>, force: bool) {
        let state = {
            let m = self.ctx.model.borrow();
            m.forms.session().map(|s| {
                (
                    s.id.clone(),
                    s.phase().clone(),
                    s.visible_fields()
                        .iter()
                        .map(|f| f.name.clone())
                        .collect::<Vec<_>>(),
                )
            })
        };
        let Some((id, phase, names)) = state else {
            return;
        };
        match phase {
            Phase::Editing | Phase::Submitting => {
                let key = (id, names, true);
                if force || self.shown.borrow().as_ref() != Some(&key) {
                    let focus = self.focused_field();
                    *self.shown.borrow_mut() = Some(key);
                    self.build_editor(focus);
                }
                self.update();
                self.schedule_expiry();
            }
            Phase::Inserted | Phase::Cancelled => {
                if self.window.is_visible() || force {
                    self.window.close();
                }
            }
            outcome => {
                let key = (id, Vec::new(), false);
                if force || self.shown.borrow().as_ref() != Some(&key) {
                    *self.shown.borrow_mut() = Some(key);
                    self.copied.set(false);
                    self.build_outcome(&outcome);
                }
                if !self.window.is_visible() && !self.closing.get() {
                    self.window.present();
                }
            }
        }
    }

    fn focused_field(&self) -> Option<String> {
        let focus = gtk::prelude::RootExt::focus(&self.window)?;
        self.controls
            .borrow()
            .iter()
            .find(|(_, w)| focus == **w || focus.is_ancestor(*w))
            .map(|(n, _)| n.clone())
    }

    fn set_value(self: &Rc<Self>, name: &str, value: TemplateFieldValue) {
        if let Some(s) = self.ctx.model.borrow_mut().forms.session_mut() {
            s.set(name, Some(value));
        }
        self.render(false);
    }

    fn build_editor(self: &Rc<Self>, focus: Option<String>) {
        let (session_view, fields) = {
            let m = self.ctx.model.borrow();
            let Some(s) = m.forms.session() else { return };
            let fields: Vec<(TemplateField, Option<TemplateFieldValue>, bool)> = s
                .visible_fields()
                .into_iter()
                .map(|f| {
                    let v = s.value(&f.name).cloned();
                    let r = s.is_required(&f);
                    (f, v, r)
                })
                .collect();
            (
                (s.title.clone(), s.shortcut.clone(), s.notes.clone()),
                fields,
            )
        };
        let (title, shortcut, notes) = session_view;
        self.window.set_title(Some(&format!("Keyloom: {shortcut}")));
        self.errors.borrow_mut().clear();
        self.controls.borrow_mut().clear();

        let content = gtk::Box::new(gtk::Orientation::Vertical, 18);
        content.set_margin_top(12);
        content.set_margin_bottom(18);
        content.set_margin_start(18);
        content.set_margin_end(18);
        let heading = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let h = gtk::Label::new(Some(&header_title(&title, &shortcut)));
        h.add_css_class("title-3");
        h.set_xalign(0.0);
        h.set_wrap(true);
        h.set_hexpand(true);
        h.set_accessible_role(gtk::AccessibleRole::Heading);
        heading.append(&h);
        if !title.is_empty() {
            let sc = gtk::Label::new(Some(&shortcut));
            sc.add_css_class("monospace");
            sc.add_css_class("dim-label");
            sc.set_valign(gtk::Align::Center);
            heading.append(&sc);
        }
        content.append(&heading);
        for note in &notes {
            let l = gtk::ListBox::new();
            l.add_css_class("boxed-list");
            l.append(&feedback_row(note, Tone::Neutral));
            content.append(&l);
        }
        let first =
            initial_text_field(&fields.iter().map(|(f, _, _)| f.clone()).collect::<Vec<_>>());
        for (field, value, required) in &fields {
            content.append(&self.field_row(field, value.as_ref(), *required));
        }

        let preview_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let expander = gtk::Expander::new(None);
        expander.set_expanded(true);
        let label_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let pl = gtk::Label::new(Some("Preview"));
        pl.add_css_class("heading");
        pl.set_hexpand(true);
        pl.set_xalign(0.0);
        label_box.append(&pl);
        expander.set_label_widget(Some(&label_box));
        let values = gtk::DropDown::from_strings(&["Example values", "Live values"]);
        values.set_tooltip_text(Some(PREVIEW_HELP));
        values.update_property(&[gtk::accessible::Property::Label("Preview values")]);
        let live = self
            .ctx
            .model
            .borrow()
            .forms
            .session()
            .is_some_and(|s| s.live_values);
        values.set_selected(u32::from(live));
        values.connect_selected_notify(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |d| win.set_live(d.selected() == 1)
        ));
        let preview_header = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        preview_header.append(&expander);
        expander.set_hexpand(true);
        preview_header.append(&values);
        preview_box.append(&preview_header);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        expander
            .bind_property("expanded", &body, "visible")
            .sync_create()
            .build();
        preview_box.append(&body);
        content.append(&preview_box);
        *self.preview.borrow_mut() = Some(body);

        let clamp = adw::Clamp::builder()
            .maximum_size(640)
            .child(&content)
            .build();
        // The window opens at the fields' natural height (up to the cap), so short forms show every field above
        // the button bar; longer ones scroll.
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .propagate_natural_height(true)
            .max_content_height(720)
            .child(&clamp)
            .build();
        self.view.set_content(Some(&scroll));

        // Footer: message, spinner, Cancel, Insert.
        let footer = gtk::Box::new(gtk::Orientation::Vertical, 6);
        footer.set_margin_top(6);
        footer.set_margin_bottom(12);
        footer.set_margin_start(18);
        footer.set_margin_end(18);
        let message_slot = gtk::Box::new(gtk::Orientation::Vertical, 0);
        footer.append(&message_slot);
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        let spinner = gtk::Spinner::new();
        spinner.update_property(&[gtk::accessible::Property::Label("Inserting")]);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        let cancel = button("_Cancel", None);
        let insert = button("_Insert", Some("suggested-action"));
        insert.set_tooltip_text(Some("Insert (Ctrl+Enter)"));
        cancel.connect_clicked(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_| win.window.close()
        ));
        insert.connect_clicked(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_| win.submit()
        ));
        bar.append(&spinner);
        bar.append(&spacer);
        bar.append(&cancel);
        bar.append(&insert);
        footer.append(&bar);
        if let Some(b) = self.bottom.borrow_mut().take() {
            self.view.remove(&b);
        }
        self.view.add_bottom_bar(&footer);
        *self.bottom.borrow_mut() = Some(footer.clone().upcast());
        self.window.set_default_widget(Some(&insert));
        *self.footer.borrow_mut() = Some((message_slot, spinner, insert));

        if let Some(name) = focus.or(first) {
            if let Some(w) = self.controls.borrow().get(&name) {
                w.grab_focus();
            }
        }
    }

    fn field_row(
        self: &Rc<Self>,
        field: &TemplateField,
        value: Option<&TemplateFieldValue>,
        required: bool,
    ) -> gtk::Box {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let label_text = field_label(field, required);
        let accessible = field.label.as_deref().unwrap_or(&field.name).to_string();
        let label = gtk::Label::new(Some(&label_text));
        label.set_xalign(0.0);
        label.add_css_class("heading");
        let text_value = match value {
            Some(TemplateFieldValue::Text(s)) => s.clone(),
            _ => String::new(),
        };
        let name = field.name.clone();
        let control: gtk::Widget = match field.kind {
            FieldKind::Text | FieldKind::Number => {
                let e = gtk::Entry::new();
                e.set_text(&text_value);
                if let Some(p) = &field.placeholder {
                    e.set_placeholder_text(Some(p));
                }
                if field.kind == FieldKind::Number {
                    e.set_input_purpose(gtk::InputPurpose::Number);
                }
                e.connect_changed(glib::clone!(
                    #[weak(rename_to = win)]
                    self,
                    #[strong]
                    name,
                    move |e| win.set_value(&name, TemplateFieldValue::Text(e.text().into()))
                ));
                // Return in a one-line field inserts, as the default button does on macOS.
                e.connect_activate(glib::clone!(
                    #[weak(rename_to = win)]
                    self,
                    move |_| win.submit()
                ));
                e.upcast()
            }
            FieldKind::Multiline => {
                let buffer = gtk::TextBuffer::new(None);
                buffer.set_text(&text_value);
                let tv = gtk::TextView::with_buffer(&buffer);
                tv.set_wrap_mode(gtk::WrapMode::WordChar);
                tv.set_top_margin(8);
                tv.set_bottom_margin(8);
                tv.set_left_margin(8);
                tv.set_right_margin(8);
                tv.set_accepts_tab(false);
                buffer.connect_changed(glib::clone!(
                    #[weak(rename_to = win)]
                    self,
                    #[strong]
                    name,
                    move |b| {
                        let (start, end) = b.bounds();
                        win.set_value(
                            &name,
                            TemplateFieldValue::Text(b.text(&start, &end, false).into()),
                        );
                    }
                ));
                let scroll = gtk::ScrolledWindow::builder()
                    .hscrollbar_policy(gtk::PolicyType::Never)
                    .min_content_height(72)
                    .max_content_height(180)
                    .propagate_natural_height(true)
                    .child(&tv)
                    .build();
                let frame = gtk::Frame::new(None);
                frame.set_child(Some(&scroll));
                row.append(&label);
                row.append(&frame);
                label.set_mnemonic_widget(Some(&tv));
                self.finish_row(&row, field, &tv.clone().upcast(), &accessible, required);
                return row;
            }
            FieldKind::Select => {
                let mut options: Vec<String> = Vec::new();
                if !required {
                    options.push("None".into());
                }
                options.extend(field.options.iter().cloned());
                let strs: Vec<&str> = options.iter().map(String::as_str).collect();
                let d = gtk::DropDown::from_strings(&strs);
                let offset = usize::from(!required);
                let index = field
                    .options
                    .iter()
                    .position(|o| *o == text_value)
                    .map_or(0, |i| i + offset);
                d.set_selected(index as u32);
                d.set_halign(gtk::Align::Start);
                let opts = field.options.clone();
                d.connect_selected_notify(glib::clone!(
                    #[weak(rename_to = win)]
                    self,
                    #[strong]
                    name,
                    move |d| {
                        let i = d.selected() as usize;
                        let v = if i < offset {
                            String::new()
                        } else {
                            opts.get(i - offset).cloned().unwrap_or_default()
                        };
                        win.set_value(&name, TemplateFieldValue::Text(v));
                    }
                ));
                d.upcast()
            }
            FieldKind::Radio => {
                let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
                let mut group: Option<gtk::CheckButton> = None;
                for option in &field.options {
                    let c = gtk::CheckButton::with_label(option);
                    c.set_active(*option == text_value);
                    if let Some(g) = &group {
                        c.set_group(Some(g));
                    } else {
                        group = Some(c.clone());
                    }
                    let opt = option.clone();
                    c.connect_toggled(glib::clone!(
                        #[weak(rename_to = win)]
                        self,
                        #[strong]
                        name,
                        move |c| {
                            if c.is_active() {
                                win.set_value(&name, TemplateFieldValue::Text(opt.clone()));
                            }
                        }
                    ));
                    b.append(&c);
                }
                b.set_accessible_role(gtk::AccessibleRole::RadioGroup);
                b.upcast()
            }
            FieldKind::Checkbox => {
                let c = gtk::CheckButton::with_label(&label_text);
                c.set_active(matches!(value, Some(TemplateFieldValue::Bool(true))));
                c.connect_toggled(glib::clone!(
                    #[weak(rename_to = win)]
                    self,
                    #[strong]
                    name,
                    move |c| win.set_value(&name, TemplateFieldValue::Bool(c.is_active()))
                ));
                row.append(&c);
                self.finish_row(&row, field, &c.clone().upcast(), &accessible, required);
                return row;
            }
            FieldKind::Multiselect => {
                let b = gtk::Box::new(gtk::Orientation::Vertical, 4);
                let chosen = match value {
                    Some(TemplateFieldValue::List(l)) => l.clone(),
                    _ => Vec::new(),
                };
                for option in &field.options {
                    let c = gtk::CheckButton::with_label(option);
                    c.set_active(chosen.contains(option));
                    let (opt, opts) = (option.clone(), field.options.clone());
                    c.connect_toggled(glib::clone!(
                        #[weak(rename_to = win)]
                        self,
                        #[strong]
                        name,
                        move |c| {
                            let current = match win
                                .ctx
                                .model
                                .borrow()
                                .forms
                                .session()
                                .and_then(|s| s.value(&name).cloned())
                            {
                                Some(TemplateFieldValue::List(l)) => l,
                                _ => Vec::new(),
                            };
                            win.set_value(
                                &name,
                                TemplateFieldValue::List(toggled(
                                    &opts,
                                    &current,
                                    &opt,
                                    c.is_active(),
                                )),
                            );
                        }
                    ));
                    b.append(&c);
                }
                b.upcast()
            }
            FieldKind::Date | FieldKind::Time => {
                self.date_control(field, &text_value, required, &label_text)
            }
        };
        row.append(&label);
        row.append(&control);
        label.set_mnemonic_widget(Some(&control));
        self.finish_row(&row, field, &control, &accessible, required);
        row
    }

    /// Help, error and accessibility for a field row.
    fn finish_row(
        &self,
        row: &gtk::Box,
        field: &TemplateField,
        control: &gtk::Widget,
        accessible: &str,
        required: bool,
    ) {
        control.update_property(&[gtk::accessible::Property::Label(accessible)]);
        if required {
            control.update_property(&[
                gtk::accessible::Property::Required(true),
                gtk::accessible::Property::Description("Required"),
            ]);
        }
        if let Some(help) = &field.help {
            let h = crate::settings::text(help);
            h.add_css_class("dim-label");
            h.add_css_class("caption");
            row.append(&h);
        }
        let error = crate::settings::text("");
        error.add_css_class("error");
        error.add_css_class("caption");
        error.set_visible(false);
        row.append(&error);
        self.errors.borrow_mut().insert(field.name.clone(), error);
        self.controls
            .borrow_mut()
            .insert(field.name.clone(), control.clone());
    }

    /// Date (`YYYY-MM-DD`) and time (`HH:mm`). An empty optional value stays empty until the user sets one.
    fn date_control(
        self: &Rc<Self>,
        field: &TemplateField,
        value: &str,
        required: bool,
        label: &str,
    ) -> gtk::Widget {
        let is_date = field.kind == FieldKind::Date;
        let name = field.name.clone();
        let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let set_now = button(if is_date { "Set _Date" } else { "Set _Time" }, None);
        set_now.connect_clicked(glib::clone!(
            #[weak(rename_to = win)]
            self,
            #[strong]
            name,
            move |_| {
                let now = Local::now();
                let v = if is_date {
                    now.format("%Y-%m-%d").to_string()
                } else {
                    now.format("%H:%M").to_string()
                };
                win.set_value(&name, TemplateFieldValue::Text(v));
                win.render(true);
            }
        ));
        if is_date {
            let Ok(date) = NaiveDate::parse_from_str(value, "%Y-%m-%d") else {
                b.append(&set_now);
                return b.upcast();
            };
            let calendar = gtk::Calendar::new();
            if let Ok(dt) = glib::DateTime::from_local(
                date.year(),
                date.month() as i32,
                date.day() as i32,
                12,
                0,
                0.0,
            ) {
                calendar.select_day(&dt);
            }
            let menu = gtk::MenuButton::builder()
                .label(value)
                .always_show_arrow(true)
                .build();
            let popover = gtk::Popover::new();
            popover.set_child(Some(&calendar));
            menu.set_popover(Some(&popover));
            calendar.connect_day_selected(glib::clone!(
                #[weak(rename_to = win)]
                self,
                #[strong]
                name,
                #[weak]
                menu,
                move |c| {
                    let d = c.date();
                    let v = format!("{:04}-{:02}-{:02}", d.year(), d.month(), d.day_of_month());
                    menu.set_label(&v);
                    win.set_value(&name, TemplateFieldValue::Text(v));
                }
            ));
            b.append(&menu);
        } else {
            let Ok(time) = NaiveTime::parse_from_str(value, "%H:%M") else {
                b.append(&set_now);
                return b.upcast();
            };
            let hour = gtk::SpinButton::with_range(0.0, 23.0, 1.0);
            hour.set_value(f64::from(time.hour()));
            hour.set_wrap(true);
            hour.set_orientation(gtk::Orientation::Vertical);
            hour.update_property(&[gtk::accessible::Property::Label(&format!("{label}, hour"))]);
            let minute = gtk::SpinButton::with_range(0.0, 59.0, 1.0);
            minute.set_value(f64::from(time.minute()));
            minute.set_wrap(true);
            minute.set_orientation(gtk::Orientation::Vertical);
            minute.update_property(&[gtk::accessible::Property::Label(&format!(
                "{label}, minute"
            ))]);
            for s in [&hour, &minute] {
                s.connect_output(|s| {
                    s.set_text(&format!("{:02}", s.value() as u32));
                    glib::Propagation::Stop
                });
            }
            let update = glib::clone!(
                #[weak(rename_to = win)]
                self,
                #[strong]
                name,
                #[weak]
                hour,
                #[weak]
                minute,
                move || {
                    let v = format!("{:02}:{:02}", hour.value() as u32, minute.value() as u32);
                    win.set_value(&name, TemplateFieldValue::Text(v));
                }
            );
            let u2 = update.clone();
            hour.connect_value_changed(move |_| update());
            minute.connect_value_changed(move |_| u2());
            b.append(&hour);
            b.append(&gtk::Label::new(Some(":")));
            b.append(&minute);
        }
        if !required {
            let clear = crate::settings::icon_button(
                "edit-clear-symbolic",
                "Clear",
                &format!("Clear {label}"),
            );
            clear.connect_clicked(glib::clone!(
                #[weak(rename_to = win)]
                self,
                #[strong]
                name,
                move |_| {
                    win.set_value(&name, TemplateFieldValue::Text(String::new()));
                    win.render(true);
                }
            ));
            b.append(&clear);
        }
        b.upcast()
    }

    fn set_live(self: &Rc<Self>, live: bool) {
        if let Some(s) = self.ctx.model.borrow_mut().forms.session_mut() {
            s.live_values = live;
        }
        if !live {
            *self.clipboard.borrow_mut() = None;
            return self.update();
        }
        // Read only on this explicit choice.
        let clipboard = self.window.clipboard();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let text = clipboard
                .read_text_future()
                .await
                .ok()
                .flatten()
                .map(|t| t.to_string());
            if let Some(w) = weak.upgrade() {
                *w.clipboard.borrow_mut() = text;
                w.update();
            }
        });
    }

    /// Errors, preview and footer, without rebuilding the fields.
    fn update(self: &Rc<Self>) {
        let m = self.ctx.model.borrow();
        let Some(s) = m.forms.session() else { return };
        for (name, label) in self.errors.borrow().iter() {
            let e = s.error(name);
            label.set_visible(e.is_some());
            label.set_text(e.as_deref().unwrap_or(""));
            if let Some(c) = self.controls.borrow().get(name) {
                if e.is_some() {
                    c.add_css_class("error");
                    c.update_state(&[gtk::accessible::State::Invalid(
                        gtk::AccessibleInvalidState::True,
                    )]);
                } else {
                    c.remove_css_class("error");
                    c.update_state(&[gtk::accessible::State::Invalid(
                        gtk::AccessibleInvalidState::False,
                    )]);
                }
            }
        }
        if let Some(body) = self.preview.borrow().as_ref() {
            while let Some(c) = body.first_child() {
                body.remove(&c);
            }
            let clip = self.clipboard.borrow().clone();
            match s.preview(&move || clip.clone(), Utc::now()) {
                Ok(out) => {
                    let l = gtk::Label::new(Some(&out.text));
                    l.add_css_class("monospace");
                    l.set_xalign(0.0);
                    l.set_wrap(true);
                    l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                    l.set_selectable(true);
                    l.set_lines(12);
                    l.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    l.set_margin_top(12);
                    l.set_margin_bottom(12);
                    l.set_margin_start(12);
                    l.set_margin_end(12);
                    l.update_property(&[gtk::accessible::Property::Label(&format!(
                        "Preview: {}",
                        out.text
                    ))]);
                    let frame = gtk::Frame::new(None);
                    frame.add_css_class("view");
                    frame.set_child(Some(&l));
                    body.append(&frame);
                }
                Err(e) => {
                    let l = gtk::ListBox::new();
                    l.add_css_class("boxed-list");
                    l.append(&feedback_row(&e.message, Tone::Warning));
                    body.append(&l);
                }
            }
        }
        if let Some((slot, spinner, insert)) = self.footer.borrow().as_ref() {
            let submitting = *s.phase() == Phase::Submitting;
            spinner.set_visible(submitting);
            spinner.set_spinning(submitting);
            insert.set_sensitive(!submitting);
            while let Some(c) = slot.first_child() {
                slot.remove(&c);
            }
            if let Some(message) = &s.message {
                let l = gtk::ListBox::new();
                l.add_css_class("boxed-list");
                l.append(&feedback_row(message, Tone::Warning));
                slot.append(&l);
            }
        }
    }

    /// One-shot expiry at the session's deadline.
    fn schedule_expiry(self: &Rc<Self>) {
        if let Some(id) = self.expiry.borrow_mut().take() {
            id.remove();
        }
        let Some(at) = self.ctx.model.borrow().forms.next_expiry() else {
            return;
        };
        let wait = (at - Utc::now()).to_std().unwrap_or_default();
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(wait, move || {
            if let Some(w) = weak.upgrade() {
                w.expiry.borrow_mut().take();
                w.ctx.model.borrow_mut().forms.tick(Utc::now());
                w.render(false);
            }
        });
        *self.expiry.borrow_mut() = Some(id);
    }

    /// Insert: local validation first; then the window hides so focus returns to the original app, and the agent
    /// types. A replaced (stale) request is never sent.
    fn submit(self: &Rc<Self>) {
        let (id, editing) = {
            let m = self.ctx.model.borrow();
            let Some(s) = m.forms.session() else { return };
            (s.id.clone(), *s.phase() == Phase::Editing)
        };
        let shown = self.shown.borrow().as_ref().map(|(i, _, _)| i.clone());
        if !editing || shown.as_deref() != Some(id.as_str()) || !self.window.is_visible() {
            return;
        }
        let transport = self.ctx.model.borrow().forms.transport();
        let begun = self.ctx.model.borrow_mut().forms.begin_submit(
            Some(&id),
            transport.is_some(),
            Utc::now(),
        );
        let Some((step, token)) = begun else { return };
        let (send_id, values) = match step {
            // Shows the inline errors (or the refusal); nothing was sent.
            SubmitStep::Done(_) => return self.render(false),
            SubmitStep::Send { id, values } => (id, values),
        };
        self.update();
        self.window.set_visible(false);
        let weak = Rc::downgrade(self);
        let ctx = self.ctx.clone();
        glib::spawn_future_local(async move {
            let reply = gtk::gio::spawn_blocking(move || {
                transport.and_then(|t| t.submit_form(&send_id, values))
            })
            .await
            .ok()
            .flatten();
            let outcome = ctx.model.borrow_mut().forms.finish_submit(token, reply);
            if outcome.is_some_and(|o| o.recheck) {
                ctx.model.borrow_mut().check_pending_forms();
            }
            if let Some(w) = weak.upgrade() {
                w.render(false);
            }
            ctx.notify();
        });
    }

    /// The window closes: an open request is cancelled (told to the agent off the main loop) and the values freed.
    fn close(self: &Rc<Self>) {
        if self.closing.replace(true) {
            return;
        }
        if let Some(id) = self.expiry.borrow_mut().take() {
            id.remove();
        }
        OPEN.with(|o| {
            let mut o = o.borrow_mut();
            if o.as_ref().is_some_and(|w| Rc::ptr_eq(w, self)) {
                *o = None;
            }
        });
        let (cancel_id, token) = self.ctx.model.borrow_mut().forms.begin_close();
        let transport = self.ctx.model.borrow().forms.transport();
        let ctx = self.ctx.clone();
        glib::spawn_future_local(async move {
            if let (Some(id), Some(t)) = (cancel_id, transport) {
                let _ = gtk::gio::spawn_blocking(move || t.cancel_form(&id)).await;
            }
            let released = ctx.model.borrow_mut().forms.finish_close(token);
            if released {
                ctx.model.borrow_mut().check_pending_forms();
            }
            ctx.notify();
        });
    }

    fn build_outcome(self: &Rc<Self>, phase: &Phase) {
        let (title, detail, icon) = match phase {
            Phase::ContextLost(_) => ("Not typed", "Nothing was typed: the app you were typing in couldn't be confirmed, or the result has several lines and the app is a terminal, where each line could run as a command. If the snippet uses a counter, a number may have been skipped (never repeated). You can copy the result and paste it yourself.".to_string(), "edit-copy-symbolic"),
            Phase::Expired => ("This form has expired", "Requests expire after two minutes, or when the expansion agent restarts. Type the shortcut again.".to_string(), "alarm-symbolic"),
            Phase::Failed(m) => ("Nothing was typed", m.clone(), "dialog-warning-symbolic"),
            _ => ("No reply in time", FormSession::NO_REPLY_MESSAGE.to_string(), "dialog-question-symbolic"),
        };
        let status = adw::StatusPage::builder()
            .icon_name(icon)
            .title(title)
            .description(glib::markup_escape_text(&detail).as_str())
            .build();
        status.add_css_class("compact");
        let child = gtk::Box::new(gtk::Orientation::Vertical, 12);
        if let Phase::ContextLost(text) = phase {
            let l = gtk::Label::new(Some(text));
            l.add_css_class("monospace");
            l.set_selectable(true);
            l.set_wrap(true);
            l.set_xalign(0.0);
            l.set_margin_top(12);
            l.set_margin_bottom(12);
            l.set_margin_start(12);
            l.set_margin_end(12);
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .max_content_height(180)
                .propagate_natural_height(true)
                .child(&l)
                .build();
            let frame = gtk::Frame::new(None);
            frame.add_css_class("view");
            frame.set_child(Some(&scroll));
            child.append(&frame);
        }
        status.set_child(Some(&child));
        self.view.set_content(Some(&status));

        if let Some(b) = self.bottom.borrow_mut().take() {
            self.view.remove(&b);
        }
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        bar.set_margin_top(6);
        bar.set_margin_bottom(12);
        bar.set_margin_start(18);
        bar.set_margin_end(18);
        let copied = gtk::Label::new(Some("Copied"));
        copied.add_css_class("success");
        copied.set_visible(false);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        bar.append(&copied);
        bar.append(&spacer);
        let close = button("_Close", None);
        close.connect_clicked(glib::clone!(
            #[weak(rename_to = win)]
            self,
            move |_| win.window.close()
        ));
        bar.append(&close);
        if let Phase::ContextLost(text) = phase {
            let copy = button("Copy to _Clipboard", Some("suggested-action"));
            let text = text.clone();
            copy.connect_clicked(glib::clone!(
                #[weak(rename_to = win)]
                self,
                #[weak]
                copied,
                move |b| {
                    copy_concealed(&b.clipboard(), &text);
                    win.copied.set(true);
                    copied.set_visible(true);
                }
            ));
            bar.append(&copy);
            self.window.set_default_widget(Some(&copy));
            copy.grab_focus();
        } else {
            close.add_css_class("suggested-action");
            self.window.set_default_widget(Some(&close));
            close.grab_focus();
        }
        self.view.add_bottom_bar(&bar);
        *self.bottom.borrow_mut() = Some(bar.upcast());
    }
}

/// Written only on the user's click, with the KDE password-manager hint so clipboard managers that honour it skip
/// the entry (the counterpart of macOS's `org.nspasteboard.ConcealedType`).
pub fn copy_concealed(clipboard: &gdk::Clipboard, text: &str) {
    let provider = gdk::ContentProvider::new_union(&[
        gdk::ContentProvider::for_value(&text.to_value()),
        gdk::ContentProvider::for_bytes(
            "x-kde-passwordManagerHint",
            &glib::Bytes::from_static(b"secret"),
        ),
    ]);
    if clipboard.set_content(Some(&provider)).is_err() {
        clipboard.set_text(text);
    }
}

/// A sample request in the coordinator (screenshots): the shapes of field a form can have.
#[cfg(debug_assertions)]
pub fn present_fixture(ctx: &Ctx) {
    let source = "{note:Fill in the meeting details.}Hi {field:name|label=First name|placeholder=Ann|required},\n\nThanks for meeting on {datefield:met|label=Meeting date}. Topic: {select:topic|Pricing|Roadmap|Support|label=Topic}.\n{textarea:details|label=Notes|help=Optional; added under the summary.}{if:{checkbox:rush|label=Send today}| (urgent)|}";
    let fields = keyloom_templates::TemplateCompiler::compile(source)
        .map(|t| t.fields)
        .unwrap_or_default();
    let now = Utc::now();
    let request = keyloom_ipc::agent::FormRequest {
        id: "SCREENSHOT".into(),
        shortcut: ";fu".into(),
        title: "Meeting follow-up".into(),
        template_source: source.into(),
        fields: serde_json::to_value(fields).unwrap_or_default(),
        created_at: now,
        expires_at: now + chrono::Duration::minutes(2),
    };
    ctx.model.borrow_mut().forms.present(request, now);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, kind: FieldKind) -> TemplateField {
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

    #[test]
    fn header_falls_back_to_the_shortcut() {
        assert_eq!(header_title("", ";sig"), ";sig");
        assert_eq!(header_title("Signature", ";sig"), "Signature");
    }

    #[test]
    fn focus_goes_to_the_first_text_entry_field() {
        let fields = [
            field("ok", FieldKind::Checkbox),
            field("when", FieldKind::Date),
            field("note", FieldKind::Multiline),
            field("name", FieldKind::Text),
        ];
        assert_eq!(initial_text_field(&fields).as_deref(), Some("note"));
        assert_eq!(initial_text_field(&fields[..2]), None);
    }

    #[test]
    fn required_fields_are_starred_in_the_label_only() {
        let mut f = field("client", FieldKind::Text);
        assert_eq!(field_label(&f, true), "client *");
        f.label = Some("Client".into());
        assert_eq!(field_label(&f, false), "Client");
    }

    #[test]
    fn multiselect_keeps_the_option_order() {
        let options: Vec<String> = ["a", "b", "c"].map(String::from).to_vec();
        assert_eq!(toggled(&options, &["c".into()], "a", true), ["a", "c"]);
        assert_eq!(
            toggled(&options, &["a".into(), "c".into()], "a", false),
            ["c"]
        );
        assert_eq!(toggled(&options, &[], "x", true), Vec::<String>::new());
    }
}
