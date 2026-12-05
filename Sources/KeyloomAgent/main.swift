// KeyloomAgent — background text expansion. Snippets come from the SQLite store and are hot-reloaded on a
// Darwin notification. Links CoreGraphics + Carbon.HIToolbox + libsqlite3 (no AppKit/SwiftUI).
// Idles in CFRunLoopRun with no timers and no open database connection.
import Carbon.HIToolbox
import CoreGraphics
import Darwin
import KeyloomCore
import KeyloomIPC
import KeyloomStorage
import notify
import os

private let log = Logger(subsystem: "com.keyloom.agent", category: "agent")
/// Stamped on every event we post so our own tap ignores it (prevents recursive expansion).
private let selfMarker: Int64 = 0x4B4C_4F4D // "KLOM"

// Main-thread state: the tap callback, expansion and index swaps all run on the main thread, so no locks.
private var engine = KeystrokeEngine() // snippet index + typed characters; reloads swap the index only
/// Set by the app over XPC. Runtime only: a restarted agent starts unpaused.
private var paused = false
private var statusToken: Int32 = 0
private var lastPostGranted = false
private var tap: CFMachPort?
private var uniChars = [UniChar](repeating: 0, count: 8) // reused; no per-keystroke allocation
/// One private-state source for the process lifetime, used only on the main thread (expand runs on the main queue).
/// Suspected cause of a 16 KB VM-region-per-expansion leak when created per call (docs/BENCHMARKS.md §4).
private let eventSource = CGEventSource(stateID: .privateState)

/// Keys that move the caret or commit text: after them the buffer no longer reflects what precedes the caret.
private let resetKeys: Set<Int> = [
    kVK_Return, kVK_ANSI_KeypadEnter, kVK_Tab, kVK_Escape, kVK_ForwardDelete,
    kVK_LeftArrow, kVK_RightArrow, kVK_UpArrow, kVK_DownArrow,
    kVK_Home, kVK_End, kVK_PageUp, kVK_PageDown,
]

private func handleKeyDown(_ event: CGEvent) {
    if event.getIntegerValueField(.eventSourceUserData) == selfMarker { return }
    if paused { return } // nothing is matched or buffered while paused; resume starts from an empty buffer
    // Secure Input (password fields etc.): never track. macOS normally withholds these events anyway.
    if IsSecureEventInputEnabled() { engine.reset(); return }
    // Cmd/Ctrl chords are commands, not text. Option is kept: many layouts type characters with it.
    if !event.flags.intersection([.maskCommand, .maskControl]).isEmpty { engine.reset(); return }
    engine.target(event.getIntegerValueField(.eventTargetUnixProcessID))

    let keyCode = Int(event.getIntegerValueField(.keyboardEventKeycode))
    if keyCode == kVK_Delete { engine.backspace(); return }
    if resetKeys.contains(keyCode) { engine.reset(); return }

    var length = 0
    event.keyboardGetUnicodeString(maxStringLength: uniChars.count, actualStringLength: &length, unicodeString: &uniChars)
    // length 0 = dead key / composition in progress; control chars = not text. Be conservative and reset.
    guard length > 0, !uniChars[0..<length].contains(where: { $0 < 0x20 || $0 == 0x7F }) else { engine.reset(); return }
    if let hit = engine.type(String(utf16CodeUnits: uniChars, count: length)) {
        // Return from the tap callback first; insertion runs on the next main-loop turn.
        DispatchQueue.main.async { expand(deleting: hit.deleteCount, insert: hit.expansion + hit.trailing) }
    }
}

private func post(_ event: CGEvent?) {
    guard let event else { return }
    event.flags = [] // don't inherit modifiers the user is still holding
    event.setIntegerValueField(.eventSourceUserData, value: selfMarker)
    event.post(tap: .cghidEventTap)
}

