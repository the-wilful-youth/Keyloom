// KeyloomBench — black-box stress/latency/edge-case harness for a running KeyloomAgent.
// Types keystrokes into the frontmost TextEdit document and observes the agent's synthetic events through its own
// listen-only tap. Latency = tap receipt of our last shortcut key → tap receipt of the agent's last inserted event
// (agent detection + insertion posting; excludes the target app's rendering).
// Needs its own Input Monitoring + PostEvent grants. Aborts if TextEdit stops being frontmost.
import AppKit
import CoreGraphics

let agentMarker: Int64 = 0x4B4C_4F4D // must match KeyloomAgent's selfMarker
let benchMarker: Int64 = 0x4B4C_4245
// The stress loop uses /kl. Edge cases need the fixtures from Scripts/gen-dataset.py in the agent's database.
let expected = "Keyloom expanded this ✓"
let shortcutBackspaces = 3 // "/kl"
var currentExpected = expected
let kDelete: CGKeyCode = 51, kLeft: CGKeyCode = 123

func arg(_ name: String, _ def: Int) -> Int {
    guard let i = CommandLine.arguments.firstIndex(of: name), i + 1 < CommandLine.arguments.count else { return def }
    return Int(CommandLine.arguments[i + 1]) ?? def
}
let iterations = arg("--iterations", 1000)
let gapMs = arg("--gap-ms", 40)
func now() -> UInt64 { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
func out(_ s: String) { print(s); fflush(stdout) }

enum Key { case text(String), code(CGKeyCode) }
func keys(_ s: String) -> [Key] { s.map { .text(String($0)) } }

func post(_ k: Key, marker: Int64) {
    for down in [true, false] {
        let e: CGEvent?
        switch k {
        case .text(let s):
            e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)
            let u = Array(s.utf16); e?.keyboardSetUnicodeString(stringLength: u.count, unicodeString: u)
        case .code(let c):
            e = CGEvent(keyboardEventSource: nil, virtualKey: c, keyDown: down)
        }
        e?.flags = []
        e?.setIntegerValueField(.eventSourceUserData, value: marker)
        e?.post(tap: .cghidEventTap)
    }
}

// MARK: observation state (main thread only)
var lastKeyAt: UInt64 = 0
var agentBackspaces = 0
var agentText = ""
var agentEvents = 0
var completedAt: UInt64?

let callback: CGEventTapCallBack = { _, type, event, _ in
    guard type == .keyDown else { return Unmanaged.passUnretained(event) }
    let t = now()
    let ud = event.getIntegerValueField(.eventSourceUserData)
    if ud == benchMarker { lastKeyAt = t } // ends at our last typed key
    if ud == agentMarker {
        agentEvents += 1
        if event.getIntegerValueField(.keyboardEventKeycode) == Int64(kDelete) {
            agentBackspaces += 1
        } else {
            var n = 0; var buf = [UniChar](repeating: 0, count: 32)
            event.keyboardGetUnicodeString(maxStringLength: 32, actualStringLength: &n, unicodeString: &buf)
            agentText += String(utf16CodeUnits: buf, count: n)
            if agentText.hasSuffix(currentExpected) { completedAt = t } // suffix: a recursive expansion still counts as expanded
        }
    }
    return Unmanaged.passUnretained(event)
}

guard CGPreflightListenEventAccess(), CGPreflightPostEventAccess() else {
    _ = CGRequestListenEventAccess(); _ = CGRequestPostEventAccess()
    out("KeyloomBench: needs Input Monitoring and PostEvent for KeyloomBench.app; grant and relaunch."); exit(77)
}
let mask: CGEventMask = 1 << CGEventType.keyDown.rawValue
guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
                                  eventsOfInterest: mask, callback: callback, userInfo: nil) else { out("tap failed"); exit(1) }
CFRunLoopAddSource(CFRunLoopGetMain(), CFMachPortCreateRunLoopSource(nil, tap, 0), .commonModes)
CGEvent.tapEnable(tap: tap, enable: true)

func textEditFrontmost() -> Bool { NSWorkspace.shared.frontmostApplication?.bundleIdentifier == "com.apple.TextEdit" }

/// Runs a case: types `seq` with `marker`, then waits up to `timeoutMs` for the agent's output.
func runCase(_ seq: [Key], marker: Int64 = benchMarker, timeoutMs: Int = 1000, expecting text: String = expected,
             done: @escaping (_ expanded: Bool, _ latencyNs: UInt64?, _ backspaces: Int, _ events: Int) -> Void) {
    guard textEditFrontmost() else { out("ABORT: TextEdit is no longer frontmost"); exit(3) }
    agentBackspaces = 0; agentText = ""; agentEvents = 0; completedAt = nil; lastKeyAt = 0; currentExpected = text
    for k in seq { post(k, marker: marker) }
    let start = now()
    func poll() {
        // Polling only inside the harness while a case is in flight; the agent itself is never polled.
        if let c = completedAt {
            // let trailing agent events (if any) arrive so recursion would be visible
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(gapMs)) {
                done(true, c >= lastKeyAt && lastKeyAt > 0 ? c - lastKeyAt : nil, agentBackspaces, agentEvents)
            }
        } else if now() - start > UInt64(timeoutMs) * 1_000_000 {
            done(false, nil, agentBackspaces, agentEvents)
        } else {
            DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(1), execute: poll)
        }
    }
    DispatchQueue.main.async(execute: poll)
}

