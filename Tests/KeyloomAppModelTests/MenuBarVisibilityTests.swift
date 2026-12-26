import Foundation
import os
import Observation
import Testing
@testable import KeyloomAppModel

/// MenuBarExtra(isInserted:) writes its binding back on every scene update. An equal write must not notify observers
/// or touch UserDefaults (@AppStorage observes every defaults change), or the scene graph and main menu never settle.
@MainActor
struct MenuBarVisibilityTests {
    @Test func equalAssignmentIsSilentAndRealChangePersists() throws {
        let suite = "keyloom-test-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        let settings = AppSettings(defaults: defaults)
        #expect(settings.showMenuBarIcon) // registered default

        let defaultsChanges = OSAllocatedUnfairLock(initialState: 0)
        let token = NotificationCenter.default.addObserver(
            forName: UserDefaults.didChangeNotification, object: defaults, queue: nil) { _ in defaultsChanges.withLock { $0 += 1 } }
        defer { NotificationCenter.default.removeObserver(token) }

        func notifies(_ change: () -> Void) -> Bool {
            let fired = Flag()
            withObservationTracking { _ = settings.showMenuBarIcon } onChange: { fired.value = true }
            change()
            return fired.value
        }

        #expect(!notifies { settings.showMenuBarIcon = true })
        #expect(defaultsChanges.withLock { $0 } == 0)
        #expect(defaults.persistentDomain(forName: suite)?["showMenuBarIcon"] == nil) // nothing written

        #expect(notifies { settings.showMenuBarIcon = false })
        #expect(defaults.bool(forKey: "showMenuBarIcon") == false)
        #expect(defaultsChanges.withLock { $0 } > 0)
        #expect(!AppSettings(defaults: defaults).showMenuBarIcon) // persisted

        defaultsChanges.withLock { $0 = 0 }
        #expect(!notifies { settings.showMenuBarIcon = false })
        #expect(defaultsChanges.withLock { $0 } == 0)
    }
}

private final class Flag: @unchecked Sendable { var value = false } // onChange runs synchronously in the setter
