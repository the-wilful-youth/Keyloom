// KeyloomAgent — Phase 0: smallest agent that expands a predefined shortcut system-wide.
// Links CoreGraphics + Carbon.HIToolbox only (no AppKit/SwiftUI). Idles in CFRunLoopRun with no timers.
import Carbon.HIToolbox
import CoreGraphics
import KeyloomCore
import os

private let log = Logger(subsystem: "com.keyloom.agent", category: "agent")
/// Stamped on every event we post so our own tap ignores it (prevents recursive expansion).
private let selfMarker: Int64 = 0x4B4C_4F4D // "KLOM"

// shortcut: one hard-coded snippet; Phase 2 loads the index from SQLite.
private let index = ShortcutIndex(["/kl": "Keyloom expanded this ✓"])
private var buffer = TypingBuffer(capacity: index.longestShortcut)
private var tap: CFMachPort?
private var uniChars = [UniChar](repeating: 0, count: 8) // reused; no per-keystroke allocation
/// One private-state source for the process lifetime, used only on the main thread (expand runs on the main queue).
/// Suspected cause of a 16 KB VM-region-per-expansion leak when created per call (docs/BENCHMARKS.md §4).
private let eventSource = CGEventSource(stateID: .privateState)

/// Keys that move the caret or commit text: after them the buffer no longer reflects what precedes the caret.
private let resetKeys: Set<Int> = [
    kVK_Return, kVK_ANSI_KeypadEnter, kVK_Tab, kVK_Escape, kVK_ForwardDelete,
    kVK_LeftArrow, kVK_RightArrow, kVK_UpArrow, kVK_DownArrow,
    kVK_Home, kVK_End, kVK_PageUp, kVK_PageDown,
]

private func handleKeyDown(_ event: CGEvent) {
    if event.getIntegerValueField(.eventSourceUserData) == selfMarker { return }
    // Secure Input (password fields etc.): never track. macOS normally withholds these events anyway.
    if IsSecureEventInputEnabled() { buffer.reset(); return }
    // Cmd/Ctrl chords are commands, not text. Option is kept: many layouts type characters with it.
    if !event.flags.intersection([.maskCommand, .maskControl]).isEmpty { buffer.reset(); return }

    let keyCode = Int(event.getIntegerValueField(.keyboardEventKeycode))
    if keyCode == kVK_Delete { buffer.deleteLast(); return }
    if resetKeys.contains(keyCode) { buffer.reset(); return }

    var length = 0
    event.keyboardGetUnicodeString(maxStringLength: uniChars.count, actualStringLength: &length, unicodeString: &uniChars)
    // length 0 = dead key / composition in progress; control chars = not text. Be conservative and reset.
    guard length > 0, !uniChars[0..<length].contains(where: { $0 < 0x20 || $0 == 0x7F }) else { buffer.reset(); return }
    for ch in String(utf16CodeUnits: uniChars, count: length) { buffer.append(ch) }

    if let hit = index.match(buffer) {
        buffer.reset()
        // Return from the tap callback first; insertion runs on the next main-loop turn.
        DispatchQueue.main.async { expand(deleting: hit.shortcut.count, insert: hit.expansion) }
    }
}

private func post(_ event: CGEvent?) {
    guard let event else { return }
    event.flags = [] // don't inherit modifiers the user is still holding
    event.setIntegerValueField(.eventSourceUserData, value: selfMarker)
    event.post(tap: .cghidEventTap)
}

/// shortcut: synthetic-keystroke insertion only; Phase 3 adds AX and clipboard strategies and focus validation.
private func expand(deleting count: Int, insert text: String) {
    // Checked per match (rare), not per keystroke: a later grant takes effect without a relaunch.
    guard CGPreflightPostEventAccess() else {
        log.notice("match detected; PostEvent unavailable, expansion skipped")
        fputs("KeyloomAgent: match detected; PostEvent unavailable, expansion skipped\n", stderr)
        return
    }
    let source = eventSource
    for _ in 0..<count {
        post(CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_Delete), keyDown: true))
        post(CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_Delete), keyDown: false))
    }
    for chunk in unicodeChunks(text) {
        let units = Array(chunk.utf16)
        for down in [true, false] {
            let e = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
            e?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
            post(e)
        }
    }
    log.debug("expansion performed") // never log shortcut or body
}

private let callback: CGEventTapCallBack = { _, type, event, _ in
    switch type {
    case .keyDown:
        handleKeyDown(event)
    case .tapDisabledByTimeout, .tapDisabledByUserInput:
        buffer.reset()
        if let tap { CGEvent.tapEnable(tap: tap, enable: true) }
        log.notice("event tap re-enabled after system disabled it")
    default:
        buffer.reset() // mouse click: caret may have moved
    }
    return Unmanaged.passUnretained(event) // ignored for listen-only taps
}

// Only CoreGraphics APIs are used, so the gates are the two CG/TCC checks, not AXIsProcessTrusted().
// TCC attributes both to the *responsible* process: this bundle when launched via LaunchServices/launchd,
// otherwise the terminal/IDE that started it.
// shortcut: add an AXIsProcessTrusted() check in Phase 3 when AX insertion (AXUIElement) is introduced.
private func createTap() -> CFMachPort? {
    let mask: CGEventMask = [CGEventType.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown]
        .reduce(0) { $0 | (1 << $1.rawValue) }
    // Listen-only: the callback can never delay or swallow the user's typing. Needs Input Monitoring only.
    return CGEvent.tapCreate(tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
                             eventsOfInterest: mask, callback: callback, userInfo: nil)
}

private func say(_ s: String) { fputs("KeyloomAgent: \(s)\n", stderr) }

// `--diagnose`: read-only report (no permission prompts, no run loop). Listening and posting are checked separately.
if CommandLine.arguments.contains("--diagnose") {
    let listen = CGPreflightListenEventAccess()
    say("[listen] Input Monitoring preflight=\(listen)")
    let probe = createTap()
    say("[listen] listen-only event tap created=\(probe != nil)")
    if let probe { CFMachPortInvalidate(probe) }
    say("[post] PostEvent preflight=\(CGPreflightPostEventAccess())")
    exit(probe != nil ? 0 : 77)
}

// Listening is mandatory: without it the agent can do nothing, so exit and let launchd throttle restarts.
guard CGPreflightListenEventAccess() || CGRequestListenEventAccess() else {
    log.error("Input Monitoring not granted")
    say("Input Monitoring not granted. Enable KeyloomAgent in System Settings → Privacy & Security, then relaunch.")
    exit(77) // EX_NOPERM
}
// Posting is optional at startup: degraded mode keeps matching but skips insertion until PostEvent is granted.
if !CGPreflightPostEventAccess() {
    _ = CGRequestPostEventAccess() // registers the app in Settings / shows the prompt once
    log.error("PostEvent not granted; running degraded (no insertion)")
    say("PostEvent not granted; running degraded: shortcuts are detected but not expanded.")
}

guard let created = createTap() else {
    log.error("CGEvent.tapCreate failed")
    say("could not create event tap.")
    exit(1)
}
tap = created
CFRunLoopAddSource(CFRunLoopGetMain(), CFMachPortCreateRunLoopSource(nil, created, 0), .commonModes)
CGEvent.tapEnable(tap: created, enable: true)
log.info("agent running, \(index.count) snippet(s)")
say("event tap created and enabled")
CFRunLoopRun()
