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

    public init(pid: Int32 = 0, running: Bool = false, paused: Bool = false, inputMonitoringDenied: Bool = false,
                postEventDenied: Bool = false, crashLoop: Bool = false) {
        self.pid = pid; self.running = running; self.paused = paused
        self.inputMonitoringDenied = inputMonitoringDenied; self.postEventDenied = postEventDenied; self.crashLoop = crashLoop
    }

    public init(state: UInt64) {
        let f = state & 0xFFFF_FFFF
        self.init(pid: Int32(truncatingIfNeeded: state >> 32), running: f & 1 != 0, paused: f & 2 != 0,
                  inputMonitoringDenied: f & 4 != 0, postEventDenied: f & 8 != 0, crashLoop: f & 16 != 0)
    }

    public var state: UInt64 {
        var f: UInt64 = 0
        if running { f |= 1 }
        if paused { f |= 2 }
        if inputMonitoringDenied { f |= 4 }
        if postEventDenied { f |= 8 }
        if crashLoop { f |= 16 }
        return UInt64(UInt32(bitPattern: pid)) << 32 | f
    }
}
