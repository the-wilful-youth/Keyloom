import AppKit
import Foundation
import KeyloomCore
import ServiceManagement

enum WindowID {
    static let main = "main"
    static let onboarding = "onboarding"
}

/// App-wide state that outlives windows: settings, agent status, and actions handed from the menu bar or menu
/// commands to the main window (which may not be open yet).
@MainActor @Observable
final class AppModel {
    static let shared = AppModel()

    enum PendingAction: Equatable { case newSnippet, search }

    let settings = AppSettings()
    let agent = AgentMonitor()
    var pendingAction: PendingAction?
    /// Set by the main window while its editor has unsaved changes (checked on quit).
    var hasUnsavedChanges = false
    /// An unsaved draft kept in memory when the main window closes, restored when it reopens. Never written to disk.
    var stashedDraft: EditorModel?
}

/// User preferences (UserDefaults). Only app-side preferences live here; snippet data lives in the database.
@MainActor @Observable
final class AppSettings {
    @ObservationIgnored private let defaults = UserDefaults.standard

    /// Menu bar icon. When shown, closing the window keeps Keyloom in the menu bar; otherwise closing quits the app.
    var showMenuBarIcon: Bool { didSet { defaults.set(showMenuBarIcon, forKey: "showMenuBarIcon") } }
    var onboardingCompleted: Bool { didSet { defaults.set(onboardingCompleted, forKey: "onboardingCompleted") } }
    var defaultTrigger: Trigger { didSet { defaults.set(defaultTrigger.rawValue, forKey: "defaultTrigger") } }
    /// Mirrors SMAppService.mainApp (the menu bar app at login; independent of the agent's login item).
    private(set) var openAtLogin = false

    init() {
        defaults.register(defaults: ["showMenuBarIcon": true])
        showMenuBarIcon = defaults.bool(forKey: "showMenuBarIcon")
        onboardingCompleted = defaults.bool(forKey: "onboardingCompleted")
        defaultTrigger = Trigger(rawValue: defaults.string(forKey: "defaultTrigger") ?? "") ?? .immediate
        refreshOpenAtLogin()
    }

    func refreshOpenAtLogin() { openAtLogin = SMAppService.mainApp.status == .enabled }

    func setOpenAtLogin(_ on: Bool) throws {
        if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
        refreshOpenAtLogin()
    }
}

/// System Settings deep links. The pane identifiers are long-standing but not formally documented (*verify* per macOS
/// release); the Privacy & Security root always works.
enum SystemSettingsLink {
    static let privacy = URL(string: "x-apple.systempreferences:com.apple.preference.security")!
    static let inputMonitoring = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent")!
    static let accessibility = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")!

    static func open(_ url: URL) { NSWorkspace.shared.open(url) }
}
