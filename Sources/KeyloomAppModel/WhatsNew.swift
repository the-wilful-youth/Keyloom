import Foundation
import KeyloomUpdate

/// "What's New" after an update: shown once, on the first launch of a newer version than the last one launched.
/// The notes come from the signed update manifest (saved just before Install and Relaunch); a manual update has none
/// saved, so the window links to the release page instead.
public enum WhatsNew {
    public struct Entry: Equatable, Sendable {
        public let version: String
        public let notes: String?
        public init(version: String, notes: String?) { self.version = version; self.notes = notes }
    }

    static let lastLaunchedKey = "whatsNewLastLaunchedVersion"
    static let notesKey = "whatsNewNotes" // [version: notes]

    /// Called with the verified manifest's notes before the app replaces itself.
    public static func remember(version: String, notes: String, defaults: UserDefaults = .standard) {
        defaults.set([version: notes], forKey: notesKey) // only the newest is ever needed
    }

    /// The notes saved for `version`, for the window and the Help menu item.
    public static func notes(for version: String, defaults: UserDefaults = .standard) -> String? {
        (defaults.dictionary(forKey: notesKey) as? [String: String])?[version]
    }

    /// The entry to show now, or nil: already seen, a downgrade, or a fresh install (nothing launched before and no
    /// notes saved by an in-app update; the saved notes also cover the first update from a build without this key).
    /// Doesn't change anything; call `markSeen` once it's shown, so a login-item launch can leave it for later.
    public static func pending(current: String, defaults: UserDefaults = .standard) -> Entry? {
        let last = defaults.string(forKey: lastLaunchedKey)
        guard last != current else { return nil }
        if let notes = notes(for: current, defaults: defaults) { return Entry(version: current, notes: notes) }
        guard let last, let old = try? SemanticVersion(last), let new = try? SemanticVersion(current), new > old else { return nil }
        return Entry(version: current, notes: nil)
    }

    public static func markSeen(current: String, defaults: UserDefaults = .standard) {
        defaults.set(current, forKey: lastLaunchedKey)
    }

    @MainActor public static func releasePage(for version: String) -> URL {
        UpdateChecker.releasesPage.appendingPathComponent("tag/v\(version)")
    }
}
