//! The snippet editor (port of `SnippetEditor.swift`): name, shortcut card (shortcut, trigger, enabled, conflicts),
//! content with template syntax colouring and tools (Insert menu, line numbers, syntax help, form fields), status
//! line, expansion preview, a floating Save bar with Revert, and an inspector (folder, description, form fields with
//! Try Form). Every rule (validation, conflicts, compile, previews, save/revert) stays in `EditorModel`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use chrono::{DateTime, Utc};
use gtk::{gio, glib};
use keyloom_appmodel::editor::EditorModel;
use keyloom_appmodel::forms::FormSession;
use keyloom_core::{Trigger, rules, text};
use keyloom_templates::{
    FieldKind, SpanKind, TemplateField, TemplateFieldValue, TemplateOutput, TemplateSyntax,
};
use uuid::Uuid;

use crate::shared::Ctx;
use crate::style::{self, Tone, spacing};

/// The Insert menu's expressions, grouped by purpose (`TemplateInsertions`). An empty token is a divider. A test
/// compiles every token, so nothing here can drift from the grammar.
pub type Item = (&'static str, &'static str);

pub const INSERT_GROUPS: &[(&str, &[Item])] = &[
    (
        "Date and time",
        &[
            ("Date", "{date}"),
            ("Date (yyyy-MM-dd)", "{date:yyyy-MM-dd}"),
            ("Date in a week", "{date:+7d}"),
            ("Start of next month", "{date:d MMM|+1M<M}"),
            ("Next Monday", "{date:EEEE d MMM|>mon}"),
            ("Time", "{time:HH:mm}"),
        ],
    ),
    (
        "Clipboard and cursor",
        &[
            ("Clipboard", "{clipboard}"),
            ("Cursor position", "{cursor}"),
        ],
    ),
    (
        "Variables and counters",
        &[
            ("Variable…", "{var:name|default}"),
            ("Counter…", "{counter:name|4}"),
        ],
    ),
    (
        "Text",
        &[
            ("Uppercase…", "{upper:text}"),
            ("Lowercase…", "{lower:text}"),
            ("Title case…", "{title:text}"),
            ("Trim…", "{trim:text}"),
        ],
    ),
    (
        "Other",
        &[
            ("UUID", "{uuid}"),
            ("Random choice…", "{random:Hi|Hello|Hey}"),
        ],
    ),
];

pub const INSERT_SUBMENUS: &[(&str, &[Item])] = &[
    (
        "Form field",
        &[
            ("Text", "{field:name|label=Name|required}"),
            ("Multi-line text", "{textarea:notes|label=Notes}"),
            ("Number", "{number:qty|1|label=Quantity}"),
            ("Pop-up menu", "{select:choice|A|B|C|label=Choice}"),
            ("Radio buttons", "{radio:choice|Yes|No|label=Choice}"),
            ("Checkbox", "{checkbox:flag|label=Include this}"),
            ("Multiple choice", "{multiselect:items|A|B|C|label=Items}"),
            ("Date", "{datefield:day|label=Date}"),
            ("Time", "{timefield:at|label=Time}"),
            ("", ""),
            ("Value of a field", "{value:name}"),
        ],
    ),
    (
        "Conditions",
        &[
            ("If… then… else", "{if:{eq:{value:name}|text}|then|else}"),
            ("Not empty", "{if:{not:{empty:{value:name}}}|then}"),
            ("And / Or", "{and:{value:a}|{value:b}}"),
            ("Greater than", "{gt:{value:qty}|10}"),
            ("Contains", "{contains:{value:items}|A}"),
            ("", ""),
            ("For each line or item", "{each:{value:items}|- {item}|\n}"),
            ("Repeat N times", "{repeat:{value:qty}|Item {item}|\n}"),
            ("", ""),
            (
                "Stop with a message",
                "{if:{gt:{value:qty}|100}|{error:Order at most 100.}}",
            ),
            (
                "Note in the form",
                "{note:Check the customer's name before sending.}",
            ),
        ],
    ),
    (
        "Calculations",
        &[
            ("Add", "{add:{value:a}|{value:b}}"),
            ("Subtract", "{sub:{value:a}|{value:b}}"),
            ("Multiply", "{mul:{value:qty}|{value:price}}"),
            ("Divide", "{div:{value:a}|{value:b}}"),
            ("Round", "{round:{value:a}|2}"),
            ("Min / Max", "{max:{value:a}|{value:b}}"),
            ("Format number", "{format:{value:a}|2}"),
            ("Format as currency", "{format:{value:price}|2|USD}"),
        ],
    ),
];

/// In-app syntax reference (`TemplateHelp`), condensed from docs/user-guide/templates.md.
const HELP: &[(&str, &[(&str, &str)])] = &[
    (
        "Date and time",
        &[
            (
                "{date}  {date:yyyy-MM-dd}",
                "Today; custom format (ICU pattern) or iso",
            ),
            (
                "{date:+7d}  {date:d MMM|-1M}",
                "Offsets: y M w d h m; combine like +1y-2d",
            ),
            (
                "{date:|+1M<M}  {date:|>w}  {date:|>mon}",
                "Start (<) or end (>) of y M w d h; next (>) or previous (<) weekday",
            ),
            ("{time:HH:mm||UTC}", "Time, with an optional time zone"),
        ],
    ),
    (
        "Clipboard and cursor",
        &[
            (
                "{clipboard}  {clipboard:fallback}",
                "Clipboard text, read only at expansion",
            ),
            ("{cursor}", "Caret position after expansion (once)"),
        ],
    ),
    (
        "Variables and counters",
        &[
            (
                "{var:name|Guest}",
                "Variable from Settings → Templates, with default",
            ),
            (
                "{counter:invoice|4}",
                "Next number of a persistent counter, zero-padded",
            ),
        ],
    ),
    (
        "Form fields",
        &[
            (
                "{field:name|label=Name|required}",
                "Asks in a form; also textarea, number, select, radio, checkbox, multiselect, datefield, timefield",
            ),
            ("{value:name}", "A form field's value again"),
        ],
    ),
    (
        "Conditions and calculations",
        &[
            (
                "{if:{eq:{value:x}|A}|then|else}",
                "Conditionals: eq neq gt gte lt lte contains empty and or not",
            ),
            (
                "{add:…} {sub:…} {mul:…} {div:…} {round:…|2}",
                "Calculations",
            ),
            (
                "{each:{value:items}|- {item}|⏎}",
                "Repeat for each line or chosen item",
            ),
            (
                "{repeat:3|Row {item}|⏎}",
                "Repeat a number of times; {item} is 1, 2, 3…",
            ),
            (
                "{format:{value:x}|2|EUR}",
                "Number with grouping and places; optional currency",
            ),
            (
                "{if:{empty:{value:x}}|{error:Enter x}}",
                "Stop the expansion with your message",
            ),
            ("{note:Read this first}", "Shown in the form, never typed"),
        ],
    ),
    (
        "Text",
        &[(
            "{upper:…} {lower:…} {title:…} {trim:…}",
            "Transform text, including nested expressions",
        )],
    ),
    (
        "Other",
        &[
            ("{random:Hi|Hello}", "One choice at random"),
            ("{uuid}", "A new UUID"),
        ],
    ),
    (
        "Snippets",
        &[(
            "{snippet:/sig}",
            "Another snippet's text (templates are evaluated)",
        )],
    ),
    (
        "Escapes",
        &[("\\{  \\}  \\|  \\\\", "Literal brace, pipe or backslash")],
    ),
];

/// Window title: the name, else the shortcut, else "New Snippet".
pub fn title(name: &str, shortcut: &str) -> String {
    let name = name.trim();
    if !name.is_empty() {
        name.to_owned()
    } else if !shortcut.is_empty() {
        shortcut.to_owned()
    } else {
        "New Snippet".to_owned()
    }
}

/// Placeholder shown over an empty editor.
pub fn empty_guidance(is_template: bool) -> &'static str {
    if is_template {
        "Type text and add {expressions} with Insert."
    } else {
        "Type the text Keyloom should insert."
    }
}

/// The action bar's quiet state line, with its icon.
pub fn save_status(is_new: bool, is_dirty: bool) -> (&'static str, &'static str) {
    if is_new {
        ("New snippet, not saved yet", "list-add-symbolic")
    } else if is_dirty {
        ("Unsaved changes", "document-save-symbolic")
    } else {
        ("Saved", "object-select-symbolic")
    }
}

