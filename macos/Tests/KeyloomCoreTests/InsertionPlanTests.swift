import Testing
@testable import KeyloomCore

// The keystroke plan behind CGEventInsertion (KeyloomAgent/Insertion.swift).

@Test func planCountsEveryStep() {
    let plan = InsertionPlan(deleting: 4, text: "be right back ", cursorLeft: 2)
    #expect(plan.backspaces == 4)
    #expect(plan.chunks == ["be right back "])
    #expect(plan.cursorLeft == 2)
    #expect(plan.eventCount == 2 * (4 + 1 + 2))
}

@Test func planClampsCounts() {
    let plan = InsertionPlan(deleting: -3, text: "ab", cursorLeft: 99)
    #expect(plan.backspaces == 0)
    #expect(plan.cursorLeft == 2) // never past the inserted text
    #expect(InsertionPlan(deleting: 1, text: "ab", cursorLeft: -1).cursorLeft == 0)
    #expect(InsertionPlan(deleting: 1, text: "", cursorLeft: 0).chunks.isEmpty)
}

@Test func planNeverSplitsSurrogatesOrClusters() {
    // 19 ASCII + 😀 (2 units) would straddle the 20-unit boundary; 👩🏽‍💻 is one 7-unit cluster.
    let text = String(repeating: "a", count: 19) + "😀" + String(repeating: "👩🏽‍💻", count: 4) + "é\u{301}"
    let plan = InsertionPlan(deleting: 0, text: text, cursorLeft: 0)
    #expect(plan.chunks.joined() == text)
    #expect(plan.chunks.allSatisfy { $0.utf16.count <= InsertionPlan.maxChunkUTF16 })
    #expect(plan.chunks[0] == String(repeating: "a", count: 19))
    // A split cluster would add characters (e + U+0301 → 2), so equal totals mean no cluster or surrogate was cut.
    #expect(plan.chunks.map(\.count).reduce(0, +) == text.count)
}

@Test func planSendsOversizeClusterWhole() {
    let zalgo = "e" + String(repeating: "\u{301}", count: 30) // one cluster, 31 units
    let plan = InsertionPlan(deleting: 0, text: "x" + zalgo, cursorLeft: 0)
    #expect(plan.chunks == ["x", zalgo])
}

@Test func planKeepsNewlinesAsText() {
    let plan = InsertionPlan(deleting: 0, text: "line 1\nline 2\r\nend", cursorLeft: 0)
    #expect(plan.chunks.joined() == "line 1\nline 2\r\nend")
    #expect(plan.chunks.count == 1) // 18 units: newlines don't force their own event
}

@Test func planBoundsLongestBody() {
    // P1-1: the largest body the editor accepts, 20,000 characters, as the agent would post it.
    let body = String(repeating: "abcdefghij", count: SnippetRules.maxContentLength / 10)
    let plan = InsertionPlan(deleting: 5, text: body, cursorLeft: 0)
    #expect(plan.chunks.count == 1_000)
    #expect(plan.eventCount == 2 * (5 + 1_000))
}
