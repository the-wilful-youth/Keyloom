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
    /// "Check for Updates…" (menu and Settings → About share one state). Network on click, or once a day when automatic checks are on.
    public let updates = UpdateChecker()

    /// Optional end-to-end encrypted folder sync, run by the app only while it is running.
    public let sync: SyncCoordinator

    /// A data operation in progress; nil when idle.
    public enum DataOperation: Equatable, Sendable { case restoring, deletingAllData, transferringArchive }
    public private(set) var dataOperation: DataOperation?
    public var isReplacingLocalData: Bool { dataOperation == .restoring || dataOperation == .deletingAllData }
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
        agent.isDatabaseMaintenanceInProgress = { [weak self] in self?.isReplacingLocalData == true }
        agent.onBecameRunning = { [weak forms] in Task { await forms?.checkPending() } }
    }

    static let busyMessage = "Another data operation is still running. Try again when it has finished."
    static let isolationMessage = "Delete All is blocked because test isolation is active: this session uses a disposable test library. Nothing was deleted, and your real library, background agent, login items and sync key were not modified."
    static let agentNotStoppedMessage = "Keyloom couldn't confirm that the expansion agent has exited, so nothing was changed. Run “keyloom agent stop” (or restart your Mac), then try again."
    static let registrationBusyMessage = "A login-item change is still in progress, so nothing was changed. Try again in a moment."

    /// Run archive work without blocking the UI or overlapping an in-process restore or deletion.
    public func performArchiveOperation<T: Sendable>(_ work: @escaping @Sendable () throws -> T) async throws -> T {
        guard dataOperation == nil else { throw ValidationError(Self.busyMessage) }
        dataOperation = .transferringArchive
        defer { dataOperation = nil }
        return try await Task.detached(priority: .userInitiated, operation: work).value
    }

    // MARK: automatic backups

    /// The last automatic backup's failure, shown in Settings; nil after a success.
    public var autoBackupError: String?
    @ObservationIgnored private var autoBackupTimer: Timer?

    /// App launch: checks now and then hourly. Backups run only while the app is open (it usually stays in the menu bar).
    /// shortcut: missed while Keyloom is quit, caught up at next launch; upgrade to a launchd job if that's not enough.
    public func startAutoBackups() {
        guard autoBackupTimer == nil else { return }
        autoBackupTimer = Timer.scheduledTimer(withTimeInterval: 3600, repeats: true) { [weak self] _ in
            Task { @MainActor in await self?.runAutoBackupIfDue() }
        }
        Task { await runAutoBackupIfDue() }
    }

    /// Runs a backup if one is due and nothing else is using the data. Busy: skipped, retried on the next check.
    public func runAutoBackupIfDue(now: Date = Date(), storeURL: URL = SnippetStore.defaultURL()) async {
        guard AutoBackup.isDue(last: settings.lastAutoBackup, now: now, frequency: settings.autoBackupFrequency),
              let folder = settings.autoBackupFolder, dataOperation == nil else { return }
        let keep = settings.autoBackupKeep
        do {
            _ = try await performArchiveOperation {
                try AutoBackup.run(into: URL(fileURLWithPath: folder), keep: keep, now: now, storeURL: storeURL)
            }
            settings.lastAutoBackup = now
            autoBackupError = nil
        } catch {
            autoBackupError = UserMessage.text(for: error)
        }
    }

    /// "Delete All Local Data" after the user confirmed. Nothing is changed until every precondition holds:
    /// 1. no login-item change is in flight;
    /// 2. in-app sync is drained;
    /// 3. no other cooperating process maintains the folder (cross-process lock);
    /// 4. the agent has provably exited, and its instance lock is held so launchd can't restart it meanwhile.
    ///
    /// Only then are login items, the sync key and the folder removed. A failed precondition leaves everything as it was.
    /// Blocked entirely under test isolation. Returns problems, if any.
    public func deleteAllLocalData(removeSyncKey: Bool, removeLoginItems: Bool, directory: URL = LocalData.supportDirectory) async -> [String] {
        guard !isTestIsolated() else { return [Self.isolationMessage] }
        guard dataOperation == nil, DataOperationLock.acquire(directory) else { return [Self.busyMessage] }
        dataOperation = .deletingAllData
        defer { dataOperation = nil; DataOperationLock.release(directory) }
        guard await agent.waitForRegistrationChanges() else { return [Self.registrationBusyMessage] }
        await sync.beginDatabaseMaintenance()
        defer { sync.endDatabaseMaintenance() }
        let folderLock: DatabaseMaintenanceLock
        do {
            guard let lock = try DatabaseMaintenanceLock.tryAcquire(forFolder: directory, .exclusive) else {
                return [DatabaseMaintenanceLock.busyMessage + " Nothing was deleted."]
            }
            folderLock = lock
        } catch {
            return ["Keyloom couldn't lock its data folder, so nothing was deleted: \(UserMessage.text(for: error))"]
        }
        guard let agentLock = await stopAgent() else { return [Self.agentNotStoppedMessage] }

        var problems: [String] = []
        let control = control
        if removeLoginItems, await AgentMonitor.offMain({ control.canManageLoginItems() }) {
            // The agent has exited and can't start again while its lock is held, so unregistering it can't race a restart.
            let failure = await AgentMonitor.offMain { () -> String? in
                do { try control.uninstallLoginItems(); return nil } catch { return error.localizedDescription }
            }
            if let failure { problems.append("Login items: \(failure)") }
            settings.refreshOpenAtLogin()
            if settings.openAtLogin {
                do { try settings.setOpenAtLogin(false) } catch { problems.append("Open at login: \(error.localizedDescription)") }
            }
            agent.refreshRegistration()
        }
        do { try sync.disable(forgetKey: removeSyncKey) } catch { problems.append("Sync key: \(UserMessage.text(for: error))") }
        let erased = await AgentMonitor.offMain { Result { try LocalData.erase(directory: directory) } }
        if case .failure(let error) = erased { problems.append(UserMessage.text(for: error)) }
        withExtendedLifetime((folderLock, agentLock)) {}
        control.notifyChange() // open windows reopen their (now new, empty) database
        return problems
    }

    /// Validates the backup first, then takes the cross-process lock and proves the agent has exited, and only then
    /// replaces the database off the main thread. The store revalidates the backup before installing it. Returns the
    /// kept previous file.
    @discardableResult
    public func restoreBackup(from backup: URL, storeURL: URL = SnippetStore.defaultURL()) async throws -> URL {
        guard dataOperation == nil, DataOperationLock.acquire(storeURL) else { throw ValidationError(Self.busyMessage) }
        dataOperation = .restoring
        defer { dataOperation = nil; DataOperationLock.release(storeURL) }
        await sync.beginDatabaseMaintenance()
        defer { sync.endDatabaseMaintenance() }
        let isolated = isTestIsolated()
        if !isolated {
            guard await agent.waitForRegistrationChanges() else { throw ValidationError(Self.registrationBusyMessage) }
            _ = try await Task.detached(priority: .userInitiated) { try SnippetStore.validateBackup(at: backup) }.value
        }
        guard let folderLock = try DatabaseMaintenanceLock.tryAcquire(forDatabase: storeURL, .exclusive) else {
            throw ValidationError(DatabaseMaintenanceLock.busyMessage + " The library was left intact.")
        }
        var agentLock: DatabaseMaintenanceLock?
        if !isolated {
            guard let held = await stopAgent() else { throw ValidationError(Self.agentNotStoppedMessage) }
            agentLock = held
        }
        let kept = try await Task.detached(priority: .userInitiated) { try SnippetStore.restore(from: backup, to: storeURL) }.value
        withExtendedLifetime((folderLock, agentLock)) {}
        control.notifyChange()
        return kept
    }

    /// Asks launchd to stop the agent, then waits (bounded, off the main thread) until its single-instance lock can be
    /// taken: proof that no agent process is alive, whoever started it. Neither launchd's "not found" nor a PID is
    /// trusted. Returns the held lock, which keeps any restarted agent from running until it is released; nil = not
    /// proven (timeout or cancellation).
    func stopAgent() async -> DatabaseMaintenanceLock? {
        let control = control
        if let held = await AgentMonitor.offMain({ control.holdAgentLock() }) { return Task.isCancelled ? nil : held }
        guard !Task.isCancelled else { return nil }
        await AgentMonitor.offMain { control.stop() }
        let deadline = ContinuousClock.now + agentStopTimeout
        while true {
            try? await Task.sleep(for: .milliseconds(100))
            if let held = await AgentMonitor.offMain({ control.holdAgentLock() }) { return Task.isCancelled ? nil : held }
            guard ContinuousClock.now < deadline, !Task.isCancelled else { return nil }
        }
    }
}

