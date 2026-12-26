import Foundation
import Testing
@testable import KeyloomAppModel
import KeyloomStorage

/// Delete All must never reach the real support folder while test isolation is active (found in the beta.3 review).
@Test func deleteAllTargetsOnlyTheIsolatedFolder() throws {
    let home = URL(fileURLWithPath: "/Users/someone")
    #expect(LocalData.supportDirectory(isolation: .success(nil), home: home).path == "/Users/someone/Library/Application Support/Keyloom")
    let test = URL(fileURLWithPath: "/Users/someone/KeyloomTest/ui-review/keyloom.sqlite3")
    #expect(LocalData.supportDirectory(isolation: .success(test), home: home).path == "/Users/someone/KeyloomTest/ui-review")
    #expect(LocalData.supportDirectory(isolation: .failure(.init("bad marker")), home: home).path.hasPrefix("/dev/null/"))
    // A marker that slips past the case-sensitive real-folder check must still never yield a folder erase() accepts.
    let sneaky = URL(fileURLWithPath: "/Users/someone/Library/application support/keyloom/t.sqlite3")
    #expect(LocalData.supportDirectory(isolation: .success(sneaky), home: home).path.hasPrefix("/dev/null/"))

    // The isolated folder isn't named "Keyloom", so erase refuses it: nothing is deleted.
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-iso-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    defer { try? FileManager.default.removeItem(at: dir) }
    #expect(throws: (any Error).self) { try LocalData.erase(directory: dir) }
    #expect(FileManager.default.fileExists(atPath: dir.path))
}
