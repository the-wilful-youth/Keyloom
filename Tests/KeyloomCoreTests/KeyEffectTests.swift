import Testing
@testable import KeyloomCore

// Simulated event tests: keyDowns described as (virtual key code, CGEventFlags raw value, Unicode string), fed through
// `KeystrokeEngine.key` exactly as the agent's tap callback does. No real events are posted.

private let opt = KeyEffect.maskAlternate, cmd = KeyEffect.maskCommand, ctrl = KeyEffect.maskControl
private let shift = KeyEffect.maskShift, fn = KeyEffect.maskSecondaryFn
private let capsLock: UInt64 = 0x1_0000, nonCoalesced: UInt64 = 0x100
private let delete = KeyEffect.keyDelete

private func u(_ s: String) -> ArraySlice<UInt16> { ArraySlice(Array(s.utf16)) }

private func engine() -> KeystrokeEngine {
    KeystrokeEngine(index: ShortcutIndex([
        ShortcutIndex.Entry(shortcut: "brb", expansion: "be right back", trigger: .delimiter),
        ShortcutIndex.Entry(shortcut: "/kl", expansion: "Keyloom"),
    ]))
}

/// Types each character as its own text keyDown (virtual key 0, like the bench and insertion events).
@discardableResult
private func typeKeys(_ e: inout KeystrokeEngine, _ s: String, flags: UInt64 = 0) -> ShortcutIndex.Match? {
    var last: ShortcutIndex.Match?
    for ch in s { last = e.key(code: 0, flags: flags, text: u(String(ch))) }
    return last
}

// MARK: K-01 regression

@Test func simulatedOptionDeleteThenDelimiterDoesNotExpand() {
    // "see you brbx", ⌥⌫ (screen: "see you "), space → previously matched "brb␣" with deleteCount 4 and erased "you ".
    var e = engine()
    #expect(typeKeys(&e, "see you brbx") == nil)
    #expect(e.key(code: delete, flags: opt, text: u("\u{7F}")) == nil)
    #expect(e.typedCount == 0)
    #expect(typeKeys(&e, " ") == nil)
    #expect(e.typedCount == 1)
}

@Test func simulatedModifiedDeletesAllReset() {
    for flags in [opt, cmd, ctrl, fn, opt | shift, cmd | shift] {
        var e = engine()
        typeKeys(&e, "/kx")
        _ = e.key(code: delete, flags: flags, text: u("\u{7F}"))
        #expect(e.typedCount == 0, "flags \(flags)")
        #expect(typeKeys(&e, "l") == nil) // "/k" + "l" must not complete after a reset
    }
}

@Test func simulatedControlHResets() {
    var e = engine()
    typeKeys(&e, "/kx")
    #expect(e.key(code: 0x04, flags: ctrl, text: u("\u{08}")) == nil)
    #expect(e.typedCount == 0)
}

@Test func simulatedPlainDeleteStillTrimsOneCharacter() {
    var e = engine()
    typeKeys(&e, "/kx")
    _ = e.key(code: delete, flags: nonCoalesced | capsLock, text: u("\u{7F}")) // device bits and Caps Lock are ignored
    #expect(e.typedCount == 2)
    #expect(typeKeys(&e, "l")?.expansion == "Keyloom")
}

// MARK: every invalidation source

@Test func simulatedCaretAndCommitKeysReset() {
    // Return, keypad Enter, Tab, Esc, Forward Delete, Help/Insert, keypad Clear, Home, PgUp, End, PgDn, ← → ↓ ↑
    let codes = [0x24, 0x4C, 0x30, 0x35, 0x75, 0x72, 0x47, 0x73, 0x74, 0x77, 0x79, 0x7B, 0x7C, 0x7D, 0x7E]
    for code in codes {
        #expect(KeyEffect.classify(code: code, flags: 0, text: u("x")) == .reset, "key \(code)")
        var e = engine()
        typeKeys(&e, "/k")
        _ = e.key(code: code, flags: fn, text: ArraySlice([0xF702]))
        #expect(typeKeys(&e, "l") == nil, "key \(code)")
    }
}

