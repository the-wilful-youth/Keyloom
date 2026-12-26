//! What the CLI may do while a test-isolation session (`KEYLOOM_HOME`) is active: never change the production agent
//! service, the login autostart entry or the real sync keyring. Port of `IsolationPolicy.swift`.

/// `keyloom agent <action>`. Isolated: only `status` (read-only) and `stop` (the documented teardown recovery step).
/// Anything else, unknown actions included, is refused.
pub fn allows_agent_command(action: &str, isolated: bool) -> bool {
    !isolated || action == "status" || action == "stop"
}

/// The login starter re-registers and starts the production agent, so an isolated session skips it entirely.
pub fn allows_login_start(isolated: bool) -> bool {
    !isolated
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SyncKeyStoreKind {
    File,
    Memory,
    /// The Secret Service (macOS: the Keychain).
    SecretService,
}

/// `file_override`: the debug-only `KEYLOOM_SYNC_KEYSTORE=file:` store. It wins even when isolated: it is already a
/// throwaway store, and unlike memory it survives across the separate CLI processes a test drives.
pub fn sync_key_store(file_override: bool, isolated: bool) -> SyncKeyStoreKind {
    if file_override {
        SyncKeyStoreKind::File
    } else if isolated {
        SyncKeyStoreKind::Memory
    } else {
        SyncKeyStoreKind::SecretService
    }
}
