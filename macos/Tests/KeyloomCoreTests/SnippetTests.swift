import Foundation
import Testing
@testable import KeyloomCore

private func typed(_ s: String) -> TypingBuffer {
    var b = TypingBuffer(capacity: 66)
    for c in s { b.append(c) }
    return b
}

@Test func delimiterTriggerNeedsDelimiterAndBoundary() {
    let idx = ShortcutIndex([.init(shortcut: "brb", expansion: "be right back", trigger: .delimiter)])
    #expect(idx.match(typed("brb")) == nil)                       // no delimiter yet
    let m = idx.match(typed("ok brb "))
    #expect(m == .init(shortcut: "brb", expansion: "be right back", deleteCount: 4, trailing: " "))
    #expect(idx.match(typed("brb,"))?.trailing == ",")            // punctuation delimits; start of buffer is a boundary
    #expect(idx.match(typed("xbrb ")) == nil)                     // inside a word
    #expect(idx.match(typed("brbx ")) == nil)
}

@Test func immediateWinsOverDelimiterOnSameKeystroke() {
    let idx = ShortcutIndex([.init(shortcut: "x.", expansion: "imm"), .init(shortcut: "x", expansion: "del", trigger: .delimiter)])
    #expect(idx.match(typed("x."))?.expansion == "imm")
}

@Test func multilineAndEmojiBodiesAreKeptVerbatim() {
    let body = "Line 1\nLine 2\n\tindented 👩🏽‍💻"
    let idx = ShortcutIndex([";sig": body])
    #expect(idx.match(typed(";sig"))?.expansion == body)
    #expect(unicodeChunks(body).joined() == body)
}

@Test func duplicateIndexEntriesAreRejectedDeterministically() {
    let idx = ShortcutIndex([.init(shortcut: "/a", expansion: "first"), .init(shortcut: "/a", expansion: "second", trigger: .delimiter)])
    #expect(idx.count == 1)
    #expect(idx.rejected == ["/a"])
    #expect(idx.match(typed("/a"))?.expansion == "first")
}

@Test func validationLimits() throws {
    let ok = Snippet(name: "n", shortcut: "/ok", content: "c")
    try SnippetRules.validate(ok)
    var s = ok; s.content = ""
    #expect(throws: ValidationError.self) { try SnippetRules.validate(s) }
    s = ok; s.content = String(repeating: "x", count: SnippetRules.maxContentLength + 1)
    #expect(throws: ValidationError.self) { try SnippetRules.validate(s) }
    s = ok; s.shortcut = "has space"
    #expect(throws: ValidationError.self) { try SnippetRules.validate(s) }
    s = ok; s.name = "  "
    #expect(throws: ValidationError.self) { try SnippetRules.validate(s) }
    s = ok; s.content = String(repeating: "é", count: SnippetRules.maxContentLength)  // limit counts characters, not bytes
    try SnippetRules.validate(s)
}

@Test func conflictDetection() {
    let c = SnippetRules.conflicts(in: [("/email", .immediate), ("/e", .immediate), ("mail", .immediate), ("/em", .delimiter)])
    // "/e" fires mid "/email" (and mid "/em"); "mail" is a suffix of "/email" so longest-wins resolves it.
    #expect(c.contains { $0.shortcut == "/e" && $0.other == "/email" })
    #expect(!c.contains { $0.shortcut == "mail" })
    #expect(!c.contains { $0.shortcut == "/em" })                 // delimiter shortcuts never fire mid-word
    // an immediate suffix of a delimiter shortcut fires before the delimiter arrives, so the delimiter one is unreachable
    let d = SnippetRules.conflicts(in: [("brb", .delimiter), ("rb", .immediate), ("b", .delimiter)])
    #expect(d.map(\.shortcut) == ["rb"] && d[0].other == "brb")
    #expect(SnippetRules.conflicts(in: [("/a", .immediate), ("/a", .delimiter)]).map(\.reason) == ["duplicate shortcut"])
    // focus limits the report to conflicts involving the shortcuts being written
    #expect(SnippetRules.conflicts(in: [("/email", .immediate), ("/e", .immediate), ("/x", .immediate)], focus: ["/x"]).isEmpty)
}