@Test func simulatedCommandAndControlChordsReset() {
    // ⌘X ⌘V ⌘Z ⌘A ⌘⇧Z ⌃A ⌃W: the shortcut must not complete after any of them, even if the chord carries text.
    for (code, flags, text) in [(7, cmd, "x"), (9, cmd, "v"), (6, cmd, "z"), (0, cmd, "a"), (6, cmd | shift, "Z"),
                                (0, ctrl, "\u{01}"), (13, ctrl, "\u{17}")] {
        var e = engine()
        typeKeys(&e, "/k")
        _ = e.key(code: code, flags: flags, text: u(text))
        #expect(e.typedCount == 0)
        #expect(typeKeys(&e, "l") == nil)
    }
}

@Test func simulatedControlAndFunctionKeyTextReset() {
    #expect(KeyEffect.classify(code: 0x0E, flags: opt, text: []) == .deadKey)        // ⌥E dead key: no text yet
    #expect(KeyEffect.classify(code: 0x60, flags: fn, text: ArraySlice([0x10])) == .reset) // F5
    #expect(KeyEffect.classify(code: 0x00, flags: 0, text: ArraySlice([0xF704])) == .reset) // NSF1FunctionKey
    #expect(KeyEffect.classify(code: 0x00, flags: 0, text: u("a\u{1B}")) == .reset)
}

@Test func simulatedOrdinaryTextAppends() {
    #expect(KeyEffect.classify(code: 0, flags: 0, text: u("a")) == .append)
    #expect(KeyEffect.classify(code: 0, flags: shift, text: u("A")) == .append)
    #expect(KeyEffect.classify(code: 0, flags: capsLock | nonCoalesced, text: u("A")) == .append)
    #expect(KeyEffect.classify(code: 0x1D, flags: opt, text: u("º")) == .append)      // Option characters are text
    #expect(KeyEffect.classify(code: 0x28, flags: opt | shift, text: u("\u{F8FF}")) == .append) // Apple logo
    #expect(KeyEffect.classify(code: 0, flags: 0, text: u("👩🏽‍💻")) == .append)
}

@Test func simulatedExistingExpansionsUnchanged() {
    var e = engine()
    #expect(typeKeys(&e, "abc/kl")?.expansion == "Keyloom")
    let m = typeKeys(&e, " brb ")
    #expect(m?.expansion == "be right back" && m?.deleteCount == 4 && m?.trailing == " ")
    #expect(typeKeys(&e, " xbrb ") == nil) // word boundary
    typeKeys(&e, "/kx")
    _ = e.key(code: delete, flags: 0, text: u("\u{7F}"))
    #expect(typeKeys(&e, "l")?.expansion == "Keyloom") // plain ⌫ correction
    typeKeys(&e, " brb", flags: shift)                   // shifted text is still text (no match: case-sensitive)
    #expect(e.typedCount == 4)
}

// MARK: buffer zeroing, tap backoff, status bit

@Test func resetEmptiesBufferAndKeepsWorking() {
    var b = TypingBuffer(capacity: 8)
    for ch in "secret" { b.append(ch) }
    b.reset()
    #expect(b.count == 0)
    for ch in "ab" { b.append(ch) }
    #expect(b.string(from: 0, to: 2) == "ab")
}

@Test func tapReenableBackoffGrowsDuringStormAndResets() {
    var b = TapReenableBackoff()
    let s: UInt64 = 1_000_000_000
    #expect(b.delay(now: 100 * s) == 0)
    #expect(b.delay(now: 101 * s) == 100_000_000)
    #expect(b.delay(now: 102 * s) == 200_000_000)
    var last: UInt64 = 0
    for i in 3..<20 { last = b.delay(now: (100 + UInt64(i)) * s) }
    #expect(last == 5 * s) // capped
    #expect(b.delay(now: 200 * s) == 0) // quiet for ≥ 10 s: immediate again
}

@Test func agentStatusSecureInputBitRoundTripsAndIsBackwardCompatible() {
    let s = AgentStatus(pid: 9, running: true, secureInputActive: true)
    #expect(AgentStatus(state: s.state) == s)
    #expect(s.state & 0xFFFF_FFFF == 1 | 32)
    #expect(!AgentStatus(state: AgentStatus(pid: 9, running: true, paused: true).state).secureInputActive)
}

