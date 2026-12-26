import AppKit
import Foundation
import KeyloomCore
import KeyloomIPC
import KeyloomService
import KeyloomStorage
import notify
import os
import Security
import ServiceManagement

/// What the app knows about the background agent. Updated only by events: the agent's status notification and a
/// process-exit source on its pid (so a crash is noticed too). Details come from an XPC call made on demand (window or
/// settings appearing, user actions), never on a timer.
@MainActor @Observable
public final class AgentMonitor {
    public struct Details: Equatable, Sendable {
        public var snippetCount: Int
        public var generation: Int
        public var listen: Bool
        public var post: Bool
        public var paused: Bool
        public var agentVersion: String
    }

    public private(set) var status = AgentStatus()
    /// What a fresh process last saw in System Settings (only while a permission request is pending; nil otherwise).
    /// Lets the permission screen tell "allowed" apart from "active in the running agent".
    public private(set) var systemGrants: FreshPermissions?
    /// The agent job is registered (XPC, manual start, crash recovery available).
    public private(set) var isInstalled = false
    public private(set) var installStatus: SMAppService.Status = .notRegistered
    /// The user's "start at login" choice (the separate login starter job).
    public private(set) var startsAtLogin = false
    public private(set) var loginStatus: SMAppService.Status = .notRegistered
    public private(set) var details: Details?
    public var lastError: String?
    /// Called when the agent becomes verified-running (e.g. it posted a form while the app was still launching).
    @ObservationIgnored public var onBecameRunning: (() -> Void)?

    @ObservationIgnored private var token: Int32 = 0
    @ObservationIgnored private var exitSource: DispatchSourceProcess?
    @ObservationIgnored private let client: AgentClient
    @ObservationIgnored private var restartedForMismatch = false
    /// Bumped by every manual start, so a pending login-start verification doesn't undo a start the user asked for.
    @ObservationIgnored private var startRequests = 0
    /// Every manual start or stop, and which came last: a Stop made during a reconcile must not be undone by it (B5-2).
    @ObservationIgnored private var agentRequests = 0
    @ObservationIgnored private var lastAgentRequestWasStart = true
    /// The user's latest start-at-login choice. Queued changes can reach the serial service queue in any order (offMain
    /// hops through the global executor), so each reads this when it runs: the last one to run applies the last choice.
    @ObservationIgnored private let startAtLoginChoice = OSAllocatedUnfairLock(initialState: false)
    /// Counts status notifications; `nextStatusEvent` waiters are woken by each one (bounded waits, no polling).
    @ObservationIgnored private var statusEvents = 0
    @ObservationIgnored private var statusWaiters: [CheckedContinuation<Void, Never>] = []

    /// TestIsolation.isActive; injectable so tests never depend on the real marker.
    @ObservationIgnored private let isTestIsolated: () -> Bool
    @ObservationIgnored var isDatabaseMaintenanceInProgress: () -> Bool = { false }
    @ObservationIgnored private var pendingRegistrationChanges = 0
    /// In arrival order: woken in that order, queued changes reach the serial service queue in the order they were made.
    @ObservationIgnored private var registrationWaiters: [(id: UUID, continuation: CheckedContinuation<Bool, Never>)] = []
    /// Covers AgentService's own registration lock wait (≤ 60 s) plus one launchctl round.
    @ObservationIgnored var registrationWaitLimit: Duration = .seconds(75)
    /// The launchd calls behind start, stop and start at login; tests replace them so no real job is touched.
    @ObservationIgnored var serviceStart: @Sendable () -> AgentState = { AgentService.start() }
    @ObservationIgnored var serviceStop: @Sendable () -> Void = { _ = AgentService.stop() }
    @ObservationIgnored var serviceRestart: @Sendable () -> Void = { _ = AgentService.restart() }
    @ObservationIgnored var serviceSetStartAtLogin: @Sendable (Bool) throws -> Void = { try AgentService.setStartAtLogin($0) }

    static let databaseMaintenanceMessage = "Finish the current data operation before changing the expansion agent."

    public convenience init(observe: Bool = true, isTestIsolated: @escaping () -> Bool = { TestIsolation.isActive }) {
        self.init(observe: observe, isTestIsolated: isTestIsolated, openConnection: AgentClient.openProductionConnection)
    }

