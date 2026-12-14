import AppKit
import KeyloomAppModel
import KeyloomTemplates
import SwiftUI

/// The agent's form panel: its own grouped Form around `FormSections`, with Cancel/Insert in an action bar.
/// All state and rules live in FormSession; this view only binds to it.
struct FormView: View {
    @Bindable var session: FormSession
    var onSubmit: () -> Void = {}
    var onCancel: () -> Void = {}

    /// The snippet's title, or its shortcut when it has none.
    static func headerTitle(title: String, shortcut: String) -> String { title.isEmpty ? shortcut : title }

    var body: some View {
        Form { FormSections(session: session, autofocus: !session.isTrial) }
            .formStyle(.grouped)
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if !session.isTrial, session.phase == .editing || session.phase == .submitting {
                    VStack(spacing: 0) {
                        if let message = session.message {
                            ScrollView {
                                InlineFeedback(message, tone: .warning)
                                    .frame(maxWidth: .infinity, alignment: .leading)
                            }
                            .frame(maxHeight: 64)
                            .padding(.horizontal, DesignSpacing.large)
                            .padding(.vertical, DesignSpacing.small)
                            .background(DesignColor.window)
                        }
                        ActionBar {
                            if session.phase == .submitting { ProgressView().controlSize(.small).accessibilityLabel("Inserting") }
                        } trailing: {
                            Button("Cancel", role: .cancel, action: onCancel).buttonStyle(.bordered).keyboardShortcut(.cancelAction)
                            Button("Insert", action: onSubmit)
                                .prominentButton(enabled: session.phase != .submitting)
                                .keyboardShortcut(.defaultAction)
                        }
                    }
                }
            }
    }
}

/// The form's fields and preview as bare `Section`s, so they compose into any parent `Form`: the panel's own
/// (FormView) or the editor inspector's (Try form, a trial session) without nesting a Form and its scroll view.
struct FormSections: View {
    @Bindable var session: FormSession
    /// Panel only: the editor's trial form must not take focus from the editor.
    var autofocus: Bool
    @FocusState private var focusedField: String?
    @State private var previewExpanded = true
    @State private var didAutofocus = false

    static let trialFooter = "Sample input. Nothing is typed; counters and variables stay unchanged."

    static func initialTextField(in visibleFields: [TemplateField]) -> String? {
        visibleFields.first { $0.kind == .text || $0.kind == .number || $0.kind == .multiline }?.name
    }

    var body: some View {
        Section {
            ForEach(Array(session.notes.enumerated()), id: \.offset) { InlineFeedback($0.element, tone: .information) }
            ForEach(session.visibleFields, id: \.name) { field in
                FieldRow(session: session, field: field, focus: $focusedField)
            }
        } header: {
            if session.isTrial {
                Text("Try form")
            } else {
                SectionHeading(title: FormView.headerTitle(title: session.title, shortcut: session.shortcut)) {
                    if !session.title.isEmpty { ShortcutLabel(shortcut: session.shortcut) }
                }
            }
        }
        // Deferred one turn: onAppear runs before the panel is key. Focus the first visible text-entry control.
        // Guarded, so rows reappearing (scrolling, conditional fields) never move focus again.
        .onAppear {
            guard autofocus, !didAutofocus else { return }
            didAutofocus = true
            let first = Self.initialTextField(in: session.visibleFields)
            DispatchQueue.main.async { focusedField = first }
        }
        Section {
            DisclosureGroup(isExpanded: $previewExpanded) {
                switch session.preview(clipboard: currentClipboardText) {
                case .success(let out):
                    Text(out.text).font(.body.monospaced()).textSelection(.enabled).lineLimit(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityLabel("Preview: \(out.text)")
                case .failure(let error):
                    InlineFeedback(error.message, tone: .warning)
                }
            } label: {
                HStack {
                    Text("Preview").font(DesignType.sectionHeading)
                    Spacer(minLength: DesignSpacing.small)
                    PreviewValuesPicker(live: $session.liveValues)
                }
            }
        } footer: {
            if session.isTrial { Text(Self.trialFooter).font(DesignType.secondary).foregroundStyle(.secondary) }
        }
    }
}

/// "Example values / Live values" for template previews (editor and form panel). Live is the only mode that reads
/// the clipboard; counters are never changed by previews either way.
struct PreviewValuesPicker: View {
    @Binding var live: Bool

    var body: some View {
        Picker("Values", selection: $live) {
            Text("Example values").tag(false)
            Text("Live values").tag(true)
        }
        .pickerStyle(.menu)
        .labelsHidden()
        .fixedSize()
        .help("Example values: a sample clipboard and fixed choices. Live values: reads your clipboard now. Counters are never changed by previews.")
    }
}

private struct FieldRow: View {
    let session: FormSession
    let field: TemplateField
    var focus: FocusState<String?>.Binding