func pct(_ s: [UInt64], _ p: Double) -> Double {
    Double(s[min(s.count - 1, Int((Double(s.count) * p).rounded(.up)) - 1)]) / 1e6
}

// MARK: edge cases, then the stress loop
struct Edge {
    let name: String; let seq: [Key]; let marker: Int64; let expect: Bool
    var text = expected, backspaces = shortcutBackspaces
}
let edges: [Edge] = [
    .init(name: "plain shortcut", seq: keys("/kl"), marker: benchMarker, expect: true),
    .init(name: "rapid burst prefix 'abc/kl'", seq: keys("abc/kl"), marker: benchMarker, expect: true),
    .init(name: "backspace correction '/kx⌫l'", seq: keys("/kx") + [.code(kDelete)] + keys("l"), marker: benchMarker, expect: true),
    .init(name: "caret move '/k←l' must not expand", seq: keys("/k") + [.code(kLeft)] + keys("l"), marker: benchMarker, expect: false),
    .init(name: "events stamped with agent marker must be ignored (recursion guard)", seq: keys("/kl"), marker: agentMarker, expect: false),
    .init(name: "unicode prefix 'é✓日本/kl'", seq: keys(" é✓日本/kl"), marker: benchMarker, expect: true),
    // Phase 1 fixtures
    .init(name: "multiline body '/ml'", seq: keys("/ml"), marker: benchMarker, expect: true, text: "Line one\nLine two"),
    .init(name: "unicode shortcut ';café' + emoji body", seq: keys(";café"), marker: benchMarker, expect: true, text: "☕️ coffee 👩🏽‍💻", backspaces: 5),
    .init(name: "delimiter trigger 'brb␣'", seq: keys(" brb "), marker: benchMarker, expect: true, text: "be right back ", backspaces: 4),
    .init(name: "delimiter needs word boundary 'xbrb␣'", seq: keys(" xbrb "), marker: benchMarker, expect: false),
    .init(name: "overlap: longest wins '/email' over 'mail'", seq: keys("/email"), marker: benchMarker, expect: true, text: "EMAIL-LONG", backspaces: 6),
    .init(name: "overlap: 'mail' alone", seq: keys(" mail"), marker: benchMarker, expect: true, text: "MAIL-SHORT", backspaces: 4),
    .init(name: "disabled snippet '/off' must not expand", seq: keys("/off"), marker: benchMarker, expect: false),
]
var edgeFailures = 0
var latencies: [UInt64] = []
var failures = 0
var badEvents = 0

func runEdges(_ i: Int) {
    guard i < edges.count else { out(""); runStress(0); return }
    let e = edges[i]
    runCase(e.seq, marker: e.marker, timeoutMs: e.expect ? 1000 : 500, expecting: e.text) { expanded, _, bs, events in
        // Negative cases: any agent output at all is a failure, whatever text it produced. The recursion case posts
        // its own keys with the agent marker, and our tap sees those too: exactly seq.count keyDowns, no backspaces.
        // Anything beyond that (e.g. 3 backspaces + text from a recursive expansion) is agent output and fails.
        let ownMarked = e.marker == agentMarker ? e.seq.count : 0
        let ok = e.expect ? (expanded && bs == e.backspaces) : (events == ownMarked && bs == 0 && !expanded)
        if !ok { edgeFailures += 1 }
        out("EDGE \(ok ? "PASS" : "FAIL") \(e.name) (expanded=\(expanded) agentBackspaces=\(bs))")
        post(.code(36), marker: benchMarker) // Return: separate cases and reset the agent buffer
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(gapMs)) { runEdges(i + 1) }
    }
}

func runStress(_ i: Int) {
    guard i < iterations else { report(); return }
    runCase(keys("/kl")) { expanded, lat, bs, events in
        if expanded, let lat { latencies.append(lat) } else { failures += 1 }
        // exactly 3 backspaces + 2 text chunks per expansion; more would mean recursion or duplication
        if expanded && (bs != shortcutBackspaces || events != shortcutBackspaces + 2) { badEvents += 1 }
        if (i + 1) % 20 == 0 { post(.code(36), marker: benchMarker) }
        if (i + 1) % 100 == 0 { out("progress \(i + 1)/\(iterations)") }
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(gapMs)) { runStress(i + 1) }
    }
}

func report() {
    let s = latencies.sorted()
    out("RESULT iterations=\(iterations) expanded=\(s.count) failed=\(failures) unexpected_event_counts=\(badEvents) edge_failures=\(edgeFailures)")
    if !s.isEmpty {
        out(String(format: "LATENCY_MS p50=%.3f p95=%.3f p99=%.3f max=%.3f min=%.3f", pct(s, 0.50), pct(s, 0.95), pct(s, 0.99),
                   Double(s.last!) / 1e6, Double(s.first!) / 1e6))
    }
    exit(failures == 0 && badEvents == 0 && edgeFailures == 0 ? 0 : 1)
}

out("KeyloomBench: iterations=\(iterations) gap=\(gapMs)ms. Focus a TextEdit document; starting in 3 s.")
DispatchQueue.main.asyncAfter(deadline: .now() + 3) { runEdges(0) }
CFRunLoopRun()
