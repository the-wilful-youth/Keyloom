/// What the CLI may do while a test-isolation session is active (KeyloomStorage/TestIsolation.isActive): never change the
/// production agent job, login items or the real sync keyring, matching the app (AgentMonitor, SyncCoordinator).
public enum IsolationPolicy {
    /// `keyloom agent <action>`. Isolated: only `status` (read-only) and `stop` (SIGTERM to the production job, no
    /// registration change; the documented teardown recovery step). Anything else, unknown actions included, is refused.
    public static func allowsAgentCommand(_ action: String, isolated: Bool) -> Bool {
        !isolated || action == "status" || action == "stop"
    }

    /// The login starter (`KEYLOOM_LOGIN_START`, run by launchd at login) re-registers and starts the production agent
    /// job, so an isolated session skips it entirely.
    public static func allowsLoginStart(isolated: Bool) -> Bool { !isolated }

    public enum SyncKeyStoreKind: Equatable, Sendable { case file, memory, keychain }

    /// `fileOverride`: the debug-only KEYLOOM_SYNC_KEYSTORE=file: store. It wins even when isolated: it is already a
    /// throwaway non-Keychain store, and unlike memory it survives across the separate CLI processes a test drives.
    public static func syncKeyStore(fileOverride: Bool, isolated: Bool) -> SyncKeyStoreKind {
        fileOverride ? .file : isolated ? .memory : .keychain
    }
}
