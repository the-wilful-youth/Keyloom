import AppKit

enum WindowID {
    static let main = "main"
    static let onboarding = "onboarding"
}

// SystemSettingsLink (deep links) lives in KeyloomAppModel next to AgentMonitor.requestAccess, which opens them.

/// Plain text from the general pasteboard, read only when the user asks for a live template preview.
@MainActor
func currentClipboardText() -> String? { NSPasteboard.general.string(forType: .string) }
