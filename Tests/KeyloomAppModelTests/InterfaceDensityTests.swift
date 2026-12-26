import Foundation
import os
import Observation
import Testing
@testable import KeyloomAppModel

/// Same contract as showMenuBarIcon: an equal write must not notify observers or touch UserDefaults.
@MainActor
struct InterfaceDensityTests {
    @Test func defaultsToBalancedAndEqualAssignmentIsSilent() throws {
        let suite = "keyloom-test-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let settings = AppSettings(defaults: defaults)
        #expect(settings.interfaceDensity == .balanced)

        let defaultsChanges = OSAllocatedUnfairLock(initialState: 0)
        let token = NotificationCenter.default.addObserver(
            forName: UserDefaults.didChangeNotification, object: defaults, queue: nil) { _ in defaultsChanges.withLock { $0 += 1 } }
        defer { NotificationCenter.default.removeObserver(token) }

        func notifies(_ change: () -> Void) -> Bool {
            let fired = DensityFlag()
            withObservationTracking { _ = settings.interfaceDensity } onChange: { fired.value = true }
            change()
            return fired.value
        }

        #expect(!notifies { settings.interfaceDensity = .balanced })
        #expect(defaultsChanges.withLock { $0 } == 0)
        #expect(defaults.persistentDomain(forName: suite)?["interfaceDensity"] == nil)

        #expect(notifies { settings.interfaceDensity = .compact })
        #expect(defaults.string(forKey: "interfaceDensity") == "compact")
        #expect(AppSettings(defaults: defaults).interfaceDensity == .compact)

        defaultsChanges.withLock { $0 = 0 }
        #expect(!notifies { settings.interfaceDensity = .compact })
        #expect(defaultsChanges.withLock { $0 } == 0)

        defaults.set("unknown", forKey: "interfaceDensity")
        #expect(AppSettings(defaults: defaults).interfaceDensity == .balanced)
    }
}

private final class DensityFlag: @unchecked Sendable { var value = false }
