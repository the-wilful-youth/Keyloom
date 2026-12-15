import KeyloomAppModel
import KeyloomCore
import SwiftUI

#if DEBUG
private struct DesignSystemSample: View {
    var body: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.standard) {
            Text("Keyloom").font(DesignType.windowHeading)
            SectionHeading(title: "Expansion", description: "Status and available actions") {
                Button("New Snippet") {}
                KeyboardShortcutIndicator(shortcut: .newSnippet)
            }
            StatusIndicator(state: .active)
            PermissionStatus(state: .allowedNotActive)
            InlineFeedback(message: "Couldn’t load the library.", tone: .error) { Button("Retry") {} }
            ShortcutLabel(shortcut: ";sig", state: .selected)
            Button("Insert Token") {}
                .buttonStyle(.plain)
                .padding(DesignSpacing.small)
                .modifier(FloatingControlSurface())
        }
        .padding(DesignSpacing.large)
        .frame(width: 440)
        .background(DesignColor.content)
    }
}

/// Static sample rows: no database, app model or agent.
private struct SnippetRowsSample: View {
    @State private var selection: UUID?
    private let rows = [
        Snippet(name: "Email signature", shortcut: ";sig", content: "Best regards,\nJane Appleseed"),
        Snippet(name: "Invoice line", shortcut: ";line", content: "{number:qty|1} × {field:item} = {mul:{value:qty}|{value:price}}",
                isTemplate: true),
        Snippet(name: "Thank you note with a deliberately long name that truncates", shortcut: "ty", content: "Thank you for your help!",
                trigger: .delimiter, enabled: false),
    ]

    var body: some View {
        List(selection: $selection) {
            Section(MainWindow.listSummary(count: rows.count, searching: false)) {
                ForEach(rows, id: \.id) { SnippetRow(snippet: $0, isSelected: selection == $0.id) }
            }
        }
        .frame(width: 280, height: 260)
    }
}

#Preview("Snippet rows · Light") { SnippetRowsSample().preferredColorScheme(.light) }
#Preview("Snippet rows · Dark") { SnippetRowsSample().preferredColorScheme(.dark) }
#Preview("Empty library") {
    EmptyState(title: "A few keys. Endless possibilities.", symbol: "text.badge.plus",
               description: "Create a snippet for something you type often.") {
        Button("New Snippet") {}
        Button("Browse Examples") {}
    }
    .frame(width: 280, height: 320)
}

/// The editor with a plain-text sample. The library is never opened: no database, agent or clipboard is touched.
@MainActor private func editorSample() -> some View {
    let snippet = Snippet(name: "Email signature", shortcut: ";sig", content: "Best regards,\nJane Appleseed")
    return SnippetEditor(editor: EditorModel(snippet: snippet, isNew: false),
                         library: SnippetLibrary(storeURL: URL(fileURLWithPath: "/dev/null/preview.sqlite3"), notifies: false),
                         onDelete: {})
        .frame(width: 620, height: 560)
}

#Preview("Editor · Light") { editorSample().preferredColorScheme(.light) }
#Preview("Editor · Dark") { editorSample().preferredColorScheme(.dark) }

/// The step-0 shared components with static values.
private struct SharedComponentsSample: View {
    @State private var expanded = true
    @State private var appearance = AppAppearance.dark

    var body: some View {
        SettingsPage(title: "Appearance", subtitle: "Choose how Keyloom looks on your Mac.") {
            Section("App Appearance") {
                HStack(spacing: DesignSpacing.medium) {
                    ForEach(AppAppearance.allCases, id: \.self) { option in
                        AppearanceTile(appearance: option, isSelected: appearance == option) { appearance = option }
                    }
                }
                InlineFeedback(appearance.selectionNote, tone: .information)
                    .padding(DesignSpacing.small)
                    .containerSurface(DesignColor.inset, radius: DesignRadius.compact)
            }
            Section {
                PreviewCard(title: "Expansion preview", isExpanded: $expanded) { Text("Accessory") } content: {
                    Text("Best regards,\nJane Appleseed").font(DesignType.shortcut)
                }
                ActionBar {
                    Text("Saved").font(DesignType.secondary)
                } trailing: {
                    Button("Revert") {}.buttonStyle(.bordered).disabled(true)
                    Button("Save") {}.prominentButton(enabled: false)
                    Button("New Snippet") {}.prominentButton()
                }
            }
        }
        .frame(width: 820, height: 640)
    }
}

#Preview("Shared components · Light") { SharedComponentsSample().preferredColorScheme(.light) }
#Preview("Shared components · Dark") { SharedComponentsSample().preferredColorScheme(.dark) }

#Preview("Design system · Light") {
    DesignSystemSample().preferredColorScheme(.light)
}

#Preview("Design system · Dark") {
    DesignSystemSample().preferredColorScheme(.dark)
}
#endif