    /// `openConnection`: tests count connection attempts with it; production opens the agent job's Mach service.
    init(observe: Bool, isTestIsolated: @escaping () -> Bool, openConnection: @escaping (NSXPCInterface) -> NSXPCConnection?) {
        self.isTestIsolated = isTestIsolated
        client = AgentClient(isTestIsolated: isTestIsolated, openConnection: openConnection)
        if observe {
            notify_register_dispatch(AgentStatus.notificationName, &token, .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.readStatus() }
            }
            readStatus()
            refreshRegistration()
            migratePhase3Registration()
            Task { await reconcileRegistration() }
        }
    }

    public var isRunning: Bool { status.running }
    /// Secure Input is on (published by the agent): macOS withholds keystrokes, so nothing expands until it is off.
    public var secureInputActive: Bool { status.running && status.secureInputActive }

    /// What the last start from this app produced, until the agent is seen running again.
    public private(set) var lastStart: AgentState?
    /// The shared state model (AgentState), from the published status plus the outcome of the last start.
    public var agentState: AgentState { Self.agentState(for: status, lastStart: lastStart) }

    public nonisolated static func agentState(for status: AgentStatus, lastStart: AgentState?) -> AgentState {
        let published = AgentState.published(running: status.running, pid: status.pid,
                                             inputMonitoringDenied: status.inputMonitoringDenied, crashLoop: status.crashLoop)
        // The published status says nothing about a start the system refused; the last start's outcome does.
        if published == .stopped, let lastStart, !lastStart.isRunning { return lastStart }
        return published
    }
    public var isPaused: Bool { status.paused }
    /// Pause, status details and the permission request go over XPC, available whenever the job is installed and running.
    public var canControl: Bool { status.running && isInstalled }

    public var menuBarSymbol: String {
        if !status.running { return status.paused ? "pause.circle" : "exclamationmark.triangle" }
        return status.paused ? "pause.circle" : "keyboard"
    }

    public var summary: String { Self.summary(for: status) }

    /// Status line for an agent state. Pure, so it is unit-tested.
    public nonisolated static func summary(for status: AgentStatus) -> String {
        if status.crashLoop { return "Expansion stopped after repeated crashes" }
        if status.inputMonitoringDenied { return "Expansion off: Input Monitoring needed" }
        if !status.running { return "Expansion agent not running" }
        if status.paused { return "Expansion paused" }
        if status.postEventDenied { return "Detecting shortcuts; typing not allowed yet" }
        return "Expansion active"
    }

    /// Where the typing (event-posting) permission lives in System Settings. The macOS 27 pane names come from
    /// third-party reports, not Apple documentation, so "(or Accessibility)" is always offered as a fallback.
    public nonisolated static func typingPermissionPane(
        _ v: OperatingSystemVersion = ProcessInfo.processInfo.operatingSystemVersion) -> String {
        let pane = v.majorVersion < 27 ? "Accessibility"
            : v.majorVersion == 27 && v.minorVersion < 3 ? "Device Control and Data Access (or Accessibility)"
            : "System & App Protection Override (or Accessibility)"
        return "System Settings → Privacy & Security → \(pane)"
    }

    /// "Need help?" text for the permission screen: where both switches live on this macOS version and the "+" route
    /// when dragging doesn't work. macOS 27.3 neither prompts nor lists the agent under "Recently Requested" (experiment,
    /// 2026-12-07), so never promise either.
    public nonisolated static func permissionHelp(
        agentPath: String, _ v: OperatingSystemVersion = ProcessInfo.processInfo.operatingSystemVersion) -> String {
        "Shortcuts: System Settings → Privacy & Security → Input Monitoring. Snippets: \(typingPermissionPane(v)). "
            + "Drag KeyloomAgent into the list and switch it on. If dragging doesn't work, click + below the list, press "
            + "Command-Shift-G, enter \(agentPath) and click Open. Keyloom notices the change when you come back; if it "
            + "doesn't, click Check Again."
    }

    /// "Check Again" restarts a running agent that can't type: macOS applies a new grant only after a relaunch, and
    /// repeated requests just return the previous answer (Apple DTS).
    public nonisolated static func checkAgainRestarts(_ status: AgentStatus) -> Bool { status.running && status.postEventDenied }

    /// Whether the running agent may type expansions; nil while it isn't running (unknown).
    public var postEventGranted: Bool? { status.running ? !status.postEventDenied : nil }

    /// Shown on the permission screen when setup isn't complete, under "Continue in Limited Mode".
    public nonisolated static func limitedModeNote(postEventGranted: Bool?) -> String? {
        switch postEventGranted {
        case true?: return nil
        case false?: return "Limited Mode: shortcuts are recognised but snippets aren't inserted. Allow access later in Settings → Permissions."
        case nil: return "Limited Mode: shortcuts aren't recognised yet. Allow access later in Settings → Permissions."
        }
    }

    // MARK: permission screen (decisions are pure and unit-tested; see PermissionScreenTests)

    /// Verified from the agent's published (and live) status only, never from the app's own permissions.
    public nonisolated static func isVerified(_ kind: PermissionKind, _ status: AgentStatus) -> Bool {
        guard status.running else { return false }
        return kind == .inputMonitoring ? !status.inputMonitoringDenied : !status.postEventDenied
    }

    public func isVerified(_ kind: PermissionKind) -> Bool { Self.isVerified(kind, status) }

    /// "Allow Access" is disabled while its own request is in flight (no repeated requests) and once verified.
    public nonisolated static func allowButtonEnabled(_ kind: PermissionKind, _ status: AgentStatus, inFlight: Bool) -> Bool {
        !inFlight && !isVerified(kind, status)
    }

    public nonisolated static func getStartedEnabled(_ status: AgentStatus) -> Bool {
        PermissionKind.allCases.allSatisfy { isVerified($0, status) }
    }

    /// `restartRevoked`: macOS no longer allows what the running agent still reports (a permission was switched off or
    /// reset while it ran). macOS doesn't stop an existing tap, it just stops delivering keys, so the agent would keep
    /// claiming to be ready (2026-12-08: published READY, expanded nothing). Restarting makes its state match macOS.
    public enum ActivationAction: Hashable, Sendable { case none, restart, start, restartRevoked }

    /// A permission row: active in the running agent (it can expand), allowed in System Settings but not picked up by
    /// the agent yet (it needs a start or restart), or not allowed.
    public enum PermissionRowState: Equatable, Sendable { case active, allowedNotActive, notAllowed, checking }

    /// Active needs the running agent AND, when `requireConfirmation`, a fresh check that macOS still allows it: the
    /// agent's own state goes stale on revocation (2026-12-08: "Active" for ~1 s on opening the screen, and for minutes
    /// with the window left open). Until that check returns: checking. A fresh "off" always wins.
    public nonisolated static func rowState(_ kind: PermissionKind, _ status: AgentStatus, granted: FreshPermissions?,
                                            requireConfirmation: Bool = false) -> PermissionRowState {
        let allowed = kind == .inputMonitoring ? granted?.listen : granted?.post
        if isVerified(kind, status) {
            if allowed == false { return .notAllowed }
            return allowed == true || !requireConfirmation ? .active : .checking
        }
        return allowed == true ? .allowedNotActive : .notAllowed
    }

    public func rowState(_ kind: PermissionKind) -> PermissionRowState {
        Self.rowState(kind, status, granted: systemGrants, requireConfirmation: AgentService.isInsideAppBundle)
    }

    /// What a fresh process sees (`--diagnose`); nil fields were missing from its output.
    public struct FreshPermissions: Equatable, Sendable {
        public var listen: Bool?
        public var post: Bool?
        public init(listen: Bool? = nil, post: Bool? = nil) { self.listen = listen; self.post = post }
    }

    /// Parses the agent's `--diagnose` report ("Input Monitoring preflight=true", "PostEvent preflight=false").
    public nonisolated static func parseDiagnose(_ text: String) -> FreshPermissions {
        func value(_ key: String) -> Bool? {
            guard let line = text.split(separator: "\n").first(where: { $0.contains(key) }),
                  let raw = line.split(separator: "=").last?.trimmingCharacters(in: .whitespaces) else { return nil }
            return raw == "true" ? true : raw == "false" ? false : nil
        }
        return FreshPermissions(listen: value("Input Monitoring preflight="), post: value("PostEvent preflight="))
    }

    /// A process keeps its permission answer until it relaunches, so the running agent can't see a new grant. When a
    /// fresh check shows a grant the agent doesn't have yet, restart it (or start it, if it stopped for lack of Input
    /// Monitoring). Each action at most once per request (`done`): a start for Input Monitoring must not use up the
    /// restart a later Text Expansion grant needs (it did, and setup waited ~40 s for a manual Check Again).
    public nonisolated static func activationAction(published: AgentStatus, fresh: FreshPermissions?,
                                                    done: Set<ActivationAction>) -> ActivationAction {
        guard let fresh else { return .none }
        if published.running, fresh.listen == false || (fresh.post == false && !published.postEventDenied) { return .restartRevoked }
        if published.running, published.postEventDenied, fresh.post == true, !done.contains(.restart) { return .restart }
        if !published.running, fresh.listen == true, !done.contains(.start) { return .start }
        return .none
    }

    /// Detection while a request is pending: the TCC change notification (debounced) plus one fallback check every
    /// 5 s, for at most 60 s, stopping once nothing pending is unverified. Never runs otherwise.
    public nonisolated static let permissionCheckInterval: Duration = .seconds(5)
    public nonisolated static let permissionCheckLimit: Duration = .seconds(60)
    public nonisolated static let permissionChangeDebounce: Duration = .milliseconds(500)
    /// Undocumented Darwin notification posted when a privacy setting changes; the fallback covers it not firing.
    public nonisolated static let tccChangedNotification = "com.apple.tcc.access.changed"

    public nonisolated static func continueChecking(elapsed: Duration, pending: Set<PermissionKind>, _ status: AgentStatus) -> Bool {
        elapsed < permissionCheckLimit && needsFreshCheck(pending: pending, status)
    }

    /// The fresh-process check runs only while a requested permission is still unverified.
    public nonisolated static func needsFreshCheck(pending: Set<PermissionKind>, _ status: AgentStatus) -> Bool {
        pending.contains { !isVerified($0, status) }
    }

    /// Rechecks the agent; while a pending permission is unverified, also runs the fresh check and applies
    /// `activationAction` (restart off-main, bounded wait for the published status).
    /// Returns the action taken (`.none` if none), so the caller can keep the once-per-request rule per action.
    @discardableResult
    public func refreshPermissions(pending: Set<PermissionKind>, done: Set<ActivationAction>) async -> ActivationAction {
        systemGrants = nil // stale until this check returns: rows show "Checking…", never a stale Active
        refreshRegistration()
        readStatus()
        let published = status
        // Every refresh of the permission screen (not only while a request is pending): a revocation must show too.
        let fresh = AgentService.isInsideAppBundle
            ? await Self.freshPermissions(agent: AgentIPC.embeddedAgent(inApp: Bundle.main.bundleURL)) : nil
        systemGrants = fresh
        await refreshDetails()
        let action = Self.activationAction(published: published, fresh: fresh, done: done)
        guard !isDatabaseMaintenanceInProgress() else { return .none }
        switch action {
        case .none: return .none
        case .restart: await restartAndWait()
        case .start: _ = await startAndWait()
        case .restartRevoked:
            guard !refusedUnderIsolation() else { break }
            await Self.offMain { _ = AgentService.restart() } // may exit 77 at once: no wait for "running"
        }
        await recheck()
        return action
    }

    /// Runs the agent bundle once with `--diagnose` through LaunchServices, so macOS attributes the check to the agent,
    /// not to Keyloom.app. Off the main actor, bounded, temp file deleted. nil if it couldn't run or timed out.
    nonisolated static func freshPermissions(agent: URL, timeout: TimeInterval = 5) async -> FreshPermissions? {
        let out = FileManager.default.temporaryDirectory.appendingPathComponent("keyloom-diagnose-\(UUID().uuidString).txt")
        guard FileManager.default.createFile(atPath: out.path, contents: nil) else { return nil }
        defer { try? FileManager.default.removeItem(at: out) }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/usr/bin/open")
        process.arguments = ["-n", "-g", "-W", "--stdout", "/dev/null", "--stderr", out.path, agent.path, "--args", "--diagnose"]
        let finished: Bool? = await withCheckedContinuation { c in
            let once = ResumeOnce(c)
            process.terminationHandler = { _ in once.resume(true) }
            do { try process.run() } catch { once.resume(false); return }
            DispatchQueue.global().asyncAfter(deadline: .now() + timeout) { once.resume(false) }
        }
        guard finished == true else { if process.isRunning { process.terminate() }; return nil }
        return parseDiagnose((try? String(contentsOf: out, encoding: .utf8)) ?? "")
    }

    /// While the permission screen is visible: `refresh` on every privacy-setting change (debounced), pending request
    /// or not, so a permission switched off while the window stays open is noticed. Returns when cancelled.
    public func watchPrivacyChanges(refresh: @escaping @MainActor () async -> Void) async {
        let changes = AsyncStream<Void>(bufferingPolicy: .bufferingNewest(1)) { c in
            var token: Int32 = 0
            guard notify_register_dispatch(Self.tccChangedNotification, &token, .main, { _ in c.yield() }) == NOTIFY_STATUS_OK
            else { c.finish(); return }
            let registered = token
            c.onTermination = { _ in notify_cancel(registered) }
        }
        for await _ in changes {
            guard (try? await Task.sleep(for: Self.permissionChangeDebounce)) != nil else { return }
            await refresh()
        }
    }

    /// Runs `refresh` on each permission change (debounced) and on the fallback interval while `pending` has an
    /// unverified permission; returns on success, after the limit, or when the caller's task is cancelled.
    public func watchWhilePending(_ pending: Set<PermissionKind>, refresh: @escaping @MainActor @Sendable () async -> Void) async {
        guard Self.needsFreshCheck(pending: pending, status) else { return }
        let start = ContinuousClock.now
        let changes = AsyncStream<Void>(bufferingPolicy: .bufferingNewest(1)) { c in
            var token: Int32 = 0
            guard notify_register_dispatch(Self.tccChangedNotification, &token, .main, { _ in c.yield() }) == NOTIFY_STATUS_OK
            else { c.finish(); return }
            let registered = token
            c.onTermination = { _ in notify_cancel(registered) }
        }
        await withTaskGroup(of: Void.self) { group in
            group.addTask { await self.refreshOnChanges(changes, pending: pending, start: start, refresh: refresh) }
            group.addTask { await self.refreshPeriodically(pending: pending, start: start, refresh: refresh) }
            await group.next()
            group.cancelAll()
        }
    }

    // The two halves of watchWhilePending, as methods: Swift 6.4's region checker rejects them as inline task closures.
    private func refreshOnChanges(_ changes: AsyncStream<Void>, pending: Set<PermissionKind>, start: ContinuousClock.Instant,
                                  refresh: @MainActor @Sendable () async -> Void) async {
        for await _ in changes {
            guard (try? await Task.sleep(for: Self.permissionChangeDebounce)) != nil else { return }
            await refresh()
            if !Self.continueChecking(elapsed: .now - start, pending: pending, status) { return }
        }
    }

    private func refreshPeriodically(pending: Set<PermissionKind>, start: ContinuousClock.Instant,
                                     refresh: @MainActor @Sendable () async -> Void) async {
        while Self.continueChecking(elapsed: .now - start, pending: pending, status) {
            guard (try? await Task.sleep(for: Self.permissionCheckInterval)) != nil else { return }
            await refresh()
        }
    }

    /// "Allow Access". The one place that decides HOW a permission is requested, so the mechanism can change without
    /// touching the UI. Current mechanism: make sure the agent runs (on its first start it asks macOS for Input
    /// Monitoring itself); for text expansion ask the agent to request access over XPC (no dialog on 27.3, but it keeps
    /// the request on the agent's identity); if still not allowed, open the matching pane, where the user drags the
    /// agent in. Never requests anything for Keyloom.app itself: a grant goes to the requesting executable.
    public func requestAccess(_ kind: PermissionKind) async -> PermissionRequestOutcome {
        switch kind {
        case .inputMonitoring:
            if let blocker = await startAndWait(), blocker != .inputMonitoringNeeded { return .blocked(blocker) }
            await recheck()
            if isVerified(.inputMonitoring) { return .granted }
        case .textExpansion:
            switch await requestPostEventAccess() {
            case .granted: return .granted
            case .notGranted, .noReply: break
            case let blocker: return .blocked(blocker)
            }
        }
        SystemSettingsLink.open(SystemSettingsLink.pane(for: kind))
        return .openedSettings
    }

    // MARK: event-driven state

    public func readStatus() {
        var state: UInt64 = 0
        notify_get_state(token, &state)
        var s = AgentStatus(state: state)
        // The state is spoofable (security review S-06): pid ≤ 0 makes kill() address process groups, so reject it,
        // and inside the bundle require the pid to be a signed Keyloom agent before calling it running.
        if s.running, s.pid <= 0 || kill(s.pid, 0) != 0 { s.running = false } // also: published, then crashed
        if s.running, AgentService.isInsideAppBundle, AgentIdentity.check(pid: s.pid) == .unverified { s.running = false }
        // Pause is persisted by the agent, so it is meaningful even while the agent isn't running.
        if !s.running, state == 0 { s.paused = Self.pausedOnDisk }
        let wasRunning = status.running
        status = s
        if !s.running { details = nil }
        if s.running { lastStart = nil }
        if s.running, !wasRunning { onBecameRunning?() }
        watchExit(of: s.running ? s.pid : 0)
        statusEvents += 1
        wakeStatusWaiters()
    }

    nonisolated static var pausedOnDisk: Bool {
        FileManager.default.fileExists(atPath: FileManager.default.homeDirectoryForCurrentUser
            .appendingPathComponent("Library/Application Support/Keyloom/agent-paused").path)
    }

    private func watchExit(of pid: Int32) {
        if let current = exitSource, current.handle == pid { return }
        exitSource?.cancel()
        exitSource = nil
        guard pid > 0 else { return }
        let source = DispatchSource.makeProcessSource(identifier: pid, eventMask: .exit, queue: .main)
        source.setEventHandler { [weak self] in
            MainActor.assumeIsolated {
                guard let self, self.status.pid == pid else { return }
                self.status.running = false
                self.details = nil
                self.exitSource?.cancel()
                self.exitSource = nil
            }
        }
        source.resume()
        exitSource = source
    }

    public func refreshRegistration() {
        guard AgentService.isInsideAppBundle else { return }
        installStatus = AgentService.status
        isInstalled = installStatus == .enabled
        loginStatus = AgentService.loginStatus
        startsAtLogin = loginStatus == .enabled
    }

    /// Phase 3 registered one job that also started at login. Keep that behaviour once, for users who had it.
    private func migratePhase3Registration() {
        let key = "lifecycleVersion"
        guard AgentService.isInsideAppBundle, !isTestIsolated(), UserDefaults.standard.integer(forKey: key) < 2 else { return }
        UserDefaults.standard.set(2, forKey: key)
        if isInstalled && !startsAtLogin { setStartAtLogin(true) }
    }

    /// After an app update, re-registers jobs registered by an older build (AgentService.reconcile). Re-registering
    /// stops the old agent, so start the new one if it was running or the user wants it running from login.
    func reconcileRegistration() async {
        guard AgentService.isInsideAppBundle, !isTestIsolated(), !isDatabaseMaintenanceInProgress() else { return }
        // An agent replaced on disk fails the identity check in readStatus, but it was running: keep expansion on.
        var state: UInt64 = 0
        notify_get_state(token, &state)
        let published = AgentStatus(state: state)
        let wanted = (published.running && published.pid > 0 && kill(published.pid, 0) == 0) || startsAtLogin
        await reconcileRegistration(wanted: wanted, reconcile: { try await AgentService.reconcile() })
    }

    /// User starts and start-at-login changes wait for this to finish (waitForRegistrationChanges), so they act after it.
    func reconcileRegistration(wanted: Bool, reconcile: @Sendable () async throws -> AgentService.ReconcileResult) async {
        pendingRegistrationChanges += 1
        defer { registrationChangeFinished() }
        let starts = startRequests, requests = agentRequests
        do {
            // Verification kickstarts the new agent: keep it only if the user had it running, starts it at login or
            // asked for a start while this ran, and didn't ask for a stop since (B5-2).
            if try await reconcile() == .reregistered {
                if agentRequests != requests, !lastAgentRequestWasStart { stop() }
                else if wanted { start() } else if startRequests == starts { stop() }
            }
        } catch {
            lastError = "Background agent update failed: \(error.localizedDescription)"
        }
        refreshRegistration()
    }

    public func refreshDetails() async {
        guard status.running else { details = nil; return } // running is enough: XPC never launches it then
        if let d = await client.status() {
            details = d
            status = Self.applying(d, to: status)
        } else {
            await recoverFromVersionMismatch()
        }
    }

    /// After an update, a still-running old agent rejects the new app (it pins the old app's signature). Detect that
    /// by comparing the running agent's code with the embedded one and restart it once; never relax the check.
    private func recoverFromVersionMismatch() async {
        guard status.running, !restartedForMismatch, AgentService.isInsideAppBundle else { return }
        // Only a verified, different Keyloom agent is restarted, never a pid taken from the spoofable state (S-06).
        if AgentIdentity.check(pid: status.pid) == .otherKeyloomAgent {
            restartedForMismatch = true
            lastError = "Restarted the expansion agent: it was from an older version of Keyloom."
            restart()
        }
    }

    // MARK: commands

    public func setPaused(_ paused: Bool) async {
        guard canControl else {
            lastError = isInstalled ? "Start the expansion agent to pause or resume it." : "Set up the background agent first (Settings → Background Agent)."
            return
        }
        if let result = await client.setPaused(paused) { status.paused = result } else { await recoverFromVersionMismatch() }
    }

    /// The agent's XPC status is live (CGPreflightPostEventAccess per call) but it republishes its notification only on
    /// a match or restart, so a grant made in System Settings would otherwise keep showing "Not allowed".
    nonisolated static func applying(_ d: Details, to status: AgentStatus) -> AgentStatus {
        var s = status
        if s.running { s.postEventDenied = !d.post; s.inputMonitoringDenied = !d.listen }
        return s
    }

    /// Re-reads registration, the published status and the agent's live details, e.g. when the app becomes active again
    /// after the user changed something in System Settings.
    public func recheck() async {
        refreshRegistration()
        readStatus()
        await refreshDetails()
    }

    /// The "Check Again" button: restarts the agent if it can't type yet (bounded wait for its fresh published status),
    /// then rechecks. Explicit click only; becoming active just rechecks.
    public func checkAgain() async {
        if Self.checkAgainRestarts(status) { await restartAndWait() }
        await recheck()
    }

    /// Restarts the agent off-main and waits (bounded, woken by status notifications) for its fresh published status.
    private func restartAndWait() async {
        startRequests += 1 // a concurrent start-at-login verification must not stop the agent restarted here
        noteAgentRequest(start: true) // before the wait, so a Stop clicked during it wins
        _ = await waitForRegistrationChanges() // after an in-flight reconcile, as launch() does (B5-2)
        guard lastAgentRequestWasStart, !refusedUnderIsolation(), !refusedDuringDatabaseMaintenance() else { return }
        let events = statusEvents, serviceRestart = serviceRestart
        await Self.offMain { serviceRestart() }
        let deadline = ContinuousClock.now + .seconds(10)
        while !(statusEvents != events && isRunning), ContinuousClock.now < deadline {
            await nextStatusEvent(until: deadline)
        }
    }

    /// Result of starting the agent for a permission request ("Allow Access").
    public enum PostAccessOutcome: Equatable, Sendable {
        case granted, notGranted
        /// The agent exited because Input Monitoring is off (exit 77).
        case inputMonitoringNeeded
        case needsLoginItemApproval
        case couldNotStart(String)
        case timedOut
        /// The running agent didn't answer in time (a system prompt can block its reply).
        case noReply

        public var message: String {
            switch self {
            case .granted: return "Allowed. Keyloom can now type your expansions."
            case .notGranted:
                return "Not allowed yet. Turn on KeyloomAgent in \(AgentMonitor.typingPermissionPane()), then click Check Again."
            case .inputMonitoringNeeded:
                return "The agent can't start without Input Monitoring. Turn on KeyloomAgent in System Settings → Privacy & Security → Input Monitoring, then click Allow Access again."
            case .needsLoginItemApproval:
                return "macOS is waiting for you to allow Keyloom's background item. Turn on Keyloom in System Settings → General → Login Items, then click Allow Access again."
            case .couldNotStart(let detail):
                return "The expansion agent couldn't start (\(detail)). Click Allow Access to try again."
            case .timedOut:
                return "The expansion agent didn't start in time. Click Allow Access to try again."
            case .noReply:
                return "No answer yet. macOS may show a prompt, or add KeyloomAgent to the list in \(AgentMonitor.typingPermissionPane()). Allow it there, then click Check Again."
            }
        }
    }

    /// Asks the agent to request event posting (explicit user action only). Starts the agent first if it isn't running,
    /// then re-reads the agent's live status so the row shows what macOS decided.
    public func requestPostEventAccess() async -> PostAccessOutcome {
        let outcome = await Self.requestPostEventAccess(isRunning: isRunning, start: { await self.startAndWait() },
                                                        request: { await self.client.requestPostEventAccess() })
        await recheck()
        return outcome
    }

    /// The decision, separate from launchd/XPC so it is unit-tested: a running agent is asked directly (whatever the
    /// job's registration state); a stopped one is started first, and never asked after a failed start.
    static func requestPostEventAccess(isRunning: Bool, start: () async -> PostAccessOutcome?,
                                       request: () async -> Bool?) async -> PostAccessOutcome {
        if !isRunning, let blocker = await start() { return blocker }
        guard let granted = await request() else { return .noReply }
        return granted ? .granted : .notGranted
    }

    /// Starts the agent and waits, bounded and woken by status notifications, until it is verified running. nil once it
    /// runs; otherwise why it isn't.
    func startAndWait(timeout: Duration = .seconds(10)) async -> PostAccessOutcome? {
        if isRunning { return nil }
        startRequests += 1
        noteAgentRequest(start: true)
        let events = statusEvents
        if let blocker = await launch() { return blocker }
        let deadline = ContinuousClock.now + timeout
        while true {
            if isRunning { return nil }
            // Only a status published after this start counts: an older "Input Monitoring denied" may be stale.
            if statusEvents != events, status.inputMonitoringDenied { return .inputMonitoringNeeded }
            if ContinuousClock.now >= deadline { return .timedOut }
            await nextStatusEvent(until: deadline)
        }
    }

    private func nextStatusEvent(until deadline: ContinuousClock.Instant) async {
        let timer = Task { [weak self] in
            guard (try? await Task.sleep(until: deadline)) != nil else { return }
            self?.wakeStatusWaiters()
        }
        await withCheckedContinuation { statusWaiters.append($0) }
        timer.cancel()
    }

    private func wakeStatusWaiters() {
        let waiters = statusWaiters
        statusWaiters = []
        waiters.forEach { $0.resume() }
    }

    /// The XPC client for interactive forms; nil unless the agent is verified running (a connection would launch it).
    public var formTransport: FormTransport? { canControl ? client : nil }

    /// launchctl can block for up to its 5 s timeout, so AgentService's launchd calls run here, off the main actor.
    /// Serial, so they keep the order in which the UI issued them (e.g. onboarding: start at login, then start).
    private nonisolated static let serviceQueue = DispatchQueue(label: "com.keyloom.app.agent-service")

    nonisolated static func offMain<T: Sendable>(_ work: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { c in serviceQueue.async { c.resume(returning: work()) } }
    }

    /// Manual start. Installs the agent job if needed; does not turn on start at login.
    public func start() {
        guard !refusedUnderIsolation(), !refusedDuringDatabaseMaintenance() else { return }
        startRequests += 1
        noteAgentRequest(start: true)
        Task { await launch() }
    }

    private func noteAgentRequest(start: Bool) {
        agentRequests += 1
        lastAgentRequestWasStart = start
    }

    /// One verified launchd start (AgentService.start: ≤ ~3 s off-main); nil once it runs or is still starting.
    @discardableResult private func launch() async -> PostAccessOutcome? {
        // After an in-flight reconcile (B5-2): it would otherwise stop this start, or fail on it mid re-registration.
        // A timed-out wait still starts: AgentService's own lock bounds the reconcile.
        _ = await waitForRegistrationChanges()
        guard lastAgentRequestWasStart else { return .couldNotStart("a stop was requested") } // a Stop clicked during the wait wins
        guard !refusedUnderIsolation() else { return .couldNotStart("test isolation is active") }
        guard !refusedDuringDatabaseMaintenance() else { return .couldNotStart(Self.databaseMaintenanceMessage) }
        let serviceStart = serviceStart
        let state = await Self.offMain { serviceStart() }
        lastStart = state
        refreshRegistration()
        if installStatus == .requiresApproval {
            AgentService.openLoginItemsSettings()
            return .needsLoginItemApproval
        }
        let outcome = Self.launchOutcome(state)
        if case .couldNotStart(let detail) = outcome { lastError = "Could not start the agent: \(detail)" }
        return outcome
    }

    /// How a start's AgentState reads to the permission flow. `.starting`: the caller keeps waiting for the published status.
    nonisolated static func launchOutcome(_ state: AgentState) -> PostAccessOutcome? {
        switch state {
        case .running, .starting: return nil
        case .permissionDenied: return .inputMonitoringNeeded
        case .stopped: return .couldNotStart("it stopped right away")
        case .startupFailed(let d), .terminated(let d), .reconciliationRequired(let d): return .couldNotStart(d)
        }
    }

    public func stop() {
        guard !refusedUnderIsolation() else { return }
        noteAgentRequest(start: false)
        let serviceStop = serviceStop
        Task { await Self.offMain { serviceStop() } }
    }

    public func restart() {
        guard !refusedUnderIsolation(), !refusedDuringDatabaseMaintenance() else { return }
        noteAgentRequest(start: true) // now, so a Stop clicked while this waits wins
        let serviceRestart = serviceRestart
        Task {
            _ = await waitForRegistrationChanges() // after an in-flight reconcile, as launch() does (B5-2)
            guard lastAgentRequestWasStart, !refusedDuringDatabaseMaintenance() else { return }
            await Self.offMain { serviceRestart() }
        }
    }

    private func refusedDuringDatabaseMaintenance() -> Bool {
        guard isDatabaseMaintenanceInProgress() else { return false }
        lastError = Self.databaseMaintenanceMessage
        return true
    }

    /// Registration verification can start an agent outside the service queue, so destructive data operations first
    /// let accepted registration changes finish. Any number of callers can wait. Each one resumes exactly once:
    /// - true when no change is pending;
    /// - false on timeout (`registrationWaitLimit`) or cancellation, so the caller aborts (fail closed).
    ///
    /// No polling: completion, the per-waiter timer and cancellation each resume the waiter directly.
    func waitForRegistrationChanges() async -> Bool {
        guard pendingRegistrationChanges > 0 else { return true }
        let id = UUID(), limit = registrationWaitLimit
        let timer = Task { [weak self] in
            try? await Task.sleep(for: limit)
            self?.resumeRegistrationWaiter(id, false)
        }
        defer { timer.cancel() }
        return await withTaskCancellationHandler {
            await withCheckedContinuation { continuation in
                if Task.isCancelled { continuation.resume(returning: false); return }
                registrationWaiters.append((id, continuation))
            }
        } onCancel: {
            Task { @MainActor [weak self] in self?.resumeRegistrationWaiter(id, false) }
        }
    }

    private func resumeRegistrationWaiter(_ id: UUID, _ finished: Bool) {
        guard let i = registrationWaiters.firstIndex(where: { $0.id == id }) else { return }
        registrationWaiters.remove(at: i).continuation.resume(returning: finished)
    }

    private func registrationChangeFinished() {
        pendingRegistrationChanges -= 1
        guard pendingRegistrationChanges == 0 else { return }
        let waiters = registrationWaiters
        registrationWaiters = []
        waiters.forEach { $0.continuation.resume(returning: true) }
    }

    /// Tests: as if the agent had published this status (readStatus needs a real, signed agent pid).
    func setStatusForTesting(_ s: AgentStatus) { status = s }

    /// Tests: the XPC client, for the form calls that otherwise need an installed job.
    var clientForTesting: AgentClient { client }

    /// Tests: a registration change that stays pending until `finish` is called.
    func beginRegistrationChangeForTesting() -> () -> Void {
        pendingRegistrationChanges += 1
        return { [weak self] in self?.registrationChangeFinished() }
    }

    /// In a test-isolated process the real agent job and login items are off limits: say so instead (true = refused).
    func refusedUnderIsolation() -> Bool {
        guard isTestIsolated() else { return false }
        lastError = TestIsolationRefusal.message
        return true
    }

    /// The user's choice; independent of starting or stopping the agent now. Turning it on verifies the login starter,
    /// then undoes the agent start that registering and verifying it cause (AgentService.verifyLoginStart).
    public func setStartAtLogin(_ on: Bool) {
        guard !refusedUnderIsolation(), !refusedDuringDatabaseMaintenance() else { return }
        let starts = startRequests, serviceSetStartAtLogin = serviceSetStartAtLogin, choice = startAtLoginChoice
        choice.withLock { $0 = on }
        Task {
            _ = await waitForRegistrationChanges() // after an in-flight reconcile, which could undo this change (B5-2)
            guard !refusedDuringDatabaseMaintenance() else { return }
            pendingRegistrationChanges += 1
            defer { registrationChangeFinished() }
            let result: Result<(wasRunning: Bool, applied: Bool), Error> = await Self.offMain {
                let wasRunning = AgentService.isInsideAppBundle && AgentService.isRunning
                let applied = choice.withLock { $0 }
                do { try serviceSetStartAtLogin(applied) } catch { return .failure(error) }
                return .success((wasRunning, applied))
            }
            guard case .success(let (wasRunning, applied)) = result else {
                if case .failure(let error) = result { lastError = "Login item change failed: \(error.localizedDescription)" }
                refreshRegistration()
                return
            }
            refreshRegistration()
            if loginStatus == .requiresApproval || installStatus == .requiresApproval { AgentService.openLoginItemsSettings() }
            guard applied, AgentService.isInsideAppBundle else { return }
            do {
                _ = try await AgentService.verifyLoginStart(wasRunning: wasRunning, keepRunning: { @MainActor in self.startRequests != starts })
            } catch {
                lastError = "Start at login: \(error.localizedDescription)"
            }
            refreshRegistration()
        }
    }
}

