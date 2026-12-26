import AppKit
import KeyloomAppModel
import KeyloomCore
import KeyloomTemplates
import SwiftUI

/// Content-first editor: context and name, compact shortcut controls, the text, template tools, a collapsible preview
/// and a persistent action bar. Folder, description and form fields live in a collapsible native inspector.
/// All rules (validation, conflicts, compile, previews, save/revert) stay in EditorModel.
struct SnippetEditor: View {
    @Bindable var editor: EditorModel
    let library: SnippetLibrary
    let onDelete: () -> Void
    var openInspector: () -> Void = {}
    var inlineInspector: Binding<Bool> = .constant(false)
    var inspectorSheet: Binding<Bool> = .constant(false)
    var inspectorMaxWidth: CGFloat = 360
    @State private var textController = TemplateTextController()
    @State private var showHelp = false
    @State private var showPreviewSheet = false
    @State private var confirmRevert = false
    @State private var trial: FormSession?
    @AppStorage("editor.previewShown") private var showPreview = true
    /// Line-number gutter for templates; off by default. Stored here (the view), never in Commands/App.
    @AppStorage("editor.lineNumbers") private var showLineNumbers = false
    @Environment(\.interfaceDensity) private var density
    @Environment(\.colorSchemeContrast) private var contrast
    /// Measured height of header + mode row + status line (they don't depend on the preview cap, so it settles).
    @State private var fixedPartsHeight: CGFloat = 157
    @FocusState private var focus: Field?

    enum Field: Hashable { case name, shortcut }

    var body: some View {
        // Computed once per update and passed down (from the library's per-revision shortcut table and the cached compile).
        let conflict = editor.conflictMessage(in: library)
        let canSave = editor.canSave(in: library)
        // The action bar sits in the bottom safe area, outside the stack, so no content can push it off.
        // Budget the preview after the controls and bounded feedback have taken their space.
        GeometryReader { geo in
            let short = geo.size.height < 420
            VStack(spacing: 0) {
                header(conflict: conflict, compactHeight: short).measuringHeight()
                modeRow(bottomSpacing: short ? DesignSpacing.small : density.contentSpacing).measuringHeight()
                editorContainer
                    .padding(.horizontal, DesignSpacing.large)
                    .frame(minHeight: Self.minimumTextHeight, maxHeight: .infinity)
                    .layoutPriority(1)
                statusLine(conflict: conflict).measuringHeight()
                previewArea(availableHeight: geo.size.height)
            }
            .onPreferenceChange(FixedPartsHeightKey.self) { fixedPartsHeight = $0 }
        }
        .background(DesignColor.window)
        .safeAreaInset(edge: .bottom, spacing: 0) { actionBar(canSave: canSave) }
        .inspector(isPresented: inlineInspector) {
            EditorInspector(editor: editor, library: library, trial: $trial)
                .inspectorColumnWidth(min: 220, ideal: WorkspaceLayout.inspectorIdeal, max: inspectorMaxWidth)
        }
        .sheet(isPresented: $showPreviewSheet) { previewSheet }
        .sheet(isPresented: inspectorSheet) {
            EditorInspector(editor: editor, library: library, trial: $trial)
                .environment(\.interfaceDensity, density)
                .frame(minWidth: 360, idealWidth: 440, minHeight: 300, idealHeight: 408)
                .safeAreaInset(edge: .bottom) {
                    HStack {
                        Text("Snippet Inspector").font(DesignType.sectionHeading)
                            .accessibilityAddTraits(.isHeader)
                        Spacer()
                        Button("Done") { inspectorSheet.wrappedValue = false }
                            .keyboardShortcut(.cancelAction)
                    }
                    .padding(DesignSpacing.medium)
                    .background(.bar)
                }
        }
        .navigationTitle(Self.title(name: editor.draft.name, shortcut: editor.draft.shortcut))
        .alert("Revert unsaved changes?", isPresented: $confirmRevert) {
            Button("Revert Changes", role: .destructive) {
                if editor.canRevert { editor.revert(from: library) }
            }
            Button("Cancel", role: .cancel) {}
                .keyboardShortcut(.defaultAction)
        } message: {
            Text("Your unsaved changes to this snippet will be discarded. This action cannot be undone.")
        }
        .onAppear {
            // New snippet or duplicate: the shortcut is the one thing that must be chosen. Deferred one turn so the
            // field exists in the window before it is focused.
            if editor.isNew { DispatchQueue.main.async { focus = .shortcut } }
        }
        .onChange(of: editor.draft.content) { _, _ in trial = nil } // the form is rebuilt from the edited template on demand
        .onChange(of: editor.draft.id) { _, _ in trial = nil }
    }

    /// Window title: the name, else the shortcut, else "New Snippet".
    static func title(name: String, shortcut: String) -> String {
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return !name.isEmpty ? name : !shortcut.isEmpty ? shortcut : "New Snippet"
    }

    private static let minimumTextHeight: CGFloat = 40
    private static let minimumPreviewContentHeight: CGFloat = 24

    private static func previewChromeHeight(density: InterfaceDensity) -> CGFloat {
        28 + 2 * density.cardPadding + 2 * density.contentSpacing + DesignSpacing.standard
    }

    /// Give the editor an 80 pt target before growing the preview.
    static func previewContentCap(availableHeight: CGFloat, fixedPartsHeight: CGFloat,
                                  density: InterfaceDensity = .balanced) -> CGFloat {
        let contentHeight = availableHeight - fixedPartsHeight - 80 - previewChromeHeight(density: density)
        return min(132, max(minimumPreviewContentHeight, contentHeight))
    }

    /// When even the smallest inline preview would crowd the editor, offer the same preview in a sheet.
    static func previewFitsInline(availableHeight: CGFloat, fixedPartsHeight: CGFloat, density: InterfaceDensity) -> Bool {
        availableHeight - fixedPartsHeight - minimumTextHeight >= previewChromeHeight(density: density) + minimumPreviewContentHeight
    }

    // MARK: header

