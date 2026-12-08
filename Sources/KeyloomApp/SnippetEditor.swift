import AppKit
import KeyloomAppModel
import KeyloomCore
import KeyloomTemplates
import SwiftUI

struct SnippetEditor: View {
    @Bindable var editor: EditorModel
    let library: SnippetLibrary
    let onDelete: () -> Void
    @State private var textController = TemplateTextController()
    @State private var showHelp = false
    @State private var trial: FormSession?

    var body: some View {
        let conflict = editor.conflictMessage(among: library.snippets)
        Form {
            Section {
                TextField("Shortcut", text: $editor.draft.shortcut, prompt: Text(";sig"))
                    .font(.body.monospaced())
                Picker("Expands", selection: $editor.draft.trigger) {
                    Text("Immediately when typed").tag(Trigger.immediate)
                    Text("After a space or punctuation").tag(Trigger.delimiter)
                }
                Toggle("Enabled", isOn: $editor.draft.enabled)
            } footer: {
                if let message = conflict ?? shortcutProblem {
                    Label(message, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange).font(.callout)
                }
            }

            Section("Snippet") {
                TextField("Name", text: $editor.draft.name, prompt: Text("Email signature"))
                Picker("Folder", selection: $editor.draft.folderID) {
                    Text("None").tag(UUID?.none)
                    ForEach(library.folders) { Text($0.name).tag(UUID?.some($0.id)) }
                }
                TextField("Description", text: optional(\.description), prompt: Text("Optional"), axis: .vertical)
                    .lineLimit(1...3)
            }

            Section {
                Picker("Type", selection: $editor.draft.isTemplate) {
                    Text("Plain text").tag(false)
                    Text("Dynamic template").tag(true)
                }
                .pickerStyle(.segmented)
                if editor.draft.isTemplate {
                    TemplateTextView(text: $editor.draft.content, controller: textController, label: "Template text")
                        .frame(minHeight: 140)
                    HStack {
                        insertMenu
                        Button { showHelp = true } label: { Label("Template Help", systemImage: "questionmark.circle") }
                            .popover(isPresented: $showHelp) { TemplateHelp().frame(width: 420, height: 460) }
                        Spacer()
                        counter
                    }
                } else {
                    // Not TextEditor: it follows the system smart quotes/dashes setting, which would change what expands.
                    TemplateTextView(text: $editor.draft.content, controller: textController, label: "Expansion text",
                                     highlights: false)
                        .frame(minHeight: 140)
                    HStack { Spacer(); counter }
                }
            } header: {
                Text("Expansion")
            } footer: {
                if let error = editor.templateError {
                    Label(error, systemImage: "xmark.octagon.fill").foregroundStyle(.red).font(.callout)
                } else if !editor.missingReferences(among: library.snippets).isEmpty {
                    Label("Not found yet: \(editor.missingReferences(among: library.snippets).joined(separator: ", ")). Expansion fails until they exist.",
                          systemImage: "exclamationmark.triangle").foregroundStyle(.orange).font(.callout)
                }
            }

            fieldsSection
            previewSection

            if let problem = editor.validationMessage, editor.templateError == nil, conflict == nil, shortcutProblem == nil, editor.isDirty {
                Section { Label(problem, systemImage: "info.circle").foregroundStyle(.secondary) }
            }
            if let error = editor.saveError {
                Section { Label(error, systemImage: "xmark.octagon.fill").foregroundStyle(.red) }
            }
        }
        .formStyle(.grouped)
        .toolbar {
            ToolbarItemGroup {
                if editor.isDirty { Button("Revert") { editor.revert(from: library) } }
                Button("Save") { editor.save(in: library) }
                    .keyboardShortcut("s", modifiers: .command)
                    .disabled(!editor.canSave(among: library.snippets))
                Button(role: .destructive, action: onDelete) { Label("Delete", systemImage: "trash") }
                    .help(editor.isNew ? "Discard this new snippet" : "Delete snippet")
            }
        }
        .navigationTitle(editor.isNew ? "New Snippet" : editor.draft.shortcut)
        .onChange(of: editor.draft.content) { _, _ in trial = nil } // the form is rebuilt from the edited template on demand
        .onChange(of: editor.draft.id) { _, _ in trial = nil }
    }

