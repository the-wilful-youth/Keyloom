import CryptoKit
import Foundation
import Security
import ServiceManagement

/// The SMAppService operations the upgrade reconcile needs; a seam so tests can drive it with a fake.
protocol ServiceJob {
    var status: SMAppService.Status { get }
    func register() throws
    /// Returns once launchd has removed the job (and stopped its process).
    func unregisterAndWait() async throws
}

extension SMAppService: ServiceJob {
    func unregisterAndWait() async throws { try await unregister() }
}

public struct AgentServiceError: LocalizedError, Equatable {
    public let message: String
    public var errorDescription: String? { message }
}

/// Login-item registration and launchd control of the agent. Used by Keyloom.app and the `keyloom` CLI, never by the
/// agent itself (the agent stays free of ServiceManagement).
public enum AgentService {
    public static let label = "com.keyloom.agent"
    public static let loginLabel = "com.keyloom.agent.login"
    public static let plistName = "com.keyloom.agent.plist"
    /// Runs the bundled CLI once at login to start the agent job; registered only while "start at login" is on.
    public static let loginPlistName = "com.keyloom.agent.login.plist"
    /// Set by com.keyloom.agent.login.plist; the CLI then only starts the agent and exits.
    public static let loginStartEnvironment = "KEYLOOM_LOGIN_START"
    public static let appBundleID = "com.keyloom.app"

    /// SMAppService locates the plist through `Bundle.main`, so registration works only from an executable inside
    /// Keyloom.app (the app itself, or the CLI at Keyloom.app/Contents/MacOS/keyloom).
    public static var isInsideAppBundle: Bool { Bundle.main.bundleIdentifier == appBundleID }

    static var service: SMAppService { .agent(plistName: plistName) }
    static var loginService: SMAppService { .agent(plistName: loginPlistName) }

    /// The agent job (on demand: XPC, manual start, crash recovery).
    public static var status: SMAppService.Status { service.status }
    public static var isInstalled: Bool { status == .enabled }
    /// The login starter.
    public static var loginStatus: SMAppService.Status { loginService.status }
    public static var startsAtLogin: Bool { loginStatus == .enabled }

    public static func describe(_ s: SMAppService.Status) -> String {
        switch s {
        case .notRegistered: return "not enabled at login"
        case .enabled: return "enabled at login"
        case .requiresApproval: return "waiting for approval in System Settings → General → Login Items"
        // SMAppService also reports notFound for an agent that was never registered, not only for a missing plist.
        case .notFound: return "not registered (or Keyloom.app is incomplete)"
        @unknown default: return "unknown (\(s.rawValue))"
        }
    }

    /// Registers the agent job. It doesn't start the agent (RunAtLoad false). Idempotent. Records no identity: only
    /// `reconcile` does, once the agent is seen running, so a registration launchd refuses is retried.
    public static func install() throws {
        if status != .enabled { try service.register() }
    }

    /// Unregisters both jobs; launchd stops the agent.
    public static func uninstall() throws {
        try setStartAtLogin(false)
        if status == .enabled || status == .requiresApproval { try service.unregister() }
        // A record left behind would make reconcile "finish an interrupted upgrade" and register the agent again.
        do { try FileManager.default.removeItem(at: recordURL(plistName)) } catch CocoaError.fileNoSuchFile {}
    }

    /// The user's "start expansion at login" choice. Independent of whether the agent can be started now.
    public static func setStartAtLogin(_ on: Bool) throws {
        if on {
            try install()
            // No record here: reconcile records the login starter once it has seen it start (an old registration can be refused).
            if loginStatus != .enabled { try loginService.register() }
        } else {
            if loginStatus == .enabled || loginStatus == .requiresApproval { try loginService.unregister() }
            // No record = the user doesn't want login start, so reconcile never brings it back.
            do { try FileManager.default.removeItem(at: recordURL(loginPlistName)) } catch CocoaError.fileNoSuchFile {}
        }
    }

    /// Call after `setStartAtLogin(true)`, with whether the agent was running before it. Verifies the new login starter
    /// (reconcile). Registering the starter runs it once (RunAtLoad) and verifying kickstarts it; both start the agent as
    /// a side effect. The user asked for a start at login, not now, so the agent is stopped again unless it was running
    /// before or `keepRunning` (the user started it meanwhile). Restores even when verification fails. Returns whether
    /// it stopped the agent.
    public static func verifyLoginStart(wasRunning: Bool, keepRunning: @Sendable () async -> Bool = { false }) async throws -> Bool {
        try await verifyLoginStart(wasRunning: wasRunning, verify: { try await reconcile() }, isRunning: { isRunning },
                                   keepRunning: keepRunning, stop: { stop() })
    }

