import AppKit
import KeyloomAppModel
import KeyloomTemplates
import SwiftUI

/// The interactive form, used for agent requests (in FormPanel) and for the editor's "Try form" (trial session).
/// All state and rules live in FormSession; this view only binds to it.
struct FormView: View {
    @Bindable var session: FormSession
    var onSubmit: () -> Void = {}
    var onCancel: () -> Void = {}

    var body: some View {
        Form {
            Section {
                ForEach(session.visibleFields, id: \.name) { field in
                    FieldRow(session: session, field: field)
                }
            } header: {
                if !session.isTrial { Text(session.title.isEmpty ? session.shortcut : session.title) }
            } footer: {
                if let message = session.message {
                    Label(message, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange).font(.callout)
                }
            }
            Section {
                switch session.preview(clipboard: currentClipboardText) {
                case .success(let out):
                    Text(out.text).font(.body.monospaced()).textSelection(.enabled).lineLimit(12)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .accessibilityLabel("Preview: \(out.text)")
                case .failure(let error):
                    Label(error.message, systemImage: "exclamationmark.triangle").foregroundStyle(.orange)
                }
            } header: {
                HStack {
                    Text("Preview")
                    Spacer()
                    Toggle("Live clipboard", isOn: $session.liveValues).toggleStyle(.switch).controlSize(.mini)
                        .help("Off: a sample clipboard is shown. On: reads your clipboard now. Counters are never changed by previews.")
                }
            }
        }
        .formStyle(.grouped)
        .safeAreaInset(edge: .bottom) {
            if !session.isTrial { buttons.padding([.horizontal, .bottom]) }
        }
    }

    @ViewBuilder private var buttons: some View {
        HStack {
            switch session.phase {
            case .editing, .submitting:
                if session.phase == .submitting { ProgressView().controlSize(.small).accessibilityLabel("Inserting") }
                Spacer()
                Button("Cancel", role: .cancel, action: onCancel).keyboardShortcut(.cancelAction)
                Button("Insert", action: onSubmit).keyboardShortcut(.defaultAction).disabled(session.phase == .submitting)
            default:
                EmptyView()
            }
        }
    }
}

private struct FieldRow: View {
    let session: FormSession
    let field: TemplateField

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            control
                .accessibilityHint(session.isRequired(field) ? "Required" : "") // VoiceOver reads " *" as "star"
            if let help = field.help { Text(help).font(.caption).foregroundStyle(.secondary) }
            if let error = session.error(for: field.name) {
                Label(error, systemImage: "exclamationmark.circle").font(.caption).foregroundStyle(.red)
            }
        }
    }

    private var label: String { (field.label ?? field.name) + (session.isRequired(field) ? " *" : "") }

    @ViewBuilder private var control: some View {
        switch field.kind {
        case .text, .number:
            TextField(label, text: text, prompt: field.placeholder.map { Text($0) })
        case .multiline:
            LabeledContent(label) {
                TextField(label, text: text, prompt: field.placeholder.map { Text($0) }, axis: .vertical)
                    .lineLimit(3...8).labelsHidden()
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
                        Button { session.set(field.name, .text("")) } label: { Image(systemName: "xmark.circle.fill") }
                            .buttonStyle(.borderless).help("Clear").accessibilityLabel("Clear \(label)")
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
        let panel = NSPanel(contentRect: NSRect(x: 0, y: 0, width: 460, height: 420),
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
        guard let session = forms.session else { return }
        if session.hasErrors { Task { await forms.submit(id: session.id) }; return } // shows the inline errors, nothing is sent
        panel?.orderOut(nil)
        NSApp.hide(nil)
        Task {
            await forms.submit(id: session.id) // a replaced (stale) id is never sent

            switch forms.session?.phase {
            case .inserted?, .cancelled?, nil: panel?.close()
            default: NSApp.activate(); panel?.makeKeyAndOrderFront(nil) // show the outcome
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
                HStack {
                    if copied { Label("Copied", systemImage: "checkmark").foregroundStyle(.secondary) }
                    Spacer()
                    Button("Close", action: cancel).keyboardShortcut(.cancelAction)
                    Button("Copy to Clipboard") { copyConcealed(text); copied = true }.keyboardShortcut(.defaultAction)
                }
            }
        case .expired:
            outcome("This form has expired", detail: "Requests expire after two minutes, or when the expansion agent restarts. Type the shortcut again.",
                    symbol: "clock.badge.exclamationmark") { closeButton }
        case .failed(let message):
            outcome("Nothing was typed", detail: message, symbol: "exclamationmark.triangle") { closeButton }
        case .noReply: // no Copy: the agent may still type, and a copy could repeat a counter number
            outcome("No reply in time", detail: FormSession.noReplyMessage,
                    symbol: "questionmark.circle") { closeButton }
        case .inserted, .cancelled:
            Color.clear.frame(width: 1, height: 1)
        }
    }

    private var closeButton: some View {
        HStack { Spacer(); Button("Close", action: cancel).keyboardShortcut(.defaultAction) }
    }

    private func outcome<Content: View>(_ title: String, detail: String, symbol: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            Label(title, systemImage: symbol).font(.headline)
            Text(detail).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            content()
        }
        .padding(20)
        .frame(width: 420)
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
