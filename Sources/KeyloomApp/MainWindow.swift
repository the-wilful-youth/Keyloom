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
    /// Each increment moves keyboard focus to the list's search field (⌘F, the toolbar magnifier, the menu bar).
    @State private var searchFocus = 0
    @AppStorage("editor.inspectorShown") private var showInspector = false
    @State private var showInspectorSheet = false
    @State private var windowWidth: CGFloat = 1120
    @AppStorage("library.sort") private var sort = SnippetSort.shortcutAscending
    @State private var pendingChange: PendingChange?
    @State private var confirmDelete = false
    @AppStorage("sidebar.foldersExpanded") private var foldersExpanded = true // M1: collapsible, like Sync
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

    private var layout: WorkspaceLayout { WorkspaceLayout(width: windowWidth, prefersInspector: showInspector) }
    private var inspectorVisible: Bool { layout.allowsInlineInspector ? showInspector : showInspectorSheet }

    var body: some View {
        NavigationSplitView {
            sidebar
        } content: {
            snippetList
        } detail: {
            detail
                .background {
                    EditorStatePublisher(editor: editor, commands: commands) { model.hasUnsavedChanges = $0 }
                }
        }
        .toolbar {
            ToolbarItemGroup(placement: .automatic) {
                Spacer()
                AgentStatusPill()
                Button { request(.newSnippet(folder: currentFolder)) } label: {
                    Label("New Snippet", systemImage: "square.and.pencil")
                }
                .help("New snippet (\(KeyboardShortcutIndicator(shortcut: .newSnippet).notation))")
                SettingsLink { Label("Settings", systemImage: "gearshape") }
                    .help("Settings")
                Button { setInspectorVisible(!inspectorVisible) } label: {
                    Label(inspectorVisible ? "Hide Inspector" : "Show Inspector", systemImage: "sidebar.right")
                }
                .disabled(editor == nil)
                .help((inspectorVisible ? "Hide folder, description and form fields" : "Show folder, description and form fields")
                      + " (\(KeyboardShortcutIndicator(shortcut: .toggleInspector).notation))")
            }
        }
        .onGeometryChange(for: CGFloat.self) { geometry in
            geometry.size.width.rounded(.down)
        } action: { width in
            windowWidth = width
        }
        .onChange(of: layout.allowsInlineInspector) { _, allowsInline in
            if allowsInline { showInspectorSheet = false }
        }
        .removingToolbarTitle()
        .environment(\.interfaceDensity, model.settings.interfaceDensity)
        .onChange(of: sort, initial: true) { _, new in library.sort = new }
        .sheet(isPresented: $showExamples) {
            ExamplesGallery(library: library, folderID: currentFolder) { id in request(.select(id)) }
        }
        .onAppear(perform: appeared)
        .onDisappear(perform: disappeared)
        .onChange(of: model.pendingAction) { _, _ in handlePendingAction() }
        .onChange(of: library.snippets) { _, _ in refreshCleanEditor() }
        .confirmationDialog("Save changes to this snippet?", isPresented: Binding(
            get: { pendingChange != nil }, set: { if !$0 { pendingChange = nil } }
        )) {
            Button("Save") { if editor?.save(in: library) == true { performPending() } else { pendingChange = nil } }
                // Reads the draft only while the dialog is up, so typing doesn't re-render the window.
                .disabled(pendingChange == nil ? false : !(editor?.canSave(in: library) ?? false))
            Button("Discard Changes", role: .destructive) { performPending() }
            Button("Cancel", role: .cancel) { pendingChange = nil }
        } message: {
            Text("Your changes will be lost if you don't save them.")
        }
        .confirmationDialog(editor?.isNew == true ? "Discard this new snippet?" : "Delete this snippet?", isPresented: $confirmDelete) {
            Button(editor?.isNew == true ? "Discard" : "Delete", role: .destructive, action: deleteSelected)
        } message: {
            Text(editor?.isNew == true ? "It hasn't been saved." : "Its content is erased from the database. This can't be undone.")
        }
        .confirmationDialog("Delete folder “\(folderToDelete?.name ?? "")”?", isPresented: Binding(
            get: { folderToDelete != nil }, set: { if !$0 { folderToDelete = nil } }
        )) {
            Button("Delete Folder", role: .destructive) {
                if let f = folderToDelete {
                    attempt(touching: editor?.original.folderID == f.id ? editor?.draft.id : nil) { try library.deleteFolder(f.id) }
                    editor?.folderDeleted(f.id)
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
        // Pure native macOS sidebar: floating Liquid Glass on macOS 26, vibrant frosted material on 14–15,
        // with native selection pill, focus ring, inactive dimming, arrow keys, type-select and VoiceOver.
        List(selection: $library.sidebar) {
            Section {
                sidebarRow("All Snippets", "tray.full.fill", .all, tint: Color.accentColor)
                sidebarRow("Enabled", "checkmark.circle.fill", .enabled, tint: Color(nsColor: .systemGreen))
                if library.count(.disabled) > 0 || library.sidebar == .disabled {
                    sidebarRow("Disabled", "pause.circle.fill", .disabled, tint: Color(nsColor: .systemOrange))
                }
                sidebarRow("Templates", "curlybraces", .templates, tint: Color(nsColor: .systemPurple))
                if library.count(.unfiled) > 0 || library.sidebar == .unfiled {
                    sidebarRow("Unfiled", "archivebox.fill", .unfiled, tint: Color(nsColor: .systemGray))
                }
            }

            Section(isExpanded: $foldersExpanded) {
                ForEach(Array(library.folders.enumerated()), id: \.element.id) { index, folder in
                    sidebarRow(folder.name, "folder.fill", .folder(folder.id), tint: Self.folderColor(index))
                        .contextMenu {
                            Button("New Snippet in Folder") { request(.newSnippet(folder: folder.id)) }
                            Button("Rename Folder…") { folderSheet = .rename(folder) }
                            Button("Delete Folder…", role: .destructive) { folderToDelete = folder }
                        }
                }
            } header: {
                HStack(spacing: DesignSpacing.extraSmall) {
                    Text("Folders")
                        .font(DesignType.secondary.weight(.semibold))
                        .foregroundStyle(.secondary)
                    Spacer(minLength: 0)
                    Button { folderSheet = .create } label: {
                        Image(systemName: "plus")
                            .font(DesignType.caption.weight(.semibold))
                            .foregroundStyle(.secondary)
                    }
                    .buttonStyle(.borderless)
                    .accessibilityLabel("New Folder")
                    .help("New folder (\(KeyboardShortcutIndicator(shortcut: .newFolder).notation))")
                }
            }

            if SidebarSyncSummary(model.sync).status != .off {
                Section("Sync") {
                    SidebarSyncSection()
                }
            }
        }
        .listStyle(.sidebar)
        .scrollContentBackground(.hidden)
        .background { SidebarSelectionSuppressor() }
        .environment(\.sidebarRowSize, model.settings.interfaceDensity.sidebarRowSize)
        .safeAreaInset(edge: .bottom, spacing: 0) {
            Button { showExamples = true } label: {
                Label("Examples", systemImage: "square.grid.2x2")
                    .font(DesignType.secondary)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, DesignSpacing.standard)
                    .padding(.vertical, 10)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.borderless)
            .foregroundStyle(.secondary)
            .overlay(alignment: .top) { Divider().opacity(0.22) }
            .accessibilityLabel("Add from Examples")
            .help("Browse template examples")
        }
        .navigationSplitViewColumnWidth(min: WorkspaceLayout.sidebarMinimum, ideal: min(220, layout.sidebarMax), max: layout.sidebarMax)
    }

    /// Subtle glass folder hues matching macOS's calm system palette.
    private static let folderPalette: [Color] = [
        Color(nsColor: .systemBlue), Color(nsColor: .systemTeal), Color(nsColor: .systemIndigo),
        Color(nsColor: .systemPurple), Color(nsColor: .systemMint)
    ]
    private static func folderColor(_ index: Int) -> Color { folderPalette[index % folderPalette.count] }

    /// Apple-style sidebar row: miniature Liquid Glass icon badge, neutral glass selection pill, and quiet tabular count.
    private func sidebarRow(_ title: String, _ symbol: String, _ item: SidebarItem, tint: Color? = nil) -> some View {
        let count = library.count(item)
        let selected = library.sidebar == item
        return SidebarRowView(title: title, symbol: symbol, tint: tint ?? Color.accentColor,
                              count: count, isSelected: selected)
            .listRowInsets(EdgeInsets(top: 1, leading: 6, bottom: 1, trailing: 6))
            .listRowSeparator(.hidden)
            .listRowBackground(Color.clear)
            .tag(item)
    }

    private var snippetList: some View {
        let selection = Binding<UUID?>(get: { editor.map { $0.isNew ? nil : $0.snippetID } ?? nil },
                                       set: { request(.select($0)) })
        let visible = library.visible // filtered once per render, shared by the rows, the heading and the empty state
        return List(selection: selection) {
            ForEach(visible, id: \.id) { s in
                snippetRow(s)
                    .listRowSeparatorTint(DesignColor.separator.opacity(0.22))
            }
        }
        .overlay {
            if let error = library.loadError {
                EmptyState(title: "Can't Open Your Snippets", symbol: "exclamationmark.triangle", description: error) {
                    Button("Retry") { library.reload() }
                }
            } else if visible.isEmpty { emptyList }
        }
        .safeAreaInset(edge: .top, spacing: 0) {
            VStack(alignment: .leading, spacing: DesignSpacing.small) {
                HStack(alignment: .firstTextBaseline, spacing: DesignSpacing.small) {
                    Text(listTitle).font(DesignType.listHeading)
                        .lineLimit(1).truncationMode(.tail)
                        .accessibilityAddTraits(.isHeader)
                    Text("\(visible.count)")
                        .font(DesignType.secondary.monospacedDigit())
                        .foregroundStyle(.tertiary)
                    Spacer(minLength: 0)
                    sortMenu
                }
                HStack(spacing: DesignSpacing.small) {
                    Image(systemName: "magnifyingglass")
                        .font(DesignType.secondary)
                        .foregroundStyle(.tertiary)
                    LibrarySearchField(text: $library.query, prompt: "Search", focusRequest: searchFocus)
                    if library.query.isEmpty {
                        Text("⌘F")
                            .font(DesignType.caption.weight(.medium))
                            .foregroundStyle(.tertiary)
                            .padding(.horizontal, 5)
                            .padding(.vertical, 2)
                            .background(RoundedRectangle(cornerRadius: 4, style: .continuous).fill(DesignColor.subtleFill))
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
                .background(
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .fill(DesignColor.subtleFill)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 9, style: .continuous)
                        .strokeBorder(DesignColor.separator.opacity(0.28), lineWidth: 0.5)
                        .allowsHitTesting(false)
                )
            }
            .padding(.horizontal, DesignSpacing.medium)
            .padding(.top, DesignSpacing.medium)
            .padding(.bottom, DesignSpacing.small)
            .background(.bar)
            .overlay(alignment: .bottom) { Divider().opacity(0.25) }
        }
        .onDeleteCommand { if editor?.isNew == false { confirmDelete = true } } // only while the list has focus; still confirmed
        .navigationSplitViewColumnWidth(min: WorkspaceLayout.listMinimum, ideal: min(296, layout.listMax), max: layout.listMax)
    }

    /// The list heading: the sidebar selection's name (same titles as `sidebar`).
    private var listTitle: String {
        switch library.sidebar {
        case .all: return "All Snippets"
        case .enabled: return "Enabled"
        case .disabled: return "Disabled"
        case .templates: return "Templates"
        case .unfiled: return "Unfiled"
        case .folder(let id): return library.folders.first { $0.id == id }?.name ?? "Folder"
        }
    }

    private var sortMenu: some View {
        Menu {
            Picker("Sort By", selection: $sort) { // a Picker in a menu shows the native checkmark on the selection
                ForEach(SnippetSort.allCases, id: \.self) { Text($0.title).tag($0) }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        } label: {
            Label("Sort", systemImage: "arrow.up.arrow.down")
                .font(DesignType.secondary)
                .foregroundStyle(.secondary)
        }
        .menuStyle(.borderlessButton)
        .menuIndicator(.hidden)
        .fixedSize()
        .help("Sort snippets: \(sort.title)")
        .accessibilityLabel("Sort snippets")
        .accessibilityValue(sort.title)
    }

    private func snippetRow(_ s: Snippet) -> some View {
        SnippetRow(snippet: s, isSelected: editor?.isNew == false && editor?.snippetID == s.id)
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

    @ViewBuilder private var emptyList: some View {
        if !library.query.isEmpty {
            ContentUnavailableView.search(text: library.query)
        } else {
            VStack(spacing: DesignSpacing.extraSmall) {
                Text(library.snippets.isEmpty ? "No snippets yet" : "Nothing in \(listTitle)")
                    .font(DesignType.body.weight(.medium))
                    .foregroundStyle(.secondary)
                Text(library.snippets.isEmpty ? "Press ⌘N to create your first one." : "Try another filter or add a snippet here.")
                    .font(DesignType.secondary)
                    .foregroundStyle(.tertiary)
                    .multilineTextAlignment(.center)
            }
            .padding(DesignSpacing.large)
        }
    }

    @ViewBuilder private var detail: some View {
        if let editor {
            // Each selection creates a new EditorModel: its identity resets the editor's view state without reading the draft.
            SnippetEditor(editor: editor, library: library, onDelete: { confirmDelete = true },
                          openInspector: { setInspectorVisible(true) },
                          inlineInspector: Binding(
                              get: { layout.allowsInlineInspector && showInspector },
                              set: { if layout.allowsInlineInspector, showInspector != $0 { showInspector = $0 } }
                          ),
                          inspectorSheet: Binding(
                              get: { !layout.allowsInlineInspector && showInspectorSheet },
                              set: { showInspectorSheet = $0 }
                          ),
                          inspectorMaxWidth: layout.inspectorMax)
                .id(ObjectIdentifier(editor))
        } else {
            WelcomeDetailPane(
                isLibraryEmpty: library.snippets.isEmpty,
                onNewSnippet: { request(.newSnippet(folder: currentFolder)) },
                onBrowseExamples: { showExamples = true }
            )
        }
    }

    private func setInspectorVisible(_ visible: Bool) {
        if layout.allowsInlineInspector { showInspector = visible }
        else { showInspectorSheet = visible }
    }

    // MARK: navigation with unsaved-change protection

    private func request(_ change: PendingChange) {
        if case .select(let id) = change, id == editor?.snippetID { return }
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
            // Deleted elsewhere: duplicate the open draft instead, so its content isn't lost.
            editor = (library.snippet(id) ?? (editor?.draft.id == id ? editor?.draft : nil)).map(EditorModel.duplicate(of:))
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

    /// Called from EditorStatePublisher's body, so the draft reads (canSave, isDirty) are tracked there, not here.
    private func commands(for editor: EditorModel?) -> SnippetCommands {
        SnippetCommands(
            newSnippet: { request(.newSnippet(folder: currentFolder)) },
            save: editor.flatMap { e in e.canSave(in: library) ? { _ = e.save(in: library) } : nil },
            duplicate: editor.flatMap { e in e.isNew ? nil : { request(.duplicate(e.draft.id)) } },
            toggleEnabled: editor.flatMap { e in e.isNew || e.isDirty ? nil : { attempt { try library.setEnabled(e.draft.id, !e.draft.enabled) } } },
            delete: editor.map { _ in { confirmDelete = true } },
            find: { searchFocus += 1 },
            newFolder: { folderSheet = .create },
            addFromExamples: { showExamples = true },
            snippetEnabled: editor?.draft.enabled ?? false,
            toggleInspector: editor.map { _ in { setInspectorVisible(!inspectorVisible) } },
            inspectorVisible: inspectorVisible)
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
        case .search: searchFocus += 1
        }
    }
}

/// The split view can resize/collapse its columns natively within these budgets, leaving room for the text editor.
struct WorkspaceLayout {
    static let sidebarMinimum: CGFloat = 180
    static let listMinimum: CGFloat = 220
    static let editorTarget: CGFloat = 340
    static let splitAllowance: CGFloat = 12
    static let inspectorIdeal: CGFloat = 260
    static let inlineInspectorThreshold = editorTarget + sidebarMinimum + listMinimum + inspectorIdeal + splitAllowance

    let width: CGFloat
    let prefersInspector: Bool

    var allowsInlineInspector: Bool { width >= Self.inlineInspectorThreshold }
    var inspectorMax: CGFloat {
        let extraWidth = max(0, width - Self.inlineInspectorThreshold - 130)
        return min(360, Self.inspectorIdeal + extraWidth)
    }

    private var navigationExtra: CGFloat {
        let inspector = allowsInlineInspector && prefersInspector ? inspectorMax : 0
        return max(0, width - Self.inlineInspectorThreshold + Self.inspectorIdeal - inspector)
    }

    var sidebarMax: CGFloat { min(300, Self.sidebarMinimum + floor(navigationExtra * 0.4)) }
    var listMax: CGFloat { min(360, Self.listMinimum + ceil(navigationExtra * 0.6)) }
}

/// The window's only reader of the draft: publishes the menu commands (Save enablement follows every keystroke) and
/// the unsaved-changes flag. Invisible, so a keystroke re-renders it instead of the whole window and the library list.
private struct EditorStatePublisher: View {
    let editor: EditorModel?
    let commands: (EditorModel?) -> SnippetCommands
    let setUnsaved: (Bool) -> Void

    var body: some View {
        Color.clear
            .focusedSceneValue(\.snippetCommands, commands(editor))
            .onChange(of: editor?.isDirty ?? false) { _, dirty in setUnsaved(dirty) }
            .accessibilityHidden(true)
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
        VStack(alignment: .leading, spacing: 0) {
            PageHeader(title: isRename ? "Rename Folder" : "New Folder")
                .padding([.horizontal, .top], 20)
            Form {
                TextField("Folder name", text: $name) // Return = the default button (no onSubmit: it would save twice)
                if let error { InlineFeedback(error, tone: .error) }
            }
            .formStyle(.grouped)
        }
        .frame(width: 340)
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
    var isSelected = false
    @Environment(\.interfaceDensity) private var density
    @Environment(\.backgroundProminence) private var prominence

    /// Calm 2-line Apple Notes-style row: bold title + trailing shortcut on line 1, muted 1-line preview on line 2.
    var body: some View {
        let foreground = ListRowForeground(isSelected: isSelected, prominence: prominence)
        VStack(alignment: .leading, spacing: 3) {
            HStack(alignment: .firstTextBaseline, spacing: DesignSpacing.small) {
                Text(snippet.name)
                    .font(DesignType.listTitle)
                    .foregroundStyle(snippet.enabled ? foreground.primary : foreground.secondary)
                    .lineLimit(1).truncationMode(.tail)
                Spacer(minLength: DesignSpacing.extraSmall)
                if !snippet.enabled {
                    Text("Off")
                        .font(DesignType.caption)
                        .foregroundStyle(foreground.secondary)
                        .fixedSize()
                }
                Text(snippet.shortcut)
                    .font(DesignType.shortcutCompact)
                    .foregroundStyle(foreground.secondary)
                    .lineLimit(1)
                    .fixedSize()
            }
            HStack(spacing: 5) {
                if snippet.isTemplate {
                    Image(systemName: "curlybraces")
                        .font(DesignType.caption)
                        .foregroundStyle(foreground.secondary)
                        .accessibilityHidden(true)
                }
                Text(Self.preview(snippet.content))
                    .font(DesignType.secondary)
                    .foregroundStyle(foreground.secondary)
                    .lineLimit(1).truncationMode(.tail)
            }
        }
        .padding(.vertical, density.rowVerticalPadding + 2)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Self.accessibilityLabel(for: snippet))
        .accessibilityValue(Self.accessibilityValue(for: snippet))
    }

    /// One line of the text; only the start is transformed (a row shows a single truncated line of up to 20,000 characters).
    static func preview(_ content: String) -> String {
        String(content.prefix(256)).replacingOccurrences(of: "\n", with: " ⏎ ")
    }

    static func accessibilityLabel(for s: Snippet) -> String {
        var parts = ["\(s.name), shortcut \(s.shortcut)"]
        if s.isTemplate { parts.append("template") }
        if s.trigger == .delimiter { parts.append("expands after a space or punctuation") }
        if !s.enabled { parts.append("disabled") }
        return parts.joined(separator: ", ")
    }

    /// The start of the text, read with plain spaces instead of the ⏎ shown on screen.
    static func accessibilityValue(for s: Snippet) -> String {
        s.content.prefix(256).split(whereSeparator: \.isNewline).joined(separator: " ")
    }
}

/// Toolbar status capsule: a menu of the existing agent actions (as in the menu bar). Reads AgentMonitor
/// (event-driven), never polls.
struct AgentStatusPill: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openSettings) private var openSettings
    @AppStorage(SettingsCategory.storageKey) private var settingsCategory = SettingsCategory.general

    var body: some View {
        let agent = model.agent
        let state = InterfaceStatus(agent: agent.status, lifecycle: agent.agentState)
        Menu {
            Text(MenuBarContent.statusLine(agent.status))
            if agent.isRunning {
                Button(agent.isPaused ? "Resume Expansion" : "Pause Expansion") {
                    Task { await agent.setPaused(!agent.isPaused) }
                }
                .disabled(!agent.canControl)
                Button("Stop Expansion Agent…") { AgentStopConfirmation.run(agent) }
            } else {
                Button("Start Expansion Agent") { agent.start() }
                    .disabled(model.isReplacingLocalData)
            }
            Divider()
            Button("Background Agent Settings…") { settingsCategory = .agent; openSettings() }
        } label: {
            StatusIndicator(state: state, title: "Expansion · \(state.title)")
        }
        .menuStyle(.button)
        .glassButtonStyle(.secondary)
        .buttonBorderShape(.capsule)
        .fixedSize()
        .accessibilityLabel("Expansion: \(state.title)")
        .help(state == .secureInput ? "Expansion is paused while macOS Secure Input is on." : agent.lastError ?? agent.summary)
    }
}

private struct SidebarRowView: View {
    let title: String
    let symbol: String
    let tint: Color
    let count: Int
    let isSelected: Bool
    @State private var isHovered = false

    var body: some View {
        HStack(spacing: DesignSpacing.small) {
            SidebarGlassIcon(symbol: symbol, tint: tint, isSelected: isSelected)
            Text(title)
                .font(isSelected ? DesignType.listTitle : DesignType.body)
                .foregroundStyle(isSelected ? DesignColor.primary : DesignColor.primary.opacity(0.88))
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: DesignSpacing.extraSmall)
            if count > 0 {
                Text("\(count)")
                    .font(DesignType.secondary.monospacedDigit())
                    .foregroundStyle(isSelected ? DesignColor.primary.opacity(0.85) : DesignColor.secondary)
            }
        }
        .padding(.horizontal, 8)
        .padding(.vertical, 4)
        .background { SidebarGlassRowBackground(isSelected: isSelected, isHovered: isHovered) }
        .contentShape(RoundedRectangle(cornerRadius: 8, style: .continuous))
        .onHover { isHovered = $0 }
    }
}

/// Calm, cohesive empty/welcome detail pane — replaces competing side-by-side empty states.
private struct WelcomeDetailPane: View {
    let isLibraryEmpty: Bool
    let onNewSnippet: () -> Void
    let onBrowseExamples: () -> Void

    var body: some View {
        VStack(spacing: DesignSpacing.large) {
            SidebarGlassIcon(symbol: isLibraryEmpty ? "sparkles" : "character.cursor.ibeam",
                             tint: .accentColor, size: 52, isSelected: false)

            VStack(spacing: DesignSpacing.small) {
                Text(isLibraryEmpty ? "Ready when you type" : "Select a snippet")
                    .font(DesignType.windowHeading)
                    .foregroundStyle(.primary)
                Text(isLibraryEmpty
                     ? "Create your first shortcut or start from a built-in template example."
                     : "Pick a snippet from the list to edit, or create a new one.")
                    .font(DesignType.body)
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
                    .frame(maxWidth: 360)
            }

            HStack(spacing: DesignSpacing.medium) {
                Button(action: onNewSnippet) {
                    Label("New Snippet", systemImage: "plus")
                }
                .glassButtonStyle(.primary)
                .controlSize(.large)

                Button("Browse Examples", action: onBrowseExamples)
                    .glassButtonStyle(.secondary)
                    .controlSize(.large)
            }

            HStack(spacing: DesignSpacing.medium) {
                shortcutHint("⌘N", "New snippet")
                shortcutHint("⌘F", "Search")
                shortcutHint(";sig", "Type anywhere")
            }
            .padding(.top, DesignSpacing.small)
        }
        .padding(DesignSpacing.extraLarge)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
    }

    private func shortcutHint(_ key: String, _ label: String) -> some View {
        VStack(spacing: 6) {
            Text(key)
                .font(DesignType.shortcutCompact.weight(.semibold))
                .foregroundStyle(.primary)
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
                .background(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .fill(DesignColor.subtleFill)
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 6, style: .continuous)
                        .strokeBorder(DesignColor.separator.opacity(0.35), lineWidth: 0.5)
                )
            Text(label)
                .font(DesignType.caption)
                .foregroundStyle(.tertiary)
        }
    }
}

