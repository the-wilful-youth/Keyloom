import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomCore
import KeyloomStorage

private func tempDir(_ name: String) throws -> URL {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-autobackup-\(UUID().uuidString)/\(name)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
}

private func database() throws -> URL {
    let db = try tempDir("Keyloom").appendingPathComponent("keyloom.sqlite3")
    let store = try SnippetStore(url: db)
    try store.insert(Snippet(name: "Sig", shortcut: ";sig", content: "Best regards"))
    store.close()
    return db
}

@Test func fileNamesSortInTimeOrder() {
    let a = AutoBackup.fileName(at: Date(timeIntervalSince1970: 1_000_000))
    let b = AutoBackup.fileName(at: Date(timeIntervalSince1970: 1_000_001))
    #expect(a < b)
    #expect(a.hasPrefix("Keyloom auto-backup ") && a.hasSuffix(".sqlite3"))
}

@Test func dueFollowsFrequency() {
    let now = Date()
    #expect(!AutoBackup.isDue(last: nil, now: now, frequency: .off))
    #expect(AutoBackup.isDue(last: nil, now: now, frequency: .daily))
    #expect(!AutoBackup.isDue(last: now.addingTimeInterval(-3600), now: now, frequency: .daily))
    #expect(AutoBackup.isDue(last: now.addingTimeInterval(-25 * 3600), now: now, frequency: .daily))
    #expect(!AutoBackup.isDue(last: now.addingTimeInterval(-3 * 24 * 3600), now: now, frequency: .weekly))
    #expect(AutoBackup.isDue(last: now.addingTimeInterval(3600), now: now, frequency: .weekly)) // clock moved back
}

@Test func pruneKeepsNewestAndIgnoresOtherFiles() throws {
    let dir = try tempDir("backups")
    let names = (1...5).map { AutoBackup.fileName(at: Date(timeIntervalSince1970: Double($0) * 1000)) }
    for n in names { try Data("x".utf8).write(to: dir.appendingPathComponent(n)) }
    let foreign = dir.appendingPathComponent("my notes.sqlite3")
    try Data("keep".utf8).write(to: foreign)
    // A symlink with our name pattern is never followed or deleted.
    let link = dir.appendingPathComponent(AutoBackup.fileName(at: Date(timeIntervalSince1970: 0)))
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: foreign)

    let removed = try AutoBackup.prune(dir, keep: 2)
    #expect(Set(removed.map(\.lastPathComponent)) == Set(names.prefix(3)))
    let left = Set(try FileManager.default.contentsOfDirectory(atPath: dir.path))
    #expect(left == Set(names.suffix(2) + ["my notes.sqlite3", link.lastPathComponent]))
    #expect(try AutoBackup.prune(dir, keep: 0).map(\.lastPathComponent) == [names[3]]) // the newest is always kept
    #expect(try FileManager.default.contentsOfDirectory(atPath: dir.path).contains(names[4]))
}

