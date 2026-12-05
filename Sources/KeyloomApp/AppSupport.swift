import AppKit

enum WindowID {
    static let main = "main"
    static let onboarding = "onboarding"
}

/// System Settings deep links. The pane identifiers are long-standing but not formally documented (*verify* per macOS
/// release); the Privacy & Security root always works.
enum SystemSettingsLink {
    static let privacy = URL(string: "x-apple.systempreferences:com.apple.preference.security")!
    static let inputMonitoring = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent")!

    static func open(_ url: URL) { NSWorkspace.shared.open(url) }
}

/// Plain text from the general pasteboard, read only when the user asks for a live template preview.
@MainActor
func currentClipboardText() -> String? { NSPasteboard.general.string(forType: .string) }