/// The production app icon (onboarding, About).
enum Brand {
    /// Read from the bundle's AppIcon.icns, not `NSApp.applicationIconImage`: that asks LaunchServices, and
    /// Scripts/bundle-app.sh unregisters build copies (`lsregister -u`), so they got the generic icon. The
    /// fallback covers `swift run` (no bundle resources).
    static let appIcon = Bundle.main.image(forResource: "AppIcon") ?? NSApp.applicationIconImage ?? NSImage()
}

private extension View {
    /// Hides the toolbar's title; the window title stays for the Window menu. `.title` is macOS 15+.
    @ViewBuilder func removingToolbarTitle() -> some View {
        if #available(macOS 15, *) { toolbar(removing: .title) } else { self }
    }
}

/// The list column's search field: a native NSSearchField (clear button, Esc clears, VoiceOver "search field" role),
/// because `.searchable` can only sit in the toolbar or the sidebar. Each change of `focusRequest` focuses it.
struct LibrarySearchField: NSViewRepresentable {
    @Binding var text: String
    var prompt: String
    var focusRequest: Int

    // Starts at 0, so a request made before the field existed (menu bar "Search Snippets…" opening the window) still focuses it.
    func makeCoordinator() -> Coordinator { Coordinator(text: $text, focusRequest: 0) }