    private func header(conflict: String?, compactHeight: Bool) -> some View {
        VStack(alignment: .leading, spacing: compactHeight ? DesignSpacing.small : density.contentSpacing) {
            VStack(alignment: .leading, spacing: DesignSpacing.small) {
                titleField
                metaRow
            }
            VStack(alignment: .leading, spacing: DesignSpacing.small) {
                GroupLabel(title: "Shortcut")
                // Wide: Enabled right-aligned to the trailing inset. Narrow: stacked (the spacer collapses).
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: DesignSpacing.medium) {
                        shortcutField; triggerPicker
                        Spacer(minLength: DesignSpacing.medium)
                        enabledToggle
                    }
                    VStack(alignment: .leading, spacing: DesignSpacing.small) {
                        HStack(spacing: DesignSpacing.medium) { shortcutField; enabledToggle }
                        triggerPicker
                    }
                }
                // Next to the shortcut it concerns.
                if let message = conflict ?? shortcutProblem { editorFeedback(message, tone: .warning) }
            }
            .padding(density.cardPadding)
            .frame(maxWidth: .infinity, alignment: .leading)
            .containerSurface()
        }
        .padding(.horizontal, DesignSpacing.large)
        .padding(.top, compactHeight ? DesignSpacing.medium : 20)
        .padding(.bottom, compactHeight ? DesignSpacing.small : density.contentSpacing)
    }

    /// Document-style title: large, bold, borderless.
    private var titleField: some View {
        TextField("Name", text: $editor.draft.name, prompt: Text("Snippet name"))
            .textFieldStyle(.plain)
            .font(DesignType.windowHeading)
            .focused($focus, equals: .name)
            .padding(.horizontal, DesignSpacing.extraSmall)
            // The plain heading field has no focus ring of its own: show the system focus colour while editing.
            .overlay {
                if focus == .name {
                    RoundedRectangle(cornerRadius: DesignRadius.compact)
                        .strokeBorder(Color(nsColor: .keyboardFocusIndicatorColor), lineWidth: 2)
                        .accessibilityHidden(true)
                }
            }
    }

    /// Folder (opens the inspector), kind and enabled state under the title — calm plain metadata, no pill noise.
    private var metaRow: some View {
        let folderName = library.folder(editor.draft.folderID)?.name ?? "Unfiled"
        return HStack(spacing: DesignSpacing.small) {
            Button(action: openInspector) {
                Label(folderName, systemImage: editor.draft.folderID == nil ? "tray.fill" : "folder.fill")
                    .font(DesignType.secondary)
                    .foregroundStyle(DesignColor.secondary)
                    .lineLimit(1)
            }
            .buttonStyle(.borderless)
            .accessibilityLabel("Folder: \(folderName)")
            .accessibilityHint("Shows the inspector, where you can change the folder")
            .help("Change the folder in the inspector")
            Text("·").foregroundStyle(DesignColor.tertiary).accessibilityHidden(true)
            Text(editor.draft.isTemplate ? "Template" : "Plain text")
                .font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
        }
        .symbolRenderingMode(.monochrome)
    }

    private var shortcutField: some View {
        TextField("Shortcut", text: $editor.draft.shortcut, prompt: Text("Shortcut"))
            .font(DesignType.shortcut)
            .textFieldStyle(.roundedBorder)
            .frame(idealWidth: 200, maxWidth: 220)
            .focused($focus, equals: .shortcut)
    }

    /// The label stays visible ("Expands  [Immediately when typed]"); fixedSize keeps it on one line in both layouts.
    private var triggerPicker: some View {
        Picker("Expands", selection: $editor.draft.trigger) {
            Text("Immediately when typed").tag(Trigger.immediate)
            Text("After a space or punctuation").tag(Trigger.delimiter)
        }
        .pickerStyle(.menu)
        .fixedSize()
        .help("When the shortcut expands")
    }

    private var enabledToggle: some View {
        Toggle("Enabled", isOn: $editor.draft.enabled)
            .toggleStyle(.switch)
            .controlSize(.small)
    }

    // MARK: mode row, editor container and status

    private func modeRow(bottomSpacing: CGFloat) -> some View {
        VStack(alignment: .leading, spacing: DesignSpacing.small) {
            GroupLabel(title: "Content")
            ViewThatFits(in: .horizontal) {
                HStack(spacing: DesignSpacing.small) {
                    modeSelector
                    Spacer(minLength: DesignSpacing.small)
                    if editor.draft.isTemplate { templateTools(compact: false) }
                }
                HStack(spacing: DesignSpacing.small) {
                    modeSelector
                    Spacer(minLength: DesignSpacing.small)
                    if editor.draft.isTemplate { templateTools(compact: true) }
                }
                VStack(alignment: .leading, spacing: DesignSpacing.small) {
                    modeSelector
                    if editor.draft.isTemplate { templateTools(compact: true) }
                }
                VStack(alignment: .leading, spacing: DesignSpacing.small) {
                    Picker("Snippet Type", selection: $editor.draft.isTemplate) {
                        Text("Plain text").tag(false)
                        Text("Dynamic template").tag(true)
                    }
                    if editor.draft.isTemplate { templateTools(compact: true) }
                }
            }
        }
        .buttonStyle(.borderless)
        .frame(minHeight: 28)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, DesignSpacing.large)
        .padding(.bottom, bottomSpacing)
        .popover(isPresented: $showHelp) { TemplateHelp().frame(width: 440, height: 480) }
    }

    private var modeSelector: some View {
        ModeSegmentedControl(isTemplate: $editor.draft.isTemplate).fixedSize()
    }

    private func templateTools(compact: Bool) -> some View {
        let count = editor.fields.count
        let fieldsTitle = count == 0 ? "Form fields" : "\(count) form field\(count == 1 ? "" : "s")"
        let outlined = contrast == .increased
        return HStack(spacing: DesignSpacing.small) {
            insertMenu(compact: compact).quietButtonChrome(outlined: outlined)
            Toggle(isOn: $showLineNumbers) { Label("Show line numbers", systemImage: "list.number") }
                .toggleStyle(.button)
                .labelStyle(.iconOnly)
                .help(showLineNumbers ? "Hide line numbers" : "Show line numbers")
                .quietButtonChrome(outlined: outlined)
            Button { showHelp = true } label: { Label("Template Help", systemImage: "questionmark.circle") }
                .labelStyle(.iconOnly)
                .help("Template syntax")
                .quietButtonChrome(outlined: outlined)
            Button(action: openInspector) {
                if compact { Label(fieldsTitle, systemImage: "list.bullet.rectangle").labelStyle(.iconOnly) }
                else { Label(fieldsTitle, systemImage: "list.bullet.rectangle") }
            }
            .help("Show form fields in the inspector")
            .quietButtonChrome(outlined: outlined)
        }
        .font(DesignType.body)
        .symbolRenderingMode(.monochrome)
        .symbolVariant(.none)
        .fixedSize()
    }

    /// One NSTextView for both modes: switching type keeps the text view, its caret and its undo history.
    private var editorContainer: some View {
        let count = editor.draft.content.count
        let lineNumbers = showLineNumbers && editor.draft.isTemplate
        return TemplateTextView(text: $editor.draft.content, controller: textController,
                                label: editor.draft.isTemplate ? "Template text" : "Expansion text",
                                highlights: editor.draft.isTemplate, showsLineNumbers: lineNumbers)
            .clipShape(RoundedRectangle(cornerRadius: DesignRadius.container, style: .continuous))
            .overlay(alignment: .topLeading) {
                if editor.draft.content.isEmpty {
                    Text(Self.emptyGuidance(isTemplate: editor.draft.isTemplate))
                        .font(DesignType.template).foregroundStyle(.tertiary)
                        // Matches textContainerInset with lineFragmentPadding 0, so the hint starts at the caret.
                        .padding(.leading, DesignSpacing.medium
                                 + (lineNumbers ? LineNumberRuler.thickness(lineCount: 1) : 0))
                        .padding(.top, DesignSpacing.medium)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
            }
            .overlay(alignment: .bottomTrailing) {
                Text("\(count) / \(SnippetRules.maxContentLength)")
                    .font(DesignType.caption).monospacedDigit()
                    .foregroundStyle(count > SnippetRules.maxContentLength ? AnyShapeStyle(DesignColor.error) : AnyShapeStyle(.secondary))
                    .padding(.horizontal, 6).padding(.vertical, 2)
                    .background(.bar, in: Capsule()) // stays readable over text scrolling under it
                    .padding(DesignSpacing.small)
                    .accessibilityLabel("\(count) of \(SnippetRules.maxContentLength) characters")
            }
            .containerSurface(Color(nsColor: DesignColor.editor))
    }

    /// Placeholder shown over an empty editor (not interactive, not read by VoiceOver).
    static func emptyGuidance(isTemplate: Bool) -> String {
        isTemplate ? "Type text and add {expressions} with Insert." : "Type the text Keyloom should insert."
    }

    /// Feedback has its own bounded scrolling area when messages exceed the space for a couple of lines.
    private func editorFeedback(_ message: String, tone: InlineFeedback<EmptyView>.Tone) -> some View {
        ViewThatFits(in: .vertical) {
            InlineFeedback(message, tone: tone)
            ScrollView {
                InlineFeedback(message, tone: tone)
                    .frame(maxWidth: .infinity, alignment: .leading)
            }
            .frame(height: 36)
        }
        .frame(maxHeight: 36, alignment: .top)
        .fixedSize(horizontal: false, vertical: true)
    }

    @ViewBuilder private func statusLine(conflict: String?) -> some View {
        Group {
            if let error = editor.saveError {
                editorFeedback(error, tone: .error)
            } else if let error = editor.templateError {
                editorFeedback(error, tone: .error)
            } else if case let missing = editor.missingReferences(in: library), !missing.isEmpty {
                editorFeedback("Not found yet: \(missing.joined(separator: ", ")). Expansion fails until they exist.", tone: .warning)
            } else if editor.isDirty, conflict == nil, shortcutProblem == nil, let problem = editor.validationMessage {
                editorFeedback(problem, tone: .information)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, DesignSpacing.large)
        .padding(.top, 6)
    }

    // MARK: preview

    @ViewBuilder private func previewArea(availableHeight: CGFloat) -> some View {
        if !showPreviewSheet && Self.previewFitsInline(availableHeight: availableHeight, fixedPartsHeight: fixedPartsHeight, density: density) {
            previewCard(maxContentHeight: Self.previewContentCap(availableHeight: availableHeight,
                                                                 fixedPartsHeight: fixedPartsHeight, density: density))
                .padding(.horizontal, DesignSpacing.large)
                .padding(.top, density.contentSpacing)
                .padding(.bottom, DesignSpacing.standard)
        } else {
            Button { showPreviewSheet = true } label: {
                Label {
                    Text("Expansion preview…")
                } icon: {
                    Image(systemName: "rectangle.on.rectangle")
                        .font(DesignType.body)
                }
            }
            .buttonStyle(.borderless)
            .symbolRenderingMode(.monochrome)
            .symbolVariant(.none)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(.horizontal, DesignSpacing.large)
            .padding(.vertical, DesignSpacing.small)
        }
    }

    private var previewSheet: some View {
        VStack(alignment: .leading, spacing: density.contentSpacing) {
            HStack {
                Text("Expansion preview").font(DesignType.sectionHeading).accessibilityAddTraits(.isHeader)
                Spacer()
                if editor.draft.isTemplate { PreviewValuesPicker(live: $editor.livePreview) }
            }
            ScrollView {
                previewContent
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(DesignSpacing.medium)
            }
            .containerSurface(DesignColor.inset)
            Button("Done") { showPreviewSheet = false }
                .keyboardShortcut(.cancelAction)
                .frame(maxWidth: .infinity, alignment: .trailing)
        }
        .padding(DesignSpacing.large)
        .frame(width: 440, height: 300)
    }

    /// Collapsed, nothing is evaluated (PreviewCard builds content only while expanded). Expanded, the same
    /// side-effect-free previews as before: counters are only peeked, and the clipboard is read only with Live values.
    private func previewCard(maxContentHeight: CGFloat) -> some View {
        PreviewCard(title: "Expansion preview", isExpanded: $showPreview, maxContentHeight: maxContentHeight) {
            if editor.draft.isTemplate { PreviewValuesPicker(live: $editor.livePreview) }
        } content: {
            previewContent
        }
    }

    @ViewBuilder private var previewContent: some View {
        let enabled = editor.draft.enabled
        VStack(alignment: .leading, spacing: DesignSpacing.small) {
            if !enabled { InlineFeedback(Self.disabledNote(shortcut: editor.draft.shortcut), tone: .information) }
            if let preview = editor.plainPreview {
                let labels = Self.plainPreviewLabels(enabled: enabled)
                Grid(alignment: .leading, horizontalSpacing: DesignSpacing.medium, verticalSpacing: DesignSpacing.extraSmall) {
                    GridRow { Text(labels.typed).foregroundStyle(.secondary); Text(visible(preview.typed)).font(DesignType.shortcut) }
                    GridRow {
                        Text(labels.erases).foregroundStyle(.secondary)
                        Text("\(preview.backspaces) character\(preview.backspaces == 1 ? "" : "s")")
                    }
                    GridRow(alignment: .top) {
                        Text(labels.inserted).foregroundStyle(.secondary)
                        Text(visible(preview.inserted)).font(DesignType.shortcut).textSelection(.enabled)
                    }
                }
                .font(DesignType.secondary)
            } else if let result = editor.templatePreview(in: library, clipboard: currentClipboardText) {
                switch result {
                case .success(let out):
                    Text(visible(withCursor(out))).font(DesignType.shortcut).textSelection(.enabled)
                case .failure(let error):
                    InlineFeedback(error.message, tone: .warning)
                }
                Text(Self.valuesCaption(live: editor.livePreview))
                    .font(DesignType.secondary).foregroundStyle(.secondary)
            } else {
                // Plain text with no valid shortcut or no text yet: say what's missing instead of an empty card.
                Text("Add a shortcut and some text to see what Keyloom will type.")
                    .font(DesignType.secondary).foregroundStyle(.secondary)
            }
        }
    }

    /// Leading note in the preview of a disabled snippet: it doesn't expand.
    static func disabledNote(shortcut: String) -> String {
        shortcut.isEmpty ? "Disabled: this snippet doesn't expand until you turn on Enabled."
            : "Disabled: typing \(shortcut) does nothing until you turn on Enabled."
    }

    /// Plain-preview grid labels; a disabled snippet's are conditional, so the grid doesn't read as if it expands.
    static func plainPreviewLabels(enabled: Bool) -> (typed: String, erases: String, inserted: String) {
        enabled ? ("You type", "Keyloom erases", "Then types") : ("When enabled, you type", "Keyloom erases", "then types")
    }

    static func valuesCaption(live: Bool) -> String {
        live ? "Live values: uses your current clipboard. Counters never change in previews."
            : "Example values: the clipboard isn't read; random picks the first choice."
    }

    // MARK: actions

    /// The primary actions keep their full labels and status wraps onto its own row if necessary.
    private func actionBar(canSave: Bool) -> some View {
        // Formatted once on render, with no timer.
        let modified = !editor.isNew && !editor.isDirty
            ? " · Last modified \(Self.lastModifiedText(editor.original.modifiedAt, relativeTo: .now))" : ""
        return ViewThatFits(in: .horizontal) {
            HStack(spacing: DesignSpacing.small) {
                saveStatusLabel(modified: modified, showLastModified: true).fixedSize()
                Spacer(minLength: DesignSpacing.small)
                editorButtons(canSave: canSave)
            }
            HStack(spacing: DesignSpacing.small) {
                saveStatusLabel(modified: modified, showLastModified: false).fixedSize()
                Spacer(minLength: DesignSpacing.small)
                editorButtons(canSave: canSave)
            }
            VStack(alignment: .leading, spacing: DesignSpacing.small) {
                saveStatusLabel(modified: modified, showLastModified: true)
                editorButtons(canSave: canSave).frame(maxWidth: .infinity, alignment: .trailing)
            }
        }
        .padding(.horizontal, DesignSpacing.standard)
        .padding(.vertical, DesignSpacing.small)
        .frame(minHeight: 40 + density.contentSpacing)
        // Controls layer: floats as Liquid Glass on macOS 26 (material on 14–15, opaque under Reduce Transparency).
        .modifier(FloatingControlSurface())
        .padding(.horizontal, DesignSpacing.large)
        .padding(.bottom, DesignSpacing.medium)
    }

    private func saveStatusLabel(modified: String, showLastModified: Bool) -> some View {
        let status = Self.saveStatus(isNew: editor.isNew, isDirty: editor.isDirty)
        return Label {
            Text(status.text + (showLastModified ? modified : ""))
        } icon: {
            Image(systemName: status.symbol)
                .foregroundStyle(editor.isNew ? AnyShapeStyle(.secondary)
                                 : editor.isDirty ? AnyShapeStyle(DesignColor.accent) : AnyShapeStyle(DesignColor.success))
        }
        .font(DesignType.secondary)
        .foregroundStyle(.secondary)
        .help(status.text + modified)
    }

    private func editorButtons(canSave: Bool) -> some View {
        HStack(spacing: DesignSpacing.small) {
            Button(role: .destructive, action: onDelete) {
                Image(systemName: "trash")
                    .font(DesignType.body)
            }
            .buttonStyle(.borderless)
            .foregroundStyle(.secondary)
            .padding(.horizontal, 6)
            .padding(.vertical, 4)
            .contentShape(Rectangle())
            .accessibilityLabel(editor.isNew ? "Discard new snippet" : "Delete snippet")
            .help(editor.isNew ? "Discard this new snippet" : "Delete snippet")
            Divider().frame(height: 16).accessibilityHidden(true)
            Button("Revert") {
                if editor.canRevert { confirmRevert = true }
            }
                .buttonStyle(.bordered)
                .disabled(!editor.canRevert)
            // ⌘S is bound once, by Snippet → Save in the menu bar (enabled exactly when this button is).
            Button("Save") { editor.save(in: library) }
                .prominentButton(enabled: canSave)
                .help("Save (\(KeyboardShortcutIndicator(shortcut: .save).notation))")
        }
        .symbolRenderingMode(.monochrome)
        .symbolVariant(.none)
        .fixedSize()
    }

    /// The action bar's quiet state line; no pop-up confirms a routine save.
    static func saveStatus(isNew: Bool, isDirty: Bool) -> (text: String, symbol: String) {
        if isNew { return ("New snippet, not saved yet", "circle.dashed") }
        return isDirty ? ("Unsaved changes", "pencil.circle") : ("Saved", "checkmark.circle")
    }

    /// "2 min. ago" style; `now` is a parameter so it is testable.
    static func lastModifiedText(_ date: Date, relativeTo now: Date) -> String {
        let formatter = RelativeDateTimeFormatter()
        formatter.dateTimeStyle = .named
        formatter.unitsStyle = .abbreviated
        return formatter.localizedString(for: date, relativeTo: now)
    }

    // MARK: insert menu

    /// Grouped by purpose; every token comes from TemplateInsertions (each one compiles: KeyloomAppTests).
    private func insertMenu(compact: Bool) -> some View {
        Menu {
            ForEach(TemplateInsertions.groups, id: \.title) { group in
                Section(group.title) {
                    ForEach(group.items, id: \.label) { item in Button(item.label) { textController.insert(item.token) } }
                }
            }
            ForEach(TemplateInsertions.submenus, id: \.title) { group in
                Menu(group.title) {
                    ForEach(group.items, id: \.label) { item in
                        if item.token.isEmpty { Divider() } else { Button(item.label) { textController.insert(item.token) } }
                    }
                }
            }
            OtherSnippetMenu(library: library, excludedID: editor.snippetID, controller: textController)
        } label: {
            if compact { Label("Insert", systemImage: "plus.square").labelStyle(.iconOnly) }
            else { Label("Insert", systemImage: "plus.square") }
        }
        .menuStyle(.button)
        .menuIndicator(.visible)
        .fixedSize()
        .help("Insert a template expression at the caret")
    }

    private var shortcutProblem: String? {
        editor.draft.shortcut.isEmpty ? nil : SnippetRules.shortcutProblem(editor.draft.shortcut)
    }

    private func withCursor(_ out: TemplateOutput) -> String {
        guard let back = out.cursorFromEnd else { return out.text }
        var chars = Array(out.text)
        let index = min(max(0, chars.count - back), chars.count)
        chars.insert("‸", at: index)
        return String(chars)
    }

    /// Makes newlines and a trailing space visible in previews.
    private func visible(_ s: String) -> String {
        var t = s.replacingOccurrences(of: "\n", with: "⏎\n")
        if t.hasSuffix(" ") { t.removeLast(); t += "␣" }
        return t
    }
}

/// Insert → Other snippet. Its own view, so a draft edit doesn't rebuild one button per snippet.
private struct OtherSnippetMenu: View {
    let library: SnippetLibrary
    let excludedID: UUID
    let controller: TemplateTextController

    var body: some View {
        Menu("Other snippet") {
            ForEach(library.snippets.filter { $0.id != excludedID }, id: \.id) { s in
                Button(s.shortcut) { controller.insert("{snippet:\(s.shortcut)}") }
            }
        }
    }
}

/// Folder, description, and the form fields with Try Form. Edits the same draft as the editor (no copy of its state).
private struct EditorInspector: View {
    @Bindable var editor: EditorModel
    let library: SnippetLibrary
    @Binding var trial: FormSession?

    var body: some View {
        Form {
            Section {
                Picker("Folder", selection: $editor.draft.folderID) {
                    Text("Unfiled").tag(UUID?.none)
                    ForEach(library.folders) { Text($0.name).tag(UUID?.some($0.id)) }
                }
                TextField("Description", text: Binding(get: { editor.draft.description ?? "" },
                                                       set: { editor.draft.description = $0.isEmpty ? nil : $0 }),
                          prompt: Text("Optional"), axis: .vertical)
                    .lineLimit(2...6)
            } header: {
                GroupLabel(title: "Details")
            }
            if editor.draft.isTemplate { fields }
        }
        .formStyle(.grouped)
    }

    /// Fields detected by the compiler, and "Try Form" with sample input (nothing is sent, nothing is changed).
    @ViewBuilder private var fields: some View {
        let fields = editor.fields
        Section {
            if fields.isEmpty {
                Text("This template asks for nothing. Add a field with Insert → Form field.")
                    .font(DesignType.secondary).foregroundStyle(.secondary)
            }
            ForEach(fields, id: \.name) { f in
                LabeledContent {
                    ViewThatFits(in: .horizontal) {
                        HStack(spacing: DesignSpacing.extraSmall) { fieldTags(for: f) }
                            .fixedSize()
                        VStack(alignment: .trailing, spacing: DesignSpacing.extraSmall) { fieldTags(for: f) }
                    }
                } label: {
                    Text(f.label ?? f.name)
                    Text(f.name).font(.caption.monospaced())
                }
            }
        } header: {
            HStack(alignment: .firstTextBaseline) {
                GroupLabel(title: "Form fields", count: fields.isEmpty ? nil : fields.count)
                Spacer(minLength: DesignSpacing.small)
                if !fields.isEmpty {
                    Button(trial == nil ? "Try Form" : "Close Form") { trial = trial == nil ? editor.trialForm(in: library) : nil }
                        .buttonStyle(.bordered)
                        .controlSize(.small)
                }
            }
        } footer: {
            if !fields.isEmpty {
                Text("When you type the shortcut, Keyloom asks for these values before inserting.")
                    .font(DesignType.secondary).foregroundStyle(.secondary)
            }
        }
        // Bare sections in this Form (no nested Form/scroll view); trial sessions never take focus from the editor.
        if let trial { FormSections(session: trial, autofocus: false) }
    }

    private func fieldTags(for f: TemplateField) -> some View {
        var parts = [f.kind.rawValue]
        if f.required { parts.append("required") }
        else if f.requiredIf != nil { parts.append("conditionally required") }
        if f.visibleIf != nil { parts.append("conditional") }
        return Text(parts.joined(separator: " · "))
            .font(DesignType.caption)
            .foregroundStyle(.secondary)
            .lineLimit(1)
    }
}

/// The Insert menu's expressions, grouped by purpose. Same tokens as before the redesign; KeyloomAppTests compiles
/// every one with TemplateCompiler, so nothing here can drift from the grammar. An empty token is a divider.
enum TemplateInsertions {
    typealias Item = (label: String, token: String)

    static let groups: [(title: String, items: [Item])] = [
        ("Date and time", [("Date", "{date}"), ("Date (yyyy-MM-dd)", "{date:yyyy-MM-dd}"), ("Date in a week", "{date:+7d}"),
                           ("Start of next month", "{date:d MMM|+1M<M}"), ("Next Monday", "{date:EEEE d MMM|>mon}"),
                           ("Time", "{time:HH:mm}")]),
        ("Clipboard and cursor", [("Clipboard", "{clipboard}"), ("Cursor position", "{cursor}")]),
        ("Variables and counters", [("Variable…", "{var:name|default}"), ("Counter…", "{counter:name|4}")]),
        ("Text", [("Uppercase…", "{upper:text}"), ("Lowercase…", "{lower:text}"), ("Title case…", "{title:text}"), ("Trim…", "{trim:text}")]),
        ("Other", [("UUID", "{uuid}"), ("Random choice…", "{random:Hi|Hello|Hey}")]),
    ]

    static let submenus: [(title: String, items: [Item])] = [
        ("Form field", [("Text", "{field:name|label=Name|required}"), ("Multi-line text", "{textarea:notes|label=Notes}"),
                        ("Number", "{number:qty|1|label=Quantity}"), ("Pop-up menu", "{select:choice|A|B|C|label=Choice}"),
                        ("Radio buttons", "{radio:choice|Yes|No|label=Choice}"), ("Checkbox", "{checkbox:flag|label=Include this}"),
                        ("Multiple choice", "{multiselect:items|A|B|C|label=Items}"), ("Date", "{datefield:day|label=Date}"),
                        ("Time", "{timefield:at|label=Time}"), ("", ""), ("Value of a field", "{value:name}")]),
        ("Conditions", [("If… then… else", "{if:{eq:{value:name}|text}|then|else}"), ("Not empty", "{if:{not:{empty:{value:name}}}|then}"),
                        ("And / Or", "{and:{value:a}|{value:b}}"), ("Greater than", "{gt:{value:qty}|10}"),
                        ("Contains", "{contains:{value:items}|A}"), ("", ""), ("For each line or item", "{each:{value:items}|- {item}|\n}"),
                        ("Repeat N times", "{repeat:{value:qty}|Item {item}|\n}"), ("", ""),
                        ("Stop with a message", "{if:{gt:{value:qty}|100}|{error:Order at most 100.}}"),
                        ("Note in the form", "{note:Check the customer's name before sending.}")]),
        ("Calculations", [("Add", "{add:{value:a}|{value:b}}"), ("Subtract", "{sub:{value:a}|{value:b}}"),
                          ("Multiply", "{mul:{value:qty}|{value:price}}"), ("Divide", "{div:{value:a}|{value:b}}"),
                          ("Round", "{round:{value:a}|2}"), ("Min / Max", "{max:{value:a}|{value:b}}"),
                          ("Format number", "{format:{value:a}|2}"), ("Format as currency", "{format:{value:price}|2|USD}")]),
    ]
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
    var showsLineNumbers = false

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        let view = scroll.documentView as! NSTextView
        let editorFont = NSFont.monospacedSystemFont(ofSize: DesignType.editorSize, weight: .regular)
        view.font = editorFont
        view.textColor = .textColor
        view.insertionPointColor = .controlAccentColor
        view.backgroundColor = DesignColor.editor
        view.textContainerInset = NSSize(width: DesignSpacing.medium, height: DesignSpacing.medium)
        view.textContainer?.lineFragmentPadding = 0 // aligns caret and first glyph flush with the inset
        view.typingAttributes = [.font: editorFont, .foregroundColor: NSColor.textColor]
        Self.configureVerbatim(view)
        view.setAccessibilityLabel(label) // a SwiftUI label on the representable doesn't reach the NSTextView
        view.delegate = context.coordinator
        view.string = text
        controller.textView = view
        context.coordinator.highlight(view)
        Self.setLineNumbers(showsLineNumbers, scroll: scroll, view: view)
        return scroll
    }

    /// Updates the existing view in place (no new NSTextView): mode and label changes keep the caret and undo history.
    /// The text is replaced only when it changed outside the view (Revert, Insert, another snippet's draft).
    func updateNSView(_ scroll: NSScrollView, context: Context) {
        guard let view = scroll.documentView as? NSTextView else { return }
        let coordinator = context.coordinator
        var restyle = false
        if coordinator.highlights != highlights { coordinator.highlights = highlights; restyle = true }
        if view.accessibilityLabel() != label { view.setAccessibilityLabel(label) }
        if view.string != text { Self.replaceText(of: view, with: text); restyle = true }
        if restyle { coordinator.highlight(view) }
        Self.setLineNumbers(showsLineNumbers, scroll: scroll, view: view)
    }

    /// Plain text with every automatic substitution off, so the template is stored exactly as typed.
    static func configureVerbatim(_ view: NSTextView) {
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
    }

    /// Replaces the whole text from outside (Revert, another snippet) and drops this view's undo history: the old
    /// edits' ranges refer to the previous text, so Cmd-Z would replay them onto the new one.
    static func replaceText(of view: NSTextView, with text: String) {
        let editorFont = view.font ?? .monospacedSystemFont(ofSize: DesignType.editorSize, weight: .regular)
        view.string = text
        view.typingAttributes = [.font: editorFont, .foregroundColor: NSColor.textColor]
        view.setSelectedRange(NSRange(location: (text as NSString).length, length: 0))
        // NSTextView registers its typing undo on the text storage (checked in TextSubstitutionTests), not on itself.
        if let storage = view.textStorage { view.undoManager?.removeAllActions(withTarget: storage) }
    }

    /// Attaches the gutter when shown and removes it (with its observers) when hidden or in Plain text.
    static func setLineNumbers(_ shown: Bool, scroll: NSScrollView, view: NSTextView) {
        guard shown != (scroll.verticalRulerView is LineNumberRuler) else { return }
        scroll.verticalRulerView = shown ? LineNumberRuler(textView: view, scrollView: scroll) : nil
        scroll.hasVerticalRuler = shown
        scroll.rulersVisible = shown
    }

    func makeCoordinator() -> Coordinator { Coordinator(text: $text, highlights: highlights) }

    @MainActor final class Coordinator: NSObject, NSTextViewDelegate {
        var text: Binding<String>
        var highlights: Bool
        init(text: Binding<String>, highlights: Bool) { self.text = text; self.highlights = highlights }

        func textDidChange(_ notification: Notification) {
            guard let view = notification.object as? NSTextView else { return }
            text.wrappedValue = view.string
            // Plain text keeps its attributes while typing; re-attributing the whole text per keystroke is wasted work.
            // Not while composing (dead keys, IME): resetting attributes drops the marked-text underline and caret.
            // Committing the composition fires textDidChange again, which highlights then.
            if highlights, !view.hasMarkedText() { highlight(view) }
        }

        func highlight(_ view: NSTextView) {
            guard let storage = view.textStorage else { return }
            let editorFont = view.font ?? .monospacedSystemFont(ofSize: DesignType.editorSize, weight: .regular)
            let plainAttributes: [NSAttributedString.Key: Any] = [.font: editorFont, .foregroundColor: NSColor.textColor]
            let full = NSRange(location: 0, length: storage.length)
            let savedSelection = view.selectedRanges
            storage.beginEditing()
            // Plain attributes first, so switching to Plain text also removes earlier colouring.
            storage.setAttributes(plainAttributes, range: full)
            if highlights {
                for span in TemplateSyntax.spans(view.string) where NSMaxRange(NSRange(location: span.location, length: span.length)) <= storage.length {
                    let color = TemplateTokenStyle.color(for: span.kind)
                    storage.addAttribute(.foregroundColor, value: color, range: NSRange(location: span.location, length: span.length))
                }
            }
            storage.endEditing()
            // Keep typing attributes and selection stable so the caret height, baseline and position never drift.
            view.typingAttributes = plainAttributes
            let validSelection = savedSelection.compactMap { value -> NSValue? in
                let range = value.rangeValue
                return NSMaxRange(range) <= storage.length ? value : nil
            }
            if !validSelection.isEmpty, view.selectedRanges != validSelection {
                view.selectedRanges = validSelection
            }
        }
    }
}

