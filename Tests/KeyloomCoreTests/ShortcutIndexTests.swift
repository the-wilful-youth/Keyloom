import Testing
@testable import KeyloomCore

private func typed(_ s: String, capacity: Int = 64) -> TypingBuffer {
    var b = TypingBuffer(capacity: capacity)
    for c in s { b.append(c) }
    return b
}

@Test func matchesSuffix() {
    let idx = ShortcutIndex(["/sig": "Regards"])
    #expect(idx.match(typed("hello /sig"))?.expansion == "Regards")
    #expect(idx.match(typed("hello /si")) == nil)
}

@Test func longestShortcutWins() {
    let idx = ShortcutIndex(["/e": "short", "/email": "long"])
    #expect(idx.match(typed("x/email"))?.shortcut == "/email")
}

@Test func backspaceEditsBuffer() {
    let idx = ShortcutIndex(["/sig": "Regards"])
    var b = typed("/six")
    b.deleteLast()
    b.append("g")
    #expect(idx.match(b) != nil)
}

@Test func bufferIsBounded() {
    var b = TypingBuffer(capacity: 4)
    for c in "abcdefgh" { b.append(c) }
    #expect(b.count == 4)
    #expect(ShortcutIndex(["efgh": "ok"]).match(b) != nil)
    #expect(TypingBuffer(capacity: 10_000).capacity == ShortcutIndex.maxShortcutLength + 2)
}

@Test func rejectsInvalidShortcuts() {
    let idx = ShortcutIndex(["": "x", "a\nb": "x", "a b": "x", String(repeating: "a", count: 65): "x", "/ok": "y"])
    #expect(idx.count == 1)
    #expect(idx.rejected.count == 4)
}

/// A row that bypassed write validation must not be typed unbounded (S-02) or erase the shortcut for nothing.
@Test func rejectsEmptyAndOverlongBodies() {
    let idx = ShortcutIndex(["/empty": "", "/long": String(repeating: "a", count: SnippetRules.maxContentLength + 1),
                             "/marks": "e" + String(repeating: "\u{301}", count: SnippetRules.maxContentUTF16),
                             "/max": String(repeating: "a", count: SnippetRules.maxContentLength)])
    #expect(idx.count == 1)
    #expect(Set(idx.rejected) == ["/empty", "/long", "/marks"])
    #expect(idx.match(typed("/max"))?.shortcut == "/max")
    #expect(idx.match(typed("/long")) == nil)
}

@Test func unicodeShortcutsAndBodies() {
    let idx = ShortcutIndex([";café": "☕️ 👩‍💻"])
    #expect(idx.match(typed("x;café"))?.expansion == "☕️ 👩‍💻")
}

@Test func chunksNeverSplitGraphemes() {
    let text = String(repeating: "👩‍👩‍👧‍👦", count: 5) + "abc"  // family emoji = 11 UTF-16 units
    let chunks = unicodeChunks(text)
    #expect(chunks.joined() == text)
    #expect(chunks.allSatisfy { $0.utf16.count <= 20 || $0.count == 1 })
}

@Test func matchingScalesTo100kSnippets() {
    var map: [String: String] = [:]
    for i in 0..<100_000 { map["/s\(i)"] = "body \(i)" }
    let idx = ShortcutIndex(map)
    let buf = typed("hello /s99999")
    let clock = ContinuousClock()
    let runs = 10_000
    let elapsed = clock.measure { for _ in 0..<runs { _ = idx.match(buf) } }
    #expect(idx.match(buf)?.expansion == "body 99999")
    // Generous CI bound; the real p95 numbers come from Benchmarks, not this assert.
    #expect(elapsed / runs < .microseconds(100))
}
