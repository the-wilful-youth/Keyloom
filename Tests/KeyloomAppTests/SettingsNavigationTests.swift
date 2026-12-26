import Foundation
import SwiftUI
import Testing
@testable import KeyloomApp

@Suite @MainActor
struct SettingsNavigationTests {
    @Test func categoriesAreInSidebarOrder() {
        #expect(SettingsCategory.allCases.map(\.title) == [
            "General", "Appearance", "Expansion", "Templates", "Permissions",
            "Background Agent", "Sync", "Privacy", "Data & Backups", "About"
        ])
        #expect(Set(SettingsCategory.allCases.map(\.symbol)).count == SettingsCategory.allCases.count)
    }

    @Test func rawValuesRoundTrip() {
        for category in SettingsCategory.allCases {
            #expect(SettingsCategory(rawValue: category.rawValue) == category)
        }
        #expect(SettingsCategory(rawValue: "transfer") == nil)
    }

    @MainActor @Test func rememberedSelectionFallsBackToGeneral() throws {
        let suite = "keyloom-test-settings-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        defaults.set("data", forKey: SettingsCategory.storageKey)
        #expect(AppStorage(wrappedValue: SettingsCategory.general, SettingsCategory.storageKey, store: defaults).wrappedValue == .data)

        defaults.set("no-such-category", forKey: SettingsCategory.storageKey)
        #expect(AppStorage(wrappedValue: SettingsCategory.general, SettingsCategory.storageKey, store: defaults).wrappedValue == .general)
    }

    @Test func everyPageButAboutHasASubtitle() {
        for category in SettingsCategory.allCases {
            #expect((category.subtitle == nil) == (category == .about), "\(category)")
        }
        #expect(SettingsCategory.appearance.subtitle == "Choose how Keyloom looks on your Mac.")
        #expect(SettingsView.windowTitle == "Keyloom Settings")
    }

    @Test func aboutVersionLineShowsPrereleaseAndBuild() {
        #expect(AboutSettings.versionLine(version: "1.0.0-beta.2", build: "22") == "Version 1.0.0-beta.2 (22)")
        #expect(AboutSettings.versionLine(version: "1.0.0", build: nil) == "Version 1.0.0")
    }
}