/// Sums the heights of the editor parts that don't depend on the preview cap (macOS 14 has no onGeometryChange).
private struct FixedPartsHeightKey: PreferenceKey {
    static let defaultValue: CGFloat = 0
    static func reduce(value: inout CGFloat, nextValue: () -> CGFloat) { value += nextValue() }
}

private extension View {
    func measuringHeight() -> some View {
        background(GeometryReader { Color.clear.preference(key: FixedPartsHeightKey.self, value: $0.size.height) })
    }

    /// Quiet grey fill for secondary controls; outlined under Increase Contrast, where the fill alone vanishes.
    func quietFill<S: InsettableShape>(_ shape: S, outlined: Bool) -> some View {
        background(DesignColor.subtleFill, in: shape)
            .overlay {
                if outlined { shape.strokeBorder(DesignColor.separator).allowsHitTesting(false).accessibilityHidden(true) }
            }
    }

    /// Grey rounded chrome around a borderless toolbar control (Insert, line numbers, help, form fields).
    func quietButtonChrome(outlined: Bool) -> some View {
        padding(.horizontal, 8).padding(.vertical, 4)
            .quietFill(RoundedRectangle(cornerRadius: DesignRadius.standard, style: .continuous), outlined: outlined)
    }
}

/// "Plain text | Dynamic template" with the accent-filled selected segment of M1 (SwiftUI's segmented picker ignores
/// tint on macOS). A native NSSegmentedControl, so keyboard navigation and VoiceOver stay standard.
private struct ModeSegmentedControl: NSViewRepresentable {
    @Binding var isTemplate: Bool