/// shortcut: synthetic-keystroke insertion only; Phase 3 adds AX and clipboard strategies and focus validation.
private func expand(deleting count: Int, insert text: String) {
    // Checked per match (rare), not per keystroke: a later grant takes effect without a relaunch.
    let postGranted = CGPreflightPostEventAccess()
    if postGranted != lastPostGranted { lastPostGranted = postGranted; publishStatus() }
    guard postGranted else {
        log.notice("match detected; PostEvent unavailable, expansion skipped")
        fputs("KeyloomAgent: match detected; PostEvent unavailable, expansion skipped\n", stderr)
        return
    }
    let source = eventSource
    for _ in 0..<count {
        post(CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_Delete), keyDown: true))
        post(CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_Delete), keyDown: false))
    }
    for chunk in unicodeChunks(text) {
        let units = Array(chunk.utf16)
        for down in [true, false] {
            let e = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
            e?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            post(e)
        }
    }
    log.debug("expansion performed") // never log shortcut or body
}

private let callback: CGEventTapCallBack = { _, type, event, _ in
    switch type {
    case .keyDown:
        handleKeyDown(event)
    case .tapDisabledByTimeout, .tapDisabledByUserInput:
        engine.reset()
        if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
        log.notice("event tap re-enabled after system disabled it")
    default:
        engine.reset() // mouse click: caret may have moved
    }
    return Unmanaged.passUnretained(event) // ignored for listen-only taps
}

// Only CoreGraphics APIs are used, so the gates are the two CG/TCC checks, not AXIsProcessTrusted().
// TCC attributes both to the *responsible* process: this bundle when launched via LaunchServices/launchd,
// otherwise the terminal/IDE that started it.
// shortcut: add an AXIsProcessTrusted() check in Phase 3 when AX insertion (AXUIElement) is introduced.
private func createTap() -> CFMachPort? {
    let mask: CGEventMask = [CGEventType.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown]
        .reduce(0) { $0 | (1 << $1.rawValue) }
    // Listen-only: the callback can never delay or swallow the user's typing. Needs Input Monitoring only.
    return CGEvent.tapCreate(tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
                             eventsOfInterest: mask, callback: callback, userInfo: nil)
}

private func say(_ s: String) { fputs("KeyloomAgent: \(s)\n", stderr) }

private func millis(since start: UInt64) -> Double { Double(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - start) / 1e6 }

/// Opens the store, reads enabled snippets, closes it: no connection is held between reloads.
private func loadIndex() throws -> ShortcutIndex {
    let store = try SnippetStore()
    defer { store.close() }
    return ShortcutIndex(try store.indexEntries())
}

// MARK: hot reload (Darwin notification → serial utility queue → atomic swap on main)

private let reloadQueue = DispatchQueue(label: "com.keyloom.agent.reload", qos: .utility)
private var reloading = false, reloadPending = false
private var generation: UInt32 = 0
private var stateToken: Int32 = 0
private var changeToken: Int32 = 0

/// Database file stamp at the last load attempt. Read and written on `reloadQueue` only (and once before it starts).
private var lastStamp: SnippetStore.FileStamp?

/// Publishes `(generation << 32) | count` for `keyloom status` / `reload --wait`: one handled reload request.
private func publish() {
    generation &+= 1
    notify_set_state(stateToken, UInt64(generation) << 32 | UInt64(UInt32(clamping: engine.index.count)))
    notify_post(ChangeNotification.agentReloaded)
}

/// Swaps in a new index. The typed characters stay (see KeystrokeEngine), so a reload never drops a half-typed shortcut.
private func install(_ new: ShortcutIndex, loadMs: Double) {
    engine.install(new)
    publish()
    if !new.rejected.isEmpty { log.error("index skipped \(new.rejected.count) invalid entries") }
    log.info("index #\(generation) loaded: \(new.count) snippets in \(loadMs, format: .fixed(precision: 1)) ms")
    say(String(format: "index #%u loaded: %d snippet(s) in %.1f ms", generation, new.count, loadMs))
}

