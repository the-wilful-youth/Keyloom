import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
import KeyloomStorage
import KeyloomSync

// Phase 10 app review: unsaved-change protection, user-facing error texts, search/folder/export/sync logic paths.
// Everything uses temp databases, in-memory keys and an isolated UserDefaults suite.

private func tempStore(_ seed: [Snippet] = []) throws -> URL {
    let url = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-ux-\(UUID().uuidString)/keyloom.sqlite3")
    let store = try SnippetStore(url: url)
    for s in seed { try store.insert(s) }
    store.close()
    return url
}

@MainActor
private func openLibrary(_ seed: [Snippet] = []) throws -> SnippetLibrary {
    let lib = SnippetLibrary(storeURL: try tempStore(seed), notifies: false)
    lib.open()
    return lib
}

@MainActor
private func isolatedModel() throws -> AppModel {
    let defaults = try #require(UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)"))
    return AppModel(settings: AppSettings(defaults: defaults), agent: AgentMonitor(observe: false), observeForms: false,
                    sync: SyncCoordinator(storeURL: try tempStore(), keys: InMemoryKeyStore(), makeWatcher: { _ in nil }, notifies: false))
}

// MARK: unsaved changes

@MainActor @Test func quittingAsksAboutADraftStashedWhenTheWindowClosed() throws {
    let model = try isolatedModel()
    #expect(!model.needsQuitConfirmation)
    model.hasUnsavedChanges = true                                             // editor open and dirty
    #expect(model.needsQuitConfirmation)
    model.hasUnsavedChanges = false                                            // window closed: flag cleared…
    let draft = EditorModel.newSnippet(folderID: nil, trigger: .immediate)
    draft.draft.content = "unsaved"
    model.stashedDraft = draft                                                 // …but the draft lives on in memory
    #expect(model.needsQuitConfirmation)
    model.stashedDraft = EditorModel.newSnippet(folderID: nil, trigger: .immediate) // clean stash: nothing to lose
    #expect(!model.needsQuitConfirmation)
}