/// A production side effect (agent job, login items) refused in a test-isolated process (TestIsolation.isActive).
public struct TestIsolationRefusal: LocalizedError, Equatable {
    public static let message = "Test isolation is active: the background agent and login items are left unchanged."
    public init() {}
    public var errorDescription: String? { Self.message }
}

public enum PermissionKind: String, CaseIterable, Hashable, Sendable {
    case inputMonitoring, textExpansion
}

/// Result of `AgentMonitor.requestAccess`.
public enum PermissionRequestOutcome: Equatable, Sendable {
    case granted
    /// System Settings was opened; automatic detection shows the result.
    case openedSettings
    case blocked(AgentMonitor.PostAccessOutcome)

    /// Short, non-technical text for the row; nil when the status icon says enough.
    public var message: String? {
        guard case .blocked(let reason) = self else { return nil }
        switch reason {
        case .inputMonitoringNeeded: return "Allow Input Monitoring first."
        case .needsLoginItemApproval: return "Turn Keyloom on in Login Items (opened for you), then try again."
        default: return "Keyloom's background helper didn't start. Try again."
        }
    }
}

/// System Settings deep links. The pane identifiers are long-standing but not formally documented (*verify* per macOS
/// release); the Privacy & Security root always works and is the fallback.
public enum SystemSettingsLink {
    public static let privacy = URL(string: "x-apple.systempreferences:com.apple.preference.security")!
    public static let inputMonitoring = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_ListenEvent")!
    public static let accessibility = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility")!

