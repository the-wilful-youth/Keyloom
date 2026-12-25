import CoreGraphics
import Testing
@testable import KeyloomCore

// Phase 4/8 insertion safety: the checks a template result must pass before it is typed, and app exclusions.

private let matched = InsertionContext(typingGeneration: 7, frontPID: 100, body: "{counter:n}")

@Test func unchangedContextIsAccepted() {
    #expect(matched.rejection(now: matched, paused: false, secureInput: false) == nil)
}

@Test func eachChangeRejectsInsertion() {
    func check(_ now: InsertionContext, paused: Bool = false, secure: Bool = false) -> InsertionContext.Rejection? {
        matched.rejection(now: now, paused: paused, secureInput: secure)
    }
    #expect(check(matched, paused: true) == .paused)
    #expect(check(matched, secure: true) == .secureInput)
    #expect(check(InsertionContext(typingGeneration: 8, frontPID: 100, body: "{counter:n}")) == .typingContinued)
    #expect(check(InsertionContext(typingGeneration: 7, frontPID: 200, body: "{counter:n}")) == .focusChanged)
    #expect(check(InsertionContext(typingGeneration: 7, frontPID: nil, body: "{counter:n}")) == .focusChanged)
    #expect(check(InsertionContext(typingGeneration: 7, frontPID: 100, body: "edited")) == .snippetChanged)
    #expect(check(InsertionContext(typingGeneration: 7, frontPID: 100, body: nil)) == .snippetChanged) // removed
}

@Test func unknownFrontAppAtMatchFallsBackToTypingGeneration() {
    let unknown = InsertionContext(typingGeneration: 7, frontPID: nil, body: "x")
    #expect(unknown.rejection(now: InsertionContext(typingGeneration: 7, frontPID: 42, body: "x"), paused: false, secureInput: false) == nil)
    #expect(unknown.rejection(now: InsertionContext(typingGeneration: 9, frontPID: 42, body: "x"), paused: false, secureInput: false) == .typingContinued)
}

@Test func indexBodyLookupSeesReloads() {
    let idx = ShortcutIndex([ShortcutIndex.Entry(shortcut: "/a", expansion: "A"),
                             ShortcutIndex.Entry(shortcut: "brb", expansion: "be right back", trigger: .delimiter)])
    #expect(idx.body(for: "/a") == "A")
    #expect(idx.body(for: "brb") == "be right back")
    #expect(idx.body(for: "/missing") == nil)
}

@Test func exclusionsResolveOncePerTargetChange() {
    var calls = 0
    let resolve: (Int64) -> String? = { calls += 1; return $0 == 1 ? "com.example.secret" : "com.example.other" }
    var ex = AppExclusions()
    func excluded(_ pid: Int64, _ r: (Int64) -> String? = resolve) -> Bool { ex.isExcluded(pid: pid, resolve: r) }
    #expect(!excluded(1))
    #expect(calls == 1)

    ex.excludedBundleIDs = ["com.example.secret"]
    #expect(excluded(1))
    #expect(excluded(1))
    #expect(calls == 2) // cached while the target stays the same
    #expect(!excluded(2))
    #expect(excluded(1))
    #expect(calls == 4)

    ex.excludedBundleIDs = ["com.example.other"] // a new list invalidates the cache
    #expect(!excluded(1))
    #expect(calls == 5)
    #expect(!excluded(3, { _ in nil })) // unresolvable process: not excluded
}

@Test func keyloomAppIsAlwaysExcluded() {
    // D-IPC-9: typing ";sig2" into Keyloom's own Shortcut field must not expand ";sig" there.
    var ex = AppExclusions()
    func excluded(_ pid: Int64, _ id: String) -> Bool { ex.isExcluded(pid: pid, resolve: { _ in id }) }
    #expect(excluded(7, "com.keyloom.app"))
    ex.excludedBundleIDs = ["com.example.secret"]
    #expect(excluded(7, "com.keyloom.app"))
    #expect(!excluded(8, "com.keyloom.agent"))
}

@Test func appBundlePathIsInnermostApp() {
    #expect(AppExclusions.appBundlePath(forExecutable: "/Applications/Foo.app/Contents/MacOS/Foo") == "/Applications/Foo.app")
    #expect(AppExclusions.appBundlePath(forExecutable: "/Applications/Xcode.app/Contents/Developer/Applications/Simulator.app/Contents/MacOS/Simulator")
            == "/Applications/Xcode.app/Contents/Developer/Applications/Simulator.app")
    #expect(AppExclusions.appBundlePath(forExecutable: "/usr/bin/vim") == nil)
    #expect(AppExclusions.appBundlePath(forExecutable: "/tmp/odd.app") == nil) // a binary named *.app isn't a bundle
}

