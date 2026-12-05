import Foundation
import KeyloomCore
import ServiceManagement

/// App-wide state that outlives windows: settings, agent status, and actions handed from the menu bar or menu
/// commands to the main window (which may not be open yet).
@MainActor @Observable
public final class AppModel {
    public static let shared = AppModel()

    public enum PendingAction: Equatable, Sendable { case newSnippet, search }

    public let settings: AppSettings
    public let agent: AgentMonitor
    public var pendingAction: PendingAction?
    /// Set by the main window while its editor has unsaved changes (checked on quit).
    public var hasUnsavedChanges = false
    /// An unsaved draft kept in memory when the main window closes, restored when it reopens. Never written to disk.
    public var stashedDraft: EditorModel?

    public init(settings: AppSettings? = nil, agent: AgentMonitor? = nil) {
        self.settings = settings ?? AppSettings()
        self.agent = agent ?? AgentMonitor()
    }
}

/// User preferences (UserDefaults). Only app-side preferences live here; snippet data lives in the database.
@MainActor @Observable
public final class AppSettings {
    @ObservationIgnored private let defaults: UserDefaults

    /// Menu bar icon. When shown, closing the window keeps Keyloom in the menu bar; otherwise closing quits the app.
    public var showMenuBarIcon: Bool { didSet { defaults.set(showMenuBarIcon, forKey: "showMenuBarIcon") } }
    public var onboardingCompleted: Bool { didSet { defaults.set(onboardingCompleted, forKey: "onboardingCompleted") } }
    public var defaultTrigger: Trigger { didSet { defaults.set(defaultTrigger.rawValue, forKey: "defaultTrigger") } }
    /// Mirrors SMAppService.mainApp (the menu bar app at login; independent of the agent).
    public private(set) var openAtLogin = false

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        defaults.register(defaults: ["showMenuBarIcon": true])
        showMenuBarIcon = defaults.bool(forKey: "showMenuBarIcon")
        onboardingCompleted = defaults.bool(forKey: "onboardingCompleted")
        defaultTrigger = Trigger(rawValue: defaults.string(forKey: "defaultTrigger") ?? "") ?? .immediate
    }

    public func refreshOpenAtLogin() { openAtLogin = SMAppService.mainApp.status == .enabled }

    public func setOpenAtLogin(_ on: Bool) throws {
        if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
        refreshOpenAtLogin()
    }
}