    /// The typing switch on every version: on 27.3 this anchor opens System & App Protection Override (user reports).
    public static let typing = accessibility

    public static func pane(for kind: PermissionKind) -> URL { kind == .inputMonitoring ? inputMonitoring : typing }

    @MainActor public static func open(_ url: URL) {
        if !NSWorkspace.shared.open(url) { NSWorkspace.shared.open(privacy) }
    }
}

/// One short-lived XPC connection per request, validated against the embedded agent's code signature, with a timeout.
/// Never connects unless the agent is known to be running (a connection to the Mach service would launch it on demand).
/// Never connects in a test-isolated process (TE-01): the Mach service belongs to the production launchd job, not to the
/// test agent, so even a status request would make launchd start the production agent.
@MainActor
final class AgentClient {
    private let isTestIsolated: () -> Bool
    private let openConnection: (NSXPCInterface) -> NSXPCConnection?

    init(isTestIsolated: @escaping () -> Bool, openConnection: @escaping (NSXPCInterface) -> NSXPCConnection?) {
        self.isTestIsolated = isTestIsolated
        self.openConnection = openConnection
    }

    private static let agentRequirement: String? =
        AgentIPC.designatedRequirement(of: AgentIPC.embeddedAgent(inApp: Bundle.main.bundleURL))