/// "2 min. ago" style (RelativeDateTimeFormatter, abbreviated, named).
pub fn last_modified_text(date: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let secs = (now - date).num_seconds();
    if secs < 0 {
        return "in the future".into();
    }
    match secs {
        0..=59 => "now".into(),
        60..=3599 => format!("{} min. ago", secs / 60),
        3600..=86_399 => format!("{} hr. ago", secs / 3600),
        86_400..=172_799 => "yesterday".into(),
        172_800..=2_591_999 => format!("{} days ago", secs / 86_400),
        2_592_000..=31_535_999 => format!("{} mo. ago", secs / 2_592_000),
        _ => format!("{} yr. ago", secs / 31_536_000),
    }
}

pub fn disabled_note(shortcut: &str) -> String {
    if shortcut.is_empty() {
        "Disabled: this snippet doesn't expand until you turn on Enabled.".into()
    } else {
        format!("Disabled: typing {shortcut} does nothing until you turn on Enabled.")
    }
}

pub fn values_caption(live: bool) -> &'static str {
    if live {
        "Live values: uses your current clipboard. Counters never change in previews."
    } else {
        "Example values: the clipboard isn't read; random picks the first choice."
    }
}

/// Makes newlines and a trailing space visible in previews.
pub fn visible(s: &str) -> String {
    let mut t = s.replace('\n', "⏎\n");
    if t.ends_with(' ') {
        t.pop();
        t.push('␣');
    }
    t
}

/// The output with a caret mark where `{cursor}` puts the caret.
pub fn with_cursor(out: &TemplateOutput) -> String {
    let Some(back) = out.cursor_from_end else {
        return out.text.clone();
    };
    let chars = text::characters(&out.text);
    let index = chars.len().saturating_sub(back);
    let mut s: String = chars[..index].concat();
    s.push('‸');
    s.push_str(&chars[index..].concat());
    s
}

/// Char offsets for UTF-16 offsets (template spans are UTF-16; `TextIter` offsets count characters).
pub fn utf16_to_char_offsets(s: &str) -> Vec<usize> {
    let mut map = Vec::with_capacity(s.len() + 1);
    for (i, c) in s.chars().enumerate() {
        for _ in 0..c.len_utf16() {
            map.push(i);
        }
    }
    map.push(s.chars().count());
    map
}

type InspectorCallback = Rc<dyn Fn(bool)>;

struct Widgets {
    split: adw::OverlaySplitView,
    title_entry: gtk::Entry,
    folder_label: gtk::Label,
    folder_icon: gtk::Image,
    folder_button: gtk::Button,
    kind_label: gtk::Label,
    shortcut_entry: gtk::Entry,
    trigger: gtk::DropDown,
    enabled: gtk::Switch,
    shortcut_feedback: gtk::Box,
    plain_toggle: gtk::ToggleButton,
    template_toggle: gtk::ToggleButton,
    tools: gtk::Box,
    line_numbers: gtk::ToggleButton,
    fields_button: gtk::Button,
    text_view: gtk::TextView,
    gutter: gtk::Fixed,
    placeholder: gtk::Label,
    count: gtk::Label,
    status: gtk::Box,
    preview: gtk::Expander,
    preview_values: gtk::DropDown,
    preview_body: gtk::Box,
    save_icon: gtk::Image,
    save_label: gtk::Label,
    delete_button: gtk::Button,
    revert_button: gtk::Button,
    save_button: gtk::Button,
    folder_row: adw::ComboRow,
    description_row: adw::EntryRow,
    fields_group: adw::PreferencesGroup,
    try_button: gtk::Button,
}

pub struct SnippetEditor {
    ctx: Ctx,
    model: RefCell<EditorModel>,
    w: Widgets,
    /// Set while widgets are filled from the model, so their change handlers don't write back.
    updating: Cell<bool>,
    folder_ids: RefCell<Vec<Option<Uuid>>>,
    field_rows: RefCell<Vec<gtk::Widget>>,
    shown_fields: RefCell<Vec<(String, FieldKind, bool)>>,
    /// The clipboard text, read once when Live values is chosen (GDK reads it asynchronously).
    clipboard: RefCell<Option<String>>,
    on_delete: RefCell<Option<Rc<dyn Fn()>>>,
    on_state: RefCell<Option<Rc<dyn Fn()>>>,
    on_inspector: RefCell<Option<InspectorCallback>>,
    folder_names: RefCell<Vec<String>>,
    /// The app-wide dark-mode handler, disconnected when the editor goes away.
    dark_handler: RefCell<Option<glib::SignalHandlerId>>,
}

fn tool_button(icon: &str, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_tooltip_text(Some(tooltip));
    b.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    b
}

impl SnippetEditor {
    pub fn new(ctx: &Ctx, model: EditorModel, show_inspector: bool) -> Rc<Self> {
        let m = ctx.model.borrow();
        let density = m.settings.interface_density();
        let preview_shown = m.settings.editor_preview_shown();
        let line_numbers_on = m.settings.editor_line_numbers();
        drop(m);
        let gap = style::content_spacing(density);

        // Header: title and meta row.
        let title_entry = gtk::Entry::builder()
            .placeholder_text("Snippet name")
            .has_frame(false)
            .build();
        title_entry.add_css_class("editor-title");
        title_entry.update_property(&[gtk::accessible::Property::Label("Name")]);

        let folder_icon = gtk::Image::from_icon_name("folder-symbolic");
        let folder_label = gtk::Label::new(None);
        folder_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        let folder_content = gtk::Box::new(gtk::Orientation::Horizontal, spacing::EXTRA_SMALL);
        folder_content.append(&folder_icon);
        folder_content.append(&folder_label);
        let folder_button = gtk::Button::builder()
            .child(&folder_content)
            .tooltip_text("Change the folder in the inspector")
            .build();
        folder_button.add_css_class("flat");
        folder_button.add_css_class("dim-label");
        let dot = gtk::Label::new(Some("·"));
        dot.add_css_class("dim-label");
        dot.set_accessible_role(gtk::AccessibleRole::Presentation);
        let kind_label = gtk::Label::new(None);
        kind_label.add_css_class("dim-label");
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, spacing::EXTRA_SMALL);
        meta.append(&folder_button);
        meta.append(&dot);
        meta.append(&kind_label);

        // Shortcut card.
        let shortcut_entry = gtk::Entry::builder()
            .placeholder_text("Shortcut")
            .width_chars(18)
            .max_width_chars(24)
            .build();
        shortcut_entry.add_css_class("shortcut-entry");
        shortcut_entry.update_property(&[gtk::accessible::Property::Label("Shortcut")]);
        let trigger = gtk::DropDown::from_strings(&[
            "Immediately when typed",
            "After a space or punctuation",
        ]);
        trigger.set_tooltip_text(Some("When the shortcut expands"));
        trigger.update_property(&[gtk::accessible::Property::Label("Expands")]);
        let expands = gtk::Label::new(Some("Expands"));
        expands.add_css_class("dim-label");
        let enabled = gtk::Switch::new();
        enabled.set_valign(gtk::Align::Center);
        enabled.update_property(&[gtk::accessible::Property::Label("Enabled")]);
        let enabled_label = gtk::Label::new(Some("Enabled"));
        // Two rows, so the card fits beside the list and the inspector (the narrow layout of macOS's ViewThatFits).
        let shortcut_row = gtk::Box::new(gtk::Orientation::Horizontal, spacing::MEDIUM);
        shortcut_entry.set_hexpand(true);
        shortcut_row.append(&shortcut_entry);
        shortcut_row.append(&enabled_label);
        shortcut_row.append(&enabled);
        let trigger_row = gtk::Box::new(gtk::Orientation::Horizontal, spacing::MEDIUM);
        trigger_row.append(&expands);
        trigger_row.append(&trigger);
        let shortcut_feedback = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let card = gtk::Box::new(gtk::Orientation::Vertical, spacing::SMALL);
        card.add_css_class("card");
        card.add_css_class("editor-card");
        card.append(&style::group_label("Shortcut"));
        card.append(&shortcut_row);
        card.append(&trigger_row);
        card.append(&shortcut_feedback);

        // Content mode row and template tools.
        let plain_toggle = gtk::ToggleButton::with_label("Plain text");
        let template_toggle = gtk::ToggleButton::with_label("Dynamic template");
        template_toggle.set_group(Some(&plain_toggle));
        let mode = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        mode.add_css_class("linked");
        mode.append(&plain_toggle);
        mode.append(&template_toggle);
        mode.update_property(&[gtk::accessible::Property::Label("Type")]);

