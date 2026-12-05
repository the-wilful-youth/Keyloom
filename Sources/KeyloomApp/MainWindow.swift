import AppKit
import KeyloomAppModel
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
    @State private var folderSheet: FolderSheet?
    @State private var folderToDelete: Folder?
    @State private var restoredNotice = false
    @State private var actionError: String?
    @State private var showExamples = false
    /// A load error the user dismissed; it stays visible in the snippet list (with Retry) instead of re-opening the alert.
    @State private var acknowledgedLoadError: String?

    /// A navigation that would discard unsaved edits waits here for the user's answer.
    enum PendingChange: Equatable { case select(UUID?), newSnippet(folder: UUID?), duplicate(UUID) }
    enum FolderSheet: Identifiable { case create, rename(Folder)
        var id: String { if case .rename(let f) = self { return f.id.uuidString } else { return "new" } }
    }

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
                Button { request(.newSnippet(folder: currentFolder)) } label: { Label("New Snippet", systemImage: "plus") }
                    .help("New snippet (⌘N)")
            }
            ToolbarItem(placement: .primaryAction) {
                Button { showExamples = true } label: { Label("Examples", systemImage: "square.grid.2x2") }
                    .help("Add a ready-made workflow template")
            }
            ToolbarItem(placement: .status) { AgentStatusPill() }
        }
        .sheet(isPresented: $showExamples) {
            ExamplesGallery(library: library, folderID: currentFolder) { id in request(.select(id)) }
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
        .confirmationDialog("Delete folder “\(folderToDelete?.name ?? "")”?", isPresented: Binding(
            get: { folderToDelete != nil }, set: { if !$0 { folderToDelete = nil } }
        )) {
            Button("Delete Folder", role: .destructive) {
                if let f = folderToDelete {
                    attempt(touching: editor?.original.folderID == f.id ? editor?.draft.id : nil) { try library.deleteFolder(f.id) }
                    if editor?.draft.folderID == f.id { editor?.draft.folderID = nil } // the picker can't show a deleted folder
                }
            }
        } message: {
            Text("Its snippets are kept and moved to Unfiled.")
        }
        .sheet(item: $folderSheet) { sheet in
            FolderNameSheet(sheet: sheet) { name in
                switch sheet {
                case .create: try library.createFolder(name)
                case .rename(let f): try library.renameFolder(f.id, to: name)
                }
            }
        }
        .alert("Unsaved changes restored", isPresented: $restoredNotice) {} message: {
            Text("The draft you were editing when the window closed has been restored. It hasn't been saved yet.")
        }
        .alert("Keyloom", isPresented: Binding(get: { (unacknowledgedLoadError ?? actionError) != nil },
                                               set: { if !$0 { actionError = nil; acknowledgedLoadError = library.loadError } })) {
            if unacknowledgedLoadError != nil {
                Button("Retry") { library.reload() }
                Button("Not Now", role: .cancel) { acknowledgedLoadError = library.loadError } // shown in the list instead
            } else {
                Button("OK") { actionError = nil }
            }
        } message: {
            Text(unacknowledgedLoadError ?? actionError ?? "")
        }
    }

    private var unacknowledgedLoadError: String? {
        library.loadError == acknowledgedLoadError ? nil : library.loadError
    }

    private var currentFolder: UUID? {
        if case .folder(let id) = library.sidebar { return id }
        return nil
    }

    // MARK: columns

    private var sidebar: some View {
        List(selection: $library.sidebar) {
            Section {
                Label("All Snippets", systemImage: "tray.full").tag(SidebarItem.all)
                Label("Enabled", systemImage: "checkmark.circle").tag(SidebarItem.enabled)
                Label("Disabled", systemImage: "slash.circle").tag(SidebarItem.disabled)
                Label("Templates", systemImage: "curlybraces").tag(SidebarItem.templates)
                Label("Unfiled", systemImage: "tray").tag(SidebarItem.unfiled)
            }
            Section("Folders") {
                ForEach(library.folders) { folder in
                    Label(folder.name, systemImage: "folder")
                        .badge(library.count(in: folder))
                        .tag(SidebarItem.folder(folder.id))
                        .contextMenu {
                            Button("New Snippet in Folder") { request(.newSnippet(folder: folder.id)) }
                            Button("Rename Folder…") { folderSheet = .rename(folder) }
                            Button("Delete Folder…", role: .destructive) { folderToDelete = folder }
                        }
                }
            }
        }
        .safeAreaInset(edge: .bottom) {
            HStack {
                Button { folderSheet = .create } label: { Label("New Folder", systemImage: "folder.badge.plus") }
                    .buttonStyle(.borderless)
                Spacer()
            }
            .padding(8)
        }
        .navigationSplitViewColumnWidth(min: 180, ideal: 210)
    }

    private var snippetList: some View {
        let selection = Binding<UUID?>(get: { editor.map { $0.isNew ? nil : $0.draft.id } ?? nil },
                                       set: { request(.select($0)) })
        return List(library.visible, id: \.id, selection: selection) { s in
            SnippetRow(snippet: s)
                .contextMenu {
                    Button(s.enabled ? "Disable" : "Enable") { attempt(touching: s.id) { try library.setEnabled(s.id, !s.enabled) } }
                    Button("Duplicate") { request(.duplicate(s.id)) }
                    Menu("Move to") {
                        Button("Unfiled") { attempt(touching: s.id) { try library.move([s.id], to: nil) } }.disabled(s.folderID == nil)
                        Divider()
                        ForEach(library.folders) { f in
                            Button(f.name) { attempt(touching: s.id) { try library.move([s.id], to: f.id) } }.disabled(s.folderID == f.id)
                        }
                    }
                }
        }
        .overlay {
            if let error = library.loadError {
                ContentUnavailableView {
                    Label("Can't Open Your Snippets", systemImage: "exclamationmark.triangle")
                } description: { Text(error) } actions: { Button("Retry") { library.reload() } }
            } else if library.visible.isEmpty { emptyList }
        }
        .onDeleteCommand { if editor?.isNew == false { confirmDelete = true } } // only while the list has focus; still confirmed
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
                Button("New Snippet") { request(.newSnippet(folder: currentFolder)) }
            }
        } else if case .folder = library.sidebar {
            ContentUnavailableView {
                Label("Empty Folder", systemImage: "folder")
            } actions: {
                Button("New Snippet in Folder") { request(.newSnippet(folder: currentFolder)) }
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

    private func request(_ change: PendingChange) {
        if case .select(let id) = change, id == editor?.draft.id { return }
        pendingChange = change
        if editor?.isDirty != true { performPending() }
    }

    private func performPending() {
        guard let change = pendingChange else { return }
        pendingChange = nil
        switch change {
        case .select(let id):
            editor = library.snippet(id).map { EditorModel(snippet: $0, isNew: false) }
        case .newSnippet(let folder):
            editor = .newSnippet(folderID: folder, trigger: model.settings.defaultTrigger)
        case .duplicate(let id):
            editor = library.snippet(id).map(EditorModel.duplicate(of:))
        }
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
        do { try library.delete(editor.draft.id); self.editor = nil } catch { editor.saveError = UserMessage.text(for: error) }
    }

    /// A write from this window. If it changes the snippet being edited (`touching`) while the draft has unsaved edits,
    /// the draft is rebased so saving doesn't report our own write as "changed elsewhere".
    private func attempt(touching id: UUID? = nil, _ body: () throws -> Void) {
        let before = editor.flatMap { $0.isDirty && !$0.isNew && $0.draft.id == id ? $0.original.revision : nil }
        do { try body() } catch { actionError = UserMessage.text(for: error); return }
        // shortcut: assumes one revision step is our own write; a CLI edit landing in the same instant would be merged.
        if let before, let e = editor, let current = library.snippet(id), current.revision == before + 1 { e.rebase(onto: current) }
    }

    private var commands: SnippetCommands {
        SnippetCommands(
            newSnippet: { request(.newSnippet(folder: currentFolder)) },
            save: editor.flatMap { e in e.canSave(among: library.snippets) ? { _ = e.save(in: library) } : nil },
            duplicate: editor.flatMap { e in e.isNew ? nil : { request(.duplicate(e.draft.id)) } },
            toggleEnabled: editor.flatMap { e in e.isNew || e.isDirty ? nil : { attempt { try library.setEnabled(e.draft.id, !e.draft.enabled) } } },
            delete: editor.map { _ in { confirmDelete = true } },
            find: { searchPresented = true },
            newFolder: { folderSheet = .create })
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
        Task { model.agent.refreshRegistration(); await model.agent.refreshDetails() }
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
        case .newSnippet: request(.newSnippet(folder: currentFolder))
        case .search: searchPresented = true
        }
    }
}