@Test func focusCheckArmedOnlyWhenKeyTargetOwnsFrontWindow() {
    #expect(InsertionContext.focusPID(keyTarget: 100, frontOwner: 100) == 100)
    #expect(InsertionContext.focusPID(keyTarget: 100, frontOwner: 200) == nil) // floating panel / helper: unknown
    #expect(InsertionContext.focusPID(keyTarget: 0, frontOwner: 100) == nil)   // no key target: unknown
    #expect(InsertionContext.focusPID(keyTarget: 100, frontOwner: nil) == nil)
}

// IPC v2 pending form request lifecycle.

@Test func pendingFormClaimIsSingleUseAndExpires() {
    var p = PendingForm<String>()
    func claim(_ id: String, now: UInt64) -> String? { p.claim(id, now: now) }
    func cancel(_ id: String, now: UInt64) -> Bool { p.cancel(id, now: now) }
    #expect(p.pending(now: 0) == nil)
    p.open(id: "a", payload: "job", now: 100, timeoutNs: 50)
    #expect(p.pending(now: 120) == "job")
    #expect(claim("b", now: 120) == nil)       // unknown id
    #expect(claim("a", now: 120) == "job")
    #expect(claim("a", now: 121) == nil)       // duplicate submission rejected
    #expect(p.pending(now: 121) == nil)          // being evaluated: not offered again
    #expect(!cancel("a", now: 121))            // can't cancel during evaluation
    p.reopen("a")                                // validation failed: waits again
    #expect(p.pending(now: 122) == "job")
    #expect(claim("a", now: 150) == nil)       // expired (expiry unchanged by reopen)
    #expect(p.pending(now: 150) == nil)
}

@Test func pendingFormReplaceCancelFinish() {
    var p = PendingForm<Int>()
    func claim(_ id: String, now: UInt64) -> Int? { p.claim(id, now: now) }
    func cancel(_ id: String, now: UInt64) -> Bool { p.cancel(id, now: now) }
    p.open(id: "old", payload: 1, now: 0, timeoutNs: 1_000)
    p.open(id: "new", payload: 2, now: 10, timeoutNs: 1_000)   // replaces
    #expect(claim("old", now: 20) == nil)
    #expect(!cancel("old", now: 20))
    #expect(cancel("new", now: 20))
    #expect(p.pending(now: 20) == nil)

    p.open(id: "x", payload: 3, now: 0, timeoutNs: 1_000)
    _ = p.claim("x", now: 1)
    p.open(id: "y", payload: 4, now: 2, timeoutNs: 1_000)      // a new match while "x" evaluates
    p.finish("x")                                              // finishing the old one leaves the new one alone
    #expect(p.pending(now: 3) == 4)
    p.finish("y")
    #expect(p.pending(now: 3) == nil)
}

// S-04: plain snippets go through the same context check as templates (KeyloomAgent `handleKeyDown`).

@Test func plainExpansionChecksFrontAppBetweenMatchAndPost() {
    func armed(keyTarget: Int64, front: Int32?) -> InsertionContext {
        InsertionContext(typingGeneration: 3, frontPID: InsertionContext.focusPID(keyTarget: keyTarget, frontOwner: front), body: "be right back")
    }
    func now(_ front: Int32?, generation: UInt64 = 3) -> InsertionContext {
        InsertionContext(typingGeneration: generation, frontPID: front, body: "be right back")
    }
    let known = armed(keyTarget: 100, front: 100)
    #expect(known.rejection(now: now(100), paused: false, secureInput: false) == nil)            // unchanged
    #expect(known.rejection(now: now(200), paused: false, secureInput: false) == .focusChanged)  // app switched
    #expect(known.rejection(now: now(nil), paused: false, secureInput: false) == .focusChanged)  // front unreadable now
    let unknown = armed(keyTarget: 100, front: 200)                                              // key went to a panel
    #expect(unknown.rejection(now: now(300), paused: false, secureInput: false) == nil)          // generation only
    #expect(unknown.rejection(now: now(300, generation: 4), paused: false, secureInput: false) == .typingContinued)
}

/// Cost of the front-owner lookup the plain path now does twice per match (same call as `frontWindowOwnerPID`).
@Test func frontWindowOwnerLookupCost() {
    func front() -> Int32? {
        guard let w = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID)
            as? [[String: Any]] else { return nil }
        return w.first { ($0[kCGWindowLayer as String] as? Int) == 0 }?[kCGWindowOwnerPID as String] as? Int32
    }
    _ = front()
    let clock = ContinuousClock()
    var samples = (0..<50).map { _ in clock.measure { _ = front() } }
    samples.sort()
    print("frontWindowOwnerPID: median \(samples[25]), p95 \(samples[47]), max \(samples[49])")
    #expect(samples[47] < .milliseconds(20)) // the whole-expansion p95 budget; a lookup near it would need a rethink
}