@Test func runWritesAValidBackupAndPrunes() throws {
    let db = try database()
    let dir = try tempDir("backups")
    for i in 0..<3 {
        try AutoBackup.run(into: dir, keep: 2, now: Date(timeIntervalSince1970: 2_000_000 + Double(i)), storeURL: db)
    }
    let files = try FileManager.default.contentsOfDirectory(at: dir, includingPropertiesForKeys: nil)
    #expect(files.count == 2)
    for f in files { #expect(try ArchiveService.inspectBackup(at: f).snippets == 1) }
}

@Test func runAfterTheClockWasSetBackKeepsTheNewBackup() throws {
    let db = try database()
    let dir = try tempDir("backups")
    for i in 1...2 { try Data("x".utf8).write(to: dir.appendingPathComponent(AutoBackup.fileName(at: Date(timeIntervalSince1970: 3_000_000 + Double(i))))) }
    let new = try AutoBackup.run(into: dir, keep: 2, now: Date(timeIntervalSince1970: 1_000_000), storeURL: db)
    let left = try FileManager.default.contentsOfDirectory(atPath: dir.path)
    #expect(left.count == 2 && left.contains(new.lastPathComponent))
}

@MainActor @Test func schedulerRunsOnlyWhenDueAndRecordsTheTime() async throws {
    let db = try database()
    let dir = try tempDir("backups")
    let suite = "keyloom-autobackup-\(UUID().uuidString)"
    let defaults = UserDefaults(suiteName: suite)!
    defer { defaults.removePersistentDomain(forName: suite) }
    let settings = AppSettings(defaults: defaults, isTestIsolated: { true })
    let app = AppModel(settings: settings, observeForms: false, isTestIsolated: { true })
    let now = Date()

    await app.runAutoBackupIfDue(now: now, storeURL: db) // off: nothing
    #expect(settings.lastAutoBackup == nil)

    settings.autoBackupFrequency = .daily
    settings.autoBackupFolder = dir.path
    await app.runAutoBackupIfDue(now: now, storeURL: db)
    #expect(settings.lastAutoBackup == now)
    #expect(app.autoBackupError == nil)
    await app.runAutoBackupIfDue(now: now.addingTimeInterval(60), storeURL: db) // not due again yet
    #expect(try FileManager.default.contentsOfDirectory(atPath: dir.path).count == 1)

    settings.autoBackupFolder = dir.appendingPathComponent("missing").path
    await app.runAutoBackupIfDue(now: now.addingTimeInterval(2 * 24 * 3600), storeURL: db)
    #expect(app.autoBackupError != nil)
    #expect(settings.lastAutoBackup == now) // a failure doesn't count as a backup
    #expect(AppSettings(defaults: defaults, isTestIsolated: { true }).autoBackupFrequency == .daily) // persisted
}

@Test func cloudFoldersFindICloudAndSignedInGoogleDrives() throws {
    let home = try tempDir("home")
    let fm = FileManager.default
    #expect(CloudFolders.available(home: home).isEmpty)
    try fm.createDirectory(at: home.appendingPathComponent("Library/Mobile Documents/com~apple~CloudDocs"), withIntermediateDirectories: true)
    try fm.createDirectory(at: home.appendingPathComponent("Library/CloudStorage/GoogleDrive-a@example.com/My Drive"), withIntermediateDirectories: true)
    try fm.createDirectory(at: home.appendingPathComponent("Library/CloudStorage/GoogleDrive-old@example.com (1-2-25)"), withIntermediateDirectories: true)
    // Leftovers macOS keeps after an account is removed or re-added still hold "My Drive".
    try fm.createDirectory(at: home.appendingPathComponent("Library/CloudStorage/GoogleDrive-a@example.com (13-03-25 1:24 AM)/My Drive"), withIntermediateDirectories: true)
    try fm.createDirectory(at: home.appendingPathComponent("Library/CloudStorage/GoogleDrive-b@example.com (10-02-25 10:01 PM)/My Drive"), withIntermediateDirectories: true)
    for live in ["OneDrive-Personal", "OneDrive-Contoso Ltd", "Dropbox"] {
        try fm.createDirectory(at: home.appendingPathComponent("Library/CloudStorage/\(live)"), withIntermediateDirectories: true)
    }
    try fm.createDirectory(at: home.appendingPathComponent("Library/CloudStorage/OneDrive-Personal (22-02-24 6:58 PM)"), withIntermediateDirectories: true)
    let names = CloudFolders.available(home: home).map(\.name)
    #expect(names == ["iCloud Drive", "Google Drive (a@example.com)", "OneDrive (Contoso Ltd)", "OneDrive (Personal)", "Dropbox"])
}

@Test func shortcutSheetGroupsEnabledSnippetsByFolder() {
    var off = Snippet(name: "Off", shortcut: ";off", content: "x"); off.enabled = false
    var b = Snippet(name: "Bee", shortcut: ";b", content: "x"); b.folder = "Work"
    var a = Snippet(name: "Ay", shortcut: ";a", content: "x"); a.folder = "Work"
    var p = Snippet(name: "Home", shortcut: ";home", content: "x"); p.folder = "Personal"
    let loose = Snippet(name: ";loose", shortcut: ";loose", content: "x") // name equal to the shortcut: not repeated
    let groups = ShortcutSheet.groups([off, b, a, p, loose])
    #expect(groups.map(\.folder) == ["Personal", "Work", "Unfiled"])
    #expect(groups[1].rows.map(\.shortcut) == [";a", ";b"])
    #expect(groups[2].rows == [ShortcutSheet.Row(shortcut: ";loose", name: "")])
}
