import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
import KeyloomStorage
import KeyloomTemplates

private func tempURL() -> URL {
    FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-app-\(UUID().uuidString)/keyloom.sqlite3")
}

@MainActor
private func library(_ seed: [Snippet] = []) throws -> SnippetLibrary {
    let url = tempURL()
    let store = try SnippetStore(url: url)
    for s in seed { try store.insert(s) }
    store.close()
    let lib = SnippetLibrary(storeURL: url, notifies: false)
    lib.open()
    return lib
}

@MainActor @Test func editorValidatesLikeTheStoreAndReportsConflicts() throws {
    let lib = try library([Snippet(name: "Email", shortcut: "/email", content: "x")])
    let e = EditorModel.newSnippet(folderID: nil, trigger: .immediate)
    #expect(!e.isDirty && !e.canSave(among: lib.snippets))
    e.draft.shortcut = "/e"; e.draft.content = "y"
    #expect(e.conflictMessage(among: lib.snippets)?.contains("/email") == true)  // /e would fire inside /email
    e.draft.shortcut = "/new"
    #expect(e.canSave(among: lib.snippets))
    e.draft.isTemplate = true; e.draft.content = "Hi {nope}"
    #expect(e.validationMessage?.contains("unknown function") == true)            // the store would reject it too
    e.draft.content = "Hi {snippet:/missing}"
    #expect(e.validationMessage == nil && e.missingReferences(among: lib.snippets) == ["/missing"])
    e.draft.content = "Hi {var:name|there}"
    #expect(e.save(in: lib) && !e.isNew && lib.snippets.count == 2)
}

@MainActor @Test func duplicateNeedsANewShortcutAndIsDirty() throws {
    let original = Snippet(name: "Sig", shortcut: ";sig", content: "Best", folderID: nil, isTemplate: true)
    let copy = EditorModel.duplicate(of: original)
    #expect(copy.isNew && copy.isDirty && copy.draft.shortcut.isEmpty && copy.draft.isTemplate && copy.draft.id != original.id)
}

@MainActor @Test func revisionConflictIsReportedNotOverwritten() throws {
    let lib = try library([Snippet(name: "A", shortcut: "/a", content: "one")])
    let e = EditorModel(snippet: lib.snippets[0], isNew: false)
    let other = try SnippetStore(url: lib.storeURL)                                // e.g. the CLI edits it meanwhile
    var s = try other.find("/a")!; s.content = "elsewhere"; try other.update(s)
    e.draft.content = "mine"
    #expect(!e.save(in: lib) && e.saveError?.contains("changed elsewhere") == true)
    #expect(try other.find("/a")?.content == "elsewhere")
}

@MainActor @Test func libraryManagesPersistentFoldersAndFilters() throws {
    let lib = try library([Snippet(name: "A", shortcut: "/a", content: "alpha"),
                           Snippet(name: "T", shortcut: "/t", content: "{date}", isTemplate: true)])
    let work = try lib.createFolder("Work")
    let empty = try lib.createFolder("Empty")
    #expect(lib.folders.map(\.name) == ["Empty", "Work"] && lib.count(.folder(empty.id)) == 0) // empty folders are listed
    try lib.move([lib.snippet(lib.snippets.first { $0.shortcut == "/a" }?.id)!.id], to: work.id)
    lib.sidebar = .folder(work.id)
    #expect(lib.visible.map(\.shortcut) == ["/a"])
    lib.sidebar = .templates
    #expect(lib.visible.map(\.shortcut) == ["/t"])
    lib.sidebar = .folder(work.id)
    try lib.deleteFolder(work.id)
    #expect(lib.sidebar == .unfiled && lib.snippets.count == 2 && lib.snippets.allSatisfy { $0.folderID == nil })
    lib.close()
    #expect(lib.snippets.isEmpty && lib.folders.isEmpty)                          // closing frees the data
}

@MainActor @Test func templatePreviewHasNoSideEffectsAndSamplesTheClipboard() throws {
    let lib = try library([Snippet(name: "S", shortcut: "/sig", content: "— Anu")])
    let store = try SnippetStore(url: lib.storeURL)
    try store.setCounter("inv", to: 4)
    lib.reload()
    var clipboardReads = 0
    let e = EditorModel(snippet: Snippet(name: "T", shortcut: "/t", content: "#{counter:inv} {clipboard} {snippet:/sig}", isTemplate: true), isNew: true)
    let sample = try e.templatePreview(in: lib, clipboard: { clipboardReads += 1; return "real" })!.get()
    #expect(sample.text == "#5 \(TemplatePreview.sampleClipboard) — Anu" && clipboardReads == 0) // sample: real clipboard untouched
    _ = e.templatePreview(in: lib, clipboard: { "real" })
    #expect(try store.counterValue("inv") == 4)                                    // previews never increment counters
    e.livePreview = true
    #expect(try e.templatePreview(in: lib, clipboard: { clipboardReads += 1; return "real" })!.get().text.contains("real"))
    #expect(clipboardReads == 1)
}

