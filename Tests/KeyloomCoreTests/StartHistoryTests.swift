import Testing
@testable import KeyloomCore

@Test func crashLoopIsDetectedOnlyForRapidRepeatedStarts() {
    var h: [Double] = []
    var loop = false
    for i in 0..<4 { (h, loop) = StartHistory.record(h, now: 1000 + Double(i) * 10); #expect(!loop) }
    (h, loop) = StartHistory.record(h, now: 1040) // 5th start within 120 s (launchd's 10 s throttle → ~40 s)
    #expect(loop)
    #expect(h.count == StartHistory.limit)            // bounded
}

@Test func spreadOutStartsAndClockJumpsAreNotALoop() {
    var h: [Double] = []
    var loop = false
    for i in 0..<20 { (h, loop) = StartHistory.record(h, now: Double(i) * 200); #expect(!loop) } // one start per 200 s
    #expect(h.count == 1)
    (h, loop) = StartHistory.record([5000, 5001, 5002, 5003], now: 100) // clock moved back: future entries dropped
    #expect(!loop && h == [100])
}

@Test func historyRoundTripsAndIgnoresGarbage() {
    let h = StartHistory.parse(StartHistory.format([1.5, 2.25]) + "junk\n\n3")
    #expect(h == [1.5, 2.25, 3])
}
