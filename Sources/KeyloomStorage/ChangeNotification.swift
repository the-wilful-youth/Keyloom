import notify

/// Darwin notifications between the CLI and the agent. They carry no data and aren't authenticated: a spoofed
/// "changed" only makes the agent re-read the owner-only database; the published state is informational.
public enum ChangeNotification {
    /// Posted by writers after a successful commit.
    public static let snippetsChanged = "com.keyloom.snippets.changed"
    /// Posted by the agent after it swaps in a new index; its state is `(generation << 32) | snippetCount`.
    public static let agentReloaded = "com.keyloom.agent.reloaded"

    public static func post(_ name: String = snippetsChanged) { notify_post(name) }

    /// Reads the agent's last published state, or nil if it never published one (state 0).
    public static func agentState() -> (generation: UInt32, count: UInt32)? {
        var token: Int32 = 0
        guard notify_register_check(agentReloaded, &token) == NOTIFY_STATUS_OK else { return nil }
        defer { notify_cancel(token) }
        var state: UInt64 = 0
        guard notify_get_state(token, &state) == NOTIFY_STATUS_OK, state != 0 else { return nil }
        return (UInt32(truncatingIfNeeded: state >> 32), UInt32(truncatingIfNeeded: state))
    }
}
