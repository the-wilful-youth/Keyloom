import AppKit
import Foundation
import KeyloomCore
import KeyloomIPC
import KeyloomService
import notify
import ServiceManagement

/// What the app knows about the background agent. Updated only by events: the agent's status notification and a
/// process-exit source on its pid (so a crash is noticed too). Details come from an XPC call made on demand (window or
/// settings appearing, user actions), never on a timer.
@MainActor @Observable
final class AgentMonitor {
    struct Details: Equatable {
        var snippetCount: Int
        var generation: Int
        var listen: Bool
        var post: Bool
        var paused: Bool
    }

    private(set) var status = AgentStatus()
    private(set) var loginItem: SMAppService.Status = .notRegistered
    private(set) var details: Details?
    var lastError: String?

    @ObservationIgnored private var token: Int32 = 0
    @ObservationIgnored private var exitSource: DispatchSourceProcess?
    @ObservationIgnored private let client = AgentClient()

    init() {
        notify_register_dispatch(AgentStatus.notificationName, &token, .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.readStatus() }
        }
        readStatus()
        refreshLoginItem()
    }

    var isRunning: Bool { status.running }
    var isManaged: Bool { loginItem == .enabled }
    var isPaused: Bool { status.running && status.paused }

    var menuBarSymbol: String {
        if !status.running { return "exclamationmark.triangle" }
        return status.paused ? "pause.circle" : "keyboard"
    }

    var summary: String {
        if status.crashLoop { return "Expansion stopped after repeated crashes" }
        if status.inputMonitoringDenied { return "Expansion off: Input Monitoring needed" }
        if !status.running { return "Expansion agent not running" }
        if status.paused { return "Expansion paused" }
        if status.postEventDenied { return "Detecting shortcuts; typing not allowed yet" }
        return "Expansion active"
    }

    // MARK: event-driven state

    func readStatus() {
        var state: UInt64 = 0
        notify_get_state(token, &state)
        var s = AgentStatus(state: state)
        if s.running, kill(s.pid, 0) != 0 { s.running = false } // published, then crashed before we looked
        status = s
        if !s.running { details = nil }
        watchExit(of: s.running ? s.pid : 0)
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
                self.status.paused = false
                self.details = nil
                self.exitSource?.cancel()
                self.exitSource = nil
            }
        }
        source.resume()
        exitSource = source
    }

    func refreshLoginItem() {
        loginItem = AgentService.isInsideAppBundle ? AgentService.status : .notFound
    }

    func refreshDetails() async {
        guard status.running, isManaged else { details = nil; return }
        details = await client.status()
    }

    // MARK: commands

    func setPaused(_ paused: Bool) async {
        guard status.running else { return }
        guard isManaged, let result = await client.setPaused(paused) else {
            lastError = "Pause needs the background agent to run as a login item (Settings → Startup & Agent)."
            return
        }
        status.paused = result
    }

    func requestPostEventAccess() async -> Bool? {
        guard status.running, isManaged else { return nil }
        return await client.requestPostEventAccess()
    }

    /// Starts the agent: through launchd when it is a login item, otherwise as a plain app (no XPC, no crash restart).
    func start() {
        refreshLoginItem()
        if isManaged {
            let r = AgentService.start()
            if r.status != 0 { lastError = "Could not start the agent: \(r.output)" }
        } else if AgentService.isInsideAppBundle {
            let agent = AgentIPC.embeddedAgent(inApp: Bundle.main.bundleURL)
            NSWorkspace.shared.openApplication(at: agent, configuration: NSWorkspace.OpenConfiguration()) { _, error in
                if let error { Task { @MainActor in self.lastError = "Could not start the agent: \(error.localizedDescription)" } }
            }
        }
    }

    func stop() {
        if isManaged {
            AgentService.stop()
        } else if status.running {
            kill(status.pid, SIGTERM)
        }
    }

    func restart() {
        if isManaged { AgentService.restart() } else { stop(); start() }
    }

    /// User-controlled start at login. Enabling also starts the agent now; disabling stops it.
    func setStartAtLogin(_ on: Bool) {
        do {
            if on {
                if status.running && !isManaged { stop() } // hand over to launchd
                try AgentService.enable()
            } else {
                try AgentService.disable()
            }
        } catch {
            lastError = "Login item change failed: \(error.localizedDescription)"
        }
        refreshLoginItem()
        if loginItem == .requiresApproval { AgentService.openLoginItemsSettings() }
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
            proxy.status { count, generation, listen, post, paused in
                done(AgentMonitor.Details(snippetCount: count, generation: generation, listen: listen, post: post, paused: paused))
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
        guard AgentService.isInsideAppBundle, let requirement = agentRequirement else { return nil }
        let connection = NSXPCConnection(machServiceName: AgentIPC.machServiceName, options: [])
        connection.remoteObjectInterface = AgentIPC.interface()
        connection.setCodeSigningRequirement(requirement)
        connection.resume()
        defer { connection.invalidate() }
        return await withCheckedContinuation { (continuation: CheckedContinuation<T?, Never>) in
            let once = ResumeOnce(continuation)
            guard let proxy = connection.remoteObjectProxyWithErrorHandler({ _ in once.resume(nil) }) as? AgentXPC else {
                once.resume(nil)
                return
            }
            body(proxy) { once.resume($0) }
            DispatchQueue.main.asyncAfter(deadline: .now() + AgentIPC.requestTimeout) { once.resume(nil) } // one-shot timeout
        }
    }
}

/// XPC replies and error handlers arrive on arbitrary queues; the continuation must resume exactly once.
private final class ResumeOnce<T>: @unchecked Sendable {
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