        let insert = gtk::MenuButton::builder()
            .label("Insert")
            .icon_name("list-add-symbolic")
            .always_show_arrow(true)
            .tooltip_text("Insert a template expression at the caret")
            .build();
        insert.update_property(&[gtk::accessible::Property::Label("Insert")]);
        let line_numbers = gtk::ToggleButton::builder()
            .icon_name("view-list-symbolic")
            .active(line_numbers_on)
            .build();
        line_numbers.update_property(&[gtk::accessible::Property::Label("Show line numbers")]);
        let help = gtk::MenuButton::builder()
            .icon_name("dialog-question-symbolic")
            .tooltip_text("Template syntax")
            .build();
        help.update_property(&[gtk::accessible::Property::Label("Template Help")]);
        help.set_popover(Some(&help_popover()));
        let fields_button = gtk::Button::with_label("Form fields");
        fields_button.set_tooltip_text(Some("Show form fields in the inspector"));
        let tools = gtk::Box::new(gtk::Orientation::Horizontal, spacing::EXTRA_SMALL);
        tools.append(&insert);
        tools.append(&line_numbers);
        tools.append(&help);
        tools.append(&fields_button);
        let mode_row = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        mode_row.append(&mode);
        let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        mode_row.append(&spacer);
        mode_row.append(&tools);

        // Text.
        let text_view = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(spacing::MEDIUM)
            .bottom_margin(spacing::LARGE + spacing::SMALL)
            .left_margin(spacing::MEDIUM)
            .right_margin(spacing::MEDIUM)
            .accepts_tab(false)
            .build();
        text_view.add_css_class("template-text");
        let gutter = gtk::Fixed::new();
        gutter.add_css_class("line-numbers");
        let scroller = gtk::ScrolledWindow::builder()
            .child(&text_view)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .min_content_height(40)
            .build();
        let placeholder = gtk::Label::new(None);
        placeholder.add_css_class("placeholder-text");
        placeholder.set_halign(gtk::Align::Start);
        placeholder.set_valign(gtk::Align::Start);
        placeholder.set_margin_start(spacing::MEDIUM);
        placeholder.set_margin_top(spacing::MEDIUM);
        placeholder.set_can_target(false);
        placeholder.set_accessible_role(gtk::AccessibleRole::Presentation);
        let count = gtk::Label::new(None);
        count.add_css_class("char-count");
        count.set_halign(gtk::Align::End);
        count.set_valign(gtk::Align::End);
        count.set_margin_end(spacing::SMALL);
        count.set_margin_bottom(spacing::SMALL);
        count.set_can_target(false);
        let text_overlay = gtk::Overlay::new();
        text_overlay.set_child(Some(&scroller));
        text_overlay.add_overlay(&placeholder);
        text_overlay.add_overlay(&count);
        text_overlay.add_css_class("editor-surface");
        text_overlay.set_overflow(gtk::Overflow::Hidden);
        text_overlay.set_vexpand(true);

        let status = gtk::Box::new(gtk::Orientation::Vertical, 0);

        // Preview.
        let preview_values = gtk::DropDown::from_strings(&["Example values", "Live values"]);
        preview_values.set_tooltip_text(Some("Example values: a sample clipboard and fixed choices. Live values: reads your clipboard now. Counters are never changed by previews."));
        preview_values.update_property(&[gtk::accessible::Property::Label("Values")]);
        preview_values.add_css_class("flat");
        let preview_title = gtk::Label::new(Some("Expansion preview"));
        preview_title.add_css_class("heading");
        let preview_header = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        preview_header.append(&preview_title);
        let preview_body = gtk::Box::new(gtk::Orientation::Vertical, spacing::SMALL);
        preview_body.set_margin_top(spacing::SMALL);
        let preview_scroll = gtk::ScrolledWindow::builder()
            .child(&preview_body)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(110)
            .build();
        let preview = gtk::Expander::builder()
            .label_widget(&preview_header)
            .child(&preview_scroll)
            .expanded(preview_shown)
            .build();
        let preview_row = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        preview.set_hexpand(true);
        preview_row.append(&preview);
        preview_values.set_valign(gtk::Align::Start);
        preview_row.append(&preview_values);
        let preview_card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        preview_card.add_css_class("card");
        preview_card.add_css_class("editor-card");
        preview_card.append(&preview_row);

        let column = gtk::Box::new(gtk::Orientation::Vertical, gap);
        column.set_margin_start(spacing::LARGE);
        column.set_margin_end(spacing::LARGE);
        column.set_margin_top(20);
        // Room for the floating save bar.
        column.set_margin_bottom(72);
        let head = gtk::Box::new(gtk::Orientation::Vertical, spacing::SMALL);
        head.append(&title_entry);
        head.append(&meta);
        column.append(&head);
        column.append(&card);
        let content_group = gtk::Box::new(gtk::Orientation::Vertical, spacing::SMALL);
        content_group.append(&style::group_label("Content"));
        content_group.append(&mode_row);
        content_group.set_vexpand(false);
        column.append(&content_group);
        column.append(&text_overlay);
        column.append(&status);
        column.append(&preview_card);

