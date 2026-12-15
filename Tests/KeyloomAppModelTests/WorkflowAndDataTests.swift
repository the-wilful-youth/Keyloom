import CryptoKit
import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
import KeyloomIPC
import KeyloomStorage
import KeyloomTemplates

private func tempDir() -> URL {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-e-\(UUID().uuidString)")
    try? FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
}

private func newStore(_ seed: [Snippet] = []) throws -> URL {
    let url = tempDir().appendingPathComponent("keyloom.sqlite3")
    let store = try SnippetStore(url: url)
    for s in seed { try store.insert(s) }
    store.close()
    return url
}

// MARK: forms

@MainActor
private final class FakeTransport: FormTransport {
    var pending: Data?
    var reply: FormReply?
    var submitted: [(String, [String: TemplateFieldValue])] = []
    var cancelled: [String] = []
    var onCancel: (() async -> Void)?
    func pendingForm() async -> Data? { pending }
    func submitForm(_ id: String, values: Data) async -> FormReply? {
        submitted.append((id, try! JSONDecoder().decode([String: TemplateFieldValue].self, from: values)))
        return reply
    }
    func cancelForm(_ id: String) async -> Bool? {
        cancelled.append(id)
        if let p = pending, (try? FormRequest.decode(p))?.id == id { pending = nil } // the agent drops it
        await onCancel?()
        return true
    }
}

private let formSource = "Hi {field:name|label=Name|required}{if:{checkbox:more|label=More}| {field:extra|label=Extra|if={value:more}|requiredif={value:more}}|} #{counter:n} {clipboard}"

private func request(_ source: String = formSource, id: String = "r1", expires: Date = Date().addingTimeInterval(120)) throws -> Data {
    let t = try TemplateCompiler.compile(source)
    return try FormRequest(id: id, shortcut: ";hi", title: ";hi", templateSource: source, fields: JSONEncoder().encode(t.fields),
                           createdAt: Date(), expiresAt: expires).encoded()
}

@MainActor @Test func formSessionVisibilityValidationAndPreview() async throws {
    let session = try FormSession.decode(try request(), sources: PreviewSources(peek: { _ in 7 }))
    #expect(session.visibleFields.map(\.name) == ["name", "more"])           // extra hidden until "more" is ticked
    #expect(session.error(for: "name") == nil)                                // untouched: no inline error yet
    var reads = 0
    let preview = try session.preview(clipboard: { reads += 1; return "secret" }).get()
    #expect(preview.text == "Hi ‹Name› #7 \(TemplatePreview.sampleClipboard)" && reads == 0) // placeholders, peeked counter, sample clipboard
    session.set("more", .bool(true))
    #expect(session.visibleFields.map(\.name) == ["name", "more", "extra"] && session.isRequired(session.fields[2]))
    let transport = FakeTransport()
    #expect(await session.submit(via: transport) == .editing)                 // local validation: nothing sent
    #expect(transport.submitted.isEmpty && session.error(for: "name") != nil && session.message != nil)
    session.liveValues = true
    _ = session.preview(clipboard: { reads += 1; return "secret" })
    #expect(reads == 1)
}

@MainActor @Test func formSessionOutcomes() async throws {
    func filled(_ reply: FormReply?) async throws -> (FormSession, FakeTransport) {
        let s = try FormSession.decode(try request())
        s.set("name", .text("Anu")); s.set("extra", .text("hidden value"))
        let t = FakeTransport(); t.reply = reply
        await s.submit(via: t)
        return (s, t)
    }
    let (inserted, t1) = try await filled(FormReply(outcome: FormOutcome.inserted.rawValue))
    #expect(inserted.phase == .inserted && t1.submitted.first?.0 == "r1")
    #expect(t1.submitted.first?.1["extra"] == nil && t1.submitted.first?.1["name"] == .text("Anu")) // hidden fields aren't sent
    let (invalid, _) = try await filled(FormReply(outcome: FormOutcome.invalid.rawValue, message: "bad"))
    #expect(invalid.phase == .editing && invalid.message == "bad")
    let (lost, _) = try await filled(FormReply(outcome: FormOutcome.contextLost.rawValue, text: "Hi Anu"))
    #expect(lost.phase == .contextLost("Hi Anu"))
    #expect(try await filled(FormReply(outcome: FormOutcome.unknownRequest.rawValue)).0.phase == .expired)
    #expect(try await filled(nil).0.phase == .noReply)                        // no answer: never "inserted", never "nothing typed"
    #expect(FormSession.noReplyMessage.contains("may still be typed") && !FormSession.noReplyMessage.contains("Nothing was typed"))
    if case .failed = try await filled(FormReply(outcome: FormOutcome.failed.rawValue, message: "x")).0.phase {} else { Issue.record("failed expected") }

    let s = try FormSession.decode(try request())
    let t = FakeTransport()
    await s.cancel(via: t)
    #expect(s.phase == .cancelled && t.cancelled == ["r1"])
    s.set("name", .text("late"))
    #expect(s.value("name") == nil)                                           // closed sessions ignore edits
}

