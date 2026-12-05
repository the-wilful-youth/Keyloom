import AppKit
import KeyloomCore
import SwiftUI

/// Snippet management: folders | snippets | editor. Owns the SnippetLibrary, so closing the window frees it.
struct MainWindow: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openWindow) private var openWindow
    @State private var library = SnippetLibrary()
    @State private var editor: EditorModel?
    @State private var searchPresented = false
    @State private var pendingChange: PendingChange?
    @State private var confirmDelete = false
    @State private var renamingFolder: String?
    @State private var folderName = ""
    @State private var restoredNotice = false

    /// A navigation that would discard unsaved edits waits here for the user's answer.
    enum PendingChange: Equatable { case select(UUID?), newSnippet, duplicate(UUID) }

    var body: some View {
        NavigationSplitView {
            sidebar
        } content: {
            snippetList
        } detail: {
            detail
        }
        .searchable(text: $library.query, isPresented: $searchPresented, placement: .toolbar, prompt: "Search snippets")
        .toolbar {
            ToolbarItem(placement: .primaryAction) {
                Button { request(.newSnippet) } label: { Label("New Snippet", systemImage: "plus") }
                    .help("New snippet (⌘N)")
            }
            ToolbarItem(placement: .status) { AgentStatusPill() }
        }
        .focusedSceneValue(\.snippetCommands, commands)
        .onAppear(perform: appeared)
        .onDisappear(perform: disappeared)
        .onChange(of: model.pendingAction) { _, _ in handlePendingAction() }
        .onChange(of: editor?.isDirty ?? false) { _, dirty in model.hasUnsavedChanges = dirty }
        .onChange(of: library.snippets) { _, _ in refreshCleanEditor() }
        .confirmationDialog("Save changes to this snippet?", isPresented: Binding(
            get: { pendingChange != nil }, set: { if !$0 { pendingChange = nil } }
        )) {
            Button("Save") { if editor?.save(in: library) == true { performPending() } else { pendingChange = nil } }
                .disabled(!(editor?.canSave(among: library.snippets) ?? false))
            Button("Discard Changes", role: .destructive) { performPending() }
            Button("Cancel", role: .cancel) { pendingChange = nil }
        } message: {
            Text("Your changes will be lost if you don't save them.")
        }
        .confirmationDialog("Delete this snippet?", isPresented: $confirmDelete) {
            Button("Delete", role: .destructive, action: deleteSelected)
        } message: {
            Text("Its content is erased from the database. This can't be undone.")
        }
        .alert("Rename Folder", isPresented: Binding(get: { renamingFolder != nil }, set: { if !$0 { renamingFolder = nil } })) {
            TextField("Folder name", text: $folderName)
            Button("Rename") { renameFolder() }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("Leave the name empty to move its snippets out of the folder.")
        }
        .alert("Unsaved changes restored", isPresented: $restoredNotice) {} message: {
            Text("The draft you were editing when the window closed has been restored. It hasn't been saved yet.")
        }
        .alert("Keyloom", isPresented: Binding(get: { library.loadError != nil }, set: { _ in })) {
            Button("Retry") { library.reload() }
        } message: {
            Text(library.loadError ?? "")
        }
    }

    // MARK: columns

    private var sidebar: some View {
        List(selection: $library.sidebar) {
            Section {
                Label("All Snippets", systemImage: "tray.full").tag(SidebarItem.all)
                Label("Enabled", systemImage: "checkmark.circle").tag(SidebarItem.enabled)
                Label("Disabled", systemImage: "slash.circle").tag(SidebarItem.disabled)
                Label("Unfiled", systemImage: "tray").tag(SidebarItem.unfiled)
            }
            Section("Folders") {
                ForEach(library.folders, id: \.name) { folder in
                    Label(folder.name, systemImage: "folder")
                        .badge(folder.count)
                        .tag(SidebarItem.folder(folder.name))
                        .contextMenu {
                            Button("New Snippet in Folder") { request(.newSnippet, folder: folder.name) }
                            Button("Rename Folder…") { folderName = folder.name; renamingFolder = folder.name }
                            Button("Remove Folder (keep snippets)") { try? library.renameFolder(folder.name, to: nil) }
                        }
                }
            }
        }
        .navigationSplitViewColumnWidth(min: 170, ideal: 200)
    }

    private var snippetList: some View {
        let selection = Binding<UUID?>(get: { editor.map { $0.isNew ? nil : $0.draft.id } ?? nil },
                                       set: { request(.select($0)) })
        return List(library.visible, id: \.id, selection: selection) { s in
            SnippetRow(snippet: s)
                .contextMenu {
                    Button(s.enabled ? "Disable" : "Enable") { try? library.setEnabled(s.id, !s.enabled) }
                    Button("Duplicate") { request(.duplicate(s.id)) }
                }
        }
        .overlay {
            if library.visible.isEmpty { emptyList }
        }
        .navigationSplitViewColumnWidth(min: 220, ideal: 280)
    }

    @ViewBuilder private var emptyList: some View {
        if !library.query.isEmpty {
            ContentUnavailableView.search(text: library.query)
        } else if library.snippets.isEmpty {
            ContentUnavailableView {
                Label("No Snippets Yet", systemImage: "text.badge.plus")
            } description: {
                Text("Create a shortcut like ;sig, and Keyloom types its text wherever you type it.")
            } actions: {
                Button("New Snippet") { request(.newSnippet) }
            }
        } else {
            ContentUnavailableView("Nothing Here", systemImage: "tray", description: Text("No snippets match this filter."))
        }
    }

    @ViewBuilder private var detail: some View {
        if let editor {
            SnippetEditor(editor: editor, library: library, onDelete: { confirmDelete = true })
                .id(editor.draft.id)
        } else {
            ContentUnavailableView("Select a Snippet", systemImage: "character.cursor.ibeam",
                                   description: Text("Choose a snippet to edit, or press ⌘N to create one."))
        }
    }

    // MARK: navigation with unsaved-change protection

    private func request(_ change: PendingChange, folder: String? = nil) {
        if case .select(let id) = change, id == editor?.draft.id { return }
        pendingFolder = folder
        if editor?.isDirty == true { pendingChange = change } else { pendingChange = change; performPending() }
    }

    @State private var pendingFolder: String?

    private func performPending() {
        guard let change = pendingChange else { return }
        pendingChange = nil
        switch change {
        case .select(let id):
            editor = library.snippet(id).map { EditorModel(snippet: $0, isNew: false) }
        case .newSnippet:
            var folder = pendingFolder
            if folder == nil, case .folder(let f) = library.sidebar { folder = f }
            editor = .newSnippet(folder: folder, trigger: model.settings.defaultTrigger)
        case .duplicate(let id):
            editor = library.snippet(id).map(EditorModel.duplicate(of:))
        }
        pendingFolder = nil
    }

    /// After any reload (own write, CLI, import), an unedited editor shows the stored version, so its revision is current.
    /// A dirty draft is left alone; saving it then reports a revision conflict instead of overwriting.
    private func refreshCleanEditor() {
        guard let e = editor, !e.isNew, !e.isDirty else { return }
        if let current = library.snippet(e.draft.id) {
            if current != e.draft { editor = EditorModel(snippet: current, isNew: false) }
        } else {
            editor = nil // deleted elsewhere
        }
    }

    private func deleteSelected() {
        guard let editor else { return }
        if editor.isNew { self.editor = nil; return }
        do { try library.delete(editor.draft.id); self.editor = nil } catch { editor.saveError = String(describing: error) }
    }

    private func renameFolder() {
        guard let old = renamingFolder else { return }
        do { try library.renameFolder(old, to: folderName) } catch { library.reload() }
        renamingFolder = nil
    }

    private var commands: SnippetCommands {
        SnippetCommands(
            newSnippet: { request(.newSnippet) },
            save: editor.flatMap { e in e.canSave(among: library.snippets) ? { _ = e.save(in: library) } : nil },
            duplicate: editor.flatMap { e in e.isNew ? nil : { request(.duplicate(e.draft.id)) } },
            toggleEnabled: editor.flatMap { e in e.isNew || e.isDirty ? nil : { try? library.setEnabled(e.draft.id, !e.draft.enabled) } },
            delete: editor.map { _ in { confirmDelete = true } },
            find: { searchPresented = true })
    }

    // MARK: window lifecycle

    private func appeared() {
        NSApp.setActivationPolicy(.regular)
        library.open()
        if let draft = model.stashedDraft {
            editor = draft
            model.stashedDraft = nil
            restoredNotice = true
        }
        handlePendingAction()
        Task { model.agent.refreshLoginItem(); await model.agent.refreshDetails() }
        if !model.settings.onboardingCompleted { openWindow(id: WindowID.onboarding) }
    }

    private func disappeared() {
        if let editor, editor.isDirty { model.stashedDraft = editor } // in memory only
        model.hasUnsavedChanges = false
        editor = nil
        library.close()
        // Back to a menu-bar-only app when no regular window remains.
        if !NSApp.windows.contains(where: { $0.isVisible && $0.canBecomeMain }) { NSApp.setActivationPolicy(.accessory) }
    }

    private func handlePendingAction() {
        guard let action = model.pendingAction else { return }
        model.pendingAction = nil
        switch action {
        case .newSnippet: request(.newSnippet)
        case .search: searchPresented = true
        }
    }
}

struct SnippetRow: View {
    let snippet: Snippet

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Text(snippet.shortcut).font(.body.monospaced()).foregroundStyle(snippet.enabled ? .primary : .secondary)
                if snippet.trigger == .delimiter {
                    Image(systemName: "space").font(.caption).foregroundStyle(.secondary).help("Expands after a space or punctuation")
                }
                if !snippet.enabled { Text("Off").font(.caption2).foregroundStyle(.secondary) }
            }
            Text(snippet.name).font(.callout).lineLimit(1)
            Text(snippet.content.replacingOccurrences(of: "\n", with: " ⏎ "))
                .font(.caption).foregroundStyle(.secondary).lineLimit(1)
        }
        .padding(.vertical, 2)
        .accessibilityElement(children: .combine)
    }
}

/// Small status indicator in the toolbar; reads AgentMonitor (event-driven), never polls.
struct AgentStatusPill: View {
    @Environment(AppModel.self) private var model

    var body: some View {
        let agent = model.agent
        Label(agent.summary, systemImage: agent.menuBarSymbol)
            .labelStyle(.titleAndIcon)
            .font(.caption)
            .foregroundStyle(agent.isRunning && !agent.isPaused ? Color.secondary : Color.orange)
            .help(agent.summary)
    }
}