    var body: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.extraSmall) {
            control
                .accessibilityLabel(field.label ?? field.name) // the visible " *" would be read as "star"
                .accessibilityHint(session.isRequired(field) ? "Required" : "")
            if let help = field.help { Text(help).font(DesignType.secondary).foregroundStyle(DesignColor.secondary) }
            if let error = session.error(for: field.name) { InlineFeedback(error, tone: .error) }
        }
    }

    private var label: String { (field.label ?? field.name) + (session.isRequired(field) ? " *" : "") }

    @ViewBuilder private var control: some View {
        switch field.kind {
        case .text, .number:
            TextField(label, text: text, prompt: field.placeholder.map { Text($0) })
                .focused(focus, equals: field.name)
        case .multiline:
            LabeledContent(label) {
                TextField(label, text: text, prompt: field.placeholder.map { Text($0) }, axis: .vertical)
                    .lineLimit(3...8).labelsHidden()
                    .focused(focus, equals: field.name)
            }
        case .select:
            Picker(label, selection: text) {
                if !session.isRequired(field) { Text("None").tag("") }
                ForEach(field.options, id: \.self) { Text($0).tag($0) }
            }
        case .radio:
            Picker(label, selection: text) {
                ForEach(field.options, id: \.self) { Text($0).tag($0) }
            }
            .pickerStyle(.radioGroup)
        case .checkbox:
            Toggle(label, isOn: Binding(get: { session.value(field.name) == .bool(true) },
                                        set: { session.set(field.name, .bool($0)) }))
        case .multiselect:
            LabeledContent(label) {
                VStack(alignment: .leading) {
                    ForEach(field.options, id: \.self) { option in
                        Toggle(option, isOn: Binding(get: { list.contains(option) }, set: { on in
                            // Keep option order, whatever order they were ticked in.
                            let chosen = Set(list).symmetricDifference(list.contains(option) == on ? [] : [option])
                            session.set(field.name, .list(field.options.filter(chosen.contains)))
                        }))
                    }
                }
            }
        case .date, .time:
            DateFieldRow(label: label, field: field, session: session)
        }
    }

    private var text: Binding<String> {
        Binding(get: { if case .text(let s)? = session.value(field.name) { return s } else { return "" } },
                set: { session.set(field.name, .text($0)) })
    }

    private var list: [String] { if case .list(let l)? = session.value(field.name) { return l } else { return [] } }
}

/// DatePicker ↔ `YYYY-MM-DD` / `HH:mm`. An empty optional value stays empty until the user sets one.
private struct DateFieldRow: View {
    let label: String
    let field: TemplateField
    let session: FormSession

    private var isDate: Bool { field.kind == .date }
    private var formatter: DateFormatter {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.calendar = Calendar(identifier: .gregorian)
        f.dateFormat = isDate ? "yyyy-MM-dd" : "HH:mm"
        return f
    }
    private var current: String? { if case .text(let s)? = session.value(field.name), !s.isEmpty { return s } else { return nil } }

    var body: some View {
        LabeledContent(label) {
            HStack {
                if let value = current, let date = formatter.date(from: value) {
                    DatePicker(label, selection: Binding(get: { date }, set: { session.set(field.name, .text(formatter.string(from: $0))) }),
                               displayedComponents: isDate ? .date : .hourAndMinute)
                        .labelsHidden()
                    if !session.isRequired(field) {
                        Button { session.set(field.name, .text("")) } label: {
                            Image(systemName: "xmark.circle")
                                .font(DesignType.body)
                        }
                        .buttonStyle(.borderless)
                        .foregroundStyle(.secondary)
                        .symbolRenderingMode(.monochrome)
                        .symbolVariant(.none)
                        .help("Clear")
                        .accessibilityLabel("Clear \(label)")
                    }
                } else {
                    Button(isDate ? "Set Date" : "Set Time") { session.set(field.name, .text(formatter.string(from: Date()))) }
                }
            }
        }
    }
}

/// Floating panel for agent form requests. Created per request and released when it closes.
@MainActor
final class FormPanelController: NSObject, NSWindowDelegate {
    static let shared = FormPanelController()
    private var panel: NSPanel?
    private var shownID: String?
    private let forms = AppModel.shared.forms