/// Coalesced: at most one reload running and one pending, however many notifications arrive.
private func requestReload() {
    if reloading { reloadPending = true; return }
    reloading = true
    reloadQueue.async {
        let start = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
        // Notifications are unauthenticated: skip the read when the file is unchanged, so a flood costs one stat
        // per coalesced batch. The stamp is taken before reading, so a write racing the read triggers another reload.
        let stamp = SnippetStore.fileStamp()
        let result: Result<ShortcutIndex, Error>? = stamp != nil && stamp == lastStamp ? nil : Result { try loadIndex() }
        lastStamp = stamp // also after a failure: an unchanged corrupt file isn't re-read on every notification
        let ms = millis(since: start)
        DispatchQueue.main.async {
            reloading = false
            switch result {
            case nil: publish() // unchanged: nothing read, nothing swapped
            case .success(let new): install(new, loadMs: ms)
            case .failure(let error):
                // Keep serving the last valid index.
                log.error("reload failed, keeping last index: \(String(describing: error), privacy: .public)")
                say("reload failed, keeping last index (\(engine.index.count) snippet(s)): \(error)")
            }
            if reloadPending { reloadPending = false; requestReload() }
        }
    }
}

// MARK: status broadcast and app commands

/// Publishes the agent's state for the app (`AgentStatus`, Darwin notify state + post). Called on changes only.
private func publishStatus(_ status: AgentStatus? = nil) {
    let s = status ?? AgentStatus(pid: getpid(), running: true, paused: paused, postEventDenied: !lastPostGranted)
    notify_set_state(statusToken, s.state)
    notify_post(AgentStatus.notificationName)
}

private func setPaused(_ value: Bool) {
    guard value != paused else { return }
    paused = value
    engine.reset()
    log.info("expansion \(value ? "paused" : "resumed")")
    publishStatus()
}

/// XPC endpoint for Keyloom.app. Accepts only peers matching the enclosing app's designated requirement, at most
/// `AgentIPC.maxConnections` at a time. Every method is O(1) and hops to the main thread, where agent state lives.
private final class AppCommandService: NSObject, NSXPCListenerDelegate, AgentXPC {
    private let lock = NSLock()
    private var active = 0

    func listener(_ listener: NSXPCListener, shouldAcceptNewConnection connection: NSXPCConnection) -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard active < AgentIPC.maxConnections else { return false }
        active += 1
        connection.exportedInterface = AgentIPC.interface()
        connection.exportedObject = self
        connection.invalidationHandler = { [weak self] in
            guard let self else { return }
            self.lock.lock(); self.active -= 1; self.lock.unlock()
        }
        connection.resume()
        return true
    }

    func status(reply: @escaping (Int, Int, Bool, Bool, Bool) -> Void) {
        DispatchQueue.main.async {
            reply(engine.index.count, Int(generation), CGPreflightListenEventAccess(), CGPreflightPostEventAccess(), paused)
        }
    }

    func setPaused(_ value: Bool, reply: @escaping (Bool) -> Void) {
        DispatchQueue.main.async { KeyloomAgent.setPaused(value); reply(paused) }
    }

    func requestPostEventAccess(reply: @escaping (Bool) -> Void) {
        DispatchQueue.main.async {
            let granted = CGRequestPostEventAccess() // explicit user action in onboarding; registers/prompts once
            lastPostGranted = CGPreflightPostEventAccess()
            publishStatus()
            reply(granted)
        }
    }
}

private var commandListener: NSXPCListener?
private let commandService = AppCommandService()

/// Process start time, for the cold-start measurement.
private func processStartNs() -> UInt64? {
    var info = kinfo_proc(), size = MemoryLayout<kinfo_proc>.stride
    var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
    guard sysctl(&mib, 4, &info, &size, nil, 0) == 0 else { return nil }
    let t = info.kp_proc.p_un.__p_starttime
    return UInt64(t.tv_sec) * 1_000_000_000 + UInt64(t.tv_usec) * 1000
}

