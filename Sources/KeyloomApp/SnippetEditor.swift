import KeyloomCore
import SwiftUI

struct SnippetEditor: View {
    @Bindable var editor: EditorModel
    let library: SnippetLibrary
    let onDelete: () -> Void

    var body: some View {
        let conflict = editor.conflictMessage(among: library.snippets)
        let problem = editor.validationMessage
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
                TextField("Folder", text: optional(\.folder), prompt: Text("None"))
                    .textContentType(.none)
                TextField("Description", text: optional(\.description), prompt: Text("Optional"), axis: .vertical)
                    .lineLimit(1...3)
            }

            Section {
                TextEditor(text: $editor.draft.content)
                    .font(.body.monospaced())
                    .frame(minHeight: 140)
                    .accessibilityLabel("Expansion text")
            } header: {
                HStack {
                    Text("Expansion")
                    Spacer()
                    Text("\(editor.draft.content.count) / \(SnippetRules.maxContentLength)")
                        .font(.caption).foregroundStyle(.secondary).monospacedDigit()
                }
            }

            if let preview = editor.preview {
                Section("Preview") {
                    LabeledContent("You type", value: visible(preview.typed))
                    LabeledContent("Keyloom erases", value: "\(preview.backspaces) character\(preview.backspaces == 1 ? "" : "s")")
                    LabeledContent("Then types") {
                        Text(visible(preview.inserted)).font(.body.monospaced()).lineLimit(4).multilineTextAlignment(.trailing)
                    }
                }
            }

            if let problem, conflict == nil, shortcutProblem == nil, editor.isDirty {
                Section { Label(problem, systemImage: "info.circle").foregroundStyle(.secondary) }
            }
            if let error = editor.saveError {
                Section { Label(error, systemImage: "xmark.octagon.fill").foregroundStyle(.red) }
            }
        }
        .formStyle(.grouped)
        .toolbar {
            ToolbarItemGroup {
                if editor.isDirty {
                    Button("Revert") { editor.revert(from: library) }
                }
                Button("Save") { editor.save(in: library) }
                    .keyboardShortcut("s", modifiers: .command)
                    .disabled(!editor.canSave(among: library.snippets))
                Button(role: .destructive, action: onDelete) { Label("Delete", systemImage: "trash") }
                    .help(editor.isNew ? "Discard this new snippet" : "Delete snippet")
            }
        }
        .navigationTitle(editor.isNew ? "New Snippet" : editor.draft.shortcut)
    }

    /// Shortcut problems are shown as soon as something is typed; other validation only once the draft changed.
    private var shortcutProblem: String? {
        editor.draft.shortcut.isEmpty ? nil : SnippetRules.shortcutProblem(editor.draft.shortcut)
    }

    private func optional(_ key: WritableKeyPath<Snippet, String?>) -> Binding<String> {
        Binding(get: { editor.draft[keyPath: key] ?? "" }, set: { editor.draft[keyPath: key] = $0.isEmpty ? nil : $0 })
    }

    /// Makes trailing spaces and newlines visible in the preview.
    private func visible(_ s: String) -> String {
        var t = s.replacingOccurrences(of: "\n", with: "⏎\n")
        if t.hasSuffix(" ") { t.removeLast(); t += "␣" }
        return t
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
}

private struct SnippetCommandsKey: FocusedValueKey { typealias Value = SnippetCommands }

extension FocusedValues {
    var snippetCommands: SnippetCommands? {
        get { self[SnippetCommandsKey.self] }
        set { self[SnippetCommandsKey.self] = newValue }
    }
}