@Test func classificationIsCheap() {
    // Hot path: no allocation, a few comparisons. Generous bound so CI noise can't flake it.
    let text = u("a")
    let clock = ContinuousClock()
    var appends = 0
    let elapsed = clock.measure {
        for i in 0..<100_000 where KeyEffect.classify(code: i & 0x7F, flags: 0, text: text) == .append { appends += 1 }
    }
    #expect(appends > 0)
    #expect(elapsed < .milliseconds(500))
}

/// ⇧⌫ deletes one character in macOS text views, so it stays a one-character backspace (review finding).
@Test func simulatedShiftDeleteIsAPlainBackspace() {
    var e = engine()
    typeKeys(&e, "/kx")
    _ = e.key(code: delete, flags: shift, text: u("\u{7F}"))
    #expect(e.typedCount == 2)
    #expect(typeKeys(&e, "l") != nil) // "/k" + "l" completes, exactly like plain Delete
}

// MARK: Dead keys (1.0.x): a shortcut with an accented character after its first character

private let deadE = (code: 0x0E, flags: opt)  // ⌥E on the US layout: no text; the next key brings the composed "é"

@Test func deadKeyKeepsTheTypedPrefix() {
    var e = KeystrokeEngine(index: ShortcutIndex([.init(shortcut: ";café", expansion: "coffee"),
                                                  .init(shortcut: "café", expansion: "coffee shop", trigger: .delimiter)]))
    typeKeys(&e, ";caf")
    #expect(e.key(code: deadE.code, flags: deadE.flags, text: []) == nil)
    #expect(e.typedCount == 4)                                                      // the dead key keeps ";caf"
    #expect(e.key(code: 0x0E, flags: 0, text: u("é"))?.deleteCount == 5)
    typeKeys(&e, "a caf")
    _ = e.key(code: deadE.code, flags: deadE.flags, text: [])
    _ = e.key(code: 0x0E, flags: 0, text: u("é"))
    #expect(typeKeys(&e, " ")?.trailing == " ")                                    // delimiter trigger
}

@Test func deleteAfterADeadKeyResets() {
    // Delete then cancels the pending accent, not the "f": trimming the buffer would desynchronise it (K-01).
    var e = engine()
    typeKeys(&e, "/kx")
    _ = e.key(code: deadE.code, flags: deadE.flags, text: [])
    _ = e.key(code: delete, flags: 0, text: [])
    #expect(e.typedCount == 0)
    #expect(typeKeys(&e, "l") == nil)
}

@Test func deadKeyStateEndsWithTheNextTextOrReset() {
    var e = engine()
    typeKeys(&e, "/")
    _ = e.key(code: deadE.code, flags: deadE.flags, text: [])
    _ = e.key(code: 0x07, flags: 0, text: u("´x"))                                // no composed form: accent + letter
    #expect(e.typedCount == 3)
    _ = e.key(code: delete, flags: 0, text: [])                                    // an ordinary Delete again
    #expect(e.typedCount == 2)
    // A reset key (Return) also clears the pending state: the Delete after it trims one character as usual.
    _ = e.key(code: deadE.code, flags: deadE.flags, text: [])
    _ = e.key(code: 0x24, flags: 0, text: u("\r"))
    typeKeys(&e, "/kx")
    _ = e.key(code: delete, flags: 0, text: [])
    #expect(typeKeys(&e, "l")?.expansion == "Keyloom")
}

// MARK: Globe/fn chords

@Test func simulatedGlobeLetterChordResets() {
    // "a", then Globe+E (emoji viewer): not typing, so an immediate "ae" must not match and the buffer starts over.
    var e = KeystrokeEngine(index: ShortcutIndex([ShortcutIndex.Entry(shortcut: "ae", expansion: "Æ")]))
    #expect(typeKeys(&e, "a") == nil)
    #expect(e.key(code: 0x0E, flags: fn, text: u("e")) == nil)
    #expect(e.typedCount == 0)
    #expect(KeyEffect.classify(code: delete, flags: fn, text: u("\u{7F}")) == .reset) // fn+Delete still resets
}