        // Floating save bar.
        let save_icon = gtk::Image::new();
        save_icon.set_accessible_role(gtk::AccessibleRole::Presentation);
        let save_label = gtk::Label::new(None);
        save_label.add_css_class("dim-label");
        save_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        save_label.set_xalign(0.0);
        save_label.set_hexpand(true);
        let delete_button = tool_button("user-trash-symbolic", "Delete snippet");
        delete_button.add_css_class("flat");
        let revert_button = gtk::Button::with_label("Revert");
        let save_button = gtk::Button::with_label("Save");
        save_button.add_css_class("suggested-action");
        save_button.set_tooltip_text(Some("Save (Ctrl+S)"));
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, spacing::SMALL);
        bar.add_css_class("save-bar");
        bar.append(&save_icon);
        bar.append(&save_label);
        bar.append(&delete_button);
        let sep = gtk::Separator::new(gtk::Orientation::Vertical);
        sep.set_margin_top(6);
        sep.set_margin_bottom(6);
        bar.append(&sep);
        bar.append(&revert_button);
        bar.append(&save_button);
        bar.set_valign(gtk::Align::End);
        bar.set_margin_start(spacing::LARGE);
        bar.set_margin_end(spacing::LARGE);
        bar.set_margin_bottom(spacing::MEDIUM);

        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&column));
        overlay.add_overlay(&bar);

        // Inspector.
        let folder_row = adw::ComboRow::builder().title("Folder").build();
        let description_row = adw::EntryRow::builder().title("Description").build();
        let details = adw::PreferencesGroup::builder().title("Details").build();
        details.add(&folder_row);
        details.add(&description_row);
        let try_button = gtk::Button::with_label("Try Form");
        try_button.set_valign(gtk::Align::Center);
        try_button.add_css_class("small");
        let fields_group = adw::PreferencesGroup::builder()
            .title("Form fields")
            .header_suffix(&try_button)
            .build();
        let page = adw::PreferencesPage::new();
        page.add(&details);
        page.add(&fields_group);
        let inspector_title = adw::WindowTitle::new("Snippet Inspector", "");
        let inspector_header = adw::HeaderBar::builder()
            .title_widget(&inspector_title)
            .show_end_title_buttons(false)
            .show_start_title_buttons(false)
            .build();
        let inspector = adw::ToolbarView::new();
        inspector.add_top_bar(&inspector_header);
        inspector.set_content(Some(&page));

        let split = adw::OverlaySplitView::builder()
            .sidebar_position(gtk::PackType::End)
            .sidebar(&inspector)
            .content(&overlay)
            .show_sidebar(show_inspector)
            .min_sidebar_width(240.0)
            .max_sidebar_width(360.0)
            .sidebar_width_fraction(0.3)
            .build();
        style::apply_density(&split, density);

        let editor = Rc::new(SnippetEditor {
            ctx: ctx.clone(),
            model: RefCell::new(model),
            w: Widgets {
                split,
                title_entry,
                folder_label,
                folder_icon,
                folder_button,
                kind_label,
                shortcut_entry,
                trigger,
                enabled,
                shortcut_feedback,
                plain_toggle,
                template_toggle,
                tools,
                line_numbers,
                fields_button,
                text_view,
                gutter,
                placeholder,
                count,
                status,
                preview,
                preview_values,
                preview_body,
                save_icon,
                save_label,
                delete_button,
                revert_button,
                save_button,
                folder_row,
                description_row,
                fields_group,
                try_button,
            },
            updating: Cell::new(false),
            folder_ids: RefCell::default(),
            field_rows: RefCell::default(),
            shown_fields: RefCell::default(),
            clipboard: RefCell::default(),
            on_delete: RefCell::default(),
            on_state: RefCell::default(),
            on_inspector: RefCell::default(),
            folder_names: RefCell::default(),
            dark_handler: RefCell::default(),
        });
        editor.setup_tags();
        editor.connect(&insert);
        editor.load_from_model();
        editor
    }

    pub fn widget(&self) -> gtk::Widget {
        self.w.split.clone().upcast()
    }

    pub fn set_on_delete(&self, f: impl Fn() + 'static) {
        *self.on_delete.borrow_mut() = Some(Rc::new(f));
    }

    /// Called whenever dirtiness, savability or the title may have changed.
    pub fn set_on_state(&self, f: impl Fn() + 'static) {
        *self.on_state.borrow_mut() = Some(Rc::new(f));
    }

    pub fn set_on_inspector(&self, f: impl Fn(bool) + 'static) {
        *self.on_inspector.borrow_mut() = Some(Rc::new(f));
    }

    pub fn model(&self) -> std::cell::Ref<'_, EditorModel> {
        self.model.borrow()
    }

    /// Takes the model out (window closing: a dirty draft is stashed in memory).
    pub fn take_model(&self) -> EditorModel {
        self.model
            .replace(EditorModel::new_snippet(None, Trigger::Immediate))
    }

    pub fn is_dirty(&self) -> bool {
        self.model.borrow().is_dirty()
    }

    pub fn can_save(&self) -> bool {
        let lib = self.ctx.library.borrow();
        self.model.borrow().can_save_in(&lib)
    }

    pub fn title(&self) -> String {
        let m = self.model.borrow();
        title(&m.draft.name, &m.draft.shortcut)
    }

    pub fn inspector_visible(&self) -> bool {
        self.w.split.shows_sidebar()
    }

    /// Narrow windows show the inspector over the editor instead of beside it (`WorkspaceLayout.allowsInlineInspector`).
    pub fn set_inspector_collapsed(&self, collapsed: bool) {
        self.w.split.set_collapsed(collapsed);
    }

    pub fn set_inspector_visible(&self, on: bool) {
        self.w.split.set_show_sidebar(on);
    }

    pub fn focus_shortcut(&self) {
        self.w.shortcut_entry.grab_focus();
    }

    /// Saves if allowed; false when nothing was saved (the error is shown in the status line).
    pub fn save(&self) -> bool {
        if !self.can_save() {
            return false;
        }
        let ok = {
            let mut lib = self.ctx.library.borrow_mut();
            self.model.borrow_mut().save(&mut lib)
        };
        self.load_from_model();
        self.ctx.notify();
        ok
    }

    /// After a write by this window to the edited snippet while the draft has unsaved edits.
    pub fn rebase(&self, current: &keyloom_core::Snippet) {
        self.model.borrow_mut().rebase(current);
        self.load_from_model();
    }

    pub fn folder_deleted(&self, id: Uuid) {
        self.model.borrow_mut().folder_deleted(id);
        self.load_from_model();
    }

    /// The library changed (folders renamed, snippets added): refresh the pickers and derived messages.
    pub fn library_changed(&self) {
        self.updating.set(true);
        self.fill_folders();
        self.updating.set(false);
        self.refresh();
    }

    fn weak(self: &Rc<Self>) -> Weak<Self> {
        Rc::downgrade(self)
    }

    fn setup_tags(&self) {
        let buffer = self.w.text_view.buffer();
        for name in ["tpl-name", "tpl-brace", "tpl-escape"] {
            buffer.create_tag(Some(name), &[]);
        }
        self.apply_tag_colors();
    }

    fn apply_tag_colors(&self) {
        let (name, brace, escape) = style::syntax_colors(adw::StyleManager::default().is_dark());
        let table = self.w.text_view.buffer().tag_table();
        for (tag, color) in [
            ("tpl-name", name),
            ("tpl-brace", brace),
            ("tpl-escape", escape),
        ] {
            if let Some(t) = table.lookup(tag) {
                t.set_foreground(Some(color));
            }
        }
    }

    fn connect(self: &Rc<Self>, insert: &gtk::MenuButton) {
        let w = &self.w;
        let weak = self.weak();
        w.title_entry.connect_changed(move |e| {
            if let Some(s) = weak.upgrade() {
                s.edit(|m| m.draft.name = e.text().into());
            }
        });
        let weak = self.weak();
        w.shortcut_entry.connect_changed(move |e| {
            if let Some(s) = weak.upgrade() {
                s.edit(|m| m.draft.shortcut = e.text().into());
            }
        });
        let weak = self.weak();
        w.trigger.connect_selected_notify(move |d| {
            if let Some(s) = weak.upgrade() {
                s.edit(|m| {
                    m.draft.trigger = if d.selected() == 1 {
                        Trigger::Delimiter
                    } else {
                        Trigger::Immediate
                    }
                });
            }
        });
        let weak = self.weak();
        w.enabled.connect_active_notify(move |sw| {
            if let Some(s) = weak.upgrade() {
                s.edit(|m| m.draft.enabled = sw.is_active());
            }
        });
        let weak = self.weak();
        w.template_toggle.connect_toggled(move |t| {
            if let Some(s) = weak.upgrade() {
                s.edit(|m| m.draft.is_template = t.is_active());
                s.highlight();
            }
        });
        let buffer = w.text_view.buffer();
        let weak = self.weak();
        buffer.connect_changed(move |b| {
            if let Some(s) = weak.upgrade() {
                let (start, end) = b.bounds();
                let text = b.text(&start, &end, false).to_string();
                s.edit(|m| m.draft.content = text);
                s.highlight();
                s.schedule_line_numbers();
            }
        });
        let weak = self.weak();
        w.description_row.connect_changed(move |e| {
            if let Some(s) = weak.upgrade() {
                let text = e.text().to_string();
                s.edit(|m| m.draft.description = (!text.is_empty()).then_some(text));
            }
        });
        let weak = self.weak();
        w.folder_row.connect_selected_notify(move |row| {
            if let Some(s) = weak.upgrade() {
                let id = s
                    .folder_ids
                    .borrow()
                    .get(row.selected() as usize)
                    .copied()
                    .flatten();
                s.edit(|m| m.draft.folder_id = id);
            }
        });
        let weak = self.weak();
        w.folder_button.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.show_inspector();
            }
        });
        let weak = self.weak();
        w.fields_button.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.show_inspector();
            }
        });
        let weak = self.weak();
        w.split.connect_show_sidebar_notify(move |split| {
            if let Some(s) = weak.upgrade() {
                if let Some(f) = s.on_inspector.borrow().clone() {
                    f(split.shows_sidebar());
                }
            }
        });
        let weak = self.weak();
        w.line_numbers.connect_toggled(move |t| {
            if let Some(s) = weak.upgrade() {
                s.ctx
                    .model
                    .borrow_mut()
                    .settings
                    .set_editor_line_numbers(t.is_active());
                s.update_gutter();
            }
        });
        let weak = self.weak();
        w.preview.connect_expanded_notify(move |e| {
            if let Some(s) = weak.upgrade() {
                s.ctx
                    .model
                    .borrow_mut()
                    .settings
                    .set_editor_preview_shown(e.is_expanded());
                s.refresh();
            }
        });
        let weak = self.weak();
        w.preview_values.connect_selected_notify(move |d| {
            let Some(s) = weak.upgrade() else { return };
            let live = d.selected() == 1;
            s.model.borrow_mut().live_preview = live;
            if live {
                s.read_clipboard();
            }
            s.refresh();
        });
        let weak = self.weak();
        w.delete_button.connect_clicked(move |_| {
            if let Some(f) = weak.upgrade().and_then(|s| s.on_delete.borrow().clone()) {
                f();
            }
        });
        let weak = self.weak();
        w.revert_button.connect_clicked(move |b| {
            if let Some(s) = weak.upgrade() {
                s.confirm_revert(b);
            }
        });
        let weak = self.weak();
        w.save_button.connect_clicked(move |_| {
            if let Some(s) = weak.upgrade() {
                s.save();
            }
        });
        let weak = self.weak();
        w.try_button.connect_clicked(move |b| {
            if let Some(s) = weak.upgrade() {
                s.try_form(b);
            }
        });
        let weak = self.weak();
        let handler = adw::StyleManager::default().connect_dark_notify(move |_| {
            if let Some(s) = weak.upgrade() {
                s.apply_tag_colors();
            }
        });
        *self.dark_handler.borrow_mut() = Some(handler);
        let weak = self.weak();
        w.text_view.vadjustment().into_iter().for_each(|adj| {
            let weak = weak.clone();
            adj.connect_value_changed(move |_| {
                if let Some(s) = weak.upgrade() {
                    s.schedule_line_numbers();
                }
            });
        });

        // Insert menu: built when opened, so "Other snippet" lists the current library.
        let actions = gio::SimpleActionGroup::new();
        let action = gio::SimpleAction::new("insert", Some(glib::VariantTy::STRING));
        let weak = self.weak();
        action.connect_activate(move |_, param| {
            let (Some(s), Some(token)) = (weak.upgrade(), param.and_then(|p| p.get::<String>()))
            else {
                return;
            };
            let buffer = s.w.text_view.buffer();
            buffer.insert_at_cursor(&token);
            s.w.text_view.grab_focus();
        });
        actions.add_action(&action);
        w.split.insert_action_group("editor", Some(&actions));
        let weak = self.weak();
        insert.set_create_popup_func(move |button| {
            if let Some(s) = weak.upgrade() {
                button.set_menu_model(Some(&s.insert_menu()));
            }
        });
    }

    fn insert_menu(&self) -> gio::Menu {
        fn item(label: &str, token: &str) -> gio::MenuItem {
            let i = gio::MenuItem::new(Some(label), None);
            i.set_action_and_target_value(Some("editor.insert"), Some(&token.to_variant()));
            i
        }
        let menu = gio::Menu::new();
        for (title, items) in INSERT_GROUPS {
            let section = gio::Menu::new();
            for (label, token) in *items {
                section.append_item(&item(label, token));
            }
            menu.append_section(Some(title), &section);
        }
        let subs = gio::Menu::new();
        for (title, items) in INSERT_SUBMENUS {
            let sub = gio::Menu::new();
            let mut section = gio::Menu::new();
            for (label, token) in *items {
                if token.is_empty() {
                    sub.append_section(None, &section);
                    section = gio::Menu::new();
                } else {
                    section.append_item(&item(label, token));
                }
            }
            sub.append_section(None, &section);
            subs.append_submenu(Some(title), &sub);
        }
        let others = gio::Menu::new();
        let excluded = self.model.borrow().snippet_id();
        for s in self.ctx.library.borrow().snippets() {
            if s.id != excluded {
                others.append_item(&item(&s.shortcut, &format!("{{snippet:{}}}", s.shortcut)));
            }
        }
        subs.append_submenu(Some("Other snippet"), &others);
        menu.append_section(None, &subs);
        menu
    }

    fn show_inspector(&self) {
        self.w.split.set_show_sidebar(true);
    }

    /// Applies an edit to the draft from a widget, then refreshes everything derived from it.
    fn edit(&self, f: impl FnOnce(&mut EditorModel)) {
        if self.updating.get() {
            return;
        }
        f(&mut self.model.borrow_mut());
        self.refresh();
    }

    /// Fills every widget from the model (new editor, save, revert, rebase).
    pub fn load_from_model(&self) {
        self.updating.set(true);
        {
            let m = self.model.borrow();
            let d = &m.draft;
            if self.w.title_entry.text() != d.name {
                self.w.title_entry.set_text(&d.name);
            }
            if self.w.shortcut_entry.text() != d.shortcut {
                self.w.shortcut_entry.set_text(&d.shortcut);
            }
            self.w
                .trigger
                .set_selected(u32::from(d.trigger == Trigger::Delimiter));
            self.w.enabled.set_active(d.enabled);
            if d.is_template {
                self.w.template_toggle.set_active(true);
            } else {
                self.w.plain_toggle.set_active(true);
            }
            let desc = d.description.clone().unwrap_or_default();
            if self.w.description_row.text() != desc {
                self.w.description_row.set_text(&desc);
            }
            let buffer = self.w.text_view.buffer();
            let (start, end) = buffer.bounds();
            if buffer.text(&start, &end, false) != d.content {
                // Replaced from outside: drop the undo history, whose ranges refer to the previous text.
                buffer.begin_irreversible_action();
                buffer.set_text(&d.content);
                buffer.end_irreversible_action();
                buffer.place_cursor(&buffer.end_iter());
            }
            self.w
                .preview_values
                .set_selected(u32::from(m.live_preview));
        }
        self.fill_folders();
        self.updating.set(false);
        self.highlight();
        self.update_gutter();
        self.refresh();
    }

    fn fill_folders(&self) {
        let lib = self.ctx.library.borrow();
        let mut names = vec!["Unfiled".to_owned()];
        let mut ids = vec![None];
        for f in lib.folders() {
            names.push(f.name.clone());
            ids.push(Some(f.id));
        }
        let current = self.model.borrow().draft.folder_id;
        let index = ids.iter().position(|i| *i == current).unwrap_or(0);
        let was = self.updating.replace(true);
        // The model is replaced only when folders changed, so an open drop-down isn't closed by unrelated updates.
        if *self.folder_names.borrow() != names || *self.folder_ids.borrow() != ids {
            let refs: Vec<&str> = names.iter().map(String::as_str).collect();
            self.w
                .folder_row
                .set_model(Some(&gtk::StringList::new(&refs)));
            *self.folder_names.borrow_mut() = names;
            *self.folder_ids.borrow_mut() = ids;
        }
        if self.w.folder_row.selected() != index as u32 {
            self.w.folder_row.set_selected(index as u32);
        }
        self.updating.set(was);
    }

    fn highlight(&self) {
        let buffer = self.w.text_view.buffer();
        let (start, end) = buffer.bounds();
        buffer.remove_all_tags(&start, &end);
        if !self.model.borrow().draft.is_template {
            return;
        }
        let text = buffer.text(&start, &end, false);
        let map = utf16_to_char_offsets(&text);
        let table = buffer.tag_table();
        for span in TemplateSyntax::spans(&text) {
            let (Some(&a), Some(&b)) =
                (map.get(span.location), map.get(span.location + span.length))
            else {
                continue;
            };
            let name = match span.kind {
                SpanKind::Name => "tpl-name",
                SpanKind::Brace | SpanKind::Separator => "tpl-brace",
                SpanKind::Escape => "tpl-escape",
            };
            if let Some(tag) = table.lookup(name) {
                buffer.apply_tag(
                    &tag,
                    &buffer.iter_at_offset(a as i32),
                    &buffer.iter_at_offset(b as i32),
                );
            }
        }
    }

    /// Line-number gutter for templates; off by default.
    fn update_gutter(&self) {
        let shown = self.w.line_numbers.is_active() && self.model.borrow().draft.is_template;
        let attached = self.w.text_view.gutter(gtk::TextWindowType::Left).is_some();
        if shown != attached {
            self.w
                .text_view
                .set_gutter(gtk::TextWindowType::Left, shown.then_some(&self.w.gutter));
        }
        self.w.line_numbers.set_tooltip_text(Some(if shown {
            "Hide line numbers"
        } else {
            "Show line numbers"
        }));
        if shown {
            self.draw_line_numbers();
        }
    }

    fn schedule_line_numbers(self: &Rc<Self>) {
        if !self.w.line_numbers.is_active() {
            return;
        }
        let weak = self.weak();
        glib::idle_add_local_once(move || {
            if let Some(s) = weak.upgrade() {
                s.draw_line_numbers();
            }
        });
    }

    /// Positions one label per visible logical line, numbering the first visual line of a wrapped paragraph.
    fn draw_line_numbers(&self) {
        let tv = &self.w.text_view;
        let fixed = &self.w.gutter;
        while let Some(child) = fixed.first_child() {
            fixed.remove(&child);
        }
        if tv.gutter(gtk::TextWindowType::Left).is_none() {
            return;
        }
        let buffer = tv.buffer();
        let lines = buffer.line_count();
        let digits = lines.max(10).to_string().len() as i32;
        fixed.set_size_request(digits * 9 + 16, -1);
        let rect = tv.visible_rect();
        let first = tv
            .iter_at_location(rect.x(), rect.y())
            .map_or(0, |i| i.line());
        for line in first..lines {
            let Some(iter) = buffer.iter_at_line(line) else {
                break;
            };
            let (y, _) = tv.line_yrange(&iter);
            if y > rect.y() + rect.height() {
                break;
            }
            let (_, wy) = tv.buffer_to_window_coords(gtk::TextWindowType::Left, 0, y);
            let label = gtk::Label::new(Some(&(line + 1).to_string()));
            label.set_xalign(1.0);
            label.set_width_chars(digits);
            fixed.put(&label, 0.0, f64::from(wy));
        }
    }

    fn read_clipboard(self: &Rc<Self>) {
        let clipboard = self.w.text_view.clipboard();
        let weak = self.weak();
        clipboard.read_text_async(None::<&gio::Cancellable>, move |result| {
            if let Some(s) = weak.upgrade() {
                *s.clipboard.borrow_mut() = result.ok().flatten().map(|t| t.to_string());
                s.refresh();
            }
        });
    }

    fn confirm_revert(self: &Rc<Self>, anchor: &gtk::Button) {
        if !self.model.borrow().can_revert() {
            return;
        }
        let dialog = adw::AlertDialog::new(
            Some("Revert unsaved changes?"),
            Some(
                "Your unsaved changes to this snippet will be discarded. This action cannot be undone.",
            ),
        );
        dialog.add_responses(&[("cancel", "Cancel"), ("revert", "Revert Changes")]);
        dialog.set_response_appearance("revert", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        dialog.set_close_response("cancel");
        let weak = self.weak();
        dialog.connect_response(None, move |_, response| {
            let Some(s) = weak.upgrade() else { return };
            if response == "revert" && s.model.borrow().can_revert() {
                let lib = s.ctx.library.borrow();
                s.model.borrow_mut().revert(&lib);
                drop(lib);
                s.load_from_model();
            }
        });
        dialog.present(Some(anchor));
    }

    /// Recomputes everything derived from the draft. Cheap: one cached compile, the library's shortcut table.
    fn refresh(&self) {
        let lib = self.ctx.library.borrow();
        let m = self.model.borrow();
        let d = &m.draft;
        let conflict = m.conflict_message_in(&lib);
        let shortcut_problem = if d.shortcut.is_empty() {
            None
        } else {
            rules::shortcut_problem(&d.shortcut)
        };
        let can_save = m.can_save_in(&lib);

        // Meta row.
        let folder = lib.folder(d.folder_id).map(|f| f.name.clone());
        self.w
            .folder_label
            .set_text(folder.as_deref().unwrap_or("Unfiled"));
        self.w.folder_icon.set_icon_name(Some(if folder.is_some() {
            "folder-symbolic"
        } else {
            "text-x-generic-symbolic"
        }));
        self.w
            .folder_button
            .update_property(&[gtk::accessible::Property::Label(&format!(
                "Folder: {}",
                folder.as_deref().unwrap_or("Unfiled")
            ))]);
        self.w.kind_label.set_text(if d.is_template {
            "Template"
        } else {
            "Plain text"
        });

        // Shortcut feedback.
        style::clear(&self.w.shortcut_feedback);
        if let Some(msg) = conflict.clone().or(shortcut_problem.clone()) {
            self.w
                .shortcut_feedback
                .append(&style::feedback(&msg, Tone::Warning));
        }

        // Template tools.
        self.w.tools.set_visible(d.is_template);
        let fields = m.fields();
        self.w.fields_button.set_label(&match fields.len() {
            0 => "Form fields".to_owned(),
            1 => "1 form field".to_owned(),
            n => format!("{n} form fields"),
        });

        // Text.
        let count = text::characters(&d.content).len();
        self.w
            .count
            .set_text(&format!("{count} / {}", rules::MAX_CONTENT_LENGTH));
        if count > rules::MAX_CONTENT_LENGTH {
            self.w.count.add_css_class("over-limit");
        } else {
            self.w.count.remove_css_class("over-limit");
        }
        self.w
            .count
            .update_property(&[gtk::accessible::Property::Label(&format!(
                "{count} of {} characters",
                rules::MAX_CONTENT_LENGTH
            ))]);
        self.w.placeholder.set_text(empty_guidance(d.is_template));
        self.w.placeholder.set_visible(d.content.is_empty());
        self.w
            .text_view
            .update_property(&[gtk::accessible::Property::Label(if d.is_template {
                "Template text"
            } else {
                "Expansion text"
            })]);

        // Status line.
        style::clear(&self.w.status);
        let missing = m.missing_references_in(&lib);
        let status = if let Some(e) = &m.save_error {
            Some((e.clone(), Tone::Error))
        } else if let Some(e) = m.template_error() {
            Some((e, Tone::Error))
        } else if !missing.is_empty() {
            Some((
                format!(
                    "Not found yet: {}. Expansion fails until they exist.",
                    missing.join(", ")
                ),
                Tone::Warning,
            ))
        } else if m.is_dirty() && conflict.is_none() && shortcut_problem.is_none() {
            m.validation_message().map(|p| (p, Tone::Information))
        } else {
            None
        };
        if let Some((msg, tone)) = status {
            self.w.status.append(&style::feedback(&msg, tone));
        }

        // Preview.
        self.w.preview_values.set_visible(d.is_template);
        style::clear(&self.w.preview_body);
        if self.w.preview.is_expanded() {
            self.fill_preview(&m, &lib);
        }

        // Save bar.
        let (status_text, icon) = save_status(m.is_new(), m.is_dirty());
        let modified = if !m.is_new() && !m.is_dirty() {
            format!(
                " · Last modified {}",
                last_modified_text(m.original().modified_at, Utc::now())
            )
        } else {
            String::new()
        };
        self.w
            .save_label
            .set_text(&format!("{status_text}{modified}"));
        self.w.save_icon.set_icon_name(Some(icon));
        for c in ["status-saved", "status-dirty", "status-new"] {
            self.w.save_icon.remove_css_class(c);
        }
        self.w.save_icon.add_css_class(if m.is_new() {
            "status-new"
        } else if m.is_dirty() {
            "status-dirty"
        } else {
            "status-saved"
        });
        let (label, tip) = if m.is_new() {
            ("Discard new snippet", "Discard this new snippet")
        } else {
            ("Delete snippet", "Delete snippet")
        };
        self.w.delete_button.set_tooltip_text(Some(tip));
        self.w
            .delete_button
            .update_property(&[gtk::accessible::Property::Label(label)]);
        self.w.revert_button.set_sensitive(m.can_revert());
        self.w.save_button.set_sensitive(can_save);

        // Inspector fields.
        let shown: Vec<(String, FieldKind, bool)> = fields
            .iter()
            .map(|f| (f.name.clone(), f.kind, f.required))
            .collect();
        let is_template = d.is_template;
        drop(m);
        drop(lib);
        self.w.fields_group.set_visible(is_template);
        if *self.shown_fields.borrow() != shown || self.field_rows.borrow().is_empty() {
            self.fill_fields(&fields);
            *self.shown_fields.borrow_mut() = shown;
        }
        if let Some(f) = self.on_state.borrow().clone() {
            f();
        }
    }

    fn fill_preview(&self, m: &EditorModel, lib: &keyloom_appmodel::library::SnippetLibrary) {
        let body = &self.w.preview_body;
        let d = &m.draft;
        if !d.enabled {
            body.append(&style::feedback(
                &disabled_note(&d.shortcut),
                Tone::Information,
            ));
        }
        if let Some(p) = m.plain_preview() {
            let (typed, erases, inserted) = if d.enabled {
                ("You type", "Keyloom erases", "Then types")
            } else {
                ("When enabled, you type", "Keyloom erases", "then types")
            };
            let grid = gtk::Grid::builder()
                .column_spacing(spacing::MEDIUM)
                .row_spacing(spacing::EXTRA_SMALL)
                .build();
            let rows = [
                (typed, visible(&p.typed), true),
                (erases, style::counted(p.backspaces, "character"), false),
                (inserted, visible(&p.inserted), true),
            ];
            for (i, (key, value, mono)) in rows.into_iter().enumerate() {
                let k = gtk::Label::new(Some(key));
                k.add_css_class("dim-label");
                k.set_xalign(0.0);
                k.set_valign(gtk::Align::Start);
                let v = gtk::Label::new(Some(&value));
                v.set_xalign(0.0);
                v.set_wrap(true);
                v.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                v.set_selectable(true);
                v.set_hexpand(true);
                if mono {
                    v.add_css_class("preview-output");
                }
                grid.attach(&k, 0, i as i32, 1, 1);
                grid.attach(&v, 1, i as i32, 1, 1);
            }
            body.append(&grid);
        } else if let Some(result) = m.template_preview(lib, &|| self.clipboard.borrow().clone()) {
            match result {
                Ok(out) => {
                    let label = gtk::Label::new(Some(&visible(&with_cursor(&out))));
                    label.add_css_class("preview-output");
                    label.set_xalign(0.0);
                    label.set_wrap(true);
                    label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
                    label.set_selectable(true);
                    body.append(&label);
                }
                Err(e) => body.append(&style::feedback(&e.message, Tone::Warning)),
            }
            let caption = gtk::Label::new(Some(values_caption(m.live_preview)));
            caption.add_css_class("dim-label");
            caption.add_css_class("caption");
            caption.set_xalign(0.0);
            caption.set_wrap(true);
            body.append(&caption);
        } else {
            let label = gtk::Label::new(Some(
                "Add a shortcut and some text to see what Keyloom will type.",
            ));
            label.add_css_class("dim-label");
            label.set_xalign(0.0);
            label.set_wrap(true);
            body.append(&label);
        }
    }

    fn fill_fields(&self, fields: &[TemplateField]) {
        let group = &self.w.fields_group;
        for row in self.field_rows.borrow_mut().drain(..) {
            group.remove(&row);
        }
        let mut rows: Vec<gtk::Widget> = Vec::new();
        if fields.is_empty() {
            let row = adw::ActionRow::builder()
                .title("This template asks for nothing. Add a field with Insert → Form field.")
                .build();
            row.add_css_class("dim-label");
            rows.push(row.upcast());
        } else {
            for f in fields {
                let row = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(
                        f.label.as_deref().unwrap_or(&f.name),
                    ))
                    .subtitle(glib::markup_escape_text(&f.name))
                    .build();
                row.add_css_class("field-row");
                let mut parts = vec![f.kind.raw_value().to_owned()];
                if f.required {
                    parts.push("required".into());
                } else if f.required_if.is_some() {
                    parts.push("conditionally required".into());
                }
                if f.visible_if.is_some() {
                    parts.push("conditional".into());
                }
                let tags = gtk::Label::new(Some(&parts.join(" · ")));
                tags.add_css_class("dim-label");
                tags.add_css_class("caption");
                row.add_suffix(&tags);
                rows.push(row.upcast());
            }
            let footer = gtk::Label::new(Some(
                "When you type the shortcut, Keyloom asks for these values before inserting.",
            ));
            footer.add_css_class("dim-label");
            footer.add_css_class("caption");
            footer.set_wrap(true);
            footer.set_xalign(0.0);
            footer.set_margin_top(spacing::SMALL);
            rows.push(footer.upcast());
        }
        for r in &rows {
            group.add(r);
        }
        self.w.try_button.set_visible(!fields.is_empty());
        *self.field_rows.borrow_mut() = rows;
    }

    /// "Try Form": the same form the agent would show; nothing is sent and no counters or variables change.
    fn try_form(&self, anchor: &gtk::Button) {
        let session = {
            let lib = self.ctx.library.borrow();
            self.model.borrow().trial_form(&lib)
        };
        if let Some(session) = session {
            trial_dialog(session).present(Some(anchor));
        }
    }
}

