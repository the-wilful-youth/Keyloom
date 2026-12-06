import Foundation
import KeyloomCore
import KeyloomIPC
import KeyloomService
import notify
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
    @ObservationIgnored private let client = AgentClient()
    @ObservationIgnored private var restartedForMismatch = false
    /// Bumped by every manual start, so a pending login-start verification doesn't undo a start the user asked for.
    @ObservationIgnored private var startRequests = 0

    public init(observe: Bool = true) {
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
        if s.running, !wasRunning { onBecameRunning?() }
        watchExit(of: s.running ? s.pid : 0)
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
        guard AgentService.isInsideAppBundle, UserDefaults.standard.integer(forKey: key) < 2 else { return }
        UserDefaults.standard.set(2, forKey: key)
        if isInstalled && !startsAtLogin { setStartAtLogin(true) }
    }

    /// After an app update, re-registers jobs registered by an older build (AgentService.reconcile). Re-registering
    /// stops the old agent, so start the new one if it was running or the user wants it running from login.
    func reconcileRegistration() async {
        guard AgentService.isInsideAppBundle else { return }
        // An agent replaced on disk fails the identity check in readStatus, but it was running: keep expansion on.
        var state: UInt64 = 0
        notify_get_state(token, &state)
        let published = AgentStatus(state: state)
        let wanted = (published.running && published.pid > 0 && kill(published.pid, 0) == 0) || startsAtLogin
        do {
            // Verification kickstarts the new agent: keep it only if the user had it running or starts it at login.
            if try await AgentService.reconcile() == .reregistered { if wanted { start() } else { stop() } }
        } catch {
            lastError = "Background agent update failed: \(error.localizedDescription)"
        }
        refreshRegistration()
    }

    public func refreshDetails() async {
        guard canControl else { details = nil; return }
        if let d = await client.status() {
            details = d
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
            lastError = isInstalled ? "Start the expansion agent to pause or resume it." : "Set up the background agent first (Settings → Startup & Agent)."
            return
        }
        if let result = await client.setPaused(paused) { status.paused = result } else { await recoverFromVersionMismatch() }
    }

    public func requestPostEventAccess() async -> Bool? {
        guard canControl else { return nil }
        return await client.requestPostEventAccess()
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
        startRequests += 1
        Task {
            let r = await Self.offMain { AgentService.start() }
            if r.status != 0 { lastError = "Could not start the agent: \(r.output.trimmingCharacters(in: .whitespacesAndNewlines))" }
            refreshRegistration()
            if installStatus == .requiresApproval { AgentService.openLoginItemsSettings() }
        }
    }

    public func stop() { Task { await Self.offMain { _ = AgentService.stop() } } }

    public func restart() { Task { await Self.offMain { _ = AgentService.restart() } } }

    /// The user's choice; independent of starting or stopping the agent now. Turning it on verifies the login starter,
    /// then undoes the agent start that registering and verifying it cause (AgentService.verifyLoginStart).
    public func setStartAtLogin(_ on: Bool) {
        let starts = startRequests
        Task {
            let result: Result<Bool, Error> = await Self.offMain {
                let wasRunning = AgentService.isInsideAppBundle && AgentService.isRunning
                do { try AgentService.setStartAtLogin(on) } catch { return .failure(error) }
                return .success(wasRunning)
            }
            guard case .success(let wasRunning) = result else {
                if case .failure(let error) = result { lastError = "Login item change failed: \(error.localizedDescription)" }
                refreshRegistration()
                return
            }
            refreshRegistration()
            if loginStatus == .requiresApproval || installStatus == .requiresApproval { AgentService.openLoginItemsSettings() }
            guard on, AgentService.isInsideAppBundle else { return }
            do {
                _ = try await AgentService.verifyLoginStart(wasRunning: wasRunning, keepRunning: { @MainActor in self.startRequests != starts })
            } catch {
                lastError = "Start at login: \(error.localizedDescription)"
            }
            refreshRegistration()
        }
    }
}

/// One short-lived XPC connection per request, validated against the embedded agent's code signature, with a timeout.
/// Never connects unless the agent is known to be running (a connection to the Mach service would launch it on demand).
@MainActor
final class AgentClient {
    private lazy var agentRequirement: String? =
        AgentIPC.designatedRequirement(of: AgentIPC.embeddedAgent(inApp: Bundle.main.bundleURL))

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

    func requestPostEventAccess() async -> Bool? {
        await call { proxy, done in proxy.requestPostEventAccess { done($0) } }
    }

    private func call<T>(_ body: @escaping (AgentXPC, @escaping (T) -> Void) -> Void) async -> T? {
        await connect(AgentIPC.interface(), timeout: AgentIPC.requestTimeout) { (proxy: AgentXPC, done) in body(proxy, done) }
    }

    /// v2 calls; nil from an agent that doesn't speak v2 (its exported interface lacks the method, so the call errors).
    private func callV2<T>(timeout: TimeInterval = AgentIPC.requestTimeout,
                           _ body: @escaping (AgentXPCv2, @escaping (T) -> Void) -> Void) async -> T? {
        await connect(AgentIPC.interfaceV2(), timeout: timeout, body)
    }

    private func connect<P, T>(_ interface: NSXPCInterface, timeout: TimeInterval,
                               _ body: @escaping (P, @escaping (T) -> Void) -> Void) async -> T? {
        guard AgentService.isInsideAppBundle, let requirement = agentRequirement else { return nil }
        let connection = NSXPCConnection(machServiceName: AgentIPC.machServiceName, options: [])
        connection.remoteObjectInterface = interface
        connection.setCodeSigningRequirement(requirement)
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
final class ResumeOnce<T>: @unchecked Sendable {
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