/// What restore and Delete All need from the agent and launchd. Injectable, so tests never touch launchd, the real
/// agent lock or the real agent. Every closure may block (launchctl, ≤ 5 s): call them off the main thread.
public struct DataOperationControl: Sendable {
    /// The agent's single-instance lock if no agent process holds it (DatabaseMaintenanceLock.tryHoldAgentLock).
    public var holdAgentLock: @Sendable () -> DatabaseMaintenanceLock?
    public var stop: @Sendable () -> Void
    public var canManageLoginItems: @Sendable () -> Bool
    public var uninstallLoginItems: @Sendable () throws -> Void
    public var notifyChange: @Sendable () -> Void

    public init(holdAgentLock: @escaping @Sendable () -> DatabaseMaintenanceLock?, stop: @escaping @Sendable () -> Void,
                canManageLoginItems: @escaping @Sendable () -> Bool, uninstallLoginItems: @escaping @Sendable () throws -> Void,
                notifyChange: @escaping @Sendable () -> Void) {
        self.holdAgentLock = holdAgentLock; self.stop = stop
        self.canManageLoginItems = canManageLoginItems; self.uninstallLoginItems = uninstallLoginItems; self.notifyChange = notifyChange
    }

    public static let live = DataOperationControl(
        holdAgentLock: { DatabaseMaintenanceLock.tryHoldAgentLock() },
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
    @ObservationIgnored private let expansionSoundFile: URL
    @ObservationIgnored private let notifyChange: () -> Void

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
    /// Sound played by the background agent when an expansion finishes (macOS's acknowledgment sound; AgentIPC.expansionSounds).
    public var playExpansionSound: Bool {
        get { expansionSoundStorage }
        set {
            guard newValue != expansionSoundStorage else { return }
            expansionSoundStorage = newValue
            if newValue { AgentStateFile.write(expansionSoundFile) } else { AgentStateFile.remove(expansionSoundFile) }
            notifyChange()
        }
    }
    private var expansionSoundStorage: Bool
    /// Automatic backups (Settings → Data & Backups).
    public var autoBackupFrequency: BackupFrequency { didSet { defaults.set(autoBackupFrequency.rawValue, forKey: "autoBackup.frequency") } }
    public var autoBackupFolder: String? { didSet { defaults.set(autoBackupFolder, forKey: "autoBackup.folder") } }
    public var autoBackupKeep: Int { didSet { defaults.set(autoBackupKeep, forKey: "autoBackup.keep") } }
    public var lastAutoBackup: Date? { didSet { defaults.set(lastAutoBackup, forKey: "autoBackup.last") } }
    /// Mirrors SMAppService.mainApp (the menu bar app at login; independent of the agent).
    public private(set) var openAtLogin = false

    public init(defaults: UserDefaults = .standard,
                isTestIsolated: @escaping () -> Bool = { TestIsolation.isActive },
                expansionSoundFile: URL = FileManager.default.homeDirectoryForCurrentUser
                    .appendingPathComponent("Library/Application Support/Keyloom/\(AgentStateFile.expansionSoundFileName)"),
                notifyChange: @escaping () -> Void = { ChangeNotification.post() }) {
        self.defaults = defaults
        self.isTestIsolated = isTestIsolated
        self.expansionSoundFile = expansionSoundFile
        self.notifyChange = notifyChange
        defaults.register(defaults: ["showMenuBarIcon": true])
        menuBarIconStorage = defaults.bool(forKey: "showMenuBarIcon")
        appearanceStorage = defaults.string(forKey: "appearance").flatMap(AppAppearance.init(rawValue:)) ?? .system
        densityStorage = defaults.string(forKey: "interfaceDensity").flatMap(InterfaceDensity.init(rawValue:)) ?? .balanced
        onboardingCompleted = defaults.bool(forKey: "onboardingCompleted")
        defaultTrigger = Trigger(rawValue: defaults.string(forKey: "defaultTrigger") ?? "") ?? .immediate
        expansionSoundStorage = AgentStateFile.exists(expansionSoundFile)
        autoBackupFrequency = defaults.string(forKey: "autoBackup.frequency").flatMap(BackupFrequency.init(rawValue:)) ?? .off
        autoBackupFolder = defaults.string(forKey: "autoBackup.folder")
        let keep = defaults.integer(forKey: "autoBackup.keep")
        autoBackupKeep = AutoBackup.keepRange.contains(keep) ? keep : 10
        lastAutoBackup = defaults.object(forKey: "autoBackup.last") as? Date
    }

    public func refreshOpenAtLogin() { openAtLogin = SMAppService.mainApp.status == .enabled }

    public func setOpenAtLogin(_ on: Bool) throws {
        guard !isTestIsolated() else { throw TestIsolationRefusal() } // never the real login item
        if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() }
        refreshOpenAtLogin()
    }
}