/// Name entry for creating or renaming a folder; errors (duplicate name, invalid) are shown inline.
struct FolderNameSheet: View {
    let sheet: MainWindow.FolderSheet
    let commit: (String) throws -> Void
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var error: String?

    var body: some View {
        Form {
            TextField("Folder name", text: $name) // Return = the default button (no onSubmit: it would save twice)
            if let error { Label(error, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.red).font(.callout) }
        }
        .formStyle(.grouped)
        .frame(width: 320)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction) }
            ToolbarItem(placement: .confirmationAction) {
                Button(isRename ? "Rename" : "Create", action: save)
                    .keyboardShortcut(.defaultAction)
                    .disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .onAppear { if case .rename(let f) = sheet { name = f.name } }
    }

    private var isRename: Bool { if case .rename = sheet { return true } else { return false } }

    private func save() {
        do { try commit(name); dismiss() } catch { self.error = UserMessage.text(for: error) }
    }
}

struct SnippetRow: View {
    let snippet: Snippet

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Text(snippet.shortcut).font(.body.monospaced()).foregroundStyle(snippet.enabled ? .primary : .secondary)
                if snippet.isTemplate {
                    Image(systemName: "curlybraces").font(.caption).foregroundStyle(.secondary).help("Dynamic template")
                        .accessibilityLabel("Template")
                }
                if snippet.trigger == .delimiter {
                    Image(systemName: "space").font(.caption).foregroundStyle(.secondary).help("Expands after a space or punctuation")
                        .accessibilityLabel("Expands after a space or punctuation")
                }
                if !snippet.enabled { Text("Off").font(.caption2).foregroundStyle(.secondary).accessibilityLabel("Disabled") }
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