    static func verifyLoginStart(wasRunning: Bool, verify: () async throws -> Void, isRunning: () -> Bool,
                                 keepRunning: () async -> Bool, stop: () -> (status: Int32, output: String)) async throws -> Bool {
        var failure: Error?
        do { try await verify() } catch { failure = error }
        var stopped = false
        // shortcut: a starter that is still running (≥ 1 s, e.g. waiting on the registration lock) can start the agent
        // after this check; acceptable for a side effect, revisit if users report it.
        if !wasRunning, isRunning(), !(await keepRunning()) {
            let r = stop()
            if r.status != 0, failure == nil {
                failure = AgentServiceError(message: "Could not stop the agent started to verify login start: \(r.output)")
            }
            stopped = r.status == 0
        }
        if let failure { throw failure }
        return stopped
    }

    // MARK: re-registration after an app update

    /// launchd pins a registered job to the code it was registered with; after Keyloom.app is replaced, the old
    /// registration can make AMFI kill the new agent at spawn. SMAppService.h: re-register (unregister first if the
    /// executable changed) whenever the plist or executable changes. Each job's registered identity (executable CDHash
    /// + plist SHA-256) is recorded after a successful register; a mismatch re-registers that job, once.
    public enum ReconcileResult: Equatable, Sendable {
        case upToDate
        /// Never registered by Keyloom (or turned off by the user): left alone.
        case notRegistered
        /// The user turned the job off in Login Items: left alone, only reported.
        case requiresApproval
        case reregistered
    }

    /// Reconciles the agent job and, only if the user has it on, the login starter. Returns the agent job's result;
    /// `.reregistered` means the agent job was (re-)registered and its new agent verified running. Throws on the first
    /// failure; the record of a failed job stays stale, so the next run retries. `register`: also register a job that
    /// was never registered (a manual start).
    @discardableResult
    public static func reconcile(includeLoginStarter: Bool = true, register: Bool = false,
                                 timeout: Duration = .seconds(10)) async throws -> ReconcileResult {
        guard isInsideAppBundle, isInstalledCopy(Bundle.main.bundlePath) else { return .upToDate }
        let agent = try await reconcile(service, identity: try requireIdentity(plistName), record: recordURL(plistName),
                                        timeout: timeout, register: register, spawnCheck: { await spawnCheck(label) })
        if includeLoginStarter {
            // Kickstarting the starter runs the bundled CLI once, which starts the agent: the user asked for that at login.
            try await reconcile(loginService, identity: try requireIdentity(loginPlistName), record: recordURL(loginPlistName),
                                timeout: timeout, spawnCheck: { await spawnCheck(loginLabel) })
        }
        return agent
    }

    /// Only an installed copy may move the registration: opening a DMG, translocated or build-tree copy of another
    /// version must not re-point the jobs at a bundle that later disappears.
    static func isInstalledCopy(_ path: String) -> Bool {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        return !path.contains("/AppTranslocation/")
            && (path.hasPrefix("/Applications/") || path.hasPrefix(home + "/Applications/"))
    }

    /// Serialises reconciles of one job across processes (the app at launch, the login starter, `keyloom agent …`):
    /// waits up to `lockTimeout` for the job's lock, then reconciles. The other process may have finished the same
    /// upgrade meanwhile; the record is read only after the lock is held, so that second reconcile is a no-op.
    @discardableResult
    static func reconcile(_ job: ServiceJob, identity: String, record: URL, timeout: Duration, register: Bool = false,
                          spawnCheck: (() async -> SpawnCheck)? = nil, throttle: Duration = .seconds(11),
                          lockTimeout: Duration = .seconds(60)) async throws -> ReconcileResult {
        let fd = try await acquireLock(lockURL(record), timeout: lockTimeout)
        defer { close(fd) } // releases the flock; the kernel also releases it if the process dies
        return try await reconcileLocked(job, identity: identity, record: record, timeout: timeout, register: register,
                                         spawnCheck: spawnCheck, throttle: throttle)
    }