    func present(_ session: FormSession) {
        let old = panel
        panel = nil
        old?.close() // windowWillClose ignores it: it is no longer `panel`
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 480, height: 460),
                            styleMask: [.titled, .closable, .resizable, .utilityWindow], backing: .buffered, defer: false)
        panel.title = "Keyloom: \(session.shortcut)"
        panel.isReleasedWhenClosed = false
        panel.hidesOnDeactivate = false
        panel.level = .floating
        panel.delegate = self
        panel.contentViewController = NSHostingController(rootView: FormPanelContent(session: session, submit: { [weak self] in self?.submit() },
                                                                                     cancel: { [weak self] in self?.panel?.close() }))
        panel.center()
        self.panel = panel
        shownID = session.id
        NSApp.activate()
        panel.makeKeyAndOrderFront(nil)
    }

    /// Hide first so macOS hands focus back to the original app (the agent verifies it before typing).
    private func submit() {
        guard let session = forms.session, session.phase == .editing, let submittingPanel = panel,
              submittingPanel.isVisible, shownID == session.id else { return }
        if session.hasErrors { Task { await forms.submit(id: session.id) }; return } // shows the inline errors, nothing is sent
        submittingPanel.orderOut(nil)
        NSApp.hide(nil)
        Task {
            await forms.submit(id: session.id) // a replaced (stale) id is never sent
            guard panel === submittingPanel else { return }

            switch forms.session?.phase {
            case .inserted?, .cancelled?, nil: submittingPanel.close()
            default: NSApp.activate(); submittingPanel.makeKeyAndOrderFront(nil) // show the outcome
            }
        }
    }

    func windowWillClose(_ notification: Notification) {
        guard (notification.object as? NSPanel) === panel else { return } // an older panel replaced by present()
        panel = nil
        let id = shownID
        Task { if forms.session?.id == id { await forms.close() } } // cancels an open request and frees the values
    }
}

private struct FormPanelContent: View {
    let session: FormSession
    let submit: () -> Void
    let cancel: () -> Void
    @State private var copied = false

    var body: some View {
        switch session.phase {
        case .editing, .submitting:
            FormView(session: session, onSubmit: submit, onCancel: cancel).frame(minWidth: 420, minHeight: 320)
        case .contextLost(let text):
            outcome("Not typed", detail: "Nothing was typed: the app you were typing in couldn't be confirmed, or the result has several lines and the app is a terminal, where each line could run as a command. If the snippet uses a counter, a number may have been skipped (never repeated). You can copy the result and paste it yourself.",
                    symbol: "doc.on.clipboard") {
                ScrollView { Text(text).font(.body.monospaced()).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading) }
                    .frame(maxHeight: 180)
            } status: {
                if copied { InlineFeedback("Copied", tone: .success) }
            } buttons: {
                Button("Close", action: cancel).buttonStyle(.bordered).keyboardShortcut(.cancelAction)
                Button("Copy to Clipboard") { copyConcealed(text); copied = true }.prominentButton().keyboardShortcut(.defaultAction)
            }
        case .expired:
            outcome("This form has expired", detail: "Requests expire after two minutes, or when the expansion agent restarts. Type the shortcut again.",
                    symbol: "clock.badge.exclamationmark") { EmptyView() } buttons: { closeButton }
        case .failed(let message):
            outcome("Nothing was typed", detail: message, symbol: "exclamationmark.triangle") { EmptyView() } buttons: { closeButton }
        case .noReply: // no Copy: the agent may still type, and a copy could repeat a counter number
            outcome("No reply in time", detail: FormSession.noReplyMessage,
                    symbol: "questionmark.circle") { EmptyView() } buttons: { closeButton }
        case .inserted, .cancelled:
            Color.clear.frame(width: 1, height: 1)
        }
    }

    private var closeButton: some View {
        Button("Close", action: cancel).prominentButton().keyboardShortcut(.defaultAction)
    }

    private func outcome<Content: View, Status: View, Buttons: View>(
        _ title: String, detail: String, symbol: String, @ViewBuilder content: () -> Content,
        @ViewBuilder status: () -> Status = { EmptyView() }, @ViewBuilder buttons: () -> Buttons
    ) -> some View {
        ScrollView {
            VStack(alignment: .leading, spacing: DesignSpacing.medium) {
                Label {
                    Text(title).font(DesignType.sectionHeading)
                } icon: {
                    Image(systemName: symbol)
                        .font(DesignType.icon)
                        .foregroundStyle(.secondary)
                }
                .symbolRenderingMode(.monochrome)
                .symbolVariant(.none)
                .accessibilityAddTraits(.isHeader)
                Text(detail).font(DesignType.body).foregroundStyle(DesignColor.secondary).fixedSize(horizontal: false, vertical: true)
                content()
            }
            .padding(DesignSpacing.large)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .frame(minWidth: 420, minHeight: 320)
        .safeAreaInset(edge: .bottom, spacing: 0) { ActionBar { status() } trailing: { buttons() } }
        .onExitCommand(perform: cancel) // Esc closes the outcome too
    }
}

/// Written only on the user's click. Marked concealed so clipboard managers that honour nspasteboard.org skip it.
@MainActor
func copyConcealed(_ text: String) {
    let pb = NSPasteboard.general
    pb.clearContents()
    pb.setString(text, forType: .string)
    pb.setString("", forType: NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"))
}
