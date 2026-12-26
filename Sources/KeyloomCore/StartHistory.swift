import Foundation

/// Bounded crash-loop guard for the launchd agent. launchd restarts the agent only after a crash (KeepAlive =
/// {Crashed}), so several launchd starts close together mean it keeps crashing. After `limit` starts within
/// `window` seconds the agent exits cleanly instead of running, and launchd (which doesn't restart clean exits)
/// leaves it stopped until the user starts it again. Evaluated once per start: no timers, no polling.
public enum StartHistory {
    public static let window: Double = 120
    public static let limit = 5

    /// Adds `now` to the history (seconds since 1970) and reports whether this start is the `limit`-th in `window`.
    /// Entries outside the window, or in the future (clock changes), are dropped; at most `limit` entries are kept.
    public static func record(_ history: [Double], now: Double) -> (history: [Double], crashLoop: Bool) {
        let recent = history.filter { $0 <= now && now - $0 < window } + [now]
        return (Array(recent.suffix(limit)), recent.count >= limit)
    }

    public static func parse(_ text: String) -> [Double] {
        text.split(whereSeparator: \.isNewline).compactMap { Double($0) }
    }

    public static func format(_ history: [Double]) -> String {
        history.map { String(format: "%.3f", $0) }.joined(separator: "\n") + "\n"
    }
}
