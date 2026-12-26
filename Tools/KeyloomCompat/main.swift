// KeyloomCompat: automated application-compatibility harness for a running KeyloomAgent. Not shipped.
//
// For each installed target app it opens a DISPOSABLE document or field inside the run folder, types real key events
// (virtual keycodes from the current layout), lets the agent expand, reads the text back through Accessibility (or a
// clipboard copy that is restored afterwards) and records expected vs actual. Writes results.json, matrix.md and
// cases.md into --out.
//
// Safety rules (docs/development/compat-harness.md):
// - refuses to run unless fail-closed test isolation points at --db (never the real database);
// - before EVERY key it checks the frontmost app is the target and its focused window is the harness's own
//   ("keyloom-compat" in the title); otherwise the app is aborted and marked untested;
// - Terminal runs a zsh `vared` loop: typed lines only fill a shell variable, nothing is executed;
// - chat and mail apps are never driven (Return could send); nothing is submitted, no user document is opened;
// - Chrome and VS Code run as separate instances with profile folders inside the run folder.
// Needs one grant: Accessibility for KeyloomCompat.app (launch it through `open`, so the grant is its own).
import AppKit
import ApplicationServices
import Carbon.HIToolbox
import KeyloomCore
import KeyloomStorage
import notify

// MARK: - pure helpers (covered by --self-test)

enum Status: String, Codable { case verified, failed, unsupported, untested }

struct CaseResult: Codable {
    var app: String
    var caseID: String
    var status: Status
    var expected: String
    var actual: String
    var method: String
    var note: String
    var ms: Int
    var raw: String = "" // last 300 characters the app showed, for failures
}

/// Text after the last `marker` line, with line endings unified and trailing whitespace dropped (terminals pad lines,
/// Word ends every document with a paragraph mark). nil if the marker isn't there.
func extract(after marker: String, in text: String) -> String? {
    let unified = text.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
        .replacingOccurrences(of: "\u{2029}", with: "\n").replacingOccurrences(of: "\u{2028}", with: "\n")
    guard let r = unified.range(of: marker, options: .backwards) else { return nil }
    var rest = unified[r.upperBound...]
    if let nl = rest.firstIndex(of: "\n") { rest = rest[rest.index(after: nl)...] } else { rest = "" }
    var s = String(rest)
    while let last = s.unicodeScalars.last, CharacterSet.whitespacesAndNewlines.contains(last) { s.unicodeScalars.removeLast() }
    return s
}

/// Exact match on Unicode scalars; a canonically-equal result (the app re-normalised) is reported separately.
enum Match: Equatable { case exact, normalized, different }
func compare(_ actual: String, _ expected: String) -> Match {
    if Array(actual.unicodeScalars) == Array(expected.unicodeScalars) { return .exact }
    return actual == expected ? .normalized : .different // Swift String == is canonical equivalence
}

