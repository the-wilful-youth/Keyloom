// KeyloomBench — black-box stress/latency/edge-case harness for a running KeyloomAgent.
// Types keystrokes into the frontmost TextEdit document and observes the agent's synthetic events through its own
// listen-only tap. Latency = tap receipt of our last shortcut key → tap receipt of the agent's last inserted event
// (agent detection + insertion posting; excludes the target app's rendering).
// Needs its own Input Monitoring + PostEvent grants. Aborts if TextEdit stops being frontmost.
// `--probe-targets SECONDS`: listen only (Input Monitoring only), types nothing; see probeTargets() below.
import AppKit
import CoreGraphics

let agentMarker: Int64 = 0x4B4C_4F4D // must match KeyloomAgent's selfMarker
let benchMarker: Int64 = 0x4B4C_4245
// The stress loop uses /kl. Edge cases need the fixtures from Scripts/gen-dataset.py in the agent's database.
let expected = "Keyloom expanded this ✓"
let shortcutBackspaces = 3 // "/kl"
/// Completion test: a regex anchored at the end of the agent's output (suffix: a recursive expansion still counts).
var currentPattern = NSRegularExpression.escapedPattern(for: expected) + "$"
func literal(_ s: String) -> String { NSRegularExpression.escapedPattern(for: s) }
let kDelete: CGKeyCode = 51, kLeft: CGKeyCode = 123

func arg(_ name: String, _ def: Int) -> Int {
    guard let i = CommandLine.arguments.firstIndex(of: name), i + 1 < CommandLine.arguments.count else { return def }
    return Int(CommandLine.arguments[i + 1]) ?? def
}
let iterations = arg("--iterations", 1000)
let gapMs = arg("--gap-ms", 40)
let templateIterations = arg("--template-iterations", 20)
func now() -> UInt64 { clock_gettime_nsec_np(CLOCK_UPTIME_RAW) }
func out(_ s: String) { print(s); fflush(stdout) }

// MARK: --probe-targets (P5-1 / P1-9): do keyDowns and clicks carry eventTargetUnixProcessID at the session tap?
// Logs, per keyDown and left/right mouse-down: the event type, the target pid, the owner pid of the frontmost layer-0
// window (at the event and 150 ms later) and each pid's bundle id. Never reads characters or keycodes of key events.
var probeStats: [String: (n: Int, nonzero: Int, matchFront: Int, matchFrontLater: Int)] = [:]
var probeTargets: [String: Int] = [:] // "type → bundle" counts
var bundleCache: [Int64: String] = [:]
let probeStart = now()

func frontOwnerPID() -> Int64 {
    // Owner pid and layer only; no Screen Recording grant needed for these keys.
    let info = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] ?? []
    let front = info.first { ($0[kCGWindowLayer as String] as? Int) == 0 }
    return Int64(front?[kCGWindowOwnerPID as String] as? Int32 ?? 0)
}

func bundleID(_ pid: Int64) -> String {
    guard pid > 0, let p32 = Int32(exactly: pid) else { return "-" }
    if let c = bundleCache[pid] { return c }
    var buf = [CChar](repeating: 0, count: 4 * Int(MAXPATHLEN))
    var id = "?"
    if proc_pidpath(p32, &buf, UInt32(buf.count)) > 0 {
        let path = String(decoding: buf.prefix { $0 != 0 }.map { UInt8(bitPattern: $0) }, as: UTF8.self)
        // innermost enclosing .app (the agent sits inside Keyloom.app)
        if let r = path.range(of: ".app/", options: .backwards) {
            id = Bundle(path: String(path[..<r.lowerBound]) + ".app")?.bundleIdentifier ?? "?"
        } else { id = (path as NSString).lastPathComponent }
    }
    bundleCache[pid] = id
    return id
}

func probeReport() -> Never {
    out("\nPROBE SUMMARY (type: events, non-zero target pid, target == front owner at event, target == front owner +150 ms)")
    for (type, s) in probeStats.sorted(by: { $0.key < $1.key }) {
        func p(_ x: Int) -> String { String(format: "%d (%.1f %%)", x, s.n == 0 ? 0 : 100.0 * Double(x) / Double(s.n)) }
        out("PROBE_RESULT type=\(type) events=\(s.n) nonzero_target=\(p(s.nonzero)) match_front=\(p(s.matchFront)) match_front_later=\(p(s.matchFrontLater))")
    }
    for (k, n) in probeTargets.sorted(by: { $0.key < $1.key }) { out("PROBE_TARGET \(k) events=\(n)") }
    if probeStats.isEmpty { out("PROBE_RESULT no events seen (is Input Monitoring granted to KeyloomBench?)") }
    exit(0)
}