@Test func archiveRoundTripAndLenientDecode() throws {
    let s = Snippet(name: "Sig", shortcut: ";sig", content: "a\nb ☕️", folder: "Work", trigger: .delimiter)
    let back = try SnippetArchive.decode(SnippetArchive(snippets: [s]).encode()).snippets[0]
    #expect(back.id == s.id && back.content == s.content && back.trigger == .delimiter && back.folder == "Work")
    let minimal = try SnippetArchive.decode(Data(#"{"format":"keyloom","version":1,"snippets":[{"shortcut":"/m","content":"x"}]}"#.utf8))
    #expect(minimal.snippets[0].name == "/m" && minimal.snippets[0].enabled && minimal.snippets[0].revision == 1)
    #expect(throws: ValidationError.self) { try SnippetArchive.decode(Data(#"{"format":"other","version":1,"snippets":[]}"#.utf8)) }
    #expect(throws: ValidationError.self) { try SnippetArchive.decode(Data(#"{"format":"keyloom","version":99,"snippets":[]}"#.utf8)) }
    #expect(throws: ValidationError.self) { try SnippetArchive.decode(Data("not json".utf8)) }
}

@Test func archiveV2CarriesVariablesCountersAndMetadataAndStillReadsV1() throws {
    let a = SnippetArchive(snippets: [Snippet(name: "A", shortcut: "/a", content: "x")], folders: ["Work"], variables: ["name": "Anu"],
                           counters: ["invoice": 7], metadata: .init(exportedAt: Date(timeIntervalSince1970: 1_700_000_000), selective: true))
    #expect(a.version == 2 && SnippetArchive.currentVersion == 2)
    let back = try SnippetArchive.decode(a.encode())
    #expect(back.variables == ["name": "Anu"] && back.counters == ["invoice": 7] && back.folders == ["Work"])
    #expect(back.metadata == .init(exportedAt: Date(timeIntervalSince1970: 1_700_000_000), generator: "Keyloom", selective: true))
    let v1 = try SnippetArchive.decode(Data(#"{"format":"keyloom","version":1,"snippets":[{"shortcut":"/m","content":"x"}],"folders":["F"]}"#.utf8))
    #expect(v1.version == 1 && v1.variables == nil && v1.counters == nil && v1.metadata == nil && v1.folders == ["F"])
    #expect(SnippetArchive(snippets: []).variables == nil)                       // old initializer still works
    #expect(throws: ValidationError.self) { try SnippetArchive.decode(Data(#"{"format":"keyloom","version":3,"snippets":[]}"#.utf8)) }
    #expect(throws: ValidationError.self) { try SnippetArchive.decode(Data(#"{"format":"keyloom","version":0,"snippets":[]}"#.utf8)) }
}

@Test func validationCapsUTF16UnitsAsWellAsCharacters() {
    let flood = "a" + String(repeating: "\u{0301}", count: SnippetRules.maxContentUTF16)   // one grapheme cluster
    #expect(throws: ValidationError.self) { try SnippetRules.validate(Snippet(name: "n", shortcut: "/z", content: flood)) }
    #expect(throws: ValidationError.self) {
        try SnippetRules.validate(Snippet(name: "n" + String(repeating: "\u{0301}", count: SnippetRules.maxNameUTF16), shortcut: "/z", content: "x"))
    }
    #expect(SnippetRules.folderNameProblem("f" + String(repeating: "\u{0301}", count: SnippetRules.maxFolderUTF16)) != nil)
    #expect((try? SnippetRules.validate(Snippet(name: "n", shortcut: "/z", content: String(repeating: "é", count: SnippetRules.maxContentLength)))) != nil)
}