@MainActor @Test func formRequestsExpireAndAreRejectedWhenMalformed() async throws {
    #expect(throws: (any Error).self) { try FormSession.decode(try request(expires: Date().addingTimeInterval(-1))) }
    #expect(throws: (any Error).self) { try FormSession.decode(Data("{}".utf8)) }
    let s = try FormSession.decode(try request(expires: Date().addingTimeInterval(5)))
    s.expire(now: Date().addingTimeInterval(10))
    #expect(s.phase == .expired)
    let late = try FormSession.decode(try request(expires: Date().addingTimeInterval(5)))
    late.set("name", .text("A"))
    let t = FakeTransport()
    #expect(await late.submit(via: t, now: Date().addingTimeInterval(10)) == .expired && t.submitted.isEmpty)
}

@MainActor @Test func coordinatorKeepsOneFormAtATime() async throws {
    let t = FakeTransport()
    let c = FormCoordinator(transport: { t }, storeURL: try newStore())
    var presented = 0
    c.onPresent = { _ in presented += 1 }
    t.pending = try request(id: "a")
    await c.checkPending()
    await c.checkPending()
    #expect(c.session?.id == "a" && presented == 1)                           // same request: not shown twice
    let a = try #require(c.session)
    a.set("name", .text("Anu"))
    t.pending = try request(id: "b")                                          // the agent replaced a with b (I-3)
    await c.checkPending()
    #expect(c.session?.id == "b" && presented == 2 && a.phase == .expired && c.session?.message != nil)
    await c.submit(id: "a")                                                   // the stale panel's submit
    #expect(t.submitted.isEmpty && c.session?.phase == .editing)              // never sent to a's (or b's) id
    await c.close()
    #expect(t.cancelled == ["b"] && c.session == nil && presented == 2)
}

@MainActor @Test func aRequestReplacedDuringSubmitIsShownAfterwards() async throws {
    let t = FakeTransport()
    let c = FormCoordinator(transport: { t }, storeURL: try newStore())
    var presented: [String] = []
    c.onPresent = { presented.append($0.id) }
    t.pending = try request(id: "a")
    await c.checkPending()
    c.session?.set("name", .text("Anu"))
    t.pending = try request(id: "b")                                          // replaced while a was being submitted
    t.reply = FormReply(outcome: FormOutcome.unknownRequest.rawValue)
    await c.submit(id: "a")
    #expect(presented == ["a", "b"] && c.session?.id == "b" && c.session?.message != nil)

    // An insert finishes a; b arrived meanwhile and is shown once the panel closes.
    let t2 = FakeTransport()
    let c2 = FormCoordinator(transport: { t2 }, storeURL: try newStore())
    var shown: [String] = []
    c2.onPresent = { shown.append($0.id) }
    t2.pending = try request(id: "a")
    await c2.checkPending()
    c2.session?.set("name", .text("Anu"))
    t2.reply = FormReply(outcome: FormOutcome.inserted.rawValue)
    t2.pending = try request(id: "b")
    await c2.submit(id: "a")
    #expect(c2.session?.id == "a" && c2.session?.phase == .inserted)
    await c2.close()
    #expect(shown == ["a", "b"] && c2.session?.id == "b" && t2.cancelled.isEmpty)
}