func probeTargets(seconds: Int) -> Never {
    guard CGPreflightListenEventAccess() else {
        _ = CGRequestListenEventAccess()
        out("KeyloomBench: --probe-targets needs Input Monitoring for KeyloomBench.app; grant and relaunch."); exit(77)
    }
    let mask: CGEventMask = 1 << CGEventType.keyDown.rawValue | 1 << CGEventType.leftMouseDown.rawValue | 1 << CGEventType.rightMouseDown.rawValue
    let cb: CGEventTapCallBack = { _, type, event, _ in
        let name: String
        switch type {
        case .keyDown: name = "keyDown" // only the type: no keycode, no characters
        case .leftMouseDown: name = "leftMouseDown"
        case .rightMouseDown: name = "rightMouseDown"
        default: return Unmanaged.passUnretained(event) // tap-disabled notifications etc.
        }
        let t = Double(now() - probeStart) / 1e9
        let target = event.getIntegerValueField(.eventTargetUnixProcessID)
        let front = frontOwnerPID()
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(150)) {
            let later = frontOwnerPID()
            var s = probeStats[name] ?? (0, 0, 0, 0)
            s.n += 1
            if target != 0 { s.nonzero += 1 }
            if target != 0 && target == front { s.matchFront += 1 }
            if target != 0 && target == later { s.matchFrontLater += 1 }
            probeStats[name] = s
            probeTargets["\(name) → \(bundleID(target))", default: 0] += 1
            out(String(format: "PROBE t=%.3f type=%@ target=%lld(%@) front=%lld(%@) front+150ms=%lld(%@) match=%@", t, name, target,
                       bundleID(target), front, bundleID(front), later, bundleID(later), target != 0 && target == front ? "yes" : "no"))
        }
        return Unmanaged.passUnretained(event)
    }
    guard let tap = CGEvent.tapCreate(tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
                                      eventsOfInterest: mask, callback: cb, userInfo: nil) else { out("tap failed"); exit(1) }
    CFRunLoopAddSource(CFRunLoopGetMain(), CFMachPortCreateRunLoopSource(nil, tap, 0), .commonModes)
    CGEvent.tapEnable(tap: tap, enable: true)
    signal(SIGINT, SIG_IGN)
    let sigint = DispatchSource.makeSignalSource(signal: SIGINT, queue: .main)
    sigint.setEventHandler { probeReport() }
    sigint.resume()
    out("KeyloomBench probe: listening for \(seconds) s (keyDown / left / right mouse-down; no characters are read). Ctrl-C ends early.")
    // +1 s so the last 150 ms follow-ups land
    DispatchQueue.main.asyncAfter(deadline: .now() + .seconds(seconds) + .seconds(1)) { probeReport() }
    withExtendedLifetime(sigint) { CFRunLoopRun() }
    exit(0)
}
let probeSeconds = arg("--probe-targets", 0)
if probeSeconds > 0 { probeTargets(seconds: probeSeconds) }

enum Key { case text(String), code(CGKeyCode), chord(CGKeyCode, CGEventFlags) }
func keys(_ s: String) -> [Key] { s.map { .text(String($0)) } }

