import Foundation
import Testing
@testable import KeyloomCore

private func snip(_ shortcut: String, _ content: String, _ trigger: Trigger = .immediate, name: String = "n",
                  folder: String? = nil, description: String? = nil) -> Snippet {
    Snippet(name: name, shortcut: shortcut, content: content, description: description, folder: folder, trigger: trigger)
}

@Test func filterMatchesAllTermsAcrossFieldsIgnoringCaseAndDiacritics() {
    let s = snip(";sig", "Kind regards,\nAnu", name: "Email signature", folder: "Work", description: "Café footer")
    #expect(SnippetFilter.matches(s, query: ""))
    #expect(SnippetFilter.matches(s, query: "REGARDS"))
    #expect(SnippetFilter.matches(s, query: "cafe"))          // diacritic-insensitive
    #expect(SnippetFilter.matches(s, query: "work sig"))      // every term, any field
    #expect(!SnippetFilter.matches(s, query: "work invoice"))
}

@Test func foldersAreCountedAndSorted() {
    let f = SnippetFilter.folders(in: [snip("/a", "x", folder: "work"), snip("/b", "x", folder: "Personal"),
                                       snip("/c", "x", folder: "work"), snip("/d", "x")])
    #expect(f.map(\.name) == ["Personal", "work"] && f.map(\.count) == [1, 2])
}

@Test func previewUsesTheAgentsMatcherAndChunking() throws {
    let imm = try #require(ExpansionPreview(snip("/kl", "Keyloom expanded this ✓")))
    #expect(imm.typed == "/kl" && imm.backspaces == 3 && imm.inserted == "Keyloom expanded this ✓" && imm.textEvents == 2)
    let del = try #require(ExpansionPreview(snip("brb", "be right back", .delimiter)))
    #expect(del.typed == "brb " && del.backspaces == 4 && del.inserted == "be right back ")
    #expect(ExpansionPreview(snip("a b", "x")) == nil)   // invalid shortcut: no preview
}

@Test func agentStatusRoundTripsThroughNotifyState() {
    let s = AgentStatus(pid: 4242, running: true, paused: true, postEventDenied: true)
    #expect(AgentStatus(state: s.state) == s)
    #expect(AgentStatus(state: 0) == AgentStatus())
    #expect(AgentStatus(state: AgentStatus(pid: 7, crashLoop: true).state).crashLoop)
}