    func makeNSView(context: Context) -> NSSearchField {
        let field = NSSearchField()
        field.placeholderString = prompt
        field.isBezeled = false
        field.drawsBackground = false
        field.focusRingType = .none
        field.setAccessibilityLabel("Search snippets")
        field.delegate = context.coordinator
        field.target = context.coordinator
        field.action = #selector(Coordinator.changed(_:)) // the clear button
        field.sendsWholeSearchString = false
        return field
    }

    func updateNSView(_ field: NSSearchField, context: Context) {
        context.coordinator.text = $text
        if field.stringValue != text { field.stringValue = text }
        if context.coordinator.focusRequest != focusRequest {
            context.coordinator.focusRequest = focusRequest
            // Deferred: the window may have just been opened from the menu bar.
            DispatchQueue.main.async { field.window?.makeFirstResponder(field) }
        }
    }

    final class Coordinator: NSObject, NSSearchFieldDelegate {
        var text: Binding<String>
        var focusRequest: Int

        init(text: Binding<String>, focusRequest: Int) {
            self.text = text
            self.focusRequest = focusRequest
        }

        func controlTextDidChange(_ note: Notification) {
            if let field = note.object as? NSSearchField { changed(field) }
        }

        @objc func changed(_ field: NSSearchField) {
            if text.wrappedValue != field.stringValue { text.wrappedValue = field.stringValue }
        }

        /// Esc clears the search (and keeps focus in the field).
        func control(_ control: NSControl, textView: NSTextView, doCommandBy selector: Selector) -> Bool {
            guard selector == #selector(NSResponder.cancelOperation(_:)), let field = control as? NSSearchField else { return false }
            field.stringValue = ""
            changed(field)
            return true
        }
    }
}
