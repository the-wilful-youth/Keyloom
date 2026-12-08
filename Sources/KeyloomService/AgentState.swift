import Foundation

/// The one agent state model the CLI, the app and AgentService report (P3-2). Two sources map onto it: launchd's job
/// state (`AgentService.state`, `AgentService.start()`) and the agent's own published status (`published(…)`).
public enum AgentState: Equatable, Sendable {
    /// launchd is spawning it, or a start was seen but hadn't settled when the check ended.
    case starting
    /// Running and past launch (≥ 1 s, or it published its own status). The pid is nil when unknown.
    case running(pid: Int32?)
    /// Not running and nothing went wrong: never started, stopped by the user, or exited cleanly.
    case stopped
    /// Exited 77 or published "Input Monitoring denied": it can't run without Input Monitoring.
    case permissionDenied
    /// A start didn't produce a running agent: launchctl failed or timed out, no spawn was seen, or it exited with an error.
    case startupFailed(String)
    /// Killed by the system (code signing, launch constraint), crashed, or stopped itself after repeated crashes.
    case terminated(String)
    /// The registration belongs to another build (identity record stale): re-registration needed (`keyloom agent start`).
    case reconciliationRequired(String)

    public var isRunning: Bool {
        if case .running = self { return true }
        return false
    }

    /// One line for the CLI and logs.
    public var description: String {
        switch self {
        case .starting: return "starting (not confirmed yet; check `keyloom agent status`)"
        case .running(let pid): return pid.map { "running (pid \($0))" } ?? "running"
        case .stopped: return "not running"
        case .permissionDenied:
            return "not running: Input Monitoring is off for KeyloomAgent (System Settings → Privacy & Security → Input Monitoring)"
        case .startupFailed(let detail): return "failed to start: \(detail)"
        case .terminated(let detail): return "terminated: \(detail)"
        case .reconciliationRequired(let detail): return "needs re-registration: \(detail)"
        }
    }

    /// From the agent's published status (`AgentStatus`, Darwin notify state). The caller checks that `pid` is alive (and,
    /// in the app, that it is a signed Keyloom agent) before passing `running`.
    public static func published(running: Bool, pid: Int32, inputMonitoringDenied: Bool, crashLoop: Bool) -> AgentState {
        if running { return .running(pid: pid > 0 ? pid : nil) }
        if inputMonitoringDenied { return .permissionDenied }
        if crashLoop { return .terminated("stopped itself after repeated crashes") }
        return .stopped
    }
}
