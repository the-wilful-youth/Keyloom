import Testing
@testable import KeyloomCore

// Beta.3 engine follow-ups: matcher prefilter (PERF-4), pending-key guard (V-03), terminal opt-in (V-27).

private func buffer(_ text: String) -> TypingBuffer {
    var b = TypingBuffer(capacity: ShortcutIndex.maxShortcutLength + 2)
    for c in text { b.append(c) }
    return b
}

@Test func prefilteredMatcherFindsTheSameShortcutsAcrossManyLengths() {
    // 63 distinct lengths ending in different characters: the case where probing every length was slow.
    var entries = (2...64).map { n in ShortcutIndex.Entry(shortcut: ";" + String(repeating: "x", count: n - 2) + String(n % 10), expansion: "\(n)") }
    entries.append(.init(shortcut: ";café", expansion: "coffee"))
    entries.append(.init(shortcut: "brb", expansion: "be right back", trigger: .delimiter))
    let index = ShortcutIndex(entries)
    #expect(index.match(buffer(";" + String(repeating: "x", count: 38) + "0"))?.expansion == "40")
    #expect(index.match(buffer(";xx4"))?.expansion == "4")
    #expect(index.match(buffer(";xx3")) == nil)                       // right length, wrong last character
    #expect(index.match(buffer("a;café"))?.expansion == "coffee")       // non-ASCII last character
    var separate = buffer("a;cafe")
    separate.append("\u{301}")                                       // a combining mark typed as its own key
    #expect(index.match(separate) == nil)                              // unmatched before the prefilter too
    #expect(index.match(buffer("ok brb "))?.trailing == " ")           // delimiter: keyed by the character before it
    #expect(index.match(buffer("okbrb ")) == nil)                      // word boundary still applies
    #expect(index.match(buffer("")) == nil)
    #expect(index.longestShortcut == 64)
}

@Test func pendingKeysWaitForTheTapThenGiveUp() {
    let keys = PendingKeys(hidKeyDowns: 100, tapKeyDowns: 7)
    #expect(keys.verdict(hidNow: 100, tapNow: 7, waits: 0) == .caughtUp)
    #expect(keys.verdict(hidNow: 101, tapNow: 7, waits: 0) == .wait)                       // typed, still queued
    #expect(keys.verdict(hidNow: 101, tapNow: 8, waits: 1) == .caughtUp)                   // the tap saw it: rejection decides
    #expect(keys.verdict(hidNow: 100, tapNow: 9, waits: 0) == .caughtUp)                   // session-level synthetic keys
    #expect(keys.verdict(hidNow: 102, tapNow: 8, waits: PendingKeys.maxWaits) == .giveUp)  // bounded
    let wrapped = PendingKeys(hidKeyDowns: .max, tapKeyDowns: .max)
    #expect(wrapped.verdict(hidNow: 0, tapNow: 0, waits: 0) == .caughtUp)                  // both counters wrap
    #expect(wrapped.verdict(hidNow: 1, tapNow: 0, waits: 0) == .wait)
}

@Test func optedInAppsAreTreatedAsTerminals() {
    let multi = "echo a\necho b"
    #expect(!TerminalSafety.blocks(multi, inApp: "com.microsoft.VSCode"))
    #expect(TerminalSafety.blocks(multi, inApp: "com.microsoft.VSCode", additionalTerminals: ["com.microsoft.VSCode"]))
    #expect(!TerminalSafety.blocks("echo a", inApp: "com.microsoft.VSCode", additionalTerminals: ["com.microsoft.VSCode"]))
    #expect(TerminalSafety.blocks(multi, inApp: "com.apple.Terminal", additionalTerminals: []))
}

// Beta.3 round 2: a hand-typed opt-in (defaults write) in other case or with stray whitespace still applies.
@Test func terminalBundleIDsMatchIgnoringCaseAndWhitespace() {
    let multi = "echo a\necho b"
    #expect(TerminalSafety.blocks(multi, inApp: "com.microsoft.VSCode", additionalTerminals: [" com.microsoft.vscode\n"]))
    #expect(TerminalSafety.blocks(multi, inApp: "COM.APPLE.TERMINAL"))
    #expect(!TerminalSafety.blocks("echo a", inApp: "com.microsoft.VSCode", additionalTerminals: ["com.microsoft.vscode"]))
    #expect(!TerminalSafety.blocks(multi, inApp: "com.microsoft.VSCodeInsiders", additionalTerminals: ["com.microsoft.vscode"]))
    #expect(!TerminalSafety.blocks(multi, inApp: "", additionalTerminals: [""]))    // empty entries never match
    #expect(!TerminalSafety.blocks(multi, inApp: nil, additionalTerminals: ["com.apple.Terminal"]))
}

// A HID counter that moves backwards (reset) or never catches up must never read as caught up: drop, don't erase.
@Test func pendingKeysNeverCatchUpOnABackwardsHIDCounter() {
    let keys = PendingKeys(hidKeyDowns: 500, tapKeyDowns: 10)
    #expect(keys.verdict(hidNow: 499, tapNow: 12, waits: 0) == .wait)
    #expect(keys.verdict(hidNow: 499, tapNow: 12, waits: PendingKeys.maxWaits) == .giveUp)
    #expect(keys.verdict(hidNow: 503, tapNow: 12, waits: PendingKeys.maxWaits + 1) == .giveUp) // waits past the bound
}
