import Foundation
@testable import KeyloomAppModel
import KeyloomCore
import Testing

@MainActor
struct ExpansionSoundTests {
    @Test func toggleWritesMarkerNotifiesAndPersists() throws {
        let dir = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-sound-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: dir) }

        let marker = dir.appendingPathComponent(AgentStateFile.expansionSoundFileName)
        let suite = "keyloom.sound.test.\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        var notifications = 0
        let settings = AppSettings(defaults: defaults, isTestIsolated: { true },
                                   expansionSoundFile: marker, notifyChange: { notifications += 1 })
        #expect(!settings.playExpansionSound)
        #expect(!AgentStateFile.exists(marker))

        settings.playExpansionSound = true
        #expect(settings.playExpansionSound)
        #expect(AgentStateFile.exists(marker))
        #expect(notifications == 1)

        // Setting the same value is a no-op.
        settings.playExpansionSound = true
        #expect(notifications == 1)

        // A fresh AppSettings reads the persisted marker.
        let reloaded = AppSettings(defaults: defaults, isTestIsolated: { true },
                                   expansionSoundFile: marker, notifyChange: { notifications += 1 })
        #expect(reloaded.playExpansionSound)

        reloaded.playExpansionSound = false
        #expect(!AgentStateFile.exists(marker))
        #expect(notifications == 2)
    }
}