    func makeNSView(context: Context) -> NSSegmentedControl {
        let control = NSSegmentedControl(labels: ["Plain text", "Dynamic template"], trackingMode: .selectOne,
                                         target: context.coordinator, action: #selector(Coordinator.changed(_:)))
        control.selectedSegmentBezelColor = .controlAccentColor
        control.setAccessibilityLabel("Type")
        return control
    }

    func updateNSView(_ control: NSSegmentedControl, context: Context) {
        context.coordinator.isTemplate = $isTemplate
        let segment = isTemplate ? 1 : 0
        if control.selectedSegment != segment { control.selectedSegment = segment }
    }

    func makeCoordinator() -> Coordinator { Coordinator(isTemplate: $isTemplate) }

    @MainActor final class Coordinator: NSObject {
        var isTemplate: Binding<Bool>
        init(isTemplate: Binding<Bool>) { self.isTemplate = isTemplate }
        @objc func changed(_ sender: NSSegmentedControl) { isTemplate.wrappedValue = sender.selectedSegment == 1 }
    }
}

/// UTF-16 offsets where each logical line (paragraph) starts, matching the text system's paragraph breaks:
/// "\n", "\r\n" (once), a lone "\r" and U+2029. A U+2028 line separator stays inside its paragraph, as in the layout.
/// A text ending in a break has an empty last line, like the editor shows.
struct LineIndex: Equatable {
    private(set) var starts: [Int] = [0]

