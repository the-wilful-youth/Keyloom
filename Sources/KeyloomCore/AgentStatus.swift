import Foundation

/// Agent state broadcast through the Darwin notification `com.keyloom.agent.status` (`notify_set_state`), so the app can
/// show status without polling or connecting. Layout: pid in the high 32 bits, flags in the low bits. State 0 means the
/// agent hasn't published since boot. Informational only: any same-user process can post this name.
public struct AgentStatus: Equatable, Sendable {
    public static let notificationName = "com.keyloom.agent.status"

    public var pid: Int32
    public var running: Bool
    public var paused: Bool
    public var inputMonitoringDenied: Bool
    public var postEventDenied: Bool
    public var crashLoop: Bool
    /// Secure Input was on when the agent last looked (keystroke, click, screen unlock): macOS withholds keys from the
    /// tap, so nothing expands. Flag value 32; publishers older than beta.2 never set it.
    public var secureInputActive: Bool
    /// The last expansion had a line break or control character, was aimed at a terminal and was not typed (TerminalSafety); cleared by the
    /// next expansion that is typed. Flag value 64; publishers older than beta.2 never set it.
    public var multilineBlocked: Bool

    public init(pid: Int32 = 0, running: Bool = false, paused: Bool = false, inputMonitoringDenied: Bool = false,
                postEventDenied: Bool = false, crashLoop: Bool = false, secureInputActive: Bool = false,
                multilineBlocked: Bool = false) {
        self.pid = pid; self.running = running; self.paused = paused
        self.inputMonitoringDenied = inputMonitoringDenied; self.postEventDenied = postEventDenied; self.crashLoop = crashLoop
        self.secureInputActive = secureInputActive; self.multilineBlocked = multilineBlocked
    }

    public init(state: UInt64) {
        let f = state & 0xFFFF_FFFF
        self.init(pid: Int32(truncatingIfNeeded: state >> 32), running: f & 1 != 0, paused: f & 2 != 0,
                  inputMonitoringDenied: f & 4 != 0, postEventDenied: f & 8 != 0, crashLoop: f & 16 != 0,
                  secureInputActive: f & 32 != 0, multilineBlocked: f & 64 != 0)
    }

    public var state: UInt64 {
        var f: UInt64 = 0
        if running { f |= 1 }
        if paused { f |= 2 }
        if inputMonitoringDenied { f |= 4 }
        if postEventDenied { f |= 8 }
        if crashLoop { f |= 16 }
        if secureInputActive { f |= 32 }
        if multilineBlocked { f |= 64 }
        return UInt64(UInt32(bitPattern: pid)) << 32 | f
    }
}

/// The agent's small marker/state files in Application Support (`agent-paused`, `agent-starts`,
/// `input-monitoring-requested`, `agent-crash-loop`). Read bounded and written 0600 from creation; symlinks, FIFOs and
/// oversized files are refused. Same-user writable preferences, not a security control: any process running as the
/// user can create `agent-paused`.
public enum AgentStateFile {
    public static let maxBytes = 4096
    public static let expansionSoundFileName = "agent-expansion-sound"

    /// Contents of a regular file of at most `maxBytes`; nil if missing, a symlink, not a regular file, or too large.
    public static func read(_ url: URL) -> Data? {
        let fd = open(url.path, O_RDONLY | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0, st.st_mode & S_IFMT == S_IFREG, st.st_size <= maxBytes else { return nil }
        var buffer = [UInt8](repeating: 0, count: Int(st.st_size))
        let n = buffer.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress, $0.count) }
        return n < 0 ? nil : Data(buffer[0..<n])
    }

    public static func exists(_ url: URL) -> Bool { read(url) != nil }

    /// Creates or replaces the file's contents with mode 0600. Refuses symlinks and non-regular files.
    @discardableResult
    public static func write(_ url: URL, _ data: Data = Data()) -> Bool {
        let fd = open(url.path, O_WRONLY | O_CREAT | O_NOFOLLOW | O_CLOEXEC | O_NONBLOCK, 0o600)
        guard fd >= 0 else { return false }
        defer { close(fd) }
        var st = stat()
        guard fstat(fd, &st) == 0, st.st_mode & S_IFMT == S_IFREG, fchmod(fd, 0o600) == 0, ftruncate(fd, 0) == 0 else { return false }
        return data.withUnsafeBytes { Darwin.write(fd, $0.baseAddress, $0.count) } == data.count
    }

    public static func remove(_ url: URL) { unlink(url.path) } // removes a symlink itself, never its target
}