    private var counter: some View {
        Text("\(editor.draft.content.count) / \(SnippetRules.maxContentLength)")
            .font(.caption).foregroundStyle(.secondary).monospacedDigit()
    }

    /// Fields detected by the compiler, and "Try form" with sample input (nothing is sent, nothing is changed).
    @ViewBuilder private var fieldsSection: some View {
        let fields = editor.fields
        if !fields.isEmpty {
            Section {
                ForEach(fields, id: \.name) { f in
                    LabeledContent {
                        Text(f.kind.rawValue + (f.required ? ", required" : f.requiredIf != nil ? ", conditionally required" : "")
                             + (f.visibleIf != nil ? ", conditional" : ""))
                            .foregroundStyle(.secondary)
                    } label: {
                        Text(f.label ?? f.name)
                        Text(f.name).font(.caption.monospaced())
                    }
                }
            } header: {
                HStack {
                    Text("Form fields")
                    Spacer()
                    Button(trial == nil ? "Try Form" : "Close Form") {
                        trial = trial == nil ? editor.trialForm(in: library) : nil
                    }
                    .controlSize(.small)
                }
            } footer: {
                Text("When you type the shortcut, Keyloom asks for these values before inserting.").font(.caption).foregroundStyle(.secondary)
            }
            if let trial {
                Section("Try form (sample input; nothing is typed, counters and variables are unchanged)") {
                    FormView(session: trial).frame(minHeight: 260)
                }
            }
        }
    }