@MainActor @Test func templateDataStoresVariablesAndCounters() throws {
    let url = tempURL()
    _ = try SnippetStore(url: url)
    let data = TemplateData(storeURL: url, notifies: false)
    data.setVariable("first_name", "Anu")
    data.setCounter("invoice", 41)
    #expect(data.variables.map(\.name) == ["first_name"] && data.counters.first?.value == 41 && data.error == nil)
    data.setVariable("1bad", "x")
    #expect(data.error != nil)
}

@MainActor @Test func archiveRoundTripKeepsFoldersIncludingEmptyOnes() throws {
    let lib = try library([Snippet(name: "A", shortcut: "/a", content: "alpha", folder: "Work")])
    _ = try lib.createFolder("Empty")
    let file = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-export-\(UUID().uuidString).json")
    #expect(try ArchiveService.export(to: file, storeURL: lib.storeURL) == 1)
    let mode = try FileManager.default.attributesOfItem(atPath: file.path)[.posixPermissions] as? Int
    #expect(mode == 0o600)
    let target = tempURL()
    _ = try SnippetStore(url: target)
    let plan = try ArchiveService.prepareImport(from: file, storeURL: target)
    try ArchiveService.commitImport(plan, storeURL: target, notify: false)
    #expect(try SnippetStore(url: target).folders().map(\.name) == ["Empty", "Work"])
}

@Test func statusSummaries() {
    #expect(AgentMonitor.summary(for: AgentStatus(pid: 1, running: true)) == "Expansion active")
    #expect(AgentMonitor.summary(for: AgentStatus(pid: 1, running: true, paused: true)) == "Expansion paused")
    #expect(AgentMonitor.summary(for: AgentStatus(inputMonitoringDenied: true)).contains("Input Monitoring"))
    #expect(AgentMonitor.summary(for: AgentStatus(crashLoop: true)).contains("crashes"))
}

/// Sidebar badges come from one pass per reload, not per render; every item, folders included, adds up.
@Test func sidebarCountsCoverEveryItemInOnePass() {
    let work = UUID()
    let snippets = [
        Snippet(name: "a", shortcut: ";a", content: "x"),
        Snippet(name: "b", shortcut: ";b", content: "{date}", folderID: work, isTemplate: true),
        Snippet(name: "c", shortcut: ";c", content: "y", folderID: work, enabled: false),
    ]
    let counts = SidebarItem.counts(snippets)
    #expect(counts[.all] == 3 && counts[.enabled] == 2 && counts[.disabled] == 1)
    #expect(counts[.templates] == 1 && counts[.unfiled] == 1 && counts[.folder(work)] == 2)
    #expect(SidebarItem.counts([]) == [.all: 0])
}

@MainActor @Test func libraryCountsFollowWritesAndClose() throws {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-counts-\(UUID().uuidString)/keyloom.sqlite3")
    let lib = SnippetLibrary(storeURL: url, notifies: false)
    lib.open()
    #expect(lib.count(.all) == 0)
    let folder = try lib.createFolder("Work")
    _ = try lib.save(Snippet(name: "a", shortcut: ";a", content: "x", folderID: folder.id), isNew: true)
    #expect(lib.count(.all) == 1 && lib.count(.folder(folder.id)) == 1 && lib.count(.unfiled) == 0)
    try lib.move([lib.snippets[0].id], to: nil)
    #expect(lib.count(.folder(folder.id)) == 0 && lib.count(.unfiled) == 1)
    lib.close()
    #expect(lib.count(.all) == 0)
}

/// The editor caches one compile per template text; every derived value must follow edits, not the cached text.
@MainActor @Test func editorCompileCacheFollowsEdits() {
    let editor = EditorModel.newSnippet(folderID: nil, trigger: .immediate)
    editor.draft.isTemplate = true
    editor.draft.content = "{field:name|label=Name}"
    #expect(editor.templateError == nil && editor.fields.map(\.name) == ["name"])
    editor.draft.content = "{field:name"                     // broken
    #expect(editor.templateError != nil && editor.fields.isEmpty && editor.trialForm(in: SnippetLibrary(storeURL: URL(fileURLWithPath: "/dev/null/x"), notifies: false)) == nil)
    editor.draft.content = "{number:qty|1} {snippet:;nope}"  // fixed again, with a missing reference
    #expect(editor.templateError == nil && editor.fields.map(\.name) == ["qty"])
    #expect(editor.missingReferences(among: []) == [";nope"])
    editor.draft.isTemplate = false
    #expect(editor.templateError == nil && editor.fields.isEmpty)
}

