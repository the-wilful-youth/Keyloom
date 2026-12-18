import KeyloomCore
import Testing

/// Under test isolation the CLI changed the production agent job/login items and overwrote or deleted the real sync
/// keyring in the Keychain. The policy keeps both production-only.
@Suite struct IsolationPolicyTests {
    static let actions = ["status", "start", "stop", "restart", "enable", "disable", "uninstall"]

    @Test func isolatedAllowsOnlyStatusAndStop() {
        for action in Self.actions {
            #expect(IsolationPolicy.allowsAgentCommand(action, isolated: true) == ["status", "stop"].contains(action), "\(action)")
        }
    }

    @Test func notIsolatedAllowsEverything() {
        for action in Self.actions + ["bogus", ""] { #expect(IsolationPolicy.allowsAgentCommand(action, isolated: false)) }
    }

    @Test func isolatedRefusesUnknownActions() {
        for action in ["bogus", "", "STATUS", "status ", "stop\n"] {
            #expect(!IsolationPolicy.allowsAgentCommand(action, isolated: true), "\(action)")
        }
    }

    @Test func isolatedNeverUsesTheKeychain() {
        #expect(IsolationPolicy.syncKeyStore(fileOverride: false, isolated: true) == .memory)
        #expect(IsolationPolicy.syncKeyStore(fileOverride: true, isolated: true) == .file)
        #expect(IsolationPolicy.syncKeyStore(fileOverride: true, isolated: false) == .file)
        #expect(IsolationPolicy.syncKeyStore(fileOverride: false, isolated: false) == .keychain)
    }

    @Test func loginStartIsSkippedOnlyWhenIsolated() {
        #expect(!IsolationPolicy.allowsLoginStart(isolated: true))
        #expect(IsolationPolicy.allowsLoginStart(isolated: false))
    }
}