impl Drop for SnippetEditor {
    fn drop(&mut self) {
        if let Some(id) = self.dark_handler.take() {
            adw::StyleManager::default().disconnect(id);
        }
    }
}

fn help_popover() -> gtk::Popover {
    let content = gtk::Box::new(gtk::Orientation::Vertical, spacing::STANDARD);
    content.set_margin_start(spacing::STANDARD);
    content.set_margin_end(spacing::STANDARD);
    content.set_margin_top(spacing::STANDARD);
    content.set_margin_bottom(spacing::STANDARD);
    let heading = gtk::Label::new(Some("Template syntax"));
    heading.add_css_class("title-4");
    heading.set_xalign(0.0);
    content.append(&heading);
    for (group, rows) in HELP {
        let section = gtk::Box::new(gtk::Orientation::Vertical, spacing::SMALL);
        let h = gtk::Label::new(Some(group));
        h.add_css_class("heading");
        h.set_xalign(0.0);
        section.append(&h);
        for (syntax, meaning) in *rows {
            let s = gtk::Label::new(Some(syntax));
            s.add_css_class("monospace");
            s.set_xalign(0.0);
            s.set_selectable(true);
            s.set_wrap(true);
            let m = gtk::Label::new(Some(meaning));
            m.add_css_class("dim-label");
            m.set_xalign(0.0);
            m.set_wrap(true);
            section.append(&s);
            section.append(&m);
        }
        content.append(&section);
    }
    content.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    let example = gtk::Label::new(Some(
        "Hi {var:first_name|there},\nInvoice INV-{date:yyyy}-{counter:invoice|4} is due {date:d MMM|+14d}.\n{cursor}\n{snippet:/sig}",
    ));
    example.add_css_class("code-block");
    example.set_xalign(0.0);
    example.set_selectable(true);
    example.set_wrap(true);
    content.append(&example);
    let note = gtk::Label::new(Some(
        "If anything fails (a missing variable, an empty clipboard), nothing is typed and your shortcut stays as it was.",
    ));
    note.add_css_class("dim-label");
    note.set_xalign(0.0);
    note.set_wrap(true);
    content.append(&note);
    let scroll = gtk::ScrolledWindow::builder()
        .child(&content)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_width(440)
        .min_content_height(480)
        .build();
    gtk::Popover::builder().child(&scroll).build()
}

