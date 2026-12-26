import Testing
@testable import KeyloomCore

// Reload-during-typing behaviour (docs/development/architecture.md §5, "Snippets edited"). `install` stands for a successful reload;
// a failed reload calls nothing, so the engine is untouched.

private func idx(_ e: [(String, String, Trigger)]) -> ShortcutIndex {
    ShortcutIndex(e.map { ShortcutIndex.Entry(shortcut: $0.0, expansion: $0.1, trigger: $0.2) })
}
private let base = idx([("/kl", "Keyloom", .immediate), ("brb", "be right back", .delimiter), ("/other", "x", .immediate)])
private let unrelatedChange = idx([("/kl", "Keyloom", .immediate), ("brb", "be right back", .delimiter),
                                   ("/other", "edited", .immediate), ("/new", "added", .immediate)])

private func typeEach(_ e: inout KeystrokeEngine, _ s: String) -> ShortcutIndex.Match? {
    var last: ShortcutIndex.Match?
    for ch in s { last = e.type(String(ch)) }
    return last
}

@Test func reloadHalfwayThroughShortcutKeepsTypedPrefix() {
    var e = KeystrokeEngine(index: base)
    #expect(typeEach(&e, "/k") == nil)
    e.install(unrelatedChange)
    #expect(e.type("l")?.expansion == "Keyloom")
    #expect(e.typedCount == 0) // an expansion clears the buffer
}

@Test func multipleReloadsDuringOneShortcut() {
    var e = KeystrokeEngine(index: base)
    _ = e.type("/"); e.install(unrelatedChange); e.install(base)
    _ = e.type("k"); e.install(unrelatedChange); e.install(unrelatedChange)
    #expect(e.type("l")?.expansion == "Keyloom")
}

@Test func reloadImmediatelyBeforeDelimiter() {
    var e = KeystrokeEngine(index: base)
    _ = typeEach(&e, " brb")
    e.install(unrelatedChange)
    let m = e.type(" ")
    #expect(m?.expansion == "be right back" && m?.deleteCount == 4 && m?.trailing == " ")
}

@Test func editedBodyOfTheShortcutBeingTypedIsUsed() {
    var e = KeystrokeEngine(index: base)
    _ = typeEach(&e, "/k")
    e.install(idx([("/kl", "NEW BODY", .immediate)]))
    #expect(e.type("l")?.expansion == "NEW BODY") // the index current at the completing keystroke wins
}

@Test func deletedOrDisabledShortcutBeingTypedDoesNotExpand() {
    var e = KeystrokeEngine(index: base)
    _ = typeEach(&e, "/k")
    e.install(idx([("brb", "be right back", .delimiter)])) // /kl deleted or disabled (both leave the index)
    #expect(e.type("l") == nil)
    #expect(typeEach(&e, " brb ")?.expansion == "be right back") // other snippets keep working
}

@Test func renamedShortcutMatchesOnlyUnderItsNewName() {
    var e = KeystrokeEngine(index: base)
    _ = typeEach(&e, "/k")
    e.install(idx([("/kx", "Keyloom", .immediate)])) // /kl renamed to /kx mid-typing
    #expect(e.type("l") == nil)
    var f = KeystrokeEngine(index: base)
    _ = typeEach(&f, "/k")
    f.install(idx([("/kx", "Keyloom", .immediate)]))
    #expect(f.type("x")?.shortcut == "/kx") // the typed prefix counts toward the new name
}

@Test func failedReloadKeepsIndexAndTypedState() {
    var e = KeystrokeEngine(index: base)
    _ = typeEach(&e, "/k")
    // a failed reload never calls install: same index, same buffer
    #expect(e.index.count == base.count && e.typedCount == 2)
    #expect(e.type("l")?.expansion == "Keyloom")
}

@Test func appSwitchDuringReloadStillResets() {
    var e = KeystrokeEngine(index: base)
    e.target(100); _ = typeEach(&e, "/k")
    e.install(unrelatedChange)
    e.target(200) // the next keystroke goes to another process
    #expect(e.type("l") == nil)
    var same = KeystrokeEngine(index: base)
    same.target(100); _ = typeEach(&same, "/k"); same.install(unrelatedChange); same.target(100)
    #expect(same.type("l") != nil)
}

@Test func cursorMovementAndBackspaceStillWorkAcrossReload() {
    var e = KeystrokeEngine(index: base)
    _ = typeEach(&e, "/kx"); e.install(unrelatedChange); e.backspace()
    #expect(e.type("l") != nil)
    _ = typeEach(&e, "/k"); e.install(unrelatedChange); e.reset() // caret key / click
    #expect(e.type("l") == nil)
}

@Test func reloadAloneNeverExpands() {
    var e = KeystrokeEngine(index: idx([]))
    _ = typeEach(&e, "/kl") // typed before the snippet existed
    e.install(base)        // install returns nothing: no expansion from a reload
    #expect(e.type("x") == nil) // "/kl" is no longer at the end
    // Delimiter snippets are evaluated at the delimiter keystroke, against the index current then (deterministic).
    var d = KeystrokeEngine(index: idx([]))
    _ = typeEach(&d, " brb"); d.install(base)
    #expect(d.type(" ")?.expansion == "be right back")
}

@Test func rapidReloadStormInterleavedWithTyping() {
    // stands in for concurrent CLI changes: every keystroke is followed by a swap to one of two indexes
    var e = KeystrokeEngine(index: base)
    var hits = 0
    for i in 0..<1000 {
        for (j, ch) in " /kl".enumerated() {
            if e.type(String(ch)) != nil { hits += 1 }
            e.install((i + j) % 2 == 0 ? base : unrelatedChange)
        }
    }
    #expect(hits == 1000)
}

@Test func unicodeAndMultilineAcrossReload() {
    let u = idx([(";café", "☕️ coffee 👩🏽‍💻", .immediate), ("/ml", "Line one\nLine two", .immediate)])
    var e = KeystrokeEngine(index: u)
    _ = typeEach(&e, ";caf"); e.install(u)
    let m = e.type("é")
    #expect(m?.expansion == "☕️ coffee 👩🏽‍💻" && m?.deleteCount == 5)
    _ = typeEach(&e, "/m"); e.install(u)
    #expect(e.type("l")?.expansion == "Line one\nLine two")
}

@Test func overlapRulesHoldAcrossReload() {
    var e = KeystrokeEngine(index: idx([("mail", "MAIL-SHORT", .immediate), ("brb", "be right back", .delimiter)]))
    _ = typeEach(&e, "/emai")
    e.install(idx([("mail", "MAIL-SHORT", .immediate), ("/email", "EMAIL-LONG", .immediate)]))
    #expect(e.type("l")?.expansion == "EMAIL-LONG") // longest wins
    _ = typeEach(&e, " br")
    e.install(idx([("brb", "IMMEDIATE", .immediate)])) // trigger changed delimiter → immediate mid-typing
    let m = e.type("b")
    #expect(m?.expansion == "IMMEDIATE" && m?.trailing == "")
}

@Test func longerShortcutInstalledMidTypingIsNotTruncated() {
    let long = String(repeating: "q", count: ShortcutIndex.maxShortcutLength - 1) + "Z"
    var e = KeystrokeEngine(index: base) // longest shortcut here is 6
    _ = typeEach(&e, " " + String(long.dropLast()))
    e.install(idx([(long, "LONG", .immediate)]))
    #expect(e.type("Z")?.deleteCount == ShortcutIndex.maxShortcutLength)
    for _ in 0..<1000 { _ = e.type("a") }
    #expect(e.typedCount == ShortcutIndex.maxShortcutLength + 2) // still bounded
}