    /// The production agent job's Mach service, pinned to the embedded agent's signature; nil outside the app bundle.
    static func openProductionConnection(_ interface: NSXPCInterface) -> NSXPCConnection? {
        guard AgentService.isInsideAppBundle, let requirement = agentRequirement else { return nil }
        let connection = NSXPCConnection(machServiceName: AgentIPC.machServiceName, options: [])
        connection.remoteObjectInterface = interface
        connection.setCodeSigningRequirement(requirement)
        return connection
    }

    func status() async -> AgentMonitor.Details? {
        await call { proxy, done in
            proxy.status { count, generation, listen, post, paused, version in
                done(AgentMonitor.Details(snippetCount: count, generation: generation, listen: listen, post: post, paused: paused,
                                          agentVersion: version))
            }
        }
    }

    func setPaused(_ paused: Bool) async -> Bool? {
        await call { proxy, done in proxy.setPaused(paused) { done($0) } }
    }

    /// The agent calls CGRequestPostEventAccess on its main thread; a system prompt can hold the reply, so wait longer.
    static let postEventRequestTimeout: TimeInterval = 60

    func requestPostEventAccess() async -> Bool? {
        await call(timeout: Self.postEventRequestTimeout) { proxy, done in proxy.requestPostEventAccess { done($0) } }
    }