/// The trial form: fields rebuilt whenever visibility changes, a live preview below. Nothing leaves the app.
pub fn trial_dialog(session: FormSession) -> adw::Dialog {
    let session = Rc::new(RefCell::new(session));
    let fields_group = adw::PreferencesGroup::builder().title("Fields").build();
    let notes_group = adw::PreferencesGroup::new();
    let preview = gtk::Label::new(None);
    preview.add_css_class("preview-output");
    preview.set_xalign(0.0);
    preview.set_wrap(true);
    preview.set_wrap_mode(gtk::pango::WrapMode::WordChar);
    preview.set_selectable(true);
    let preview_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    preview_box.add_css_class("inset-surface");
    preview_box.append(&preview);
    let preview_group = adw::PreferencesGroup::builder()
        .title("Preview")
        .description(
            "Try Form never types or sends anything, and counters and variables don't change.",
        )
        .build();
    preview_group.add(&preview_box);
    let page = adw::PreferencesPage::new();
    {
        let s = session.borrow();
        for note in &s.notes {
            notes_group.add(&style::feedback(note, Tone::Information));
        }
        notes_group.set_visible(!s.notes.is_empty());
    }
    page.add(&notes_group);
    page.add(&fields_group);
    page.add(&preview_group);
    let title = session.borrow().title.clone();
    let header = adw::HeaderBar::new();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&page));
    let dialog = adw::Dialog::builder()
        .title(format!("Try Form: {}", title))
        .content_width(480)
        .content_height(560)
        .child(&toolbar)
        .build();

    type Rebuild = Rc<RefCell<Option<Box<dyn Fn()>>>>;
    let rows: Rc<RefCell<Vec<gtk::Widget>>> = Rc::default();
    let shown: Rc<RefCell<Vec<String>>> = Rc::default();
    let rebuild: Rebuild = Rc::default();
    let update_preview = {
        let session = session.clone();
        let preview = preview.clone();
        move || {
            let s = session.borrow();
            match s.preview(&|| None, Utc::now()) {
                Ok(out) => preview.set_text(&visible(&with_cursor(&out))),
                Err(e) => preview.set_text(&e.message),
            }
        }
    };
    let update_preview = Rc::new(update_preview);
    let after_change = {
        let session = session.clone();
        let shown = shown.clone();
        let rebuild = rebuild.clone();
        let update_preview = update_preview.clone();
        Rc::new(move || {
            let names: Vec<String> = session
                .borrow()
                .visible_fields()
                .into_iter()
                .map(|f| f.name)
                .collect();
            if *shown.borrow() != names {
                // Deferred: the change came from a row that the rebuild removes.
                let rebuild = rebuild.clone();
                glib::idle_add_local_once(move || {
                    if let Some(r) = rebuild.borrow().as_ref() {
                        r();
                    }
                });
            }
            update_preview();
        })
    };
    {
        let session = session.clone();
        let group = fields_group.clone();
        let after_change = after_change.clone();
        let shown = shown.clone();
        let rows = rows.clone();
        *rebuild.borrow_mut() = Some(Box::new(move || {
            for r in rows.borrow_mut().drain(..) {
                group.remove(&r);
            }
            let fields = session.borrow().visible_fields();
            *shown.borrow_mut() = fields.iter().map(|f| f.name.clone()).collect();
            for f in fields {
                let row = field_row(&session, &f, after_change.clone());
                group.add(&row);
                rows.borrow_mut().push(row);
            }
        }));
    }
    if let Some(r) = rebuild.borrow().as_ref() {
        r();
    }
    update_preview();
    dialog
}