    static func lockURL(_ record: URL) -> URL { record.appendingPathExtension("lock") }

    /// Exclusive `flock` (as KeyloomCore's InstanceLock, which this target doesn't link) on a descriptor the caller closes.
    /// Bounded: non-blocking attempts only during this call, ending at the deadline.
    static func acquireLock(_ url: URL, timeout: Duration) async throws -> Int32 {
        try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true,
                                                attributes: [.posixPermissions: 0o700])
        let fd = open(url.path, O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0o600)
        guard fd >= 0 else { throw AgentServiceError(message: "Cannot open \(url.path): \(String(cString: strerror(errno)))") }
        let deadline = ContinuousClock.now + timeout
        while true {
            if flock(fd, LOCK_EX | LOCK_NB) == 0 { return fd }
            guard ContinuousClock.now < deadline, !Task.isCancelled else {
                close(fd)
                throw AgentServiceError(message: "Another Keyloom process is updating the background agent; try again in a minute.")
            }
            try? await Task.sleep(for: .milliseconds(100))
        }
    }

    /// `spawnCheck` starts the job and reports an AMFI kill at spawn. A re-registration can keep
    /// the old build's launch constraint (BTM reuses its stored record); launchd repairs it only on the first spawn
    /// after its 10 s throttle, and a re-registration after that repair works. So: at most one repair cycle.
    static func reconcileLocked(_ job: ServiceJob, identity: String, record: URL, timeout: Duration, register: Bool,
                                spawnCheck: (() async -> SpawnCheck)?, throttle: Duration) async throws -> ReconcileResult {
        let status = job.status
        if status == .requiresApproval { return .requiresApproval }
        // Missing or unreadable record → treated as stale (a pre-reconcile install or an interrupted write).
        let recorded = try? String(contentsOf: record, encoding: .utf8)
        if recorded == identity { return .upToDate }
        // A record with no enabled job is an upgrade interrupted after unregister: finish it. No record, no job: not ours.
        guard status == .enabled || recorded != nil || register else { return .notRegistered }
        try await reregister(job, timeout: timeout)
        if let spawnCheck {
            var check = await spawnCheck()
            if check == .rejected {
                try await Task.sleep(for: throttle)
                _ = await spawnCheck() // the repair spawn; it fails itself (EX_CONFIG) but makes BTM replace the record
                try await Task.sleep(for: .seconds(1)) // margin for BTM's asynchronous invalidation (≈ 20 ms observed)
                try await reregister(job, timeout: timeout)
                check = await spawnCheck()
            }
            switch check {
            case .accepted: break
            case .rejected:
                throw AgentServiceError(message: "macOS refused to start the updated background agent; "
                                        + "run `keyloom agent start` again in a minute or reinstall Keyloom.")
            case .unverified: // record stays stale, so the next launch checks again instead of trusting an unseen start
                throw AgentServiceError(message: "Could not confirm that the background agent started; Keyloom checks again next time.")
            }
        }
        try FileManager.default.createDirectory(at: record.deletingLastPathComponent(), withIntermediateDirectories: true)
        try identity.write(to: record, atomically: true, encoding: .utf8)
        return .reregistered
    }

    /// Unregisters the job if registered (bounded wait for launchd to drop it), then registers it.
    static func reregister(_ job: ServiceJob, timeout: Duration) async throws {
        if job.status == .enabled {
            try await job.unregisterAndWait()
            let deadline = ContinuousClock.now + timeout
            // Bounded: ends at the deadline at the latest, nothing keeps running afterwards.
            while job.status == .enabled {
                guard ContinuousClock.now < deadline else {
                    throw AgentServiceError(message: "The old background agent did not stop within \(timeout); try again or restart the Mac.")
                }
                try await Task.sleep(for: .milliseconds(50))
            }
        }
        do { try job.register() } catch {
            throw AgentServiceError(message: "Could not re-register the background agent after an update: \(error.localizedDescription)")
        }
    }

    public enum SpawnCheck: Equatable, Sendable { case accepted, rejected, unverified }

    /// Kickstarts job `label` and watches its next spawn for up to 3 s. `.rejected`: the system killed it before its
    /// code ran (an exit reason such as OS_REASON_CODESIGNING, an AMFI launch-constraint kill). `.accepted`: it ran
    /// ≥ 1 s or exited by itself (the agent's exit 77 without permission, the login starter's exit 0). `.unverified`:
    /// no spawn of the new registration was seen (kickstart failed, launchctl timed out or its output wasn't understood).
    static func spawnCheck(_ label: String, launchctl: ([String]) -> (status: Int32, output: String) = { launchctl($0) }) async -> SpawnCheck {
        let target = "gui/\(getuid())/\(label)"
        let first = launchctl(["print", target])
        if first.status == launchctlTimedOut { return .unverified }
        let before = spawnState(first.output).runs
        let start = ContinuousClock.now
        var kicked = false
        while ContinuousClock.now - start < .seconds(3) {
            if !kicked { // the job may take a moment to appear
                let k = launchctl(["kickstart", target])
                if k.status == launchctlTimedOut { return .unverified }
                kicked = k.status == 0
            }
            let p = launchctl(["print", target])
            if p.status == launchctlTimedOut { return .unverified }
            let s = spawnState(p.output)
            // Judge only a finished or settled spawn: right after kickstart launchd reports "spawn scheduled",
            // "spawning" or "xpcproxy" (runs already bumped) before AMFI has had its say (R1).
            if kicked, s.runs > before {
                if s.exited { return s.killedBySystem ? .rejected : .accepted }
                if s.running, ContinuousClock.now - start >= .seconds(1) { return .accepted }
            }
            try? await Task.sleep(for: .milliseconds(100))
        }
        // No new spawn seen, e.g. a RunAtLoad job (the login starter) spawned by its registration, killed and briefly
        // dropped by launchd so kickstart failed. Called only right after a (re-)registration, so a spawn on record
        // belongs to the new registration: judge that one.
        let last = launchctl(["print", target])
        if last.status == launchctlTimedOut { return .unverified }
        let s = spawnState(last.output)
        if s.runs > 0, s.exited { return s.killedBySystem ? .rejected : .accepted }
        if s.runs > 0, s.running { return .accepted }
        return .unverified
    }

    /// The fields of `launchctl print` the spawn check needs. Only the job's own lines (one tab deep) count: nested
    /// endpoint and event sections have their own `state =` lines.
    static func spawnState(_ out: String) -> (runs: Int, running: Bool, exited: Bool, killedBySystem: Bool) {
        var runs = 0, running = false, exited = false, killed = false
        for line in out.split(separator: "\n") where line.hasPrefix("\t") && !line.hasPrefix("\t\t") {
            let t = line.dropFirst()
            if t.hasPrefix("runs = ") { runs = Int(t.dropFirst(7)) ?? 0 }
            if t == "state = running" { running = true }
            if t == "state = not running" { exited = true }
            if t.hasPrefix("last exit reason = OS_REASON_") { killed = true }
        }
        return (runs, running, exited, killed)
    }

    static func recordURL(_ plist: String) -> URL { supportDirectory.appendingPathComponent("registered-\(plist)") }

    static func requireIdentity(_ plist: String) throws -> String {
        guard let id = identity(plist) else { throw AgentServiceError(message: "Keyloom.app is incomplete or unsigned (\(plist)).") }
        return id
    }

    /// CDHash of the job's executable + SHA-256 of its plist, in the running Keyloom.app.
    static func identity(_ plist: String) -> String? {
        let contents = Bundle.main.bundleURL.appendingPathComponent("Contents")
        let executable = plist == loginPlistName ? contents.appendingPathComponent("MacOS/keyloom")
                                                 : contents.appendingPathComponent("Library/LoginItems/KeyloomAgent.app")
        guard let plistData = try? Data(contentsOf: contents.appendingPathComponent("Library/LaunchAgents/\(plist)")),
              let cdhash = cdhash(of: executable) else { return nil }
        let hex = { (d: Data) in d.map { String(format: "%02x", $0) }.joined() }
        return "\(hex(cdhash)) \(hex(Data(SHA256.hash(data: plistData))))"
    }

    static func cdhash(of url: URL) -> Data? {
        var code: SecStaticCode?
        var info: CFDictionary?
        guard SecStaticCodeCreateWithPath(url as CFURL, [], &code) == errSecSuccess, let code,
              SecCodeCopySigningInformation(code, SecCSFlags(rawValue: kSecCSSigningInformation), &info) == errSecSuccess
        else { return nil }
        return (info as? [String: Any])?[kSecCodeInfoUnique as String] as? Data
    }

    public static func openLoginItemsSettings() { SMAppService.openSystemSettingsLoginItems() }

    // MARK: launchd control of the registered job

    static var target: String { "gui/\(getuid())/\(label)" }

    /// Whether launchd has the job loaded (registered and enabled), independent of whether it is running.
    public static var isLoaded: Bool { launchctl(["print", target]).status == 0 }
    /// Whether launchd reports the agent job's process running.
    public static var isRunning: Bool { spawnState(launchctl(["print", target]).output).running }

    /// Starts the job if it isn't running (e.g. after a permission grant, since exit 77 isn't restarted). A user start
    /// clears the crash-loop history, so a stopped-after-crashes agent gets a fresh set of attempts.
    @discardableResult public static func start() -> (status: Int32, output: String) {
        clearCrashLoop()
        if !isLoaded, isInsideAppBundle { // manual start doesn't require login start
            do { try install() } catch { return (-1, "could not register the background agent: \(error.localizedDescription)") }
        }
        return launchctl(["kickstart", target])
    }

    /// Kills and restarts the job.
    @discardableResult public static func restart() -> (status: Int32, output: String) {
        clearCrashLoop()
        return launchctl(["kickstart", "-k", target])
    }

    // MARK: crash-loop state (written by the agent, see StartHistory)

    static var supportDirectory: URL {
        FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support/Keyloom")
    }

    /// True if the agent last stopped itself because launchd kept restarting it after crashes.
    public static var stoppedAfterCrashLoop: Bool {
        FileManager.default.fileExists(atPath: supportDirectory.appendingPathComponent("agent-crash-loop").path)
    }

    public static func clearCrashLoop() {
        for name in ["agent-starts", "agent-crash-loop"] {
            try? FileManager.default.removeItem(at: supportDirectory.appendingPathComponent(name))
        }
    }

    /// Graceful stop (SIGTERM → clean exit 0). KeepAlive restarts only crashes, so it stays stopped until it is
    /// started again (or at the next login, if login start is on).
    @discardableResult public static func stop() -> (status: Int32, output: String) { launchctl(["kill", "SIGTERM", target]) }

    /// The status `launchctl` returns when launchctl did not finish in time (it was killed). Callers treat it as failure.
    public static let launchctlTimedOut: Int32 = -2

    static func launchctl(_ args: [String]) -> (status: Int32, output: String) { run("/bin/launchctl", args, timeout: 5) }

    /// Runs a tool with a deadline: a hung tool is killed and reported as `launchctlTimedOut`, so a reconcile can't block forever.
    /// Output is collected by a readability handler (no blocked reader thread, so a grandchild holding the pipe open
    /// leaks nothing) into a locked buffer that is only snapshotted, never read while being written.
    static func run(_ tool: String, _ args: [String], timeout: TimeInterval) -> (status: Int32, output: String) {
        final class Output: @unchecked Sendable {
            private let lock = NSLock()
            private var data = Data()
            func append(_ d: Data) { lock.withLock { data.append(d) } }
            var snapshot: Data { lock.withLock { data } }
        }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: tool)
        p.arguments = args
        let out = Pipe()
        p.standardOutput = out
        p.standardError = out
        let exited = DispatchSemaphore(value: 0)
        p.terminationHandler = { _ in exited.signal() }
        let output = Output(), eof = DispatchSemaphore(value: 0)
        let reader = out.fileHandleForReading
        // Read while it runs so a full pipe can't stall it.
        reader.readabilityHandler = { h in
            let d = h.availableData
            if d.isEmpty { h.readabilityHandler = nil; eof.signal() } else { output.append(d) }
        }
        // Not closed explicitly: an in-flight handler could still be reading it; FileHandle closes it on dealloc.
        defer { reader.readabilityHandler = nil }
        guard (try? p.run()) != nil else { return (-1, "cannot run \(tool)") }
        guard exited.wait(timeout: .now() + timeout) == .success else {
            kill(p.processIdentifier, SIGKILL)
            _ = exited.wait(timeout: .now() + 1)
            return (launchctlTimedOut, "\(URL(fileURLWithPath: tool).lastPathComponent) \(args.first ?? "") timed out after \(Int(timeout)) s")
        }
        _ = eof.wait(timeout: .now() + 1) // EOF follows exit unless a child inherited the pipe
        reader.readabilityHandler = nil
        return (p.terminationStatus, String(decoding: output.snapshot, as: UTF8.self))
    }
}