@MainActor @Test func closingOldFormPreservesTheReplacementPresentedDuringCancellation() async throws {
    let transport = FakeTransport()
    let coordinator = FormCoordinator(transport: { transport }, storeURL: try newStore())
    var presented: [String] = []
    coordinator.onPresent = { presented.append($0.id) }
    transport.pending = try request(id: "old")
    await coordinator.checkPending()
    let replacement = try request(id: "new")
    transport.onCancel = { [weak coordinator, weak transport] in
        transport?.pending = replacement
        await coordinator?.checkPending()
        coordinator?.session?.set("name", .text("Already entering a value"))
    }
    await coordinator.close()
    #expect(transport.cancelled == ["old"])
    #expect(presented == ["old", "new"])
    #expect(coordinator.session?.id == "new")
    #expect(coordinator.session?.value("name") == .text("Already entering a value"))
}

@MainActor @Test func trialFormNeverLeavesTheApp() async throws {
    let url = try newStore()
    try SnippetStore(url: url).setCounter("n", to: 3)
    let lib = SnippetLibrary(storeURL: url, notifies: false)
    lib.open()
    let e = EditorModel(snippet: Snippet(name: "T", shortcut: ";t", content: formSource, isTemplate: true), isNew: true)
    #expect(e.fields.map(\.name) == ["name", "more", "extra"])
    let trial = try #require(e.trialForm(in: lib))
    trial.set("name", .text("Anu"))
    #expect(try trial.preview(clipboard: { nil }).get().text.hasPrefix("Hi Anu #4"))
    #expect(await trial.submit(via: FakeTransport()) == .editing && trial.isTrial)
    #expect(try SnippetStore(url: url).counterValue("n") == 3)
}

@MainActor @Test func examplesAreAddedDisabled() throws {
    let lib = SnippetLibrary(storeURL: try newStore(), notifies: false)
    lib.open()
    let example = try #require(TemplateExamples.all.first)
    let s = try lib.addExample(example, shortcut: ";mine")
    #expect(!s.enabled && s.isTemplate && s.shortcut == ";mine" && s.content == example.source)
}

// MARK: import / export / backup

@MainActor @Test func importPreviewDisclosesRiskyTemplatesAndIsAllOrNothing() throws {
    let url = try newStore([Snippet(name: "Taken", shortcut: ";taken", content: "x")])
    let csv = tempDir().appendingPathComponent("in.csv")
    try "shortcut,content,name,template\n;addr,{clipboard},Address,true\n;n,No {counter:n},Num,true\n;p,plain,Plain,false\n"
        .write(to: csv, atomically: true, encoding: .utf8)
    let plan = try ArchiveService.prepareImport(from: csv, storeURL: url)
    #expect(plan.format == .csv && plan.snippets.count == 3)
    #expect(plan.notes.contains { $0.contains("clipboard") && $0.contains(";addr") })   // S-14
    #expect(plan.notes.contains { $0.contains("counters") && $0.contains(";n") })
    try ArchiveService.commitImport(plan, storeURL: url, notify: false)
    #expect(try SnippetStore(url: url).all().count == 4)

    let clash = tempDir().appendingPathComponent("clash.csv")
    try "shortcut,content\n;fresh,a\n;taken,b\n".write(to: clash, atomically: true, encoding: .utf8)
    #expect(throws: (any Error).self) { try ArchiveService.prepareImport(from: clash, storeURL: url) }
    #expect(try SnippetStore(url: url).all().count == 4)                      // nothing partial
}

@MainActor @Test func selectiveExportWithOptInVariablesAndCounters() throws {
    let url = try newStore()
    let store = try SnippetStore(url: url)
    let work = try store.createFolder("Work")
    try store.insert(Snippet(name: "A", shortcut: ";a", content: "a", folderID: work.id))
    try store.insert(Snippet(name: "B", shortcut: ";b", content: "b"))
    try store.setVariable("name", to: "Anu"); try store.setVariable("token", to: "s3cret")
    try store.setVariableFlags(name: "token", synced: false, sensitive: true)
    try store.setCounter("inv", to: 9)
    store.close()
    let out = tempDir().appendingPathComponent("out.json")
    #expect(try ArchiveService.export(to: out, scope: .folder(work.id), variableNames: ["name"], includeCounters: true, storeURL: url) == 1)
    let archive = try SnippetArchive.decode(Data(contentsOf: out))
    #expect(archive.snippets.map(\.shortcut) == [";a"] && archive.variables == ["name": "Anu"] && archive.counters == ["inv": 9])
    #expect(try FileManager.default.attributesOfItem(atPath: out.path)[.posixPermissions] as? Int == 0o600)

    // Import into a fresh library: variables and counters only when opted in.
    let target = try newStore()
    let plan = try ArchiveService.prepareImport(from: out, storeURL: target)
    #expect(plan.variableCount == 1 && plan.counterCount == 1)
    try ArchiveService.commitImport(plan, includeVariables: false, includeCounters: true, storeURL: target, notify: false)
    let t = try SnippetStore(url: target)
    #expect(try t.variables().isEmpty && t.counterValue("inv") == 9)

    let csv = tempDir().appendingPathComponent("out.csv")
    #expect(try ArchiveService.export(to: csv, format: .csv, storeURL: url) == 2)
    #expect(try String(contentsOf: csv, encoding: .utf8).hasPrefix("shortcut,"))
}