@MainActor @Test func ownFolderDeleteAndMoveDoNotTurnUnsavedEditsIntoConflicts() throws {
    let lib = try openLibrary()
    let work = try lib.createFolder("Work")
    let home = try lib.createFolder("Home")
    let s = try lib.save(Snippet(name: "A", shortcut: ";a", content: "one", folderID: work.id), isNew: true)
    let e = EditorModel(snippet: s, isNew: false)
    e.draft.content = "mine"                                                   // unsaved edit
    try lib.deleteFolder(work.id)                                              // bumps the snippet's revision
    let current = try #require(lib.snippet(s.id))
    #expect(current.revision == s.revision + 1 && current.folderID == nil)

    let stale = EditorModel(snippet: s, isNew: false); stale.draft.content = "mine"; stale.draft.folderID = nil
    #expect(!stale.save(in: lib) && stale.saveError?.contains("changed elsewhere") == true) // the defect without rebase

    e.rebase(onto: current)
    #expect(e.isDirty && e.draft.content == "mine" && e.draft.folderID == nil)
    try lib.move([s.id], to: home.id)                                          // another own write
    e.rebase(onto: try #require(lib.snippet(s.id)))
    #expect(e.draft.folderID == home.id && e.save(in: lib) && lib.snippet(s.id)?.content == "mine")
}

@MainActor @Test func deletingTheOpenSnippetsFolderKeepsACleanEditorClean() throws {
    let lib = try openLibrary()
    let work = try lib.createFolder("Work")
    let s = try lib.save(Snippet(name: "A", shortcut: ";a", content: "one", folderID: work.id), isNew: true)
    let clean = EditorModel(snippet: s, isNew: false)
    let fresh = EditorModel.newSnippet(folderID: work.id, trigger: .immediate)
    let moved = EditorModel(snippet: try lib.save(Snippet(name: "B", shortcut: ";b", content: "b"), isNew: true), isNew: false)
    moved.draft.folderID = work.id; moved.draft.content = "edited"             // unsaved edits, one picks the folder
    try lib.deleteFolder(work.id)
    for e in [clean, fresh, moved] { e.folderDeleted(work.id) }
    #expect(!clean.isDirty && clean.draft.folderID == work.id)                 // left for the clean-editor reload
    #expect(!fresh.isDirty && fresh.draft.folderID == nil)
    #expect(moved.isDirty && moved.draft.folderID == nil && moved.save(in: lib))
    let reloaded = EditorModel(snippet: try #require(lib.snippet(s.id)), isNew: false) // what refreshCleanEditor does
    reloaded.draft.content = "two"
    #expect(reloaded.save(in: lib) && lib.snippet(s.id)?.folderID == nil)
}

@MainActor @Test func unsavedEditsToASnippetDeletedElsewhereCanBeSavedAsNew() throws {
    let lib = try openLibrary([Snippet(name: "A", shortcut: ";a", content: "one")])
    let s = lib.snippets[0]
    let e = EditorModel(snippet: s, isNew: false)
    e.draft.content = "mine"
    try SnippetStore(url: lib.storeURL).delete(id: s.id)                       // CLI, sync or restore
    lib.reload()
    #expect(!e.save(in: lib) && e.isNew && e.isDirty && e.draft.content == "mine")
    #expect(e.saveError?.contains("deleted elsewhere") == true && e.snippetID == e.draft.id && e.draft.id != s.id)
    #expect(e.canSave(in: lib) && e.save(in: lib) && !e.isNew)
    #expect(lib.snippets.map(\.content) == ["mine"] && lib.snippets[0].shortcut == ";a")
}

@MainActor @Test func previewCountersComeFromTheLoadedLibrary() throws {
    let lib = try openLibrary()
    let store = try SnippetStore(url: lib.storeURL)
    try store.setCounter("inv", to: 4)
    #expect(lib.peekCounter("inv") == 1)                                       // no database read per preview
    lib.reload()                                                               // the agent's change notification
    #expect(lib.peekCounter("inv") == 5 && lib.peekCounter("other") == 1)
    lib.close()
    #expect(lib.peekCounter("inv") == 1)
}

@MainActor @Test func rebaseKeepsTheUsersOwnChoiceOnTheSameField() throws {
    let lib = try openLibrary([Snippet(name: "A", shortcut: ";a", content: "x")])
    let s = lib.snippets[0]
    let e = EditorModel(snippet: s, isNew: false)
    e.draft.enabled = false; e.draft.name = "Renamed"
    try lib.setEnabled(s.id, false)                                            // context menu on the edited row
    e.rebase(onto: try #require(lib.snippet(s.id)))
    #expect(e.draft.name == "Renamed" && !e.draft.enabled && e.save(in: lib))
    let fresh = EditorModel.newSnippet(folderID: nil, trigger: .immediate)
    fresh.draft.content = "new"
    fresh.rebase(onto: s)                                                      // never for a new snippet
    #expect(fresh.draft.content == "new" && fresh.isNew)
}

// MARK: search, folders, export

@MainActor @Test func searchCombinesWithSidebarFilters() throws {
    let lib = try openLibrary([
        Snippet(name: "Invoice", shortcut: ";inv", content: "INV-{counter:inv}", isTemplate: true),
        Snippet(name: "Invoice note", shortcut: ";note", content: "Thanks for the invoice", trigger: .delimiter, enabled: false),
        Snippet(name: "Address", shortcut: ";addr", content: "Café Straße 1", isTemplate: true),
    ])
    lib.query = "invoice"
    #expect(Set(lib.visible.map(\.shortcut)) == [";inv", ";note"])
    lib.sidebar = .templates
    #expect(lib.visible.map(\.shortcut) == [";inv"])                          // template filter and query together
    lib.sidebar = .disabled
    #expect(lib.visible.map(\.shortcut) == [";note"])
    lib.sidebar = .all; lib.query = "cafe strasse"                            // diacritic-insensitive, every term
    #expect(lib.visible.map(\.shortcut) == [";addr"])
    lib.query = "  "
    #expect(lib.visible.count == 3)
}

@MainActor @Test func folderErrorsAreSentencesAndAFolderSelectionSurvivesDeletion() throws {
    let lib = try openLibrary()
    let work = try lib.createFolder("Work")
    do { _ = try lib.createFolder("work"); Issue.record("duplicate accepted") } catch {
        #expect(UserMessage.text(for: error) == "A folder named “work” already exists.") // not "conflict: a folder…"
    }
    lib.sidebar = .folder(work.id)
    let store = try SnippetStore(url: lib.storeURL); try store.deleteFolder(id: work.id); store.close() // elsewhere (CLI, sync)
    lib.reload()
    #expect(lib.sidebar == .all)                                               // a vanished folder isn't left selected
}

@MainActor @Test func savingIntoADeletedFolderExplainsWhatToDo() throws {
    let lib = try openLibrary([Snippet(name: "A", shortcut: ";a", content: "x")])
    let gone = try lib.createFolder("Gone")
    let e = EditorModel(snippet: lib.snippets[0], isNew: false)
    e.draft.folderID = gone.id
    try lib.deleteFolder(gone.id)
    #expect(!e.save(in: lib) && e.saveError?.contains("Choose another folder") == true)
}

@MainActor @Test func exportOfChosenSnippetsContainsOnlyThose() throws {
    let url = try tempStore([Snippet(name: "A", shortcut: ";a", content: "a"), Snippet(name: "B", shortcut: ";b", content: "b"),
                             Snippet(name: "C", shortcut: ";c", content: "c")])
    let ids = Set(try SnippetStore(url: url).all().filter { $0.shortcut != ";b" }.map(\.id))
    let out = url.deletingLastPathComponent().appendingPathComponent("chosen.json")
    #expect(try ArchiveService.export(to: out, scope: .snippets(ids), storeURL: url) == 2)
    let archive = try SnippetArchive.decode(Data(contentsOf: out))
    #expect(Set(archive.snippets.map(\.shortcut)) == [";a", ";c"] && archive.variables == nil && archive.counters == nil)
}

@MainActor @Test func importAndRestoreFailuresAreExplainedWithDetailsKept() throws {
    let url = try tempStore([Snippet(name: "A", shortcut: ";a", content: "a")])
    let export = url.deletingLastPathComponent().appendingPathComponent("again.json")
    try ArchiveService.export(to: export, storeURL: url)
    do { _ = try ArchiveService.prepareImport(from: export, storeURL: url); Issue.record("re-import accepted") } catch {
        let text = UserMessage.withDetails(error)                              // the same file imported twice
        #expect(text.hasPrefix("This file contains snippets that are already in your library") && text.contains("Details: conflict:"))
    }
    let junk = url.deletingLastPathComponent().appendingPathComponent("junk.sqlite3")
    try Data("not a database".utf8).write(to: junk)
    do { _ = try ArchiveService.inspectBackup(at: junk); Issue.record("junk accepted") } catch {
        #expect(UserMessage.text(for: error).contains("isn't a Keyloom database") || UserMessage.text(for: error).hasPrefix("Not a Keyloom database"))
    }
}

@MainActor @Test func unreadableLibraryReportsAReadableLoadError() throws {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-ux-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let file = dir.appendingPathComponent("keyloom.sqlite3")
    try Data(repeating: 0x41, count: 4096).write(to: file)                     // not SQLite
    let lib = SnippetLibrary(storeURL: file, notifies: false)
    lib.open()
    let error = try #require(lib.loadError)
    #expect(error.first?.isUppercase == true && !error.hasPrefix("database is corrupt") && error.hasSuffix("."))
}

// MARK: sync settings error states

@MainActor @Test func syncSetupAndResolveErrorsAreActionable() async throws {
    let c = SyncCoordinator(storeURL: try tempStore(), keys: InMemoryKeyStore(), makeWatcher: { _ in nil }, notifies: false)
    let notAFolder = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-missing-\(UUID().uuidString)")
    do { _ = try await c.connect(folder: notAFolder, password: "correct horse battery", deviceName: "A"); Issue.record("missing folder accepted") } catch {
        #expect(UserMessage.text(for: error).hasSuffix("isn't a folder.") && !c.isEnabled)
    }
    c.resolve(UUID(), .keepRemote)                                             // already resolved elsewhere
    #expect(c.error?.contains("already resolved") == true)

    let clash = StoreError.conflict(";a conflicts with ;ab: ;a expands while typing ;ab, so ;ab can never be typed")
    let snippet = SyncCoordinator.resolutionMessage(clash, .keepRemote, kind: .snippet)
    #expect(snippet.hasPrefix("Can't keep the other Mac's version: ;a conflicts with ;ab") && snippet.contains("Keep Both"))
    let folder = SyncCoordinator.resolutionMessage(StoreError.conflict("a folder named “Work” already exists"), .keepRemote, kind: .folder)
    #expect(folder.contains("clashing folder") && !folder.contains("Keep Both"))
    #expect(SyncCoordinator.resolutionMessage(clash, .keepLocal, kind: .snippet) == UserMessage.text(for: clash))
}

@Test func userMessagesAreSentencesForEveryStoreError() {
    #expect(UserMessage.text(for: StoreError.conflict("snippet changed elsewhere (revision 3, expected 2)")).contains("Revert"))
    #expect(UserMessage.text(for: StoreError.corrupt("malformed")).contains("restore a backup"))
    #expect(UserMessage.text(for: StoreError.newerSchema(found: 9, supported: 4)).contains("Update Keyloom"))
    #expect(UserMessage.text(for: StoreError.sqlite(code: 5, message: "database is locked")).contains("busy"))
    #expect(UserMessage.text(for: StoreError.sqlite(code: 261, message: "busy recovery")).contains("busy"))   // extended code
    #expect(UserMessage.text(for: StoreError.sqlite(code: 13, message: "full")).contains("free space"))
    #expect(UserMessage.text(for: ValidationError("shortcut must not be empty")) == "Shortcut must not be empty.")
    #expect(UserMessage.withDetails(ValidationError("already fine.")) == "Already fine.")          // no duplicate details
    #expect(UserMessage.withDetails(StoreError.notFound("x")).hasSuffix("Details: not found: x"))
}