func post(_ k: Key, marker: Int64) {
    for down in [true, false] {
        let e: CGEvent?
        switch k {
        case .text(let s):
            e = CGEvent(keyboardEventSource: nil, virtualKey: 0, keyDown: down)
            let u = Array(s.utf16); e?.keyboardSetUnicodeString(stringLength: u.count, unicodeString: u)
        case .code(let c), .chord(let c, _):
            e = CGEvent(keyboardEventSource: nil, virtualKey: c, keyDown: down)
        }
        if case .chord(_, let flags) = k { e?.flags = flags } else { e?.flags = [] }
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
            if agentText.range(of: currentPattern, options: .regularExpression) != nil { completedAt = t }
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
func runCase(_ seq: [Key], marker: Int64 = benchMarker, timeoutMs: Int = 1000, pattern: String = literal(expected),
             done: @escaping (_ expanded: Bool, _ latencyNs: UInt64?, _ backspaces: Int, _ events: Int) -> Void) {
    guard textEditFrontmost() else { out("ABORT: TextEdit is no longer frontmost"); exit(3) }
    agentBackspaces = 0; agentText = ""; agentEvents = 0; completedAt = nil; lastKeyAt = 0; currentPattern = pattern + "$"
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
    var pattern: String? = nil // regex instead of `text`, for template output (dates, counters)
}
// Template fixtures from Scripts/gen-dataset.py. Each also runs --template-iterations times for a latency distribution.
struct TemplateCase { let name, shortcut, pattern: String }
let mluPattern: String = literal("Ünïcødé ✓\n") + "[0-9]{4}-[0-9]{2}-[0-9]{2}" + literal("\n日本語 👩🏽‍💻 end")
let templateCases: [TemplateCase] = [
    .init(name: "date '/kdate'", shortcut: "/kdate", pattern: "Year [0-9]{4} ✓"),
    .init(name: "counter '/kcnt'", shortcut: "/kcnt", pattern: "CNT-[0-9]{6}\\."),
    .init(name: "multiline unicode date '/kmlu'", shortcut: "/kmlu", pattern: mluPattern),
]
// Split into typed parts: older Swift compilers (CI macos-15) time out type-checking one large literal + map.
let backspaceSeq: [Key] = keys("/kx") + [Key.code(kDelete)] + keys("l")
let caretSeq: [Key] = keys("/k") + [Key.code(kLeft)] + keys("l")
let wordDeleteSeq: [Key] = keys(" see you brbx") + [Key.chord(kDelete, .maskAlternate)] + keys(" ") // K-01
let plainEdges: [Edge] = [
    .init(name: "plain shortcut", seq: keys("/kl"), marker: benchMarker, expect: true),
    .init(name: "rapid burst prefix 'abc/kl'", seq: keys("abc/kl"), marker: benchMarker, expect: true),
    .init(name: "backspace correction '/kx⌫l'", seq: backspaceSeq, marker: benchMarker, expect: true),
    .init(name: "caret move '/k←l' must not expand", seq: caretSeq, marker: benchMarker, expect: false),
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
    // Phase 10
    .init(name: "delimiter punctuation 'brb.'", seq: keys(" brb."), marker: benchMarker, expect: true, text: "be right back.", backspaces: 4),
    // beta.2
    .init(name: "word delete 'see you brbx⌥⌫␣' must not expand", seq: wordDeleteSeq, marker: benchMarker, expect: false),
]
let templateEdges: [Edge] = templateCases.map { (t: TemplateCase) -> Edge in
    Edge(name: "template \(t.name)", seq: keys(t.shortcut), marker: benchMarker, expect: true,
         backspaces: t.shortcut.count, pattern: t.pattern)
}
let edges: [Edge] = plainEdges + templateEdges

var edgeFailures = 0
var latencies: [UInt64] = []
var failures = 0
var badEvents = 0

func runEdges(_ i: Int) {
    guard i < edges.count else { out(""); runTemplates(0, 0); return }
    let e = edges[i]
    runCase(e.seq, marker: e.marker, timeoutMs: e.expect ? 1000 : 500, pattern: e.pattern ?? literal(e.text)) { expanded, _, bs, events in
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

var templateLatencies: [[UInt64]] = templateCases.map { _ in [] }
var templateFailures = 0
var counterValues: [Int] = []

/// Each template case `templateIterations` times; latency as for plain expansions (includes evaluation on templateQueue,
/// the two main-thread context checks and, for counters, the SQLite commit).
func runTemplates(_ c: Int, _ i: Int) {
    guard c < templateCases.count, templateIterations > 0 else { reportTemplates(); runStress(0); return }
    guard i < templateIterations else { runTemplates(c + 1, 0); return }
    let t = templateCases[c]
    runCase(keys(t.shortcut), timeoutMs: 2000, pattern: t.pattern) { expanded, lat, bs, _ in
        if expanded, bs == t.shortcut.count, let lat { templateLatencies[c].append(lat) } else { templateFailures += 1 }
        if expanded, t.shortcut == "/kcnt", let r = agentText.range(of: "[0-9]{6}(?=\\.$)", options: .regularExpression) {
            counterValues.append(Int(agentText[r]) ?? -1)
        }
        post(.code(36), marker: benchMarker)
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(gapMs)) { runTemplates(c, i + 1) }
    }
}

func reportTemplates() {
    guard templateIterations > 0 else { return }
    for (c, t) in templateCases.enumerated() {
        let s = templateLatencies[c].sorted()
        guard !s.isEmpty else { out("TEMPLATE_LATENCY_MS \(t.shortcut) n=0"); continue }
        out(String(format: "TEMPLATE_LATENCY_MS %@ n=%d p50=%.3f p95=%.3f max=%.3f min=%.3f", t.shortcut, s.count, pct(s, 0.50), pct(s, 0.95),
                   Double(s.last!) / 1e6, Double(s.first!) / 1e6))
    }
    // every number must be new and increasing (a reused number would be a duplicate invoice etc.)
    let monotonic = zip(counterValues, counterValues.dropFirst()).allSatisfy { $0 < $1 }
    if !monotonic { templateFailures += 1 }
    out("TEMPLATE_RESULT failures=\(templateFailures) counter_values=\(counterValues.count) counter_strictly_increasing=\(monotonic)")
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
    out("RESULT iterations=\(iterations) expanded=\(s.count) failed=\(failures) unexpected_event_counts=\(badEvents) edge_failures=\(edgeFailures) template_failures=\(templateFailures)")
    if !s.isEmpty {
        out(String(format: "LATENCY_MS p50=%.3f p95=%.3f p99=%.3f max=%.3f min=%.3f", pct(s, 0.50), pct(s, 0.95), pct(s, 0.99),
                   Double(s.last!) / 1e6, Double(s.first!) / 1e6))
    }
    exit(failures == 0 && badEvents == 0 && edgeFailures == 0 && templateFailures == 0 ? 0 : 1)
}

out("KeyloomBench: iterations=\(iterations) template-iterations=\(templateIterations) gap=\(gapMs)ms. Focus a TextEdit document; starting in 3 s.")
DispatchQueue.main.asyncAfter(deadline: .now() + 3) { runEdges(0) }
CFRunLoopRun()