    init(_ text: NSString) {
        let length = text.length
        guard length > 0 else { return }
        var buffer = [unichar](repeating: 0, count: length)
        text.getCharacters(&buffer, range: NSRange(location: 0, length: length))
        for i in 0..<length {
            switch buffer[i] {
            case 0x0A, 0x2029: starts.append(i + 1)
            case 0x0D where i + 1 == length || buffer[i + 1] != 0x0A: starts.append(i + 1)
            default: break
            }
        }
    }

    var lineCount: Int { starts.count }

    /// 0-based logical line containing a UTF-16 location (binary search).
    func line(containing location: Int) -> Int {
        var low = 0, high = starts.count
        while high - low > 1 {
            let mid = (low + high) / 2
            if starts[mid] <= location { low = mid } else { high = mid }
        }
        return low
    }

    func isLineStart(_ location: Int) -> Bool { starts[line(containing: location)] == location }
}

/// Line-number gutter for the template editor. Draws only the visible logical lines (from the TextKit 2 layout
/// fragments in the visible rect), numbering only the first visual line of a wrapped paragraph. The line index is
/// rebuilt on character edits only; drawing is invalidated by edits, scrolling and text-view frame changes.
/// It never touches the text, selection, undo or attributes.
final class LineNumberRuler: NSRulerView {
    private(set) var index: LineIndex
    private weak var textView: NSTextView?
    private static let font = NSFont.monospacedDigitSystemFont(ofSize: NSFont.smallSystemFontSize, weight: .regular)
    private static let padding: CGFloat = 8