// `--diagnose`: read-only report (no permission prompts, no run loop). Listening and posting are checked separately.
if CommandLine.arguments.contains("--diagnose") {
    let listen = CGPreflightListenEventAccess()
    say("[listen] Input Monitoring preflight=\(listen)")
    let probe = createTap()
    say("[listen] listen-only event tap created=\(probe != nil)")
    if let probe { CFMachPortInvalidate(probe) }
    say("[post] PostEvent preflight=\(CGPreflightPostEventAccess())")
    do { say("[store] \(SnippetStore.defaultURL().path): \(try loadIndex().count) enabled snippet(s)") } catch { say("[store] \(error)") }
    exit(probe != nil ? 0 : 77)
}

// Single instance, before anything that can prompt or tap: two agents would expand every shortcut twice. The lock lives
// next to the user's real data even when KEYLOOM_DB points elsewhere, so a benchmark agent and the login agent exclude
// each other too. Exit 0: launchd's KeepAlive restarts only crashes, so a duplicate isn't relaunched.
private let lockURL = FileManager.default.homeDirectoryForCurrentUser
    .appendingPathComponent("Library/Application Support/Keyloom/agent.lock")
guard let instanceLock = InstanceLock.acquire(at: lockURL) else {
    say("another KeyloomAgent is already running; exiting.")
    exit(0)
}
notify_register_check(AgentStatus.notificationName, &statusToken)

// KEYLOOM_NO_TAP is a compile-time test flag (never set in release builds): it skips permissions and the tap so the
// storage/reload path can be exercised without TCC grants.
#if !KEYLOOM_NO_TAP
// Listening is mandatory: without it the agent can do nothing, so exit 77. launchd does not restart it (KeepAlive =
// crashes only), so there is no restart loop; launching Keyloom.app or `keyloom agent start` after the grant starts it.
// The system prompt (which also lists the agent in System Settings) is requested once per user, never again: a user
// who denied it is guided by Keyloom.app's onboarding instead of being prompted on every start.
if !CGPreflightListenEventAccess() {
    let asked = lockURL.deletingLastPathComponent().appendingPathComponent("input-monitoring-requested")
    if !FileManager.default.fileExists(atPath: asked.path) {
        FileManager.default.createFile(atPath: asked.path, contents: Data(), attributes: [.posixPermissions: 0o600])
        _ = CGRequestListenEventAccess()
    }
}
guard CGPreflightListenEventAccess() else {
    log.error("Input Monitoring not granted")
    say("Input Monitoring not granted. Enable KeyloomAgent in System Settings → Privacy & Security, then relaunch.")
    publishStatus(AgentStatus(inputMonitoringDenied: true))
    exit(77) // EX_NOPERM
}
// Posting is optional: degraded mode keeps matching but skips insertion until PostEvent is granted. It is never requested
// automatically; onboarding asks for it on an explicit click (AgentXPC.requestPostEventAccess).
lastPostGranted = CGPreflightPostEventAccess()
if !lastPostGranted {
    log.error("PostEvent not granted; running degraded (no insertion)")
    say("PostEvent not granted; running degraded: shortcuts are detected but not expanded.")
}

#endif