@MainActor @Test func backupAndRestoreRoundTrip() throws {
    let url = try newStore([Snippet(name: "A", shortcut: ";a", content: "a")])
    let backup = tempDir().appendingPathComponent("b.sqlite3")
    try ArchiveService.backup(to: backup, storeURL: url)
    #expect(try ArchiveService.inspectBackup(at: backup).snippets == 1)
    let store = try SnippetStore(url: url)
    try store.insert(Snippet(name: "B", shortcut: ";b", content: "b"))
    store.close()
    let kept = try ArchiveService.restore(from: backup, storeURL: url, notify: false)
    #expect(try SnippetStore(url: url).all().map(\.shortcut) == [";a"])
    #expect(FileManager.default.fileExists(atPath: kept.path))                // previous database kept
    #expect(throws: (any Error).self) { try ArchiveService.inspectBackup(at: tempDir().appendingPathComponent("missing")) }
}

@MainActor @Test func exclusionsAndVariableFlags() throws {
    let url = try newStore()
    let ex = ExclusionsModel(storeURL: url, notifies: false)
    let defaults = Set(ExclusionsModel.defaultApps.map(\.bundleID))
    ex.load()
    #expect(Set(ex.apps.map(\.bundleID)) == defaults)                     // seeded once (security review A-02)
    func custom() -> [ExclusionsModel.App] { ex.apps.filter { !defaults.contains($0.bundleID) } }
    ex.add(.init(bundleID: "com.example.Terminal", name: "Terminal"))
    ex.add(.init(bundleID: "com.example.Bank", name: "Bank"))
    #expect(custom().map(\.name) == ["Bank", "Terminal"])
    ex.remove(.init(bundleID: "com.example.Bank", name: "Bank"))
    #expect(custom().map(\.bundleID) == ["com.example.Terminal"] && ex.error == nil)
    ex.remove(.init(bundleID: "com.bitwarden.desktop", name: "Bitwarden"))
    ex.load()
    #expect(!ex.apps.contains { $0.bundleID == "com.bitwarden.desktop" })   // a removed default stays removed
    ex.restoreDefaults()
    #expect(Set(ex.apps.map(\.bundleID)) == defaults.union(["com.example.Terminal"]) && ex.error == nil)
    ex.add(.init(bundleID: "bad id", name: "x"))
    #expect(ex.error != nil)
    #expect(ExclusionsModel.app(at: URL(fileURLWithPath: "/System/Applications/TextEdit.app"))?.bundleID == "com.apple.TextEdit")

    let data = TemplateData(storeURL: url, notifies: false)
    data.setVariable("token", "x")
    data.setFlags("token", synced: true, sensitive: true)
    #expect(data.variables.first.map { $0.synced && $0.sensitive } == true)
}

@Test func deleteAllDataRemovesOnlyKeyloomsFolder() throws {
    let root = tempDir()
    let dir = root.appendingPathComponent("Keyloom")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let outside = root.appendingPathComponent("precious.txt")
    try Data("keep".utf8).write(to: outside)
    try FileManager.default.createSymbolicLink(at: dir.appendingPathComponent("link"), withDestinationURL: outside)
    try Data("db".utf8).write(to: dir.appendingPathComponent("keyloom.sqlite3"))
    try LocalData.erase(directory: dir)
    #expect(!FileManager.default.fileExists(atPath: dir.path) && FileManager.default.fileExists(atPath: outside.path))
    try LocalData.erase(directory: dir)                                       // already gone: fine
    #expect(throws: (any Error).self) { try LocalData.erase(directory: root) } // not named Keyloom
    let linked = tempDir().appendingPathComponent("Keyloom")
    try FileManager.default.createSymbolicLink(at: linked, withDestinationURL: root)
    #expect(throws: (any Error).self) { try LocalData.erase(directory: linked) } // a symlink is never followed
    #expect(FileManager.default.fileExists(atPath: outside.path))
}