    /// Gutter width for at least two digits, plus padding on both sides.
    static func thickness(lineCount: Int) -> CGFloat {
        let digits = max(2, String(lineCount).count)
        let digitWidth = ("8" as NSString).size(withAttributes: [.font: font]).width
        return ceil(CGFloat(digits) * digitWidth) + 2 * padding
    }

    init(textView: NSTextView, scrollView: NSScrollView) {
        self.textView = textView
        index = LineIndex(textView.string as NSString)
        super.init(scrollView: scrollView, orientation: .verticalRuler)
        textView.usesRuler = false // keep AppKit's paragraph-ruler handling (TextKit 1 fallback risk) out of selection changes
        clientView = textView
        reservedThicknessForMarkers = 0
        reservedThicknessForAccessoryView = 0
        ruleThickness = Self.thickness(lineCount: index.lineCount)
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(textStorageEdited(_:)),
                           name: NSTextStorage.didProcessEditingNotification, object: textView.textStorage)
        scrollView.contentView.postsBoundsChangedNotifications = true
        center.addObserver(self, selector: #selector(invalidate),
                           name: NSView.boundsDidChangeNotification, object: scrollView.contentView)
        textView.postsFrameChangedNotifications = true
        center.addObserver(self, selector: #selector(invalidate), name: NSView.frameDidChangeNotification, object: textView)
    }