    private func call<T: Sendable>(timeout: TimeInterval = AgentIPC.requestTimeout,
                         _ body: @escaping (AgentXPC, @escaping @Sendable (T) -> Void) -> Void) async -> T? {
        await connect(AgentIPC.interface(), timeout: timeout) { (proxy: AgentXPC, done) in body(proxy, done) }
    }

    /// v2 calls; nil from an agent that doesn't speak v2 (its exported interface lacks the method, so the call errors).
    private func callV2<T: Sendable>(timeout: TimeInterval = AgentIPC.requestTimeout,
                           _ body: @escaping (AgentXPCv2, @escaping @Sendable (T) -> Void) -> Void) async -> T? {
        await connect(AgentIPC.interfaceV2(), timeout: timeout, body)
    }

    private func connect<P, T: Sendable>(_ interface: NSXPCInterface, timeout: TimeInterval,
                               _ body: @escaping (P, @escaping @Sendable (T) -> Void) -> Void) async -> T? {
        // Checked per request: TestIsolation.isActive is latched, so removing the marker later doesn't re-enable XPC.
        guard !isTestIsolated(), let connection = openConnection(interface) else { return nil }
        connection.resume()
        defer { connection.invalidate() } // no connection outlives its request, so none can go stale
        return await withCheckedContinuation { (continuation: CheckedContinuation<T?, Never>) in
            let once = ResumeOnce(continuation)
            connection.interruptionHandler = { once.resume(nil) }
            guard let proxy = connection.remoteObjectProxyWithErrorHandler({ _ in once.resume(nil) }) as? P else {
                once.resume(nil)
                return
            }
            body(proxy) { once.resume($0) }
            DispatchQueue.main.asyncAfter(deadline: .now() + timeout) { once.resume(nil) } // one-shot timeout
        }
    }
}