    @ViewBuilder private var previewSection: some View {
        if let preview = editor.plainPreview {
            Section("Preview") {
                LabeledContent("You type", value: visible(preview.typed))
                LabeledContent("Keyloom erases", value: "\(preview.backspaces) character\(preview.backspaces == 1 ? "" : "s")")
                LabeledContent("Then types") {
                    Text(visible(preview.inserted)).font(.body.monospaced()).lineLimit(4).multilineTextAlignment(.trailing)
                }
            }
        } else if let result = editor.templatePreview(in: library, clipboard: currentClipboardText) {
            Section {
                switch result {
                case .success(let out):
                    Text(visible(withCursor(out))).font(.body.monospaced()).textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                case .failure(let error):
                    Label(error.message, systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
                }
            } header: {
                HStack {
                    Text("Preview")
                    Spacer()
                    Toggle("Live values", isOn: $editor.livePreview)
                        .toggleStyle(.switch).controlSize(.mini)
                        .help("Off: sample clipboard and fixed choices. On: reads the clipboard now. Counters are never changed by previews.")
                }
            } footer: {
                Text(editor.livePreview ? "Uses your current clipboard." : "Sample values: the clipboard isn't read; random picks the first choice.")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
    }

    private var insertMenu: some View {
        Menu {
            Button("Date") { textController.insert("{date}") }
            Button("Date (yyyy-MM-dd)") { textController.insert("{date:yyyy-MM-dd}") }
            Button("Date in a week") { textController.insert("{date:+7d}") }
            Button("Time") { textController.insert("{time:HH:mm}") }
            Divider()
            Button("Clipboard") { textController.insert("{clipboard}") }
            Button("Cursor position") { textController.insert("{cursor}") }
            Button("Variable…") { textController.insert("{var:name|default}") }
            Button("Counter…") { textController.insert("{counter:name|4}") }
            Button("UUID") { textController.insert("{uuid}") }
            Button("Random choice…") { textController.insert("{random:Hi|Hello|Hey}") }
            Divider()
            Menu("Form field") {
                Button("Text") { textController.insert("{field:name|label=Name|required}") }
                Button("Multi-line text") { textController.insert("{textarea:notes|label=Notes}") }
                Button("Number") { textController.insert("{number:qty|1|label=Quantity}") }
                Button("Pop-up menu") { textController.insert("{select:choice|A|B|C|label=Choice}") }
                Button("Radio buttons") { textController.insert("{radio:choice|Yes|No|label=Choice}") }
                Button("Checkbox") { textController.insert("{checkbox:flag|label=Include this}") }
                Button("Multiple choice") { textController.insert("{multiselect:items|A|B|C|label=Items}") }
                Button("Date") { textController.insert("{datefield:day|label=Date}") }
                Button("Time") { textController.insert("{timefield:at|label=Time}") }
                Divider()
                Button("Value of a field") { textController.insert("{value:name}") }
            }
            Menu("Logic") {
                Button("If… then… else") { textController.insert("{if:{eq:{value:name}|text}|then|else}") }
                Button("Not empty") { textController.insert("{if:{not:{empty:{value:name}}}|then}") }
                Button("And / Or") { textController.insert("{and:{value:a}|{value:b}}") }
                Button("Greater than") { textController.insert("{gt:{value:qty}|10}") }
                Button("Contains") { textController.insert("{contains:{value:items}|A}") }
                Divider()
                Button("For each line or item") { textController.insert("{each:{value:items}|- {item}|\n}") }
            }
            Menu("Calculation") {
                Button("Add") { textController.insert("{add:{value:a}|{value:b}}") }
                Button("Subtract") { textController.insert("{sub:{value:a}|{value:b}}") }
                Button("Multiply") { textController.insert("{mul:{value:qty}|{value:price}}") }
                Button("Divide") { textController.insert("{div:{value:a}|{value:b}}") }
                Button("Round") { textController.insert("{round:{value:a}|2}") }
                Button("Min / Max") { textController.insert("{max:{value:a}|{value:b}}") }
            }
            Divider()
            Button("Uppercase…") { textController.insert("{upper:text}") }
            Button("Lowercase…") { textController.insert("{lower:text}") }
            Button("Title case…") { textController.insert("{title:text}") }
            Button("Trim…") { textController.insert("{trim:text}") }
            Divider()
            Menu("Other snippet") {
                ForEach(library.snippets.filter { $0.id != editor.draft.id }, id: \.id) { s in
                    Button(s.shortcut) { textController.insert("{snippet:\(s.shortcut)}") }
                }
            }
        } label: {
            Label("Insert", systemImage: "plus.square.on.square")
        }
        .fixedSize()
    }

    private var shortcutProblem: String? {
        editor.draft.shortcut.isEmpty ? nil : SnippetRules.shortcutProblem(editor.draft.shortcut)
    }

    private func optional(_ key: WritableKeyPath<Snippet, String?>) -> Binding<String> {
        Binding(get: { editor.draft[keyPath: key] ?? "" }, set: { editor.draft[keyPath: key] = $0.isEmpty ? nil : $0 })
    }

    private func withCursor(_ out: TemplateOutput) -> String {
        guard let back = out.cursorFromEnd else { return out.text }
        var chars = Array(out.text)
        chars.insert("‸", at: chars.count - back)
        return String(chars)
    }

    /// Makes newlines and a trailing space visible in previews.
    private func visible(_ s: String) -> String {
        var t = s.replacingOccurrences(of: "\n", with: "⏎\n")
        if t.hasSuffix(" ") { t.removeLast(); t += "␣" }
        return t
    }
}

/// Lets the Insert menu put text at the caret of the template editor.
@MainActor
final class TemplateTextController {
    weak var textView: NSTextView?

    func insert(_ text: String) {
        guard let textView else { return }
        textView.window?.makeFirstResponder(textView)
        textView.insertText(text, replacementRange: textView.selectedRange())
    }
}

/// Monospaced text view with syntax colouring from the engine's own lexer (TemplateSyntax), so highlighting can't
/// disagree with what the parser accepts. Plain AppKit; no third-party editor.
/// Every automatic substitution is off, so code, JSON, URLs and templates are stored exactly as typed.
struct TemplateTextView: NSViewRepresentable {
    @Binding var text: String
    let controller: TemplateTextController
    let label: String
    var highlights = true

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        let view = scroll.documentView as! NSTextView
        view.font = .monospacedSystemFont(ofSize: NSFont.systemFontSize, weight: .regular)
        view.isRichText = false
        view.allowsUndo = true
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.isAutomaticDashSubstitutionEnabled = false
        view.isAutomaticTextReplacementEnabled = false
        view.isAutomaticSpellingCorrectionEnabled = false
        view.isAutomaticLinkDetectionEnabled = false
        view.isAutomaticDataDetectionEnabled = false
        view.isAutomaticTextCompletionEnabled = false
        view.smartInsertDeleteEnabled = false // would add or remove spaces around pasted words
        view.setAccessibilityLabel(label) // a SwiftUI label on the representable doesn't reach the NSTextView
        view.delegate = context.coordinator
        view.string = text
        controller.textView = view
        context.coordinator.highlight(view)
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let view = scroll.documentView as? NSTextView, view.string != text else { return }
        view.string = text
        context.coordinator.highlight(view)
    }

    func makeCoordinator() -> Coordinator { Coordinator(text: $text, highlights: highlights) }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var text: Binding<String>
        let highlights: Bool
        init(text: Binding<String>, highlights: Bool) { self.text = text; self.highlights = highlights }

        func textDidChange(_ notification: Notification) {
            guard let view = notification.object as? NSTextView else { return }
            text.wrappedValue = view.string
            highlight(view)
        }

        func highlight(_ view: NSTextView) {
            guard highlights, let storage = view.textStorage else { return }
            let full = NSRange(location: 0, length: storage.length)
            storage.beginEditing()
            storage.setAttributes([.font: view.font as Any, .foregroundColor: NSColor.textColor], range: full)
            for span in TemplateSyntax.spans(view.string) where NSMaxRange(NSRange(location: span.location, length: span.length)) <= storage.length {
                let color: NSColor
                switch span.kind {
                case .name: color = .systemPurple
                case .brace, .separator: color = .systemBlue
                case .escape: color = .secondaryLabelColor
                }
                storage.addAttribute(.foregroundColor, value: color, range: NSRange(location: span.location, length: span.length))
            }
            storage.endEditing()
        }
    }
}

/// In-app reference, condensed from docs/user-guide/templates.md.
struct TemplateHelp: View {
    private let rows: [(String, String)] = [
        ("{date}  {date:yyyy-MM-dd}", "Today; custom format (ICU pattern) or iso"),
        ("{date:+7d}  {date:d MMM|-1M}", "Offsets: y M w d h m; combine like +1y-2d"),
        ("{time:HH:mm||UTC}", "Time, with an optional time zone"),
        ("{clipboard}  {clipboard:fallback}", "Clipboard text, read only at expansion"),
        ("{cursor}", "Caret position after expansion (once)"),
        ("{var:name|Guest}", "Variable from Settings → Templates, with default"),
        ("{counter:invoice|4}", "Next number of a persistent counter, zero-padded"),
        ("{random:Hi|Hello}", "One choice at random"),
        ("{upper:…} {lower:…} {title:…} {trim:…}", "Transform text, including nested expressions"),
        ("{snippet:/sig}", "Another snippet's text (templates are evaluated)"),
        ("{uuid}", "A new UUID"),
        ("{field:name|label=Name|required}", "Asks in a form; also textarea, number, select, radio, checkbox, multiselect, datefield, timefield"),
        ("{value:name}", "A form field's value again"),
        ("{if:{eq:{value:x}|A}|then|else}", "Conditionals: eq neq gt gte lt lte contains empty and or not"),
        ("{add:…} {sub:…} {mul:…} {div:…} {round:…|2}", "Calculations"),
        ("{each:{value:items}|- {item}|⏎}", "Repeat for each line or chosen item"),
        ("\\{  \\}  \\|  \\\\", "Literal brace, pipe or backslash"),
    ]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                Text("Template syntax").font(.headline)
                ForEach(rows, id: \.0) { row in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(row.0).font(.body.monospaced()).textSelection(.enabled)
                        Text(row.1).font(.caption).foregroundStyle(.secondary)
                    }
                }
                Divider()
                Text("Example").font(.headline)
                Text("Hi {var:first_name|there},\nInvoice INV-{date:yyyy}-{counter:invoice|4} is due {date:d MMM|+14d}.\n{cursor}\n{snippet:/sig}")
                    .font(.callout.monospaced()).textSelection(.enabled)
                Text("If anything fails (a missing variable, an empty clipboard), nothing is typed and your shortcut stays as it was.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            .padding()
        }
    }
}

/// Menu-command hooks published by the focused main window (nil = command disabled).
struct SnippetCommands {
    var newSnippet: () -> Void
    var save: (() -> Void)?
    var duplicate: (() -> Void)?
    var toggleEnabled: (() -> Void)?
    var delete: (() -> Void)?
    var find: () -> Void
    var newFolder: () -> Void
}

private struct SnippetCommandsKey: FocusedValueKey { typealias Value = SnippetCommands }

extension FocusedValues {
    var snippetCommands: SnippetCommands? {
        get { self[SnippetCommandsKey.self] }
        set { self[SnippetCommandsKey.self] = newValue }
    }
}
