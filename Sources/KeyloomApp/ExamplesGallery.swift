import KeyloomAppModel
import KeyloomCore
import KeyloomTemplates
import SwiftUI

/// TemplateExamples as a gallery. "Add" creates a new, disabled snippet with the shortcut the user picks; nothing is
/// enabled automatically.
struct ExamplesGallery: View {
    let library: SnippetLibrary
    let folderID: UUID?
    let onAdded: (UUID) -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var selection: String?
    @State private var shortcut = ""
    @State private var error: String?

    private var example: TemplateExample? { TemplateExamples.all.first { $0.title == selection } }

    var body: some View {
        let problem = example == nil ? nil : shortcutProblem
        NavigationSplitView {
            List(selection: $selection) {
                ForEach(Dictionary(grouping: TemplateExamples.all, by: \.category).sorted { $0.key < $1.key }, id: \.key) { group in
                    Section(group.key) {
                        ForEach(group.value, id: \.title) { Text($0.title).tag($0.title) }
                    }
                }
            }
            .navigationSplitViewColumnWidth(220)
            .toolbar(removing: .sidebarToggle)
        } detail: {
            if let example {
                Form {
                    Section {
                        SectionHeading(example.title, description: "\(example.category) · \(example.shortcut) · \(ExampleSummary.text(for: example))")
                    }
                    Section("Template") {
                        Text(example.source).font(DesignType.template).textSelection(.enabled)
                            .padding(DesignSpacing.medium)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .containerSurface(DesignColor.inset)
                    }
                    Section("Sample preview") {
                        // Sample mode: fixed clipboard text and choices, counters only peeked; nothing is read or written.
                        switch TemplatePreview.evaluate(source: example.source, shortcut: example.shortcut, snippets: library.snippets,
                                                        variables: library.variables, peekCounter: library.peekCounter, mode: .sample) {
                        case .success(let out):
                            Text(out.text).font(DesignType.template).textSelection(.enabled).lineLimit(12)
                                .padding(DesignSpacing.medium)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .containerSurface(DesignColor.inset)
                                .accessibilityLabel("Preview: \(out.text)")
                        case .failure(let error):
                            InlineFeedback(error.message, tone: .warning)
                        }
                    }
                    Section {
                        TextField("Shortcut", text: $shortcut).font(DesignType.shortcut)
                        if let message = error ?? problem { InlineFeedback(message, tone: error != nil ? .error : .warning) }
                    } footer: {
                        Text("Added disabled: enable it in the editor when you're ready.")
                            .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
                    }
                }
                .formStyle(.grouped)
            } else {
                EmptyState(title: "Choose an example", symbol: "square.grid.2x2") { EmptyView() }
                    .symbolRenderingMode(.monochrome)
                    .symbolVariant(.none)
            }
        }
        .frame(width: 800, height: 560)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction) }
            ToolbarItem(placement: .confirmationAction) {
                Button("Add Snippet") { add() }.keyboardShortcut(.defaultAction).prominentButton(enabled: example != nil && problem == nil)
            }
        }
        .onChange(of: selection) { _, _ in shortcut = example?.shortcut ?? ""; error = nil }
        .onChange(of: shortcut) { _, _ in error = nil }
    }

    private var shortcutProblem: String? {
        let s = shortcut.trimmingCharacters(in: .whitespaces)
        if s.isEmpty { return "Choose a shortcut." }
        if let p = SnippetRules.shortcutProblem(s) { return p }
        // Same rule as the editor and the store: duplicates, and immediate shortcuts that fire inside another one.
        let others = library.snippets.map { (shortcut: $0.shortcut, trigger: $0.trigger) }
        return SnippetRules.conflicts(in: others + [(s, .immediate)], focus: [s]).first.map { "\($0)." }
    }

    private func add() {
        guard let example else { return }
        do {
            let saved = try library.addExample(example, shortcut: shortcut, folderID: folderID)
            dismiss()
            onAdded(saved.id)
        } catch {
            self.error = UserMessage.text(for: error)
        }
    }
}

/// One line about an example, from its data only: the category and the labels of the fields its template asks for.
enum ExampleSummary {
    static func text(for example: TemplateExample) -> String {
        let fields = (try? TemplateCompiler.compile(example.source))?.fields ?? []
        guard !fields.isEmpty else { return example.category }
        return "\(example.category) · Asks for " + fields.map { $0.label ?? $0.name }.joined(separator: ", ")
    }
}