extension AgentClient: FormTransport {
    func pendingForm() async -> Data? {
        // Version handshake first: a different protocol is refused rather than guessed at.
        guard await callV2({ proxy, done in proxy.protocolVersion { done($0) } }) == AgentIPC.protocolVersion else { return nil }
        let data: Data?? = await callV2 { proxy, done in proxy.pendingForm { done($0) } }
        return data ?? nil
    }

    func submitForm(_ id: String, values: Data) async -> FormReply? {
        // The agent waits (bounded) for focus to return to the original app before typing, so allow more than 2 s.
        await callV2(timeout: FormSession.submitTimeout) { proxy, done in
            proxy.submitForm(id, values: values) { done(FormReply(outcome: $0, message: $1, text: $2)) }
        }
    }

    func cancelForm(_ id: String) async -> Bool? {
        await callV2 { proxy, done in proxy.cancelForm(id) { done($0) } }
    }
}

/// Who a pid from the (spoofable) status notification really is (security review S-06).
enum AgentIdentity: Equatable {
    /// Passes the embedded agent's designated requirement (what XPC checks too).
    case embedded
    /// Signed as com.keyloom.agent from inside this app bundle, but different code: an old agent after an update.
    case otherKeyloomAgent
    /// Anything else, including unreadable signatures. Never shown as running, never acted on.
    case unverified