    required init(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    @objc private func invalidate() { needsDisplay = true }

    @objc private func textStorageEdited(_ note: Notification) {
        guard let storage = note.object as? NSTextStorage, storage.editedMask.contains(.editedCharacters) else { return }
        let oldThickness = Self.thickness(lineCount: index.lineCount)
        index = LineIndex(storage.string as NSString)
        let newThickness = Self.thickness(lineCount: index.lineCount)
        if newThickness != oldThickness {
            // Retiling resizes the text view; not while the storage is still processing this edit.
            DispatchQueue.main.async { [weak self] in self?.ruleThickness = newThickness }
        }
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        DesignColor.editor.setFill()
        dirtyRect.fill()
        let hairline = 1 / (window?.backingScaleFactor ?? 2)
        NSColor.separatorColor.setFill()
        NSRect(x: bounds.maxX - hairline, y: dirtyRect.minY, width: hairline, height: dirtyRect.height).fill()
        let attributes: [NSAttributedString.Key: Any] = [.font: Self.font, .foregroundColor: NSColor.secondaryLabelColor]
        for label in visibleLabels() where label.rect.maxY >= dirtyRect.minY && label.rect.minY <= dirtyRect.maxY {
            let number = String(label.number) as NSString
            let size = number.size(withAttributes: attributes)
            number.draw(at: NSPoint(x: bounds.maxX - Self.padding - size.width,
                                    y: label.rect.midY - size.height / 2), withAttributes: attributes)
        }
    }

    /// 1-based numbers of the visible logical lines with the rect of each one's first visual line, in ruler coordinates.
    func visibleLabels() -> [(number: Int, rect: NSRect)] {
        guard let textView, let layout = textView.textLayoutManager, let content = layout.textContentManager else { return [] }
        let origin = textView.textContainerOrigin
        let visible = textView.visibleRect
        let lineHeight = ceil(Self.lineHeight(textView.font))
        var labels: [(number: Int, rect: NSRect)] = []
        func add(_ number: Int, _ rect: NSRect) { // rect in text-container coordinates
            guard number > (labels.last?.number ?? 0) else { return }
            labels.append((number, convert(rect.offsetBy(dx: origin.x, dy: origin.y), from: textView)))
        }
        let documentStart = content.documentRange.location
        let top = layout.textLayoutFragment(for: CGPoint(x: 0, y: max(0, visible.minY - origin.y)))?.rangeInElement.location
            ?? documentStart
        var last: NSTextLayoutFragment?
        layout.enumerateTextLayoutFragments(from: top, options: [.ensuresLayout]) { fragment in
            let frame = fragment.layoutFragmentFrame
            if frame.minY + origin.y > visible.maxY { return false }
            last = fragment
            let offset = content.offset(from: documentStart, to: fragment.rangeInElement.location)
            if let first = fragment.textLineFragments.first, index.isLineStart(offset) {
                let bounds = first.typographicBounds
                add(index.line(containing: offset) + 1, NSRect(x: frame.minX, y: frame.minY + bounds.minY,
                                                               width: bounds.width, height: bounds.height))
            }
            return true
        }
        // The empty line after a final break (or an empty text) has no fragment of its own: it is the last
        // fragment's extra (empty) line, or else the line just below that fragment.
        let length = textView.textStorage?.length ?? 0 // no full-string copy per draw
        if index.starts.last == length {
            var rect = NSRect(x: 0, y: 0, width: 0, height: lineHeight)
            if let last {
                let frame = last.layoutFragmentFrame
                if let extra = last.textLineFragments.last, last.textLineFragments.count > 1, extra.characterRange.length == 0 {
                    rect = extra.typographicBounds.offsetBy(dx: frame.minX, dy: frame.minY)
                } else {
                    rect.origin.y = length == 0 ? frame.minY : frame.maxY
                }
            }
            if rect.minY + origin.y <= visible.maxY { add(index.lineCount, rect) }
        }
        return labels
    }

    private static func lineHeight(_ font: NSFont?) -> CGFloat {
        guard let font else { return 17 }
        return font.ascender - font.descender + font.leading
    }
}

/// In-app reference, condensed from docs/user-guide/templates.md, grouped like the Insert menu (TemplateInsertions).
struct TemplateHelp: View {
    static let groups: [(title: String, rows: [(String, String)])] = [
        ("Date and time", [
            ("{date}  {date:yyyy-MM-dd}", "Today; custom format (ICU pattern) or iso"),
            ("{date:+7d}  {date:d MMM|-1M}", "Offsets: y M w d h m; combine like +1y-2d"),
            ("{date:|+1M<M}  {date:|>w}  {date:|>mon}", "Start (<) or end (>) of y M w d h; next (>) or previous (<) weekday"),
            ("{time:HH:mm||UTC}", "Time, with an optional time zone"),
        ]),
        ("Clipboard and cursor", [
            ("{clipboard}  {clipboard:fallback}", "Clipboard text, read only at expansion"),
            ("{cursor}", "Caret position after expansion (once)"),
        ]),
        ("Variables and counters", [
            ("{var:name|Guest}", "Variable from Settings → Templates, with default"),
            ("{counter:invoice|4}", "Next number of a persistent counter, zero-padded"),
        ]),
        ("Form fields", [
            ("{field:name|label=Name|required}", "Asks in a form; also textarea, number, select, radio, checkbox, multiselect, datefield, timefield"),
            ("{value:name}", "A form field's value again"),
        ]),
        ("Conditions and calculations", [
            ("{if:{eq:{value:x}|A}|then|else}", "Conditionals: eq neq gt gte lt lte contains empty and or not"),
            ("{add:…} {sub:…} {mul:…} {div:…} {round:…|2}", "Calculations"),
            ("{each:{value:items}|- {item}|⏎}", "Repeat for each line or chosen item"),
            ("{repeat:3|Row {item}|⏎}", "Repeat a number of times; {item} is 1, 2, 3…"),
            ("{format:{value:x}|2|EUR}", "Number with grouping and places; optional currency"),
            ("{if:{empty:{value:x}}|{error:Enter x}}", "Stop the expansion with your message"),
            ("{note:Read this first}", "Shown in the form, never typed"),
        ]),
        ("Text", [
            ("{upper:…} {lower:…} {title:…} {trim:…}", "Transform text, including nested expressions"),
        ]),
        ("Other", [
            ("{random:Hi|Hello}", "One choice at random"),
            ("{uuid}", "A new UUID"),
        ]),
        ("Snippets", [
            ("{snippet:/sig}", "Another snippet's text (templates are evaluated)"),
        ]),
        ("Escapes", [
            ("\\{  \\}  \\|  \\\\", "Literal brace, pipe or backslash"),
        ]),
    ]

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: DesignSpacing.standard) {
                SectionHeading("Template syntax")
                ForEach(Self.groups, id: \.title) { group in
                    VStack(alignment: .leading, spacing: DesignSpacing.small) {
                        SectionHeading(group.title)
                        ForEach(group.rows, id: \.0) { row in
                            VStack(alignment: .leading, spacing: DesignSpacing.extraSmall / 2) {
                                Text(row.0).font(DesignType.shortcutCompact).textSelection(.enabled)
                                Text(row.1).font(DesignType.secondary).foregroundStyle(.secondary)
                            }
                        }
                    }
                }
                Divider()
                SectionHeading("Example")
                Text("Hi {var:first_name|there},\nInvoice INV-{date:yyyy}-{counter:invoice|4} is due {date:d MMM|+14d}.\n{cursor}\n{snippet:/sig}")
                    .font(DesignType.shortcut).textSelection(.enabled)
                Text("If anything fails (a missing variable, an empty clipboard), nothing is typed and your shortcut stays as it was.")
                    .font(DesignType.secondary).foregroundStyle(.secondary)
            }
            .padding(DesignSpacing.standard)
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
    var addFromExamples: () -> Void
    var snippetEnabled = false
    var toggleInspector: (() -> Void)?
    var inspectorVisible = false
}

private struct SnippetCommandsKey: FocusedValueKey { typealias Value = SnippetCommands }

extension FocusedValues {
    var snippetCommands: SnippetCommands? {
        get { self[SnippetCommandsKey.self] }
        set { self[SnippetCommandsKey.self] = newValue }
    }
}