fn text_value(session: &FormSession, name: &str) -> String {
    match session.value(name) {
        Some(TemplateFieldValue::Text(t)) => t.clone(),
        _ => String::new(),
    }
}

/// One control per field kind.
fn field_row(
    session: &Rc<RefCell<FormSession>>,
    f: &TemplateField,
    changed: Rc<dyn Fn()>,
) -> gtk::Widget {
    let required = session.borrow().is_required(f);
    let label = f.label.clone().unwrap_or_else(|| f.name.clone());
    let title = if required {
        format!("{label} *")
    } else {
        label.clone()
    };
    let name = f.name.clone();
    let set = {
        let session = session.clone();
        move |v: Option<TemplateFieldValue>| {
            session.borrow_mut().set(&name, v);
            changed();
        }
    };
    let widget: gtk::Widget = match f.kind {
        FieldKind::Text | FieldKind::Number | FieldKind::Date | FieldKind::Time => {
            let row = adw::EntryRow::builder()
                .title(glib::markup_escape_text(&title))
                .text(text_value(&session.borrow(), &f.name))
                .build();
            row.connect_changed(move |e| {
                let t = e.text().to_string();
                set((!t.is_empty()).then_some(TemplateFieldValue::Text(t)));
            });
            row.upcast()
        }
        FieldKind::Multiline => {
            let view = gtk::TextView::builder()
                .wrap_mode(gtk::WrapMode::WordChar)
                .top_margin(6)
                .bottom_margin(6)
                .left_margin(8)
                .right_margin(8)
                .height_request(72)
                .build();
            view.buffer()
                .set_text(&text_value(&session.borrow(), &f.name));
            view.buffer().connect_changed(move |b| {
                let (s, e) = b.bounds();
                let t = b.text(&s, &e, false).to_string();
                set((!t.is_empty()).then_some(TemplateFieldValue::Text(t)));
            });
            let frame = gtk::Frame::new(None);
            frame.set_child(Some(&view));
            let row = adw::ActionRow::builder()
                .title(glib::markup_escape_text(&title))
                .build();
            let column = gtk::Box::new(gtk::Orientation::Vertical, spacing::SMALL);
            column.set_margin_top(spacing::SMALL);
            column.set_margin_bottom(spacing::SMALL);
            column.set_margin_start(spacing::MEDIUM);
            column.set_margin_end(spacing::MEDIUM);
            let l = gtk::Label::new(Some(&title));
            l.set_xalign(0.0);
            column.append(&l);
            column.append(&frame);
            row.set_child(Some(&column));
            view.update_property(&[gtk::accessible::Property::Label(&label)]);
            row.upcast()
        }
        FieldKind::Select | FieldKind::Radio => {
            let mut options = vec![String::new()];
            options.extend(f.options.iter().cloned());
            let refs: Vec<&str> = options.iter().map(String::as_str).collect();
            let row = adw::ComboRow::builder()
                .title(glib::markup_escape_text(&title))
                .model(&gtk::StringList::new(&refs))
                .build();
            let current = text_value(&session.borrow(), &f.name);
            row.set_selected(options.iter().position(|o| *o == current).unwrap_or(0) as u32);
            row.connect_selected_notify(move |r| {
                let t = options
                    .get(r.selected() as usize)
                    .cloned()
                    .unwrap_or_default();
                set((!t.is_empty()).then_some(TemplateFieldValue::Text(t)));
            });
            row.upcast()
        }
        FieldKind::Checkbox => {
            let on = matches!(
                session.borrow().value(&f.name),
                Some(TemplateFieldValue::Bool(true))
            );
            let row = adw::SwitchRow::builder()
                .title(glib::markup_escape_text(&title))
                .active(on)
                .build();
            row.connect_active_notify(move |r| set(Some(TemplateFieldValue::Bool(r.is_active()))));
            row.upcast()
        }
        FieldKind::Multiselect => {
            let chosen: Vec<String> = match session.borrow().value(&f.name) {
                Some(TemplateFieldValue::List(l)) => l.clone(),
                _ => Vec::new(),
            };
            let row = adw::ExpanderRow::builder()
                .title(glib::markup_escape_text(&title))
                .expanded(true)
                .build();
            let state = Rc::new(RefCell::new(chosen.clone()));
            let set = Rc::new(set);
            for option in &f.options {
                let check = gtk::CheckButton::new();
                check.set_active(chosen.contains(option));
                let sub = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(option))
                    .activatable_widget(&check)
                    .build();
                sub.add_prefix(&check);
                let (state, set, option, options) = (
                    state.clone(),
                    set.clone(),
                    option.clone(),
                    f.options.clone(),
                );
                check.connect_toggled(move |c| {
                    let mut s = state.borrow_mut();
                    s.retain(|o| *o != option);
                    if c.is_active() {
                        s.push(option.clone());
                    }
                    // Source order, as the form does.
                    let ordered: Vec<String> =
                        options.iter().filter(|o| s.contains(o)).cloned().collect();
                    *s = ordered.clone();
                    drop(s);
                    set(Some(TemplateFieldValue::List(ordered)));
                });
                row.add_row(&sub);
            }
            row.upcast()
        }
    };
    if let Some(help) = &f.help {
        widget.set_tooltip_text(Some(help));
    }
    widget.update_property(&[
        gtk::accessible::Property::Label(&label),
        gtk::accessible::Property::Required(required),
    ]);
    widget
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;
    use keyloom_templates::TemplateCompiler;

    #[test]
    fn every_insert_token_compiles() {
        // {value:x} must refer to a declared field, so field references compile next to the fields they name.
        let fields =
            "{field:name}{field:a}{field:b}{number:qty}{number:price}{multiselect:items|A|B}";
        for (_, items) in INSERT_GROUPS.iter().chain(INSERT_SUBMENUS) {
            for (label, token) in *items {
                if token.is_empty() {
                    continue;
                }
                let source = if token.contains("{value:") {
                    format!("{fields}{token}")
                } else {
                    token.to_string()
                };
                assert!(
                    TemplateCompiler::compile(&source).is_ok(),
                    "{label}: {token} doesn't compile"
                );
            }
        }
    }

    #[test]
    fn titles_fall_back_to_shortcut_then_placeholder() {
        assert_eq!(title("  Sig ", ";sig"), "Sig");
        assert_eq!(title(" ", ";sig"), ";sig");
        assert_eq!(title("", ""), "New Snippet");
    }

    #[test]
    fn relative_dates() {
        let now = Utc::now();
        assert_eq!(last_modified_text(now, now), "now");
        assert_eq!(
            last_modified_text(now - Duration::minutes(2), now),
            "2 min. ago"
        );
        assert_eq!(
            last_modified_text(now - Duration::hours(3), now),
            "3 hr. ago"
        );
        assert_eq!(
            last_modified_text(now - Duration::hours(30), now),
            "yesterday"
        );
        assert_eq!(
            last_modified_text(now - Duration::days(5), now),
            "5 days ago"
        );
    }

    #[test]
    fn previews_show_invisible_characters_and_cursor() {
        assert_eq!(visible("a\nb "), "a⏎\nb␣");
        let out = TemplateOutput {
            text: "Hello world".into(),
            cursor_from_end: Some(5),
        };
        assert_eq!(with_cursor(&out), "Hello ‸world");
    }

    #[test]
    fn utf16_offsets_map_to_characters() {
        // "😀" is two UTF-16 units and one character.
        let map = utf16_to_char_offsets("a😀{x}");
        assert_eq!(map, vec![0, 1, 1, 2, 3, 4, 5]);
    }

    #[test]
    fn save_status_texts() {
        assert_eq!(save_status(true, true).0, "New snippet, not saved yet");
        assert_eq!(save_status(false, true).0, "Unsaved changes");
        assert_eq!(save_status(false, false).0, "Saved");
    }
}