/// Two template lines: today's date, a time within ±2 min of `now`, and a counter that went up by exactly one.
func templateOK(_ s: String, now: Date = Date()) -> Bool {
    let lines = s.split(separator: "\n", omittingEmptySubsequences: false)
    guard lines.count == 2 else { return false }
    let re = try! NSRegularExpression(pattern: #"^date=(\d{4}-\d{2}-\d{2}) time=(\d{2}:\d{2}) n=(\d+)$"#)
    var ns: [Int] = []
    for line in lines {
        let l = String(line)
        guard let m = re.firstMatch(in: l, range: NSRange(l.startIndex..., in: l)) else { return false }
        func g(_ i: Int) -> String { String(l[Range(m.range(at: i), in: l)!]) }
        let f = DateFormatter(); f.locale = Locale(identifier: "en_US_POSIX"); f.dateFormat = "yyyy-MM-dd HH:mm"
        guard let when = f.date(from: g(1) + " " + g(2)), abs(when.timeIntervalSince(now)) <= 120 + 60 else { return false }
        ns.append(Int(g(3)) ?? -1)
    }
    return ns[1] == ns[0] + 1
}

/// The stress result as five pieces, each the expansion or the untouched shortcut; the number expanded, or nil if anything
/// else is there (erased or interleaved characters).
func stressPieces(_ s: String, body: String, shortcut: String = ";kplain", count: Int = 5) -> Int? {
    var rest = Substring(s), expanded = 0
    for _ in 0..<count {
        if rest.hasPrefix(body) { rest = rest.dropFirst(body.count); expanded += 1 }
        else if rest.hasPrefix(shortcut) { rest = rest.dropFirst(shortcut.count) }
        else { return nil }
    }
    return rest.isEmpty ? expanded : nil
}

func show(_ s: String) -> String {
    s.replacingOccurrences(of: "|", with: "\\|").replacingOccurrences(of: "\n", with: "⏎")
}

func selfTest() -> Never {
    precondition(extract(after: "KLC01", in: "banner\nKLC01\nKeyloom plain OK  \n") == "Keyloom plain OK")
    precondition(extract(after: "KLC02", in: "KLC02\r\nline 1\rline 2\u{2029}line 3\r") == "line 1\nline 2\nline 3")
    precondition(extract(after: "KLC03", in: "KLC03") == "")
    precondition(extract(after: "KLC09", in: "KLC01\nx") == nil)
    precondition(extract(after: "KLC01", in: "KLC01\nold\nKLC01\nnew") == "new") // last marker wins
    precondition(compare("caf\u{65}\u{301}", "caf\u{65}\u{301}") == .exact)
    precondition(compare("caf\u{e9}", "caf\u{65}\u{301}") == .normalized)
    precondition(compare("cafe", "café") == .different)
    let f = DateFormatter(); f.dateFormat = "yyyy-MM-dd'T'HH:mm"; let now = f.date(from: "2026-12-08T20:04")!
    precondition(templateOK("date=2026-12-08 time=20:04 n=7\ndate=2026-12-08 time=20:04 n=8", now: now))
    precondition(!templateOK("date=2026-12-08 time=20:04 n=7\ndate=2026-12-08 time=20:04 n=7", now: now))
    precondition(!templateOK("date=2026-12-08 time=20:04 n=7", now: now))
    precondition(!templateOK("date=2025-01-01 time=20:04 n=1\ndate=2025-01-01 time=20:04 n=2", now: now))
    precondition(show("a|b\nc") == "a\\|b⏎c")
    precondition(stressPieces("OKO;kOK", body: "OK", shortcut: ";k", count: 3) == nil)
    precondition(stressPieces("OK;kOK;kOK", body: "OK", shortcut: ";k", count: 5) == 3)
    precondition(stressPieces(";OKeyloom", body: "OK", shortcut: ";k", count: 1) == nil)
    print("self-test ok")
    exit(0)
}

// MARK: - arguments, logging

let args = CommandLine.arguments
func opt(_ name: String) -> String? {
    guard let i = args.firstIndex(of: name), i + 1 < args.count else { return nil }
    return args[i + 1]
}
if args.contains("--self-test") { selfTest() }

let outDir = URL(fileURLWithPath: opt("--out") ?? "", isDirectory: true)
let logURL = outDir.appendingPathComponent("harness.log")
func log(_ s: String) {
    let line = "\(ISO8601DateFormatter().string(from: Date())) \(s)\n"
    FileHandle.standardError.write(Data(line.utf8))
    if let h = try? FileHandle(forWritingTo: logURL) { h.seekToEndOfFile(); h.write(Data(line.utf8)); try? h.close() }
}
func fail(_ s: String, code: Int32 = 1) -> Never { log("ERROR: " + s); exit(code) }
func pause(_ s: Double) { RunLoop.current.run(until: Date().addingTimeInterval(s)) }

// MARK: - targets

enum Launch { case shared, isolated([String]) }
enum Doc { case file(ext: String), web, terminal }

struct Target {
    let key, name, bundleID, framework: String
    let doc: Doc
    let launch: Launch
    var unsafe: String? = nil // installed but never driven, with the reason
    /// The element that holds the caret. Pages and Word expose no text area (probe, 2026-12-08): their body is a
    /// scroll area / layout area without a value, so they are read through the clipboard.
    var editorRoles: Set<String> = [kAXTextAreaRole]
}

let targets: [Target] = [
    Target(key: "textedit", name: "TextEdit", bundleID: "com.apple.TextEdit", framework: "AppKit NSTextView", doc: .file(ext: "txt"), launch: .shared),
    Target(key: "pages", name: "Pages", bundleID: "com.apple.iWork.Pages", framework: "iWork text engine", doc: .file(ext: "rtf"), launch: .shared,
           editorRoles: [kAXTextAreaRole]), // needs the click into the body first (like Safari)
    Target(key: "xcode", name: "Xcode", bundleID: "com.apple.dt.Xcode", framework: "native code editor", doc: .file(ext: "txt"), launch: .shared),
    Target(key: "safari", name: "Safari", bundleID: "com.apple.Safari", framework: "WebKit", doc: .web, launch: .shared),
    Target(key: "chrome", name: "Google Chrome", bundleID: "com.google.Chrome", framework: "Chromium", doc: .web,
           launch: .isolated(["--no-first-run", "--no-default-browser-check", "--disable-sync", "--force-renderer-accessibility", "--new-window"])),
    Target(key: "vscode", name: "Visual Studio Code", bundleID: "com.microsoft.VSCode", framework: "Electron code editor", doc: .file(ext: "txt"),
           launch: .isolated(["--new-window", "--disable-workspace-trust", "--skip-welcome", "--skip-release-notes", "--force-renderer-accessibility"])),
    Target(key: "antigravity", name: "Antigravity IDE", bundleID: "com.google.antigravity-ide", framework: "Electron code editor (VS Code-based)",
           doc: .file(ext: "txt"),
           launch: .isolated(["--new-window", "--disable-workspace-trust", "--skip-welcome", "--skip-release-notes", "--force-renderer-accessibility"])),
    Target(key: "terminal", name: "Terminal", bundleID: "com.apple.Terminal", framework: "terminal (zsh line editor)", doc: .terminal, launch: .shared),
    Target(key: "word", name: "Microsoft Word", bundleID: "com.microsoft.Word", framework: "Microsoft Office", doc: .file(ext: "docx"), launch: .shared,
           editorRoles: [kAXTextAreaRole, "AXLayoutArea"]),
    Target(key: "discord", name: "Discord", bundleID: "com.hnc.Discord", framework: "Electron chat", doc: .web, launch: .shared,
           unsafe: "chat: Return or an inserted newline can send a message"),
    Target(key: "teams", name: "Microsoft Teams", bundleID: "com.microsoft.teams2", framework: "Electron/web chat", doc: .web, launch: .shared,
           unsafe: "chat: Return or an inserted newline can send a message"),
    Target(key: "mail", name: "Mail", bundleID: "com.apple.mail", framework: "native (WebKit compose)", doc: .web, launch: .shared,
           unsafe: "drafts sync to the mail account"),
    Target(key: "notes", name: "Notes", bundleID: "com.apple.Notes", framework: "native", doc: .web, launch: .shared,
           unsafe: "notes sync to the user's account"),
]

let caseIDs = ["delimiter", "plain", "multiline", "unicode", "template", "cursor", "rapid", "stress", "optDelete", "cmdDelete", "long", "max"]
let caseTitles = ["delimiter": "Delim", "plain": "Plain", "multiline": "Multi", "unicode": "Uni", "template": "Tpl",
                  "cursor": "Cur", "rapid": "Rapid ×5", "stress": "Stress ×5", "optDelete": "⌥⌫ (K-01)", "cmdDelete": "⌘⌫", "long": "Long 2k", "max": "Long 20k"]
let token = "keyloom-compat"
/// Snippet bodies as stored in the test database (read-only), so expectations never drift from the fixture.
var stored: [String: String] = [:]
func loadStored(db: String) {
    for shortcut in [";kplain", ";kml", ";kuni", "kdel", ";klong", ";kmax"] {
        let p = Process(), pipe = Pipe()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/sqlite3")
        p.arguments = ["-readonly", db, "select content from snippets where shortcut = '\(shortcut)' and deleted = 0 and enabled = 1"]
        p.standardOutput = pipe
        try? p.run(); p.waitUntilExit()
        var text = String(data: pipe.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8) ?? ""
        if text.hasSuffix("\n") { text.removeLast() }
        if !text.isEmpty { stored[shortcut] = text }
    }
}

func currentAgentStatus() -> AgentStatus {
    var token: Int32 = 0, state: UInt64 = 0
    notify_register_check(AgentStatus.notificationName, &token); notify_get_state(token, &state); notify_cancel(token)
    return AgentStatus(state: state)
}

// MARK: - keyboard

/// Character → (virtual keycode, modifiers) for the current layout, so apps receive real key events.
func buildKeymap() -> [Character: (CGKeyCode, CGEventFlags)] {
    guard let src = TISCopyCurrentKeyboardLayoutInputSource()?.takeRetainedValue(),
          let ptr = TISGetInputSourceProperty(src, kTISPropertyUnicodeKeyLayoutData) else { return [:] }
    let data = Unmanaged<CFData>.fromOpaque(ptr).takeUnretainedValue() as Data
    var map: [Character: (CGKeyCode, CGEventFlags)] = [:]
    data.withUnsafeBytes { raw in
        guard let base = raw.baseAddress else { return }
        let layout = base.assumingMemoryBound(to: UCKeyboardLayout.self)
        for (mods, flags) in [(UInt32(0), CGEventFlags()), (UInt32(shiftKey >> 8) & 0xFF, CGEventFlags.maskShift)] {
            for code in 0..<128 { // main block before keypad, so digits map to the top row
                var dead: UInt32 = 0, len = 0
                var chars = [UniChar](repeating: 0, count: 4)
                let st = UCKeyTranslate(layout, UInt16(code), UInt16(kUCKeyActionDown), mods, UInt32(LMGetKbdType()),
                                        OptionBits(kUCKeyTranslateNoDeadKeysBit), &dead, 4, &len, &chars)
                guard st == noErr, len == 1, let ch = String(utf16CodeUnits: chars, count: 1).first, map[ch] == nil else { continue }
                map[ch] = (CGKeyCode(code), flags)
            }
        }
    }
    return map
}

struct Aborted: Error { let reason: String }

final class Keyboard {
    let map = buildKeymap()
    let source = CGEventSource(stateID: .privateState)
    var targetPID: pid_t = 0

    /// The one gate in front of every event: the target app must be frontmost.
    func guardFront() throws {
        guard NSWorkspace.shared.frontmostApplication?.processIdentifier == targetPID else {
            throw Aborted(reason: "the target app lost focus (\(NSWorkspace.shared.frontmostApplication?.bundleIdentifier ?? "?") is frontmost)")
        }
    }

    /// Modifiers are pressed and released as their own keys around the key, as on a physical keyboard
    /// (some apps ignore a flag-only ⌘A/⌘C).
    func tap(_ code: CGKeyCode, _ flags: CGEventFlags = []) throws {
        try guardFront()
        let mods: [(CGEventFlags, Int)] = [(.maskShift, kVK_Shift), (.maskControl, kVK_Control), (.maskAlternate, kVK_Option), (.maskCommand, kVK_Command)]
        var held: CGEventFlags = []
        func post(_ key: CGKeyCode, _ down: Bool) {
            let e = CGEvent(keyboardEventSource: source, virtualKey: key, keyDown: down)
            e?.flags = held
            e?.post(tap: .cghidEventTap)
        }
        for (f, k) in mods where flags.contains(f) { held.insert(f); post(CGKeyCode(k), true) }
        post(code, true); post(code, false)
        for (f, k) in mods.reversed() where flags.contains(f) { held.remove(f); post(CGKeyCode(k), false) }
    }

    func type(_ s: String, gap: Double) throws {
        for ch in s {
            if ch == "\n" { try tap(CGKeyCode(kVK_Return)) } else {
                guard let k = map[ch] else { throw Aborted(reason: "no key for \(ch) on this layout") }
                try tap(k.0, k.1)
            }
            pause(gap)
        }
    }
}

// MARK: - Accessibility

func ax(_ e: AXUIElement, _ attr: String) -> AnyObject? {
    var v: AnyObject?
    return AXUIElementCopyAttributeValue(e, attr as CFString, &v) == .success ? v : nil
}
func axString(_ e: AXUIElement, _ attr: String) -> String? { ax(e, attr) as? String }
func children(_ e: AXUIElement) -> [AXUIElement] { (ax(e, kAXChildrenAttribute) as? [AXUIElement]) ?? [] }

/// Breadth-first, bounded: the first element with one of `roles`.
func find(in root: AXUIElement, roles: Set<String>, limit: Int = 4000) -> AXUIElement? {
    var queue = [root], seen = 0
    while !queue.isEmpty, seen < limit {
        let e = queue.removeFirst(); seen += 1
        if let r = axString(e, kAXRoleAttribute), roles.contains(r) { return e }
        queue.append(contentsOf: children(e))
    }
    return nil
}

func ourWindow(_ app: AXUIElement) -> AXUIElement? {
    ((ax(app, kAXWindowsAttribute) as? [AXUIElement]) ?? []).first { (axString($0, kAXTitleAttribute) ?? "").contains(token) }
}

// Never a text FIELD: it may be an address or search bar, where Return navigates (Target.editorRoles).

// MARK: - session per app

final class Session {
    let target: Target
    let appURL: URL
    let version: String
    let kb: Keyboard
    var running: NSRunningApplication?
    var axApp: AXUIElement?
    var launchedByUs = false
    var method = "ax"
    var sinkPIDFile: URL?
    /// Terminal only: every line the zsh sink accepted (Return), one per line. Evidence that nothing was submitted.
    var acceptedFile: URL?
    func lastAccepted() -> String {
        let lines = acceptedFile.flatMap { try? String(contentsOf: $0, encoding: .utf8) }?.split(separator: "\n") ?? []
        return lines.last.map(String.init) ?? ""
    }
    func acceptedCount() -> Int {
        acceptedFile.flatMap { try? String(contentsOf: $0, encoding: .utf8) }.map { $0.split(separator: "\n", omittingEmptySubsequences: false).count - 1 } ?? 0
    }
    var results: [CaseResult] = []

    init(target: Target, appURL: URL, kb: Keyboard) {
        self.target = target; self.appURL = appURL; self.kb = kb
        let info = Bundle(url: appURL)?.infoDictionary ?? [:]
        version = "\(info["CFBundleShortVersionString"] as? String ?? "?") (\(info["CFBundleVersion"] as? String ?? "?"))"
    }

    // Disposable document inside the run folder.
    func makeDocument() throws -> URL {
        let docs = outDir.appendingPathComponent("docs", isDirectory: true)
        try FileManager.default.createDirectory(at: docs, withIntermediateDirectories: true)
        let base = docs.appendingPathComponent("\(token)-\(target.key)")
        switch target.doc {
        case .file(let ext):
            let url = base.appendingPathExtension(ext)
            switch ext {
            case "rtf": try #"{\rtf1\ansi\deff0 {\fonttbl {\f0 Helvetica;}}\f0\fs24 \par}"#.write(to: url, atomically: true, encoding: .utf8)
            case "docx":
                let txt = base.appendingPathExtension("seed.txt")
                try "".write(to: txt, atomically: true, encoding: .utf8)
                let p = Process()
                p.executableURL = URL(fileURLWithPath: "/usr/bin/textutil")
                p.arguments = ["-convert", "docx", "-output", url.path, txt.path]
                try p.run(); p.waitUntilExit()
                guard p.terminationStatus == 0 else { throw Aborted(reason: "textutil could not create the .docx") }
            default: try "".write(to: url, atomically: true, encoding: .utf8)
            }
            return url
        case .web:
            let url = base.appendingPathExtension("html")
            // No <form>, no script, no network: a text area that can't submit anywhere.
            try """
            <!doctype html><meta charset="utf-8"><title>\(token)-\(target.key)</title>
            <p>Keyloom compatibility test field (disposable; nothing is submitted).</p>
            <textarea id="t" autofocus style="width:95%;height:80vh;font:16px monospace"></textarea>
            """.write(to: url, atomically: true, encoding: .utf8)
            return url
        case .terminal:
            let url = base.appendingPathExtension("command")
            let pidFile = base.appendingPathExtension("pid")
            sinkPIDFile = pidFile
            acceptedFile = base.appendingPathExtension("accepted")
            // vared only edits a variable; Return accepts the line into it and the loop discards it. Nothing runs.
            try """
            #!/bin/zsh -f
            setopt COMBINING_CHARS # as macOS /etc/zshrc does; `zsh -f` skips it
            print -n '\\e]0;\(token)-terminal\\a'
            print 'Keyloom compatibility sink: typed lines go into a variable and are discarded; nothing is executed.'
            print $$ > '\(pidFile.path)'
            while :; do l=; vared -p '' l || break; print -r -- "$l" >> '\(base.appendingPathExtension("accepted").path)'; done
            """.write(to: url, atomically: true, encoding: .utf8)
            try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: url.path)
            return url
        }
    }

    func open() throws {
        let doc = try makeDocument()
        launchedByUs = NSRunningApplication.runningApplications(withBundleIdentifier: target.bundleID).isEmpty
        let cfg = NSWorkspace.OpenConfiguration()
        cfg.activates = true
        let done = DispatchSemaphore(value: 0)
        // Written by the completion handler before `done.signal()`, read only after `done.wait`: the semaphore orders them.
        nonisolated(unsafe) var opened: NSRunningApplication?, error: Error?
        switch target.launch {
        case .shared:
            NSWorkspace.shared.open([doc], withApplicationAt: appURL, configuration: cfg) { a, e in opened = a; error = e; done.signal() }
        case .isolated(let extra):
            let profile = outDir.appendingPathComponent("profiles/\(target.key)", isDirectory: true)
            try FileManager.default.createDirectory(at: profile, withIntermediateDirectories: true)
            var a = extra
            if ["vscode", "antigravity"].contains(target.key) {
                let user = profile.appendingPathComponent("User", isDirectory: true)
                try FileManager.default.createDirectory(at: user, withIntermediateDirectories: true)
                // Screen-reader mode exposes the text to Accessibility; suggestions off so Return is always a newline.
                try """
                {"editor.accessibilitySupport": "on", "editor.quickSuggestions": {"other": false, "comments": false, "strings": false},
                 "editor.suggestOnTriggerCharacters": false, "editor.acceptSuggestionOnEnter": "off", "editor.wordBasedSuggestions": "off",
                 "workbench.startupEditor": "none", "telemetry.telemetryLevel": "off", "update.mode": "none",
                 "extensions.autoCheckUpdates": false, "security.workspace.trust.enabled": false, "window.restoreWindows": "none"}
                """.write(to: user.appendingPathComponent("settings.json"), atomically: true, encoding: .utf8)
                a += ["--user-data-dir", profile.path, "--extensions-dir", profile.appendingPathComponent("ext").path, doc.path]
            } else {
                a += ["--user-data-dir=\(profile.path)", doc.absoluteString]
            }
            cfg.arguments = a
            cfg.createsNewApplicationInstance = true
            launchedByUs = true
            NSWorkspace.shared.openApplication(at: appURL, configuration: cfg) { a, e in opened = a; error = e; done.signal() }
        }
        guard done.wait(timeout: .now() + 60) == .success else { throw Aborted(reason: "the app didn't open within 60 s") }
        if let error { throw Aborted(reason: "open failed: \(error.localizedDescription)") }
        guard let opened else { throw Aborted(reason: "open returned no app") }
        running = opened
        kb.targetPID = opened.processIdentifier
        let a = AXUIElementCreateApplication(opened.processIdentifier)
        AXUIElementSetMessagingTimeout(a, 3)
        // Ask Chromium/Electron to build their accessibility tree (no effect elsewhere).
        AXUIElementSetAttributeValue(a, "AXManualAccessibility" as CFString, kCFBooleanTrue)
        AXUIElementSetAttributeValue(a, "AXEnhancedUserInterface" as CFString, kCFBooleanTrue)
        axApp = a
    }

    /// Brings our window forward and puts the caret in its text area. Throws unless it ends up focused there.
    func focus() throws {
        guard let a = axApp else { throw Aborted(reason: "no app") }
        let deadline = Date().addingTimeInterval(90)
        var window: AXUIElement?
        while window == nil, Date() < deadline { window = ourWindow(a); if window == nil { pause(0.5) } }
        guard let window else { throw Aborted(reason: "the test window never appeared") }
        AXUIElementSetAttributeValue(a, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        AXUIElementPerformAction(window, kAXRaiseAction as CFString)
        AXUIElementSetAttributeValue(window, kAXMainAttribute as CFString, kCFBooleanTrue)
        pause(1.0)
        if focusedText() == nil, let field = find(in: window, roles: target.editorRoles) {
            AXUIElementSetAttributeValue(field, kAXFocusedAttribute as CFString, kCFBooleanTrue)
            pause(0.5)
            if focusedText() == nil, let p = ax(field, kAXPositionAttribute), let s = ax(field, kAXSizeAttribute) {
                var pt = CGPoint.zero, sz = CGSize.zero
                AXValueGetValue(p as! AXValue, .cgPoint, &pt); AXValueGetValue(s as! AXValue, .cgSize, &sz)
                try kb.guardFront()
                let c = CGPoint(x: pt.x + min(40, sz.width / 2), y: pt.y + min(40, sz.height / 2))
                for t in [CGEventType.leftMouseDown, .leftMouseUp] {
                    CGEvent(mouseEventSource: kb.source, mouseType: t, mouseCursorPosition: c, mouseButton: .left)?.post(tap: .cghidEventTap)
                }
                pause(0.5)
            }
        }
        if focusedText() == nil { try click(window) } // Safari builds its page tree only once the page is clicked
        try guardWindow()
        guard focusedText() != nil else { throw Aborted(reason: "couldn't put the caret in the test field") }
    }

    /// One click in the middle of the harness's own window (its content is the disposable text area), after the guard.
    func click(_ window: AXUIElement) throws {
        guard let p = ax(window, kAXPositionAttribute), let z = ax(window, kAXSizeAttribute) else { return }
        var pt = CGPoint.zero, sz = CGSize.zero
        AXValueGetValue(p as! AXValue, .cgPoint, &pt); AXValueGetValue(z as! AXValue, .cgSize, &sz)
        try guardWindow(caret: false)
        let c = CGPoint(x: pt.x + sz.width / 2, y: pt.y + sz.height * 0.6)
        for t in [CGEventType.leftMouseDown, .leftMouseUp] {
            CGEvent(mouseEventSource: kb.source, mouseType: t, mouseCursorPosition: c, mouseButton: .left)?.post(tap: .cghidEventTap)
        }
        pause(1.0)
    }

    func focusedText() -> AXUIElement? {
        guard let a = axApp, let f = ax(a, kAXFocusedUIElementAttribute) else { return nil }
        let e = f as! AXUIElement
        return target.editorRoles.contains(axString(e, kAXRoleAttribute) ?? "") ? e : nil
    }

    /// Frontmost + our window focused (+ the caret in its editor, except for cleanup's ⌘S/⌘W).
    func guardWindow(caret: Bool = true) throws {
        try kb.guardFront()
        let w = axApp.flatMap { ax($0, kAXFocusedWindowAttribute) }.map { $0 as! AXUIElement }
        let title = w.flatMap { axString($0, kAXTitleAttribute) } ?? "none"
        guard title.contains(token) else { throw Aborted(reason: "the focused window isn't the harness's test window (\(title))") }
        guard !caret || focusedText() != nil else {
            let role = axApp.flatMap { ax($0, kAXFocusedUIElementAttribute) }.flatMap { axString($0 as! AXUIElement, kAXRoleAttribute) } ?? "none"
            throw Aborted(reason: "the caret isn't in the test text area (focused: \(role))")
        }
    }

    func readAX() -> String? { focusedText().flatMap { axString($0, kAXValueAttribute) } }

    /// ⌘A ⌘C, read, collapse the selection with →, then put the user's clipboard back exactly (every item and type).
    func readClipboard() throws -> String? {
        let pb = NSPasteboard.general
        let saved: [NSPasteboardItem] = (pb.pasteboardItems ?? []).map { item in
            let copy = NSPasteboardItem()
            for t in item.types { if let d = item.data(forType: t) { copy.setData(d, forType: t) } }
            return copy
        }
        let before = pb.changeCount
        try kb.tap(CGKeyCode(kVK_ANSI_A), .maskCommand)
        try kb.tap(CGKeyCode(kVK_ANSI_C), .maskCommand)
        let deadline = Date().addingTimeInterval(1.5)
        while pb.changeCount == before, Date() < deadline { pause(0.05) }
        let text = pb.changeCount == before ? nil : pb.string(forType: .string)
        try kb.tap(CGKeyCode(kVK_RightArrow))
        pb.clearContents()
        if !saved.isEmpty { pb.writeObjects(saved) }
        return text
    }

    func read() throws -> String? { method == "ax" ? readAX() : try readClipboard() }

    /// Decides how this app's text can be read: a marker must come back through AX, else through the clipboard.
    func chooseMethod() throws {
        try kb.type("KLC00\n", gap: 0.03)
        pause(0.6)
        if extract(after: "KLC00", in: readAX() ?? "") != nil { method = "ax"; return }
        if extract(after: "KLC00", in: try readClipboard() ?? "") != nil { method = "clipboard"; return }
        method = "none"
    }

    // MARK: cases

    func run(gap: Double, rapidGap: Double, cases: [String], repeats: Int) {
        var index = 0
        var control: [String: String] = [:]
        for id in Array(repeating: cases, count: repeats).flatMap({ $0 }) {
            index += 1
            let marker = String(format: "KLC%03d", index)
            let t0 = Date()
            do {
                try guardWindow()
                try kb.type(marker + "\n", gap: gap)
                pause(0.3)
                if method == "none" {
                    record(id, .unsupported, "", "", "the text can't be read back (no Accessibility value, no clipboard copy)"); continue
                }
                switch id {
                case "delimiter":
                    try kb.type("kdel ", gap: gap)
                    let want = stored["kdel"]!
                    let a = try settle(marker) { $0.hasPrefix(want) }
                    let ok = a.hasPrefix(want) && !a.contains("kdel")
                    record(id, ok ? .verified : .failed, want, a, "positive control for the delimiter trigger", t0)
                case "plain": try simple(id, marker, ";kplain", stored[";kplain"]!, gap, t0)
                case "multiline":
                    guard case .terminal = target.doc else { try simple(id, marker, ";kml", stored[";kml"]!, gap, t0); break }
                    // TerminalSafety: never typed into a terminal; the shortcut stays, the agent flags it, nothing is submitted.
                    let before = acceptedCount()
                    try kb.type(";kml", gap: gap)
                    pause(1.5)
                    let a = extract(after: marker, in: try read() ?? "") ?? ""
                    let flagged = currentAgentStatus().multilineBlocked, submitted = acceptedCount() - before
                    let ok = a == ";kml" && flagged && submitted == 0
                    record(id, ok ? .verified : .failed, ";kml (refused in a terminal)", a,
                           "agent blocked flag: \(flagged); lines submitted to the shell: \(submitted)", t0)
                case "unicode": try simple(id, marker, ";kuni", stored[";kuni"]!, gap, t0)
                case "template":
                    try kb.type(";ktpl", gap: gap)
                    _ = try settle(marker) { $0.hasPrefix("date=") && $0.contains(" n=") }
                    try kb.type("\n;ktpl", gap: gap)
                    let a = try settle(marker) { templateOK($0) }
                    record(id, templateOK(a) ? .verified : .failed, "date=<today> time=<now> n=N⏎date=<today> time=<now> n=N+1", a, "", t0)
                case "cursor":
                    try kb.type(";kcur", gap: gap)
                    _ = try settle(marker) { $0 == "<b></b>" }
                    try kb.type("X", gap: gap)
                    let a = try settle(marker) { $0 == "<b>X</b>" }
                    record(id, a == "<b>X</b>" ? .verified : .failed, "<b>X</b>", a, "caret placed at {cursor}, then X typed", t0)
                    for _ in 0..<4 { try kb.tap(CGKeyCode(kVK_RightArrow)); pause(gap) } // past "</b>", so later cases start clean
                case "rapid", "stress":
                    // rapid: a fast burst (40 ms/key, ~3× a 100 wpm typist); stress: keys arrive while the agent is still inserting.
                    let want = String(repeating: stored[";kplain"]!, count: 5)
                    let g = id == "rapid" ? burstGap : rapidGap
                    try kb.type(String(repeating: ";kplain", count: 5), gap: g)
                    var a = try settle(marker, timeout: 6) { $0 == want }
                    if id == "rapid" {
                        record(id, a == want ? .verified : .failed, want, a, "35 keys at \(Int(g * 1000)) ms/key, no wait between shortcuts", t0)
                    } else {
                        // Safety, not speed: each shortcut is either expanded or left exactly as typed (skipped because
                        // typing continued). Anything else means characters were erased or interleaved.
                        pause(1); a = extract(after: marker, in: try read() ?? "") ?? a
                        let body = stored[";kplain"]!
                        let pieces = stressPieces(a, body: body)
                        record(id, pieces != nil ? .verified : .failed, "5 × (\(body) or ;kplain)", a,
                               "\(pieces ?? -1) of 5 expanded; 35 keys at \(Int(g * 1000)) ms/key", t0)
                    }
                case "optDelete", "cmdDelete":
                    // Control first: the same keys with a word that isn't a shortcut give this app's own ⌥⌫/⌘⌫ result.
                    let flag: CGEventFlags = id == "optDelete" ? .maskAlternate : .maskCommand
                    try kb.type("see you zzzzx", gap: gap)
                    try kb.tap(CGKeyCode(kVK_Delete), flag); pause(gap)
                    try kb.type(" ", gap: gap)
                    pause(0.8)
                    let c = extract(after: marker, in: try read() ?? "") ?? ""
                    control[id] = c
                    let m2 = marker + "b"
                    try kb.type("\n" + m2 + "\n", gap: gap)
                    try kb.type("see you kdelx", gap: gap)
                    try kb.tap(CGKeyCode(kVK_Delete), flag); pause(gap)
                    try kb.type(" ", gap: gap)
                    pause(1.2) // a wrong expansion would arrive in this window
                    let a = extract(after: m2, in: try read() ?? "") ?? ""
                    let want = c.replacingOccurrences(of: "zzzz", with: "kdel")
                    let ok = a == want && !a.contains(stored["kdel"]!)
                    record(id, ok ? .verified : .failed, want, a, "expected = this app's own result for the same keys on a non-shortcut word", t0)
                case "long", "max":
                    // Numbered tokens: a dropped, doubled or reordered event shows up as a token mismatch (P1-1).
                    let shortcut = id == "long" ? ";klong" : ";kmax"
                    let want = stored[shortcut]!.split(whereSeparator: \.isWhitespace)
                    try kb.type(shortcut, gap: gap)
                    if case .terminal = target.doc {
                        // Ground truth from the shell: Return hands the line to the sink's variable (nothing runs) and the
                        // sink records it. The agent's events are all queued before this Return, so it lands after them.
                        let before = acceptedCount()
                        pause(2); try kb.tap(CGKeyCode(kVK_Return))
                        let deadline = Date().addingTimeInterval(90)
                        while acceptedCount() == before, Date() < deadline { pause(0.5) }
                        let line = lastAccepted()
                        let got = line.split(whereSeparator: \.isWhitespace)
                        record(id, got == want ? .verified : .failed, "\(want.count) tokens in order",
                               got == want ? "\(got.count) tokens in order" : "\(got.count) tokens; first \(got.first ?? "-"), last \(got.last ?? "-")",
                               "\(stored[shortcut]!.count) characters; read from the shell's own record of the line", t0)
                        break
                    }
                    var a = try settle(marker, timeout: 90) { $0.split(whereSeparator: \.isWhitespace) == want }
                    var via = method
                    if a.split(whereSeparator: \.isWhitespace) != want, method == "ax" { // AX may expose only part of a long line
                        a = extract(after: marker, in: try readClipboard() ?? "") ?? a; via = "clipboard"
                    }
                    let got = a.split(whereSeparator: \.isWhitespace)
                    let firstBad = zip(got, want).enumerated().first { $0.element.0 != $0.element.1 }.map { $0.offset }.map { "first mismatch at token \($0 + 1)" } ?? (got.count == want.count ? "" : "\(got.count) of \(want.count) tokens")
                    record(id, got == want ? .verified : .failed, "\(want.count) tokens in order", got == want ? "\(got.count) tokens in order" : firstBad,
                           "\(stored[shortcut]!.count) characters; read via \(via)", t0)
                default: break
                }
            } catch let e as Aborted {
                record(id, .untested, "", "", "aborted: \(e.reason)")
                for rest in cases.drop(while: { $0 != id }).dropFirst() { record(rest, .untested, "", "", "aborted earlier: \(e.reason)") }
                return
            } catch {
                record(id, .untested, "", "", "error: \(error)")
            }
        }
    }

    func simple(_ id: String, _ marker: String, _ shortcut: String, _ want: String, _ gap: Double, _ t0: Date) throws {
        try kb.type(shortcut, gap: gap)
        let a = try settle(marker) { compare($0, want) != .different }
        switch compare(a, want) {
        case .exact: record(id, .verified, want, a, "", t0)
        case .normalized: record(id, .verified, want, a, "canonically equal; the app re-normalised the Unicode", t0)
        case .different: record(id, .failed, want, a, "", t0)
        }
    }

    /// Polls until `done` holds (AX) or waits once (clipboard), then returns the text after the marker.
    func settle(_ marker: String, timeout: Double = 4, _ done: (String) -> Bool) throws -> String {
        if method == "clipboard" { pause(1.5); return extract(after: marker, in: try read() ?? "") ?? "" }
        let deadline = Date().addingTimeInterval(timeout)
        var last = ""
        while Date() < deadline {
            last = extract(after: marker, in: readAX() ?? "") ?? ""
            if done(last) { pause(0.3); return extract(after: marker, in: readAX() ?? "") ?? last } // catch late extra events
            pause(0.1)
        }
        return last
    }

    func record(_ id: String, _ s: Status, _ expected: String, _ actual: String, _ note: String, _ t0: Date? = nil) {
        let ms = t0.map { Int(Date().timeIntervalSince($0) * 1000) } ?? 0
        let raw = s == .failed && method == "ax" ? String((readAX() ?? "").suffix(300)) : ""
        results.append(CaseResult(app: target.name, caseID: id, status: s, expected: expected, actual: actual, method: method, note: note, ms: ms, raw: raw))
        log("\(target.key) \(id): \(s.rawValue)\(s == .failed ? " expected=\(show(expected)) actual=\(show(actual))" : "") \(note)")
    }

    // MARK: cleanup: never saves outside the run folder, never closes a window that isn't ours

    func cleanup() {
        guard let a = axApp, let app = running else { return }
        if case .terminal = target.doc, let f = sinkPIDFile,
           let pid = Int32((try? String(contentsOf: f, encoding: .utf8))?.trimmingCharacters(in: .whitespacesAndNewlines) ?? "") {
            kill(pid, SIGTERM); pause(1)
        }
        if case .isolated = target.launch {
            if ["vscode", "antigravity"].contains(target.key), (try? guardWindow(caret: false)) != nil { try? kb.tap(CGKeyCode(kVK_ANSI_S), .maskCommand); pause(1) }
            app.terminate(); pause(3)
            if !app.isTerminated { app.forceTerminate() }
            return
        }
        if (try? guardWindow(caret: false)) != nil {
            if ["textedit", "xcode"].contains(target.key) { try? kb.tap(CGKeyCode(kVK_ANSI_S), .maskCommand); pause(1) }
            try? kb.tap(CGKeyCode(kVK_ANSI_W), .maskCommand)
            pause(1.5)
            dismissSheet(a)
        }
        if ourWindow(a) != nil { log("\(target.key): test window left open (close it without saving)") }
        if launchedByUs { app.terminate(); pause(2) }
    }

    /// Only buttons that discard: on our own window's sheet or the app's dialog.
    func dismissSheet(_ a: AXUIElement) {
        let discard = ["Don’t Save", "Don't Save", "Delete", "Discard", "Revert Changes", "Close Page", "Leave Page"]
        for _ in 0..<6 {
            let windows = (ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? []
            for w in windows where (axString(w, kAXTitleAttribute) ?? "").contains(token) || axString(w, kAXSubroleAttribute) == "AXDialog" {
                var q = children(w), n = 0
                while !q.isEmpty, n < 500 {
                    let e = q.removeFirst(); n += 1
                    if axString(e, kAXRoleAttribute) == kAXButtonRole, let t = axString(e, kAXTitleAttribute), discard.contains(t) {
                        AXUIElementPerformAction(e, kAXPressAction as CFString); log("\(target.key): pressed \"\(t)\""); return
                    }
                    q.append(contentsOf: children(e))
                }
            }
            pause(0.5)
        }
    }
}

// MARK: - reports

func writeReports(_ rows: [(Target, String, String, [CaseResult])]) {
    let all = rows.flatMap { $0.3 }
    let enc = JSONEncoder(); enc.outputFormatting = [.prettyPrinted, .sortedKeys]
    try? enc.encode(all).write(to: outDir.appendingPathComponent("results.json"))
    func cell(_ r: CaseResult?) -> String {
        switch r?.status {
        case .verified?: return "verified"
        case .failed?: return "**FAILED**"
        case .unsupported?: return "unsupported"
        case .untested?, nil: return "untested"
        }
    }
    var m = "# Keyloom application compatibility matrix (automated)\n\n"
    m += "- Run: \(ISO8601DateFormatter().string(from: Date()))\n- macOS \(ProcessInfo.processInfo.operatingSystemVersionString)\n"
    m += "- Keyloom: \(opt("--keyloom") ?? "?")\n- Test database: \(opt("--db") ?? "?")\n\n"
    m += "Legend: **verified** = expected text read back; **FAILED** = mismatch (see cases.md); **unsupported** = can't be checked in this app; **untested** = not run (reason in Notes).\n\n"
    m += "| App | Version | Framework | Read via | " + caseIDs.map { caseTitles[$0]! }.joined(separator: " | ") + " | Notes |\n"
    m += "|" + String(repeating: "---|", count: caseIDs.count + 5) + "\n"
    for (t, version, note, rs) in rows {
        let method = rs.first?.method ?? "–"
        m += "| \(t.name) | \(version) | \(t.framework) | \(method) | " + caseIDs.map { id -> String in
            let all = rs.filter { $0.caseID == id }
            guard all.count > 1 else { return cell(all.first) }
            let ok = all.filter { $0.status == .verified }.count
            return ok == all.count ? "verified \(ok)/\(all.count)" : "**FAILED \(all.count - ok)/\(all.count)**"
        }.joined(separator: " | ") + " | \(note) |\n"
    }
    try? m.write(to: outDir.appendingPathComponent("matrix.md"), atomically: true, encoding: .utf8)
    var c = "# Cases: expected vs actual\n\n| App | Case | Status | Expected | Actual | Read via | ms | Note |\n|---|---|---|---|---|---|---|---|\n"
    for r in all {
        c += "| \(r.app) | \(r.caseID) | \(r.status.rawValue) | \(show(r.expected)) | \(show(r.actual)) | \(r.method) | \(r.ms) | \(show(r.note))\(r.raw.isEmpty ? "" : " — screen: `" + show(r.raw) + "`") |\n"
    }
    try? c.write(to: outDir.appendingPathComponent("cases.md"), atomically: true, encoding: .utf8)
}

// MARK: - main

guard opt("--out") != nil else { fail("usage: KeyloomCompat --out DIR --db TEST_DB [--apps a,b] [--gap-ms 30] [--rapid-gap-ms 12] | --self-test | --list", code: 64) }
try? FileManager.default.createDirectory(at: outDir, withIntermediateDirectories: true)
FileManager.default.createFile(atPath: logURL.path, contents: nil)

func installed(_ t: Target) -> URL? { NSWorkspace.shared.urlForApplication(withBundleIdentifier: t.bundleID) }

if args.contains("--list") {
    log("Accessibility granted to KeyloomCompat: \(AXIsProcessTrusted())")
    for t in targets { log("\(t.key): \(installed(t)?.path ?? "not installed")\(t.unsafe.map { " (never driven: \($0))" } ?? "")") }
    exit(0)
}

// --windows BUNDLE_ID: window titles only. --probe KEY: open the disposable document, dump its Accessibility
// structure (roles, no text), close it. Neither types anything into a document; both need Accessibility.
func describe(_ e: AXUIElement) -> String {
    let role = axString(e, kAXRoleAttribute) ?? "?", sub = axString(e, kAXSubroleAttribute).map { "/" + $0 } ?? ""
    let label = (axString(e, kAXTitleAttribute) ?? axString(e, kAXDescriptionAttribute) ?? "").prefix(40)
    let value = ax(e, kAXValueAttribute).map { v in (v as? String).map { "value \($0.count) chars" } ?? "value \(type(of: v))" } ?? "no value"
    var settable: DarwinBoolean = false
    AXUIElementIsAttributeSettable(e, kAXFocusedAttribute as CFString, &settable)
    return "\(role)\(sub) \"\(label)\" \(value)\(settable.boolValue ? " focusable" : "")"
}
// --dump BUNDLE_ID: read-only listing of that app's windows (roles, labels, values), e.g. which System Settings rows
// exist and whether their switches are on. Types and clicks nothing.
// --counter-probe: is the window server's key-down counter updated synchronously when a key is posted, and does it move
// while nobody types? Posts F19 (no function) 20 times. Evidence for the agent's typing-continued check.
// --open-permissions N: opens Keyloom → Settings → Permissions N times (closing it in between), so the watcher can see
// what the rows show on opening. Keys go only to Keyloom, only while it is frontmost.
if let times = opt("--open-permissions").flatMap(Int.init) {
    let kb = Keyboard()
    guard let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.keyloom.app") else { fail("Keyloom not installed") }
    for i in 1...times {
        let cfg = NSWorkspace.OpenConfiguration(); cfg.activates = true
        let done = DispatchSemaphore(value: 0); nonisolated(unsafe) var app: NSRunningApplication? // ordered by `done`
        NSWorkspace.shared.openApplication(at: url, configuration: cfg) { a, _ in app = a; done.signal() }
        _ = done.wait(timeout: .now() + 30)
        guard let app else { fail("Keyloom didn't open") }
        kb.targetPID = app.processIdentifier
        let a = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetAttributeValue(a, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        pause(1.5)
        do {
            try kb.tap(CGKeyCode(kVK_ANSI_Comma), .maskCommand) // Settings…
            pause(1.5)
            var pressed = false
            for w in (ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? [] {
                var q = [w], n = 0
                while !q.isEmpty, n < 1500, !pressed {
                    let e = q.removeFirst(); n += 1
                    if (axString(e, kAXTitleAttribute) ?? axString(e, kAXDescriptionAttribute)) == "Permissions",
                       ["AXButton", "AXRadioButton", "AXTab", "AXCheckBox"].contains(axString(e, kAXRoleAttribute) ?? "") {
                        AXUIElementPerformAction(e, kAXPressAction as CFString); pressed = true
                    }
                    q.append(contentsOf: children(e))
                }
            }
            log("open \(i): Permissions tab pressed: \(pressed)")
            pause(6) // the watcher samples every 250 ms
            try kb.tap(CGKeyCode(kVK_ANSI_W), .maskCommand) // close Settings
            pause(2)
            NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.apple.finder").map { NSWorkspace.shared.openApplication(at: $0, configuration: .init()) }
            pause(2) // Keyloom inactive before the next opening
        } catch { log("open \(i): \(error)") }
    }
    exit(0)
}
if args.contains("--counter-probe") {
    func count() -> UInt32 { CGEventSource.counterForEventType(.combinedSessionState, eventType: .keyDown) }
    let src = CGEventSource(stateID: .privateState)
    var immediate = 0, later = 0
    for _ in 0..<20 {
        let before = count()
        CGEvent(keyboardEventSource: src, virtualKey: CGKeyCode(kVK_F19), keyDown: true)?.post(tap: .cghidEventTap)
        let right = count()
        CGEvent(keyboardEventSource: src, virtualKey: CGKeyCode(kVK_F19), keyDown: false)?.post(tap: .cghidEventTap)
        pause(0.05)
        let after = count()
        if right == before &+ 1 { immediate += 1 }
        if after == before &+ 1 { later += 1 }
        log("before \(before) right-after-post \(right) +50ms \(after)")
    }
    let idleStart = count(); pause(10); let idleEnd = count()
    log("posted 20: counted immediately \(immediate)/20, within 50 ms \(later)/20; idle 10 s drift: \(idleEnd &- idleStart)")
    exit(0)
}
if let bundle = opt("--dump") {
    for app in NSRunningApplication.runningApplications(withBundleIdentifier: bundle) {
        let a = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetMessagingTimeout(a, 2)
        var q: [(AXUIElement, Int)] = ((ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? []).map { ($0, 0) }, n = 0
        while !q.isEmpty, n < 4000 {
            let (e, d) = q.removeFirst(); n += 1
            let role = axString(e, kAXRoleAttribute) ?? "?"
            let label = axString(e, kAXTitleAttribute) ?? axString(e, kAXDescriptionAttribute) ?? ""
            let value = ax(e, kAXValueAttribute).map { "\($0)" } ?? ""
            if !label.isEmpty || !value.isEmpty { log(String(repeating: " ", count: min(d, 30)) + "\(role) \"\(label.prefix(60))\" \(value.prefix(60))") }
            q.append(contentsOf: children(e).map { ($0, d + 1) })
        }
    }
    exit(0)
}
if let bundle = opt("--windows") {
    for app in NSRunningApplication.runningApplications(withBundleIdentifier: bundle) {
        let a = AXUIElementCreateApplication(app.processIdentifier)
        for w in (ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? [] { log("window: \(axString(w, kAXTitleAttribute) ?? "?")") }
    }
    exit(0)
}
if let key = opt("--probe"), let t = targets.first(where: { $0.key == key }), let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: t.bundleID) {
    let s = Session(target: t, appURL: url, kb: Keyboard())
    do {
        try s.open()
        let deadline = Date().addingTimeInterval(90)
        var w: AXUIElement?
        while w == nil, Date() < deadline { w = ourWindow(s.axApp!); if w == nil { pause(0.5) } }
        AXUIElementSetAttributeValue(s.axApp!, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        pause(2)
        if let f = ax(s.axApp!, kAXFocusedUIElementAttribute) { log("focused: " + describe(f as! AXUIElement)) } else { log("focused: none") }
        if let w {
            var q: [(AXUIElement, Int)] = [(w, 0)], n = 0
            while !q.isEmpty, n < 2500 {
                let (e, d) = q.removeFirst(); n += 1
                let line = describe(e)
                if !line.hasPrefix("AXButton") && !line.hasPrefix("AXStaticText") && !line.hasPrefix("AXImage") { log(String(repeating: "  ", count: min(d, 20)) + line) }
                q.append(contentsOf: children(e).map { ($0, d + 1) })
            }
        } else { log("test window never appeared") }
    } catch { log("probe: \(error)") }
    s.cleanup()
    exit(0)
}

// --watch-permissions SECONDS: every 250 ms, Keyloom's permission rows (their accessibility labels) next to what the agent
// itself publishes; logs each change. Types nothing. Evidence for "the UI never says Active before the agent is ready".
if let seconds = opt("--watch-permissions").flatMap(Double.init) {
    func rowLabels() -> String {
        guard let app = NSRunningApplication.runningApplications(withBundleIdentifier: "com.keyloom.app").first else { return "app not running" }
        let a = AXUIElementCreateApplication(app.processIdentifier)
        AXUIElementSetMessagingTimeout(a, 1)
        var found: [String] = [], q = (ax(a, kAXWindowsAttribute) as? [AXUIElement]) ?? [], n = 0
        while !q.isEmpty, n < 3000 {
            let e = q.removeFirst(); n += 1
            for attr in [kAXDescriptionAttribute, kAXTitleAttribute] {
                if let t = axString(e, attr), t.hasPrefix("Input Monitoring:") || t.hasPrefix("Text Expansion:") { found.append(t) }
            }
            q.append(contentsOf: children(e))
        }
        return found.isEmpty ? "no permission rows visible" : Array(Set(found)).sorted().joined(separator: " | ")
    }
    func agentLine() -> String {
        let s = currentAgentStatus()
        let alive = s.pid > 0 && kill(s.pid, 0) == 0
        let ready = alive && s.running && !s.inputMonitoringDenied && !s.postEventDenied
        return "agent pid \(s.pid) alive=\(alive) running=\(s.running) imDenied=\(s.inputMonitoringDenied) postDenied=\(s.postEventDenied) → \(ready ? "READY" : "not ready")"
    }
    var last = ""
    let end = Date().addingTimeInterval(seconds)
    while Date() < end {
        let line = rowLabels() + "  ||  " + agentLine()
        if line != last { log(line); last = line }
        pause(0.25)
    }
    exit(0)
}

// Fail closed: only against the isolated test database.
guard let dbArg = opt("--db") else { fail("--db is required", code: 64) }
switch TestIsolation.resolve() {
case .success(let url?) where url.path == URL(fileURLWithPath: dbArg).standardizedFileURL.path: break
case .success(let url?): fail("test isolation points at \(url.path), not --db \(dbArg)", code: TestIsolation.exitCode)
case .success(nil): fail("no test-isolation marker: refusing to drive the agent against a real database", code: TestIsolation.exitCode)
case .failure(let r): fail("test isolation refused: \(r.message)", code: TestIsolation.exitCode)
}
guard AXIsProcessTrusted() else {
    fail("Accessibility isn't granted to KeyloomCompat.app (System Settings → Privacy & Security → Accessibility). Launch it with `open`.", code: 77)
}
let agent = currentAgentStatus()
// --no-agent-check: run anyway, to show that nothing expands while a permission is off (readiness checks).
guard args.contains("--no-agent-check") || (agent.running && !agent.paused && !agent.inputMonitoringDenied && !agent.postEventDenied && !agent.secureInputActive) else {
    fail("the agent isn't ready to expand (running=\(agent.running) paused=\(agent.paused) IM-denied=\(agent.inputMonitoringDenied) post-denied=\(agent.postEventDenied) secure-input=\(agent.secureInputActive))", code: 69)
}

loadStored(db: dbArg)
guard stored.count == 6 else { fail("the test database lacks the compatibility fixtures (Scripts/compat-check.sh seeds them)") }
let selected = opt("--apps").map { Set($0.split(separator: ",").map(String.init)) }
let gap = Double(opt("--gap-ms") ?? "30")! / 1000, rapidGap = Double(opt("--rapid-gap-ms") ?? "12")! / 1000
let burstGap = Double(opt("--burst-gap-ms") ?? "40")! / 1000
let selectedCases = opt("--cases").map { $0.split(separator: ",").map(String.init) } ?? caseIDs
let repeats = max(1, Int(opt("--repeat") ?? "1") ?? 1)
guard selectedCases.allSatisfy(caseIDs.contains) else { fail("unknown case in --cases (known: \(caseIDs.joined(separator: ",")))", code: 64) }
let kb = Keyboard()
guard !kb.map.isEmpty else { fail("couldn't read the keyboard layout") }
let previousFront = NSWorkspace.shared.frontmostApplication
log("agent pid \(agent.pid); layout keys \(kb.map.count); gap \(Int(gap * 1000)) ms, rapid \(Int(rapidGap * 1000)) ms")

var rows: [(Target, String, String, [CaseResult])] = []
func untestedRow(_ t: Target, _ version: String, _ why: String) -> (Target, String, String, [CaseResult]) {
    (t, version, why, caseIDs.map { CaseResult(app: t.name, caseID: $0, status: .untested, expected: "", actual: "", method: "–", note: why, ms: 0) })
}
for t in targets {
    guard let url = installed(t) else { rows.append(untestedRow(t, "–", "not installed")); continue }
    let s = Session(target: t, appURL: url, kb: kb)
    if let why = t.unsafe { rows.append(untestedRow(t, s.version, "never driven: \(why)")); continue }
    if let selected, !selected.contains(t.key) { rows.append(untestedRow(t, s.version, "not selected for this run")); continue }
    log("== \(t.name) \(s.version)")
    do {
        try s.open()
        try s.focus()
        try s.chooseMethod()
        s.run(gap: gap, rapidGap: rapidGap, cases: selectedCases, repeats: repeats)
        rows.append((t, s.version, s.method == "none" ? "text not readable" : "", s.results))
    } catch {
        let why = (error as? Aborted)?.reason ?? "\(error)"
        log("\(t.key): \(why)")
        rows.append(untestedRow(t, s.version, "setup failed: \(why)"))
    }
    s.cleanup()
    writeReports(rows) // partial results survive an interrupted run
}
previousFront?.activate()
writeReports(rows)
let counts = Dictionary(grouping: rows.flatMap { $0.3 }, by: \.status).mapValues(\.count)
log("done: " + [Status.verified, .failed, .unsupported, .untested].map { "\($0.rawValue) \(counts[$0] ?? 0)" }.joined(separator: ", "))
exit(counts[.failed, default: 0] > 0 ? 1 : 0)
