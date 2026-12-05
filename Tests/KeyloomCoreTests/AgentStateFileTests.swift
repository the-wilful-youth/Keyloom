import Foundation
import Testing
@testable import KeyloomCore

// S-09: the agent's marker files are bounded, 0600 from creation and never follow symlinks. Temporary directory only.

private func tempDir() throws -> URL {
    let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-statefile-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
}

@Test func stateFileRoundTripIsOwnerOnly() throws {
    let dir = try tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
    let f = dir.appendingPathComponent("agent-starts")
    #expect(!AgentStateFile.exists(f))
    #expect(AgentStateFile.write(f, Data("1.000\n".utf8)))
    #expect(AgentStateFile.read(f) == Data("1.000\n".utf8))
    let mode = try FileManager.default.attributesOfItem(atPath: f.path)[.posixPermissions] as? Int
    #expect(mode == 0o600)
    #expect(AgentStateFile.write(f, Data("2".utf8)))
    #expect(AgentStateFile.read(f) == Data("2".utf8)) // replaced, not appended
    AgentStateFile.remove(f)
    #expect(!AgentStateFile.exists(f))
}

@Test func existingLooseFileIsTightenedTo0600() throws {
    let dir = try tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
    let f = dir.appendingPathComponent("agent-paused")
    FileManager.default.createFile(atPath: f.path, contents: nil, attributes: [.posixPermissions: 0o644])
    #expect(AgentStateFile.write(f))
    #expect(try FileManager.default.attributesOfItem(atPath: f.path)[.posixPermissions] as? Int == 0o600)
}

@Test func symlinksAndOversizedFilesAreRefused() throws {
    let dir = try tempDir(); defer { try? FileManager.default.removeItem(at: dir) }
    let target = dir.appendingPathComponent("target")
    try Data("x".utf8).write(to: target)
    let link = dir.appendingPathComponent("agent-paused")
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: target)
    #expect(AgentStateFile.read(link) == nil)
    #expect(!AgentStateFile.exists(link))
    #expect(!AgentStateFile.write(link, Data("y".utf8)))
    #expect(try Data(contentsOf: target) == Data("x".utf8)) // target untouched
    AgentStateFile.remove(link)
    #expect(FileManager.default.fileExists(atPath: target.path)) // only the link is removed

    let big = dir.appendingPathComponent("agent-starts")
    try Data(repeating: 0x31, count: AgentStateFile.maxBytes + 1).write(to: big)
    #expect(AgentStateFile.read(big) == nil)
}