// MARK: updates

private struct Release {
    let key = Curve25519.Signing.PrivateKey()
    var keyFile: String { "# comment\n" + key.publicKey.rawRepresentation.base64EncodedString() + "\n" }
    func manifest(version: String, artifact: Data = Data("zip".utf8), minimumSystem: String = "14.0") -> Data {
        let hash = SHA256.hash(data: artifact).map { String(format: "%02x", $0) }.joined()
        return Data("""
            {"version":"\(version)","build":3,"minimumSystemVersion":"\(minimumSystem)","url":"https://example.com/Keyloom.zip",\
            "sha256":"\(hash)","size":\(artifact.count),"releaseNotes":"Notes","publishedAt":"2026-12-01T00:00:00Z"}
            """.utf8)
    }
    func sign(_ data: Data) -> Data { Data(try! key.signature(for: data).base64EncodedString().utf8) }
}

@MainActor
private func checker(_ keyFile: String?, manifest: Data, signature: Data, artifact: Data = Data("zip".utf8),
                     fetched: @escaping @Sendable (URL) -> Void = { _ in }) -> UpdateChecker {
    UpdateChecker(publicKeyFile: keyFile, currentVersion: "1.0.0", systemVersion: OperatingSystemVersion(majorVersion: 15, minorVersion: 0, patchVersion: 0),
                  defaults: UserDefaults(suiteName: "keyloom-test-\(UUID().uuidString)")!, // isolated replay floor
                  fetch: { [api = singleRelease(manifest: manifest, signature: signature)] url in fetched(url); return try await api(url) },
                  download: { _ in
                      let f = FileManager.default.temporaryDirectory.appendingPathComponent("dl-\(UUID().uuidString)")
                      try artifact.write(to: f)
                      return f
                  })
}

private final class Counter: @unchecked Sendable { var n = 0 }

@MainActor @Test func updateCheckerNeverFetchesWithThePlaceholderKey() async {
    let calls = Counter()
    let u = checker("# x\nPLACEHOLDER\n", manifest: Data(), signature: Data(), fetched: { _ in calls.n += 1 })
    await u.check()
    #expect(u.state == .unverifiable && calls.n == 0)
}

@MainActor @Test func updateCheckerVerifiesSignatureVersionAndArtifact() async throws {
    let r = Release()
    let newer = r.manifest(version: "1.1.0")
    let ok = checker(r.keyFile, manifest: newer, signature: r.sign(newer))
    await ok.check()
    #expect(ok.state == .available(version: "1.1.0", notes: "Notes"))
    await ok.download()
    guard case .downloaded(let file) = ok.state else { Issue.record("expected a verified download"); return }
    #expect(FileManager.default.fileExists(atPath: file.path))

    let older = r.manifest(version: "0.9.0")
    let old = checker(r.keyFile, manifest: older, signature: r.sign(older))
    await old.check()
    #expect(old.state == .upToDate("1.0.0"))

    let forged = checker(Release().keyFile, manifest: newer, signature: r.sign(newer)) // signed with another key
    await forged.check()
    if case .failed(let m) = forged.state { #expect(m.contains("signed")) } else { Issue.record("bad signature accepted") }

    let tampered = checker(r.keyFile, manifest: newer, signature: r.sign(newer), artifact: Data("evil".utf8))
    await tampered.check()
    await tampered.download()
    if case .failed(let m) = tampered.state { #expect(m.contains("checksum")) } else { Issue.record("tampered artifact accepted") }

    let needsNewOS = r.manifest(version: "2.0.0", minimumSystem: "99.0")
    let os = checker(r.keyFile, manifest: needsNewOS, signature: r.sign(needsNewOS))
    await os.check()
    #expect(os.state == .unsupported(version: "2.0.0", minimumSystem: "99.0"))
}

// MARK: S-06

@Test func spoofedStatusPidsAreNeverTrusted() {
    #expect(AgentIdentity.check(pid: 0) == .unverified)
    #expect(AgentIdentity.check(pid: -1) == .unverified)
    #expect(AgentIdentity.check(pid: getpid()) == .unverified)                // a live process that isn't the Keyloom agent
}