// Bounded crash-loop guard, for launchd starts only, after the permission gate (so exit-77 starts, including on-demand
// XPC launches while ungranted, don't count) (launchd sets XPC_SERVICE_NAME to the job label). launchd restarts
// this job only after crashes, so StartHistory.limit starts within StartHistory.window mean a crash loop: exit 0 and
// stay stopped (clean exits aren't restarted) until the user starts it, which clears the history. One small file
// write per launchd start; nothing runs while idle.
if ProcessInfo.processInfo.environment["XPC_SERVICE_NAME"] == "com.keyloom.agent" {
    let dir = lockURL.deletingLastPathComponent()
    let historyFile = dir.appendingPathComponent("agent-starts"), marker = dir.appendingPathComponent("agent-crash-loop")
    let previous = (try? String(contentsOf: historyFile, encoding: .utf8)).map(StartHistory.parse) ?? []
    let (history, crashLoop) = StartHistory.record(previous, now: Date().timeIntervalSince1970)
    FileManager.default.createFile(atPath: historyFile.path, contents: Data(StartHistory.format(history).utf8),
                                   attributes: [.posixPermissions: 0o600])
    if crashLoop {
        FileManager.default.createFile(atPath: marker.path, contents: Data(), attributes: [.posixPermissions: 0o600])
        log.error("crash loop: \(StartHistory.limit) launchd starts within \(Int(StartHistory.window)) s; staying stopped")
        say("crash loop detected; staying stopped until started again (Keyloom.app or `keyloom agent start`).")
        publishStatus(AgentStatus(crashLoop: true))
        exit(0)
    }
    try? FileManager.default.removeItem(at: marker)
}

// Initial load is synchronous so the agent expands as soon as the tap is live. A failure leaves an empty index;
// a later `keyloom reload` (after `keyloom doctor --repair`, say) recovers without a restart.
let loadStart = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
notify_register_check(ChangeNotification.agentReloaded, &stateToken)
lastStamp = SnippetStore.fileStamp() // before any reload is queued
do { install(try loadIndex(), loadMs: millis(since: loadStart)) } catch {
    log.error("initial load failed: \(String(describing: error), privacy: .public)")
    say("initial snippet load failed, starting with no snippets: \(error)")
}
notify_register_dispatch(ChangeNotification.snippetsChanged, &changeToken, DispatchQueue.main) { _ in requestReload() }

// Graceful shutdown (launchd stop, `keyloom agent stop`, logout, Ctrl-C): stop listening and exit 0. Dispatch signal
// sources run on the main queue between events, so no expansion is cut off half-posted. No timers involved.
private var signalSources: [DispatchSourceSignal] = []
for sig in [SIGTERM, SIGINT, SIGHUP] {
    signal(sig, SIG_IGN) // the dispatch source receives it instead of the default handler
    let source = DispatchSource.makeSignalSource(signal: sig, queue: .main)
    source.setEventHandler {
        if let tap { CGEvent.tapEnable(tap: tap, enable: false); CFMachPortInvalidate(tap) }
        notify_cancel(changeToken)
        commandListener?.invalidate()
        publishStatus(AgentStatus()) // not running
        log.info("shutting down on signal \(sig)")
        say("shutting down (signal \(sig))")
        exit(0)
    }
    source.resume()
    signalSources.append(source)
}

#if !KEYLOOM_NO_TAP
guard let created = createTap() else {
    log.error("CGEvent.tapCreate failed")
    say("could not create event tap.")
    exit(1)
}
tap = created
CFRunLoopAddSource(CFRunLoopGetMain(), CFMachPortCreateRunLoopSource(nil, created, 0), .commonModes)
CGEvent.tapEnable(tap: created, enable: true)
#endif
// App commands over XPC: only for the launchd job (the Mach service exists only there) embedded in Keyloom.app.
if ProcessInfo.processInfo.environment["XPC_SERVICE_NAME"] == "com.keyloom.agent",
   let app = AgentIPC.enclosingApp(ofAgent: Bundle.main.bundleURL),
   let requirement = AgentIPC.designatedRequirement(of: app) {
    let listener = NSXPCListener(machServiceName: AgentIPC.machServiceName)
    listener.setConnectionCodeSigningRequirement(requirement)
    listener.delegate = commandService
    listener.resume()
    commandListener = listener
}
publishStatus()
log.info("agent running, \(engine.index.count) snippet(s)")
if let started = processStartNs() {
    let wall = Date().timeIntervalSince1970 * 1e9
    say(String(format: "event tap created and enabled (cold start %.1f ms after exec)", (wall - Double(started)) / 1e6))
} else {
    say("event tap created and enabled")
}
CFRunLoopRun()
