import Foundation
import KeyloomCore
import KeyloomService
import KeyloomStorage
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
    /// Quitting would lose edits: in the open editor, or a draft stashed when the window closed (memory only).
    public var needsQuitConfirmation: Bool { hasUnsavedChanges || stashedDraft?.isDirty == true }

    /// Interactive forms requested by the agent (IPC v2).
    public let forms: FormCoordinator
    /// "Check for Updates…" (menu and Settings → About share one state). Network only on click.
    public let updates = UpdateChecker()

    /// Optional end-to-end encrypted folder sync, run by the app only while it is running.
    public let sync: SyncCoordinator

    /// A restore or Delete All in progress (the UI shows progress and disables both); nil when idle.
    public enum DataOperation: Equatable, Sendable { case restoring, deletingAllData }
    public private(set) var dataOperation: DataOperation?
    /// How long Delete All waits for the agent to exit before giving up (and deleting nothing).
    @ObservationIgnored public var agentStopTimeout: Duration = .seconds(5)
    @ObservationIgnored let control: DataOperationControl
    /// TestIsolation.isActive; injectable so tests never depend on the real marker.
    @ObservationIgnored let isTestIsolated: () -> Bool

    public init(settings: AppSettings? = nil, agent: AgentMonitor? = nil, observeForms: Bool = true, sync: SyncCoordinator? = nil,
                control: DataOperationControl = .live, isTestIsolated: @escaping () -> Bool = { TestIsolation.isActive }) {
        self.isTestIsolated = isTestIsolated
        self.settings = settings ?? AppSettings()
        let agent = agent ?? AgentMonitor()
        self.agent = agent
        let forms = FormCoordinator(transport: { [weak agent] in agent?.formTransport }, observe: observeForms)
        self.forms = forms
        self.sync = sync ?? SyncCoordinator()
        self.control = control
        agent.onBecameRunning = { [weak forms] in Task { await forms?.checkPending() } }
    }

    static let busyMessage = "Another restore or deletion is still running. Try again when it has finished."
    static let isolationMessage = "Test isolation is active: login items, the background agent and the sync key were left untouched; the test data folder was not deleted."

    /// "Delete All Local Data" after the user confirmed. The agent is stopped first (login items unregistered if asked,
    /// then a bounded wait for its exit, off the main thread); if it can't be confirmed stopped, nothing is deleted.
    /// Then sync is stopped (optionally forgetting its key) and the support folder removed. Returns problems, if any.
    public func deleteAllLocalData(removeSyncKey: Bool, removeLoginItems: Bool, directory: URL = LocalData.supportDirectory) async -> [String] {
        guard dataOperation == nil, DataOperationLock.acquire(directory) else { return [Self.busyMessage] }
        dataOperation = .deletingAllData
        defer { dataOperation = nil; DataOperationLock.release(directory) }
        let control = control
        var problems: [String] = []
        // An isolated session must never touch the real login items, agent job or Keychain (TestIsolation.isActive).
        let isolated = isTestIsolated()
        if isolated { problems.append(Self.isolationMessage) }
        if !isolated, removeLoginItems, control.canManageLoginItems() {
            let failure = await AgentMonitor.offMain { () -> String? in
                do { try control.uninstallLoginItems(); return nil } catch { return error.localizedDescription } // launchd stops the agent
            }
            if let failure { problems.append("Login items: \(failure)") }
            settings.refreshOpenAtLogin()
            if settings.openAtLogin {
                do { try settings.setOpenAtLogin(false) } catch { problems.append("Open at login: \(error.localizedDescription)") }
            }
            agent.refreshRegistration()
        }
        if !isolated, !(await stopAgent(evenIfUnmanaged: agent.isRunning)) {
            problems.append("The expansion agent didn't stop, so no data was deleted (login items may already be turned off; you can turn them back on in Settings). Run “keyloom agent stop” (or restart your Mac), then try again.")
            return problems
        }
        do { try sync.disable(forgetKey: removeSyncKey && !isolated) } catch { problems.append("Sync key: \(UserMessage.text(for: error))") }
        let erased = await AgentMonitor.offMain { Result { try LocalData.erase(directory: directory) } }
        if case .failure(let error) = erased { problems.append(UserMessage.text(for: error)) }
        control.notifyChange() // open windows reopen their (now new, empty) database
        return problems
    }


    /// Replaces the database with a validated copy of `backup` off the main thread (SnippetStore.restore); the agent and
    /// open windows reload through the change notification (windows reopen: the file is new). Returns the kept file.
    @discardableResult
    public func restoreBackup(from backup: URL, storeURL: URL = SnippetStore.defaultURL()) async throws -> URL {
        guard dataOperation == nil, DataOperationLock.acquire(storeURL) else { throw ValidationError(Self.busyMessage) }
        dataOperation = .restoring
        defer { dataOperation = nil; DataOperationLock.release(storeURL) }
        let kept = try await AgentMonitor.offMain { Result { try SnippetStore.restore(from: backup, to: storeURL) } }.get()
        control.notifyChange()
        return kept
    }

    /// Stops the agent's job if it is loaded (or `evenIfUnmanaged`) and waits, bounded and without blocking the main
    /// thread, until launchd no longer reports it running. False: still running at the deadline, or cancelled.
    func stopAgent(evenIfUnmanaged: Bool) async -> Bool {
        let control = control
        guard await AgentMonitor.offMain({ control.isManaged() }) || evenIfUnmanaged else { return true }
        await AgentMonitor.offMain { control.stop() }
        let deadline = ContinuousClock.now + agentStopTimeout
        while await AgentMonitor.offMain({ control.isRunning() }) {
            guard ContinuousClock.now < deadline, !Task.isCancelled else { return false }
            try? await Task.sleep(for: .milliseconds(100))
        }
        return true
    }
}

