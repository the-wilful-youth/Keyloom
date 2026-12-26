import Foundation
@testable import KeyloomAppModel
import Testing

struct WhatsNewTests {
    let defaults: UserDefaults

    init() throws {
        let suite = "whatsnew-\(UUID().uuidString)"
        defaults = try #require(UserDefaults(suiteName: suite))
        defaults.removePersistentDomain(forName: suite)
    }

    @Test func freshInstallShowsNothing() {
        #expect(WhatsNew.pending(current: "1.2.0", defaults: defaults) == nil)
    }

    @Test func inAppUpdateShowsSavedNotesOnce() {
        WhatsNew.markSeen(current: "1.1.1", defaults: defaults)
        WhatsNew.remember(version: "1.2.0", notes: "- New thing", defaults: defaults)
        #expect(WhatsNew.pending(current: "1.1.1", defaults: defaults) == nil) // install failed: still on the old one
        #expect(WhatsNew.pending(current: "1.2.0", defaults: defaults) == .init(version: "1.2.0", notes: "- New thing"))
        WhatsNew.markSeen(current: "1.2.0", defaults: defaults)
        #expect(WhatsNew.pending(current: "1.2.0", defaults: defaults) == nil)
        #expect(WhatsNew.notes(for: "1.2.0", defaults: defaults) == "- New thing") // kept for the Help menu
    }

    @Test func firstInAppUpdateFromABuildWithoutTheKeyStillShows() {
        WhatsNew.remember(version: "1.2.0", notes: "notes", defaults: defaults)
        #expect(WhatsNew.pending(current: "1.2.0", defaults: defaults)?.notes == "notes")
    }

    @Test func manualUpdateShowsWithoutNotesButDowngradeDoesNot() {
        WhatsNew.markSeen(current: "1.1.1", defaults: defaults)
        #expect(WhatsNew.pending(current: "1.2.0-beta.1", defaults: defaults) == .init(version: "1.2.0-beta.1", notes: nil))
        #expect(WhatsNew.pending(current: "1.1.0", defaults: defaults) == nil)
    }

    @MainActor @Test func releasePageIsTheVersionTag() {
        #expect(WhatsNew.releasePage(for: "1.2.0").absoluteString == "https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.2.0")
    }
}
