import Foundation
import Security
import Testing
import KeyloomIPC

/// S-12: the agent's peer requirement must be a valid code requirement and must pin a signer, not just "whatever encloses
/// me". Uses a system app as a stand-in signed "agent" (tests cannot build a signed agent bundle).
@Test func peerRequirementPinsTheSignerAndParses() throws {
    let runner = URL(fileURLWithPath: "/System/Applications/TextEdit.app") // any certificate-signed bundle (read only)
    let text = try #require(AgentIPC.appPeerRequirement(agent: runner, app: runner))
    #expect(text.contains("identifier \"com.keyloom.app\"") || text.contains("cdhash"))
    var req: SecRequirement?
    #expect(SecRequirementCreateWithString(text as CFString, [], &req) == errSecSuccess)
}