/// What restore and Delete All need from the agent's launchd job and the change notification. Injectable, so tests
/// never touch launchd or notify the real agent. Every closure may block (launchctl, ≤ 5 s): call them off the main thread.
public struct DataOperationControl: Sendable {
    public var isManaged: @Sendable () -> Bool
    public var isRunning: @Sendable () -> Bool
    public var stop: @Sendable () -> Void
    public var canManageLoginItems: @Sendable () -> Bool
    public var uninstallLoginItems: @Sendable () throws -> Void
    public var notifyChange: @Sendable () -> Void

    public init(isManaged: @escaping @Sendable () -> Bool, isRunning: @escaping @Sendable () -> Bool, stop: @escaping @Sendable () -> Void,
                canManageLoginItems: @escaping @Sendable () -> Bool, uninstallLoginItems: @escaping @Sendable () throws -> Void,
                notifyChange: @escaping @Sendable () -> Void) {
        self.isManaged = isManaged; self.isRunning = isRunning; self.stop = stop
        self.canManageLoginItems = canManageLoginItems; self.uninstallLoginItems = uninstallLoginItems; self.notifyChange = notifyChange
    }

    public static let live = DataOperationControl(
        isManaged: { AgentService.isInsideAppBundle && AgentService.isLoaded }, isRunning: { AgentService.isRunning },
        stop: { _ = AgentService.stop() }, canManageLoginItems: { AgentService.isInsideAppBundle },
        uninstallLoginItems: { try AgentService.uninstall() }, notifyChange: { ChangeNotification.post() })
}

public enum AppAppearance: String, CaseIterable, Sendable {
    case system, light, dark
}

public enum InterfaceDensity: String, CaseIterable, Sendable {
    case compact, balanced, spacious
}

/// User preferences (UserDefaults). Only app-side preferences live here; snippet data lives in the database.
@MainActor @Observable
public final class AppSettings {
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let isTestIsolated: () -> Bool

    /// Menu bar icon. When shown, closing the window keeps Keyloom in the menu bar; otherwise closing quits the app.
    /// Equal assignments are ignored: MenuBarExtra(isInserted:) writes the binding back on every scene update, and a
    /// notification or defaults write there re-invalidates the scene graph and the main menu (launch hang, beta.3).
    public var showMenuBarIcon: Bool {
        get { menuBarIconStorage }
        set {
            guard newValue != menuBarIconStorage else { return }
            menuBarIconStorage = newValue
            defaults.set(newValue, forKey: "showMenuBarIcon")
        }
    }
    private var menuBarIconStorage: Bool // observation-tracked; read and written only through showMenuBarIcon
    public var appearance: AppAppearance {
        get { appearanceStorage }
        set { // equal assignments ignored, like showMenuBarIcon
            guard newValue != appearanceStorage else { return }
            appearanceStorage = newValue
            defaults.set(newValue.rawValue, forKey: "appearance")
        }
    }
    private var appearanceStorage: AppAppearance
    public var interfaceDensity: InterfaceDensity {
        get { densityStorage }
        set { // equal assignments ignored, like showMenuBarIcon
            guard newValue != densityStorage else { return }
            densityStorage = newValue
            defaults.set(newValue.rawValue, forKey: "interfaceDensity")
        }
    }
    private var densityStorage: InterfaceDensity
    public var onboardingCompleted: Bool { didSet { defaults.set(onboardingCompleted, forKey: "onboardingCompleted") } }
    public var defaultTrigger: Trigger { didSet { defaults.set(defaultTrigger.rawValue, forKey: "defaultTrigger") } }
    /// Mirrors SMAppService.mainApp (the menu bar app at login; independent of the agent).
    public private(set) var openAtLogin = false

    public init(defaults: UserDefaults = .standard, isTestIsolated: @escaping () -> Bool = { TestIsolation.isActive }) {
        self.defaults = defaults
        self.isTestIsolated = isTestIsolated
        defaults.register(defaults: ["showMenuBarIcon": true])
        menuBarIconStorage = defaults.bool(forKey: "showMenuBarIcon")
        appearanceStorage = defaults.string(forKey: "appearance").flatMap(AppAppearance.init(rawValue:)) ?? .system
        densityStorage = defaults.string(forKey: "interfaceDensity").flatMap(InterfaceDensity.init(rawValue:)) ?? .balanced
        onboardingCompleted = defaults.bool(forKey: "onboardingCompleted")
        defaultTrigger = Trigger(rawValue: defaults.string(forKey: "defaultTrigger") ?? "") ?? .immediate
    }

    public func refreshOpenAtLogin() { openAtLogin = SMAppService.mainApp.status == .enabled }

    public func setOpenAtLogin(_ on: Bool) throws {
        guard !isTestIsolated() else { throw TestIsolationRefusal() } // never the real login item
        if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
        refreshOpenAtLogin()
    }
}