    static func check(pid: Int32, app: URL = Bundle.main.bundleURL) -> AgentIdentity {
        guard pid > 0 else { return .unverified }
        var code: SecCode?
        guard SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributePid: pid] as CFDictionary, [], &code) == errSecSuccess,
              let code, SecCodeCheckValidity(code, [], nil) == errSecSuccess else { return .unverified }
        let embedded = AgentIPC.embeddedAgent(inApp: app)
        var requirement: SecRequirement?
        if let text = AgentIPC.designatedRequirement(of: embedded),
           SecRequirementCreateWithString(text as CFString, [], &requirement) == errSecSuccess, let requirement,
           SecCodeCheckValidity(code, [], requirement) == errSecSuccess {
            return .embedded
        }
        var staticCode: SecStaticCode?
        var info: CFDictionary?
        var path: CFURL?
        guard SecCodeCopyStaticCode(code, [], &staticCode) == errSecSuccess, let staticCode,
              SecCodeCopySigningInformation(staticCode, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess,
              (info as? [String: Any])?[kSecCodeInfoIdentifier as String] as? String == "com.keyloom.agent",
              SecCodeCopyPath(staticCode, [], &path) == errSecSuccess,
              let p = (path as URL?)?.standardizedFileURL.path,
              p.hasPrefix(app.standardizedFileURL.path + "/") else { return .unverified }
        return .otherKeyloomAgent
    }
}

/// XPC replies, interruptions and error handlers arrive on arbitrary queues; the continuation must resume exactly once.
final class ResumeOnce<T: Sendable>: @unchecked Sendable {
    private let lock = NSLock()
    private var continuation: CheckedContinuation<T?, Never>?
    init(_ c: CheckedContinuation<T?, Never>) { continuation = c }
    func resume(_ value: T?) {
        lock.lock()
        let c = continuation
        continuation = nil
        lock.unlock()
        c?.resume(returning: value)
    }
}
