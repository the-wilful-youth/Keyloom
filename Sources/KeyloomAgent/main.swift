// KeyloomAgent — background text expansion. Snippets come from the SQLite store and are hot-reloaded on a
// Darwin notification. Links CoreGraphics + Carbon.HIToolbox + libsqlite3 (no AppKit/SwiftUI).
// Idles in CFRunLoopRun with no timers and no open database connection.
import ApplicationServices
import AudioToolbox // the alert sound when a multi-line expansion is refused in a terminal
import Carbon.HIToolbox
import CoreGraphics
import Darwin
import KeyloomCore
import KeyloomIPC
import KeyloomStorage
import KeyloomTemplates
import notify
import os

// Before anything opens a database: an invalid test-isolation marker stops the agent (fail closed).
TestIsolation.enforce("KeyloomAgent")

let log = Logger(subsystem: "com.keyloom.agent", category: "agent")
/// Stamped on every event we post so our own tap ignores it (prevents recursive expansion).
private let selfMarker: Int64 = 0x4B4C_4F4D // "KLOM"

// Main-thread state: the tap callback, expansion and index swaps all run on the main thread, so no locks.
var engine = KeystrokeEngine() // snippet index + typed characters; reloads swap the index only
/// Set by the app over XPC; persisted (`agent-paused`) so a restart keeps the user's choice.
var paused = false
/// Incremented by every user keystroke and click, and by context resets (sleep/wake, screen lock, input source change).
/// A template result is typed only if this hasn't changed since the match, so text is never erased into a context the
/// user has moved on from.
var typingGeneration: UInt64 = 0
/// The selected input source is an input method (IME): keystrokes are composition, not text. Refreshed on the
/// input-source-changed notification; a keystroke only reads it.
private var inputMethodActive = false
/// Apps where nothing is matched (Settings → Exclusions), loaded with every reload.
private var exclusions = AppExclusions()
/// Compiled templates (enabled template snippets), referenced snippet bodies and variables, swapped with the index.
private var templates: [String: CompiledTemplate] = [:]
var templateSources: [String: TemplateSnippetSource] = [:]
var templateVariables: [String: String] = [:]
/// Template evaluation (clipboard, counters) runs here, never in the tap callback.
let templateQueue = DispatchQueue(label: "com.keyloom.agent.templates", qos: .userInitiated)
private let supportDirectory = FileManager.default.homeDirectoryForCurrentUser.appendingPathComponent("Library/Application Support/Keyloom")
private let pausedFile = supportDirectory.appendingPathComponent("agent-paused")
private let expansionSoundFile = supportDirectory.appendingPathComponent(AgentStateFile.expansionSoundFileName)
private var expansionSoundEnabled = false
private var expansionSoundID: SystemSoundID = 0
private let launchedByLaunchd = ProcessInfo.processInfo.environment["KEYLOOM_LAUNCHD_JOB"] == "1" // set in the plist
private var statusToken: Int32 = 0
private var lastPostGranted = false
private var tap: CFMachPort?
private var uniChars = [UniChar](repeating: 0, count: 64) // reused; no per-keystroke allocation
/// Reuses one private-state CGEventSource for the process lifetime (see CGEventInsertion).
private let insertion: InsertionStrategy = CGEventInsertion(source: CGEventSource(stateID: .privateState), marker: selfMarker)

/// Secure Input as last observed (keystroke, click, context change). Keys are withheld from the tap while it is on, so
/// a click is often the only event that shows it; any transition drops what was typed and invalidates pending results.
private var secureInputActive = false

@MainActor private func noteSecureInput() {
    let on = IsSecureEventInputEnabled()
    guard on != secureInputActive else { return }
    secureInputActive = on
    typingGeneration &+= 1
    formGeneration &+= 1
    engine.reset()
    publishStatus()
}

// Synthetic keys from other processes (A-04/K-22) are deliberately treated like typing: they do change the field, so
// ignoring them would leave a stale buffer, and resetting on them would stop remote-desktop and assistive keyboards
// (and the bench harness). Only our own marked insertion events are skipped.
@MainActor private func handleKeyDown(_ event: CGEvent) {
    // Our own posted event: any user key the tap delivered before it was typed during the synchronous insertion loop, so
    // it sits between posted chunks in the field, not after the expansion. Reset, or a later match would erase the wrong characters.
    if event.getIntegerValueField(.eventSourceUserData) == selfMarker { engine.reset(); return }
    typingGeneration &+= 1
    noteFormInput(event)
    noteSecureInput() // also while paused, so the published notice stays current
    if paused { return } // nothing is matched or buffered while paused; resume starts from an empty buffer
    // IME composition: the keys are romanised input, not the final text, so they must never complete a shortcut.
    if inputMethodActive { engine.reset(); return }
    // Secure Input (password fields etc.): never track. macOS normally withholds these events anyway.
    if secureInputActive { engine.reset(); return }
    let targetPID = event.getIntegerValueField(.eventTargetUnixProcessID)
    engine.target(targetPID)
    if exclusions.isExcluded(pid: targetPID, resolve: bundleIdentifier(ofPID:)) { engine.reset(); return }

    var length = 0
    event.keyboardGetUnicodeString(maxStringLength: uniChars.count, actualStringLength: &length, unicodeString: &uniChars)
    // A full buffer may be truncated (some tools post long strings per event): unknown text reached the field.
    if length >= uniChars.count { engine.reset(); return }
    // Chords, modified Delete, caret keys and control characters reset; a dead key waits for its text (KeyEffect.classify).
    let code = Int(event.getIntegerValueField(.keyboardEventKeycode))
    if let hit = engine.key(code: code, flags: event.flags.rawValue, text: uniChars[0..<length]) {
        if hit.isTemplate { expandTemplate(hit, keyTarget: targetPID); return }
        // Plain text: return from the tap callback first; insertion runs on the next main-loop turn, after the same
        // context check as templates (typing generation, front app, pause, Secure Input, snippet unchanged; S-04).
        var matched = currentContext(for: hit.shortcut)
        matched.frontPID = InsertionContext.focusPID(keyTarget: targetPID, frontOwner: matched.frontPID)
        let keys = pendingKeys()
        DispatchQueue.main.async {
            afterPendingKeys(keys) {
                if let reason = rejection(of: matched, shortcut: hit.shortcut) {
                    log.info("plain expansion dropped: \(reason.rawValue, privacy: .public)")
                    return
                }
                expand(deleting: hit.deleteCount, insert: hit.expansion + hit.trailing, target: targetPID)
            }
        }
    }
}

/// Templates, as one transaction: evaluate on `templateQueue` (any counters reserved in a still-open SQLite transaction)
/// → on main, verify the context is unchanged → commit on `templateQueue` → on main, verify again → type.
/// A failed first check rolls the counters back and erases nothing. Committing *before* typing means every number that
/// can reach the screen is durable first, so a reused number (duplicate) is impossible, even if the agent is killed;
/// the cost is a gap when the second check fails, the commit fails, or the app ignores the posted events.
/// Templates without counters skip the commit hop.
/// The open counter transaction, handed between templateQueue and main (see above). Never used by both at once, so it
/// may cross queues although SnippetStore isn't Sendable.
private struct CounterHandoff: @unchecked Sendable { let store: SnippetStore }

@MainActor private func expandTemplate(_ hit: ShortcutIndex.Match, keyTarget: Int64) {
    guard let template = templates[hit.shortcut] else { return }
    if template.isInteractive { openForm(template, hit: hit, keyTarget: keyTarget); return }
    // Per template match only: one window-list read. The focus check is armed only when the key's target process owns
    // the front window; otherwise (floating panels, helpers) it is unknown and typingGeneration alone guards focus.
    var context = currentContext(for: hit.shortcut)
    context.frontPID = InsertionContext.focusPID(keyTarget: keyTarget, frontOwner: context.frontPID)
    let matched = context
    let keys = pendingKeys()
    let sources = templateSources, variables = templateVariables
    templateQueue.async {
        let (result, evaluated) = evaluateTemplate(template, shortcut: hit.shortcut, sources: sources, variables: variables)
        let store = evaluated.map(CounterHandoff.init)
        let discard = { if let store { templateQueue.async { CounterExposure.discard(counterTransaction(store.store)) } } }
        DispatchQueue.main.async { afterPendingKeys(keys, {
            if let reason = rejection(of: matched, shortcut: hit.shortcut) {
                if let store { templateQueue.async { CounterExposure.discard(counterTransaction(store.store)) } } // nothing exposed: no gap
                log.info("template expansion dropped before commit: \(reason.rawValue, privacy: .public)")
                return
            }
            let out: TemplateOutput
            switch result {
            case .success(let o): out = o
            case .failure(let error): // evaluateTemplate already rolled back and closed
                log.error("template expansion failed: \(error.message, privacy: .private)")
                say("template expansion failed") // detail only in the .private log line: messages can quote clipboard/field text (S10-04)
                return
            }
            // Refused before the counter commit too, so a blocked expansion leaves no counter gap.
            if blockedInTerminal(out.text + hit.trailing, target: keyTarget) {
                if let store { templateQueue.async { CounterExposure.discard(counterTransaction(store.store)) } }
                return
            }
            let type: @MainActor @Sendable () -> Void = {
                let left = out.cursorFromEnd.map { $0 + hit.trailing.count } ?? 0
                expand(deleting: hit.deleteCount, insert: out.text + hit.trailing, cursorLeft: left, target: keyTarget)
            }
            guard let store else { type(); return }
            templateQueue.async {
                let committed = CounterExposure.commit(counterTransaction(store.store))
                DispatchQueue.main.async {
                    guard committed else { log.error("counter commit failed; template expansion dropped"); return }
                    afterPendingKeys(keys) {
                        if let reason = rejection(of: matched, shortcut: hit.shortcut) {
                            log.info("template expansion dropped after commit (counter gap): \(reason.rawValue, privacy: .public)")
                            return
                        }
                        type()
                    }
                }
            }
        }, gaveUp: discard) }
    }
}

/// keyDowns the tap has delivered (main thread).
private var tapKeyDowns: UInt64 = 0

@MainActor private func pendingKeys() -> PendingKeys {
    PendingKeys(hidKeyDowns: CGEventSource.counterForEventType(.hidSystemState, eventType: .keyDown), tapKeyDowns: tapKeyDowns)
}

/// Runs `body` once the tap has seen every key the HID layer counted since `keys` was taken (PendingKeys): a key typed
/// right after the match is then handled first, and the caller's rejection check sees it. Bounded (about 20 ms); gives
/// up and calls nothing if the tap doesn't catch up. Main thread.
@MainActor private func afterPendingKeys(_ keys: PendingKeys, waits: Int = 0, _ body: @escaping () -> Void, gaveUp: @escaping () -> Void = {}) {
    switch keys.verdict(hidNow: CGEventSource.counterForEventType(.hidSystemState, eventType: .keyDown), tapNow: tapKeyDowns, waits: waits) {
    case .caughtUp: body()
    case .wait:
        DispatchQueue.main.asyncAfter(deadline: .now() + .milliseconds(PendingKeys.waitMilliseconds)) {
            afterPendingKeys(keys, waits: waits + 1, body, gaveUp: gaveUp)
        }
    case .giveUp:
        log.info("expansion dropped: keys typed after the shortcut didn't reach the agent in time")
        gaveUp()
    }
}

/// Main thread. Snapshot used both at match time and right before posting.
@MainActor private func currentContext(for shortcut: String) -> InsertionContext {
    InsertionContext(typingGeneration: typingGeneration, frontPID: frontWindowOwnerPID(), body: engine.index.body(for: shortcut))
}

/// Main thread. Secure Input is re-checked here, immediately before posting. Shutdown needs no check: the signal
/// source runs on the main queue and exits synchronously, so no verification or posting can run after it.
@MainActor private func rejection(of matched: InsertionContext, shortcut: String) -> InsertionContext.Rejection? {
    matched.rejection(now: currentContext(for: shortcut), paused: paused, secureInput: IsSecureEventInputEnabled())
}

/// One evaluation with real dependencies. Counters are reserved in one short transaction (200 ms busy timeout). On
/// success the transaction is returned still open (holding the write lock): the caller must commit (`CounterExposure`)
/// before exposing any value, or roll back, within one queue hop; never across a wait (I-2). On failure it is rolled back here. The clipboard is read only if the template asks for it.
func evaluateTemplate(_ template: CompiledTemplate, shortcut: String, sources: [String: TemplateSnippetSource],
                      variables: [String: String], fieldValues: [String: TemplateFieldValue] = [:])
    -> (Result<TemplateOutput, TemplateError>, SnippetStore?) {
    var store: SnippetStore?
    var context = TemplateContext(variables: variables, fieldValues: fieldValues)
    context.clipboard = readClipboardText
    context.snippet = { sources[$0] }
    context.counter = { name in
        if store == nil {
            let opened = try SnippetStore(checkIntegrity: false, busyTimeoutMs: 200)
            try opened.beginTransaction()
            store = opened
        }
        return try store!.reserveCounter(name)
    }
    do {
        return (.success(try TemplateEngine.evaluate(template, shortcut: shortcut, context: context)), store)
    } catch {
        store?.rollback()
        store?.close()
        return (.failure(error as? TemplateError ?? TemplateError(String(describing: error))), nil)
    }
}

/// The open counter transaction of `store`, for the exposure rules in KeyloomCore (`CounterExposure`, `FormCompletion`).
func counterTransaction(_ store: SnippetStore) -> CounterTransaction {
    CounterTransaction(commit: store.commit, rollback: store.rollback, close: store.close)
}

/// Plain text from the general pasteboard, through the C Pasteboard API (no AppKit in the agent). Called only while
/// evaluating a template that contains {clipboard}; never polled, stored or logged.
/// Larger clipboard contents are treated as empty (the template's fallback applies, else it fails): no multi-MB decode (S-03).
private let clipboardByteLimit = 1 << 20

private func readClipboardText() -> String? {
    var board: Pasteboard?
    guard PasteboardCreate(kPasteboardClipboard as CFString, &board) == noErr, let board else { return nil }
    _ = PasteboardSynchronize(board)
    var count = 0
    guard PasteboardGetItemCount(board, &count) == noErr, count > 0 else { return nil }
    var item: PasteboardItemID?
    guard PasteboardGetItemIdentifier(board, 1, &item) == noErr, let item else { return nil }
    var data: CFData?
    guard PasteboardCopyItemFlavorData(board, item, "public.utf8-plain-text" as CFString, &data) == noErr, let data,
          CFDataGetLength(data) <= clipboardByteLimit else { return nil }
    return String(data: data as Data, encoding: .utf8)
}

/// The last expansion was blocked by TerminalSafety (published as AgentStatus.multilineBlocked).
private var multilineBlocked = false
/// One-entry pid → bundle ID cache for the terminal check (main thread).
/// shortcut: a pid reused by another app while the cache holds it keeps the old answer until the pid changes; rare.
private var terminalCheckPID: Int64 = -1
private var terminalCheckBundle: String?

/// TerminalSafety, checked before anything is erased: text with a line break or another control character is refused in a terminal, with a beep and the
/// published flag (the menu bar explains it). `target` is the key's target process; 0 falls back to the front window.
@MainActor func blockedInTerminal(_ text: String, target: Int64) -> Bool {
    // Single-line text (almost every expansion) costs one scan and no process lookup.
    guard TerminalSafety.hasCommandCharacter(text) else { return false }
    let pid = target > 0 ? target : Int64(frontWindowOwnerPID() ?? 0)
    if pid != terminalCheckPID { terminalCheckPID = pid; terminalCheckBundle = bundleIdentifier(ofPID: pid) }
    // Read only for such text, so the opt-in list (TerminalSafety.additionalTerminalsKey) costs nothing otherwise.
    let optedIn = Set(UserDefaults.standard.stringArray(forKey: TerminalSafety.additionalTerminalsKey) ?? [])
    guard TerminalSafety.blocks(text, inApp: terminalCheckBundle, additionalTerminals: optedIn) else { return false }
    engine.reset()
    log.notice("expansion with a line break or control character not typed: the target is a terminal") // never log shortcut or body
    AudioServicesPlayAlertSound(kSystemSoundID_UserPreferredAlert)
    if !multilineBlocked { multilineBlocked = true; publishStatus() }
    return true
}

/// shortcut: synthetic-keystroke insertion only (InsertionStrategy); AX and clipboard strategies come later.
/// `cursorLeft` presses ← that many times afterwards (grapheme clusters after the template's {cursor}).
/// Returns whether the text was typed.
@discardableResult
@MainActor func expand(deleting count: Int, insert text: String, cursorLeft: Int = 0, target: Int64) -> Bool {
    if blockedInTerminal(text, target: target) { return false }
    // Checked per match (rare), not per keystroke: a later grant takes effect without a relaunch.
    let postGranted = CGPreflightPostEventAccess()
    if postGranted != lastPostGranted { lastPostGranted = postGranted; publishStatus() }
    guard postGranted else {
        log.notice("match detected; PostEvent unavailable, expansion skipped")
        fputs("KeyloomAgent: match detected; PostEvent unavailable, expansion skipped\n", stderr)
        return false
    }
    guard insertion.insert(deleting: count, text: text, cursorLeft: cursorLeft) else {
        engine.reset()
        log.error("expansion skipped: keyboard events could not be created; nothing was erased")
        return false
    }
    log.debug("expansion performed") // never log shortcut or body
    if expansionSoundEnabled { playExpansionSound() }
    if multilineBlocked { multilineBlocked = false; publishStatus() }
    return true
}

@MainActor private func playExpansionSound() {
    if expansionSoundID == 0 {
        // Once, lazily: the first available of macOS's acknowledgment sound, Keyloom's own chime, Tink.
        let candidates = AgentIPC.expansionSounds(inApp: AgentIPC.enclosingApp(ofAgent: Bundle.main.bundleURL))
        guard let found = candidates.first(where: { FileManager.default.fileExists(atPath: $0.path) }) else {
            AudioServicesPlayAlertSound(kSystemSoundID_UserPreferredAlert)
            return
        }
        let url = found as CFURL
        var id: SystemSoundID = 0
        if AudioServicesCreateSystemSoundID(url, &id) == kAudioServicesNoError {
            expansionSoundID = id
        } else {
            AudioServicesPlayAlertSound(kSystemSoundID_UserPreferredAlert)
            return
        }
    }
    AudioServicesPlaySystemSound(expansionSoundID)
}

private let callback: CGEventTapCallBack = { _, type, event, _ in
    switch type {
    case .keyDown:
        tapKeyDowns &+= 1 // every keyDown, our own insertion included (PendingKeys compares it with the HID count)
        handleKeyDown(event)
    case .tapDisabledByTimeout, .tapDisabledByUserInput:
        // Keys were missed while disabled: whatever was typed is stale.
        typingGeneration &+= 1
        formGeneration &+= 1
        engine.reset()
        tapDisabled()
    default:
        typingGeneration &+= 1
        noteFormInput(event)
        engine.reset() // mouse click: caret may have moved
        noteSecureInput()
    }
    return Unmanaged.passUnretained(event) // ignored for listen-only taps
}

private var tapBackoff = TapReenableBackoff()

/// Input Monitoring revoked: stop matching for good (a re-grant needs a relaunch) and say so in the status. Otherwise
/// re-enable, with backoff if the system keeps disabling the tap (K-29). Main thread.
@MainActor private func tapDisabled() {
    guard let tap else { return }
    if !CGPreflightListenEventAccess() {
        CGEvent.tapEnable(tap: tap, enable: false)
        log.error("Input Monitoring revoked; exiting (77) like a start without the grant")
        engine.reset()
        // Exit rather than linger: a later publishStatus() would drop the denial and the app would show "running".
        // launchd doesn't restart exit 77 (KeepAlive = crashes only); a re-grant plus Start brings it back.
        publishStatus(AgentStatus(inputMonitoringDenied: true))
        exit(77)
    }
    let delay = tapBackoff.delay(now: clock_gettime_nsec_np(CLOCK_UPTIME_RAW))
    let enable: @MainActor @Sendable () -> Void = {
        engine.reset() // nothing seen while disabled may stay in the buffer
        CGEvent.tapEnable(tap: tap, enable: true)
        log.notice("event tap re-enabled after system disabled it")
    }
    if delay == 0 { enable() } else { DispatchQueue.main.asyncAfter(deadline: .now() + .nanoseconds(Int(delay)), execute: enable) }
}

// Only CoreGraphics APIs are used, so the gates are the two CG/TCC checks, not AXIsProcessTrusted().
// TCC attributes both to the *responsible* process: this bundle when launched via LaunchServices/launchd,
// otherwise the terminal/IDE that started it.
// shortcut: add an AXIsProcessTrusted() check in Phase 3 when AX insertion (AXUIElement) is introduced.
@MainActor private func createTap() -> CFMachPort? {
    let mask: CGEventMask = [CGEventType.keyDown, .leftMouseDown, .rightMouseDown, .otherMouseDown]
        .reduce(0) { $0 | (1 << $1.rawValue) }
    // Listen-only: the callback can never delay or swallow the user's typing. Needs Input Monitoring only.
    return CGEvent.tapCreate(tap: .cgSessionEventTap, place: .tailAppendEventTap, options: .listenOnly,
                             eventsOfInterest: mask, callback: callback, userInfo: nil)
}

func say(_ s: String) { fputs("KeyloomAgent: \(s)\n", stderr) }

private func millis(since start: UInt64) -> Double { Double(clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - start) / 1e6 }

/// Everything a reload produces; swapped as a unit on the main thread.
private struct Snapshot {
    let index: ShortcutIndex
    let templates: [String: CompiledTemplate]
    let sources: [String: TemplateSnippetSource]
    let variables: [String: String]
    let excluded: Set<String>
}

/// Opens the store, reads enabled snippets, compiles templates once (never per keystroke), collects the snippets they
/// reference (transitively, bounded) and variables, closes the store: no connection is held between reloads.
/// `quick_check` runs on the first successful open only (PERF-5): a reload is a hot path for large libraries, and a file
/// corrupted later still fails its queries, which keeps the last good index.
// Confined to reloadQueue (plus the first load on main before that queue starts), not the main actor.
nonisolated(unsafe) private var integrityChecked = false

private func loadIndex(_ mode: SnippetStore.OpenMode = .readWrite) throws -> Snapshot {
    let store = try SnippetStore(mode: mode, checkIntegrity: !integrityChecked)
    integrityChecked = true
    defer { store.close() }
    let entries = try store.indexEntries()
    var compiled: [String: CompiledTemplate] = [:]
    for e in entries where e.isTemplate {
        if let t = try? TemplateCompiler.compile(e.expansion) { compiled[e.shortcut] = t } // storage validates on write
    }
    var sources: [String: TemplateSnippetSource] = [:]
    var wanted = Set(compiled.values.flatMap(\.snippetReferences)), seen = Set<String>()
    while !wanted.isEmpty, seen.count < 1_000 {
        let batch = wanted.subtracting(seen)
        seen.formUnion(batch)
        wanted = []
        for (shortcut, body) in try store.snippetBodies(batch) {
            if !body.isTemplate { sources[shortcut] = .plain(body.content) }
            else if let t = try? TemplateCompiler.compile(body.content) { sources[shortcut] = .template(t); wanted.formUnion(t.snippetReferences) }
        }
    }
    let variables = compiled.isEmpty ? [:] : try store.variables()
    // A template that doesn't compile is left out of the index, so its shortcut is never erased for nothing.
    let index = ShortcutIndex(entries.filter { !$0.isTemplate || compiled[$0.shortcut] != nil })
    let excluded = Set(try store.excludedApps().map(\.bundleID))
    return Snapshot(index: index, templates: compiled, sources: sources, variables: variables, excluded: excluded)
}

// MARK: hot reload (Darwin notification → serial utility queue → atomic swap on main)

private let reloadQueue = DispatchQueue(label: "com.keyloom.agent.reload", qos: .utility)
private var reloading = false, reloadPending = false
private var generation: UInt32 = 0
private var stateToken: Int32 = 0
private var changeToken: Int32 = 0

/// Database file stamp at the last load attempt. Read and written on `reloadQueue` only (and once before it starts).
nonisolated(unsafe) private var lastStamp: SnippetStore.FileStamp?

/// Publishes `(generation << 32) | count` for `keyloom status` / `reload --wait`: one handled reload request.
@MainActor private func publish() {
    generation &+= 1
    notify_set_state(stateToken, UInt64(generation) << 32 | UInt64(UInt32(clamping: engine.index.count)))
    notify_post(ChangeNotification.agentReloaded)
}

/// Swaps in a new index. The typed characters stay (see KeystrokeEngine), so a reload never drops a half-typed shortcut.
@MainActor private func install(_ snapshot: Snapshot, loadMs: Double) {
    let new = snapshot.index
    engine.install(new)
    templates = snapshot.templates
    templateSources = snapshot.sources
    templateVariables = snapshot.variables
    exclusions.excludedBundleIDs = snapshot.excluded
    publish()
    if !new.rejected.isEmpty { log.error("index skipped \(new.rejected.count) invalid entries") }
    log.info("index #\(generation) loaded: \(new.count) snippets in \(loadMs, format: .fixed(precision: 1)) ms")
    say(String(format: "index #%u loaded: %d snippet(s) in %.1f ms", generation, new.count, loadMs))
}

/// Coalesced: at most one reload running and one pending, however many notifications arrive.
@MainActor private func requestReload() {
    if reloading { reloadPending = true; return }
    reloading = true
    reloadQueue.async {
        let start = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
        // Notifications are unauthenticated: skip the read when the file is unchanged, so a flood costs one stat
        // per coalesced batch. The stamp is taken before reading, so a write racing the read triggers another reload.
        let stamp = SnippetStore.fileStamp()
        let result: Result<Snapshot, Error>? = stamp != nil && stamp == lastStamp ? nil : Result { try loadIndex() }
        // Also after a failure, so an unchanged corrupt file isn't re-read on every notification; but not after a
        // transient one (a CLI restore/repair still holding the maintenance lock), so `keyloom reload` reads it again.
        if case .failure(let e as StoreError)? = result, e.isTransient { lastStamp = nil } else { lastStamp = stamp }
        let ms = millis(since: start)
        DispatchQueue.main.async {
            reloading = false
            expansionSoundEnabled = AgentStateFile.exists(expansionSoundFile)
            switch result {
            case nil: publish() // unchanged: nothing read, nothing swapped
            case .success(let new): install(new, loadMs: ms)
            case .failure(let error):
                // Keep serving the last valid index.
                log.error("reload failed, keeping last index: \(String(describing: error), privacy: .public)")
                say("reload failed, keeping last index (\(engine.index.count) snippet(s)): \(error)")
            }
            if reloadPending { reloadPending = false; requestReload() }
        }
    }
}

// MARK: status broadcast and app commands

/// Publishes the agent's state for the app (`AgentStatus`, Darwin notify state + post). Called on changes only.
@MainActor private func publishStatus(_ status: AgentStatus? = nil) {
    let s = status ?? AgentStatus(pid: getpid(), running: true, paused: paused, postEventDenied: !lastPostGranted,
                                  secureInputActive: secureInputActive, multilineBlocked: multilineBlocked)
    notify_set_state(statusToken, s.state)
    notify_post(AgentStatus.notificationName)
}

@MainActor private func setPaused(_ value: Bool) {
    guard value != paused else { return }
    paused = value
    if value {
        AgentStateFile.write(pausedFile)
    } else {
        AgentStateFile.remove(pausedFile)
    }
    engine.reset()
    log.info("expansion \(value ? "paused" : "resumed")")
    publishStatus()
}

/// XPC endpoint for Keyloom.app. Accepts only peers matching the enclosing app's designated requirement, at most
/// `AgentIPC.maxConnections` at a time. Every method is O(1) and hops to the main thread, where agent state lives.
private final class AppCommandService: NSObject, NSXPCListenerDelegate, AgentXPCv2 {
    private let lock = NSLock()
    private var active = 0

    // Only peers that passed setConnectionCodeSigningRequirement get here ("rejected before consulting the delegate",
    // NSXPCConnection.h, macOS 13+), so unauthenticated processes can't take connection slots (S-05).
    func listener(_ listener: NSXPCListener, shouldAcceptNewConnection connection: NSXPCConnection) -> Bool {
        lock.lock(); defer { lock.unlock() }
        guard active < AgentIPC.maxConnections else { return false }
        active += 1
        connection.exportedInterface = AgentIPC.interfaceV2()
        connection.exportedObject = self
        connection.invalidationHandler = { [weak self] in
            guard let self else { return }
            self.lock.lock(); self.active -= 1; self.lock.unlock()
        }
        connection.resume()
        return true
    }

    func status(reply: @escaping @Sendable (Int, Int, Bool, Bool, Bool, String) -> Void) {
        DispatchQueue.main.async {
            reply(engine.index.count, Int(generation), CGPreflightListenEventAccess(), CGPreflightPostEventAccess(), paused, agentVersion)
        }
    }

    func setPaused(_ value: Bool, reply: @escaping @Sendable (Bool) -> Void) {
        DispatchQueue.main.async { KeyloomAgent.setPaused(value); reply(paused) }
    }

    func protocolVersion(reply: @escaping @Sendable (Int) -> Void) { reply(AgentIPC.protocolVersion) }

    func pendingForm(reply: @escaping @Sendable (Data?) -> Void) {
        DispatchQueue.main.async { reply(pendingFormRequest()) }
    }

    func cancelForm(_ requestID: String, reply: @escaping @Sendable (Bool) -> Void) {
        DispatchQueue.main.async { reply(cancelPendingForm(requestID)) }
    }

    func submitForm(_ requestID: String, values: Data, reply: @escaping @Sendable (Int, String?, String?) -> Void) {
        // Bounded before anything is decoded; the request itself is checked on the main thread.
        guard values.count <= AgentIPC.maxPayloadBytes else {
            reply(FormOutcome.invalid.rawValue, "the form values are too large", nil); return
        }
        DispatchQueue.main.async { submitPendingForm(requestID, values: values, reply: reply) }
    }

    func requestPostEventAccess(reply: @escaping @Sendable (Bool) -> Void) {
        DispatchQueue.main.async {
            let granted = CGRequestPostEventAccess() // explicit user action in onboarding; registers/prompts once
            lastPostGranted = CGPreflightPostEventAccess()
            publishStatus()
            reply(granted)
        }
    }
}

private var commandListener: NSXPCListener?
private let agentVersion = [Bundle.main.infoDictionary?["CFBundleShortVersionString"], Bundle.main.infoDictionary?["CFBundleVersion"]]
    .compactMap { $0 as? String }.joined(separator: " (") + ")"
private let commandService = AppCommandService()

/// Process start time, for the cold-start measurement.
private func processStartNs() -> UInt64? {
    var info = kinfo_proc(), size = MemoryLayout<kinfo_proc>.stride
    var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, getpid()]
    guard sysctl(&mib, 4, &info, &size, nil, 0) == 0 else { return nil }
    let t = info.kp_proc.p_un.__p_starttime
    return UInt64(t.tv_sec) * 1_000_000_000 + UInt64(t.tv_usec) * 1000
}

// `--diagnose`: read-only report (no permission prompts, no run loop, no agent.lock). The store opens `.readOnly`, so the
// probe never creates, migrates or seeds the database (the app may run it during maintenance). Listening and posting are checked separately.
if CommandLine.arguments.contains("--diagnose") {
    let listen = CGPreflightListenEventAccess()
    say("[listen] Input Monitoring preflight=\(listen)")
    let probe = createTap()
    say("[listen] listen-only event tap created=\(probe != nil)")
    if let probe { CFMachPortInvalidate(probe) }
    say("[post] PostEvent preflight=\(CGPreflightPostEventAccess())")
    do { say("[store] \(SnippetStore.defaultURL().path): \(try loadIndex(.readOnly).index.count) enabled snippet(s)") } catch { say("[store] \(error)") }
    exit(probe != nil ? 0 : 77)
}

// Single instance, before anything that can prompt or tap: two agents would expand every shortcut twice. The lock lives
// next to the user's real data even when KEYLOOM_DB points elsewhere, so a benchmark agent and the login agent exclude
// each other too. Exit 0: launchd's KeepAlive restarts only crashes, so a duplicate isn't relaunched.
private let lockURL = FileManager.default.homeDirectoryForCurrentUser
    .appendingPathComponent("Library/Application Support/Keyloom/agent.lock")
// tryHoldAgentLock also checks that the locked file is still the one at the path (Delete All).
guard let instanceLock = DatabaseMaintenanceLock.tryHoldAgentLock(at: lockURL) else {
    say("another KeyloomAgent is already running; exiting.")
    exit(0)
}
notify_register_check(AgentStatus.notificationName, &statusToken)
paused = AgentStateFile.exists(pausedFile) // the user's choice survives restarts (a preference, not a security control)
expansionSoundEnabled = AgentStateFile.exists(expansionSoundFile)

// KEYLOOM_NO_TAP is a compile-time test flag (never set in release builds): it skips permissions and the tap so the
// storage/reload path can be exercised without TCC grants.
#if !KEYLOOM_NO_TAP
// Listening is mandatory: without it the agent can do nothing, so exit 77. launchd does not restart it (KeepAlive =
// crashes only), so there is no restart loop; launching Keyloom.app or `keyloom agent start` after the grant starts it.
// The system prompt (which also lists the agent in System Settings) is requested once per user, never again: a user
// who denied it is guided by Keyloom.app's onboarding instead of being prompted on every start.
if !CGPreflightListenEventAccess() {
    let asked = lockURL.deletingLastPathComponent().appendingPathComponent("input-monitoring-requested")
    if !AgentStateFile.exists(asked) {
        AgentStateFile.write(asked)
        _ = CGRequestListenEventAccess()
    }
}
guard CGPreflightListenEventAccess() else {
    log.error("Input Monitoring not granted")
    say("Input Monitoring not granted. Enable KeyloomAgent in System Settings → Privacy & Security, then relaunch.")
    publishStatus(AgentStatus(inputMonitoringDenied: true))
    exit(77) // EX_NOPERM
}
// Posting is optional: degraded mode keeps matching but skips insertion until PostEvent is granted. It is never requested
// automatically; onboarding asks for it on an explicit click (AgentXPC.requestPostEventAccess).
lastPostGranted = CGPreflightPostEventAccess()
if !lastPostGranted {
    log.error("PostEvent not granted; running degraded (no insertion)")
    say("PostEvent not granted; running degraded: shortcuts are detected but not expanded.")
}

#endif

// Bounded crash-loop guard, for launchd starts only, after the permission gate (so exit-77 starts, including on-demand
// XPC launches while ungranted, don't count). `launchedByLaunchd` comes from the plist's EnvironmentVariables. launchd restarts
// this job only after crashes, so StartHistory.limit starts within StartHistory.window mean a crash loop: exit 0 and
// stay stopped (clean exits aren't restarted) until the user starts it, which clears the history. One small file
// write per launchd start; nothing runs while idle.
if launchedByLaunchd {
    let dir = lockURL.deletingLastPathComponent()
    let historyFile = dir.appendingPathComponent("agent-starts"), marker = dir.appendingPathComponent("agent-crash-loop")
    let previous = AgentStateFile.read(historyFile).map { StartHistory.parse(String(decoding: $0, as: UTF8.self)) } ?? []
    let (history, crashLoop) = StartHistory.record(previous, now: Date().timeIntervalSince1970)
    AgentStateFile.write(historyFile, Data(StartHistory.format(history).utf8))
    if crashLoop {
        AgentStateFile.write(marker)
        log.error("crash loop: \(StartHistory.limit) launchd starts within \(Int(StartHistory.window)) s; staying stopped")
        say("crash loop detected; staying stopped until started again (Keyloom.app or `keyloom agent start`).")
        publishStatus(AgentStatus(crashLoop: true))
        exit(0)
    }
    AgentStateFile.remove(marker)
}

// Initial load is synchronous so the agent expands as soon as the tap is live. A failure leaves an empty index;
// a later `keyloom reload` (after `keyloom doctor --repair`, say) recovers without a restart.
let loadStart = clock_gettime_nsec_np(CLOCK_UPTIME_RAW)
notify_register_check(ChangeNotification.agentReloaded, &stateToken)
lastStamp = SnippetStore.fileStamp() // before any reload is queued
do { install(try loadIndex(), loadMs: millis(since: loadStart)) } catch {
    if (error as? StoreError)?.isTransient == true { lastStamp = nil } // a CLI restore/repair: `keyloom reload` retries
    log.error("initial load failed: \(String(describing: error), privacy: .public)")
    say("initial snippet load failed, starting with no snippets: \(error)")
}
notify_register_dispatch(ChangeNotification.snippetsChanged, &changeToken, DispatchQueue.main) { _ in requestReload() }
// The first call in a process takes tens of milliseconds (PERF-10): pay it at launch, not on the first keystroke.
secureInputActive = IsSecureEventInputEnabled()

// Context changes (input source, screen lock, sleep/wake): drop what was typed and invalidate pending template results.
inputMethodActive = selectedInputSourceIsInputMethod()
observeContextChanges { inputSourceChanged in
    if inputSourceChanged { inputMethodActive = selectedInputSourceIsInputMethod() }
    typingGeneration &+= 1
    formGeneration &+= 1
    engine.reset()
    noteSecureInput() // screen lock/unlock toggles Secure Input
}

// Graceful shutdown (launchd stop, `keyloom agent stop`, logout, Ctrl-C): stop listening and exit 0. Dispatch signal
// sources run on the main queue between events, so no expansion is cut off half-posted and no template result is posted
// afterwards. A counter transaction still open on `templateQueue` is abandoned: SQLite's rollback journal undoes it when
// the database is next opened (and the kernel drops its locks at exit), which is the same guarantee a crash gets, so an
// explicit rollback here would add cross-thread state for nothing. Results whose counters already committed but weren't
// typed yet leave a gap. No timers involved.
private var signalSources: [DispatchSourceSignal] = []
for sig in [SIGTERM, SIGINT, SIGHUP] {
    signal(sig, SIG_IGN) // the dispatch source receives it instead of the default handler
    let source = DispatchSource.makeSignalSource(signal: sig, queue: .main)
    source.setEventHandler {
        if let tap { CGEvent.tapEnable(tap: tap, enable: false); CFMachPortInvalidate(tap) }
        notify_cancel(changeToken)
        commandListener?.invalidate()
        publishStatus(AgentStatus()) // not running
        log.info("shutting down on signal \(sig)")
        say("shutting down (signal \(sig))")
        exit(0)
    }
    source.resume()
    signalSources.append(source)
}

#if !KEYLOOM_NO_TAP
guard let created = createTap() else {
    log.error("CGEvent.tapCreate failed")
    say("could not create event tap.")
    exit(1)
}
tap = created
CFRunLoopAddSource(CFRunLoopGetMain(), CFMachPortCreateRunLoopSource(nil, created, 0), .commonModes)
CGEvent.tapEnable(tap: created, enable: true)
#endif
// App commands over XPC: only for the launchd job (the Mach service exists only there) embedded in Keyloom.app.
if launchedByLaunchd,
   let app = AgentIPC.enclosingApp(ofAgent: Bundle.main.bundleURL),
   let requirement = AgentIPC.appPeerRequirement(agent: Bundle.main.bundleURL, app: app) { // S-12: pin to our own signer
    let listener = NSXPCListener(machServiceName: AgentIPC.machServiceName)
    listener.setConnectionCodeSigningRequirement(requirement)
    listener.delegate = commandService
    listener.resume()
    commandListener = listener
}
publishStatus()
log.info("agent running, \(engine.index.count) snippet(s)")
if let started = processStartNs() {
    let wall = Date().timeIntervalSince1970 * 1e9
    say(String(format: "event tap created and enabled (cold start %.1f ms after exec)", (wall - Double(started)) / 1e6))
} else {
    say("event tap created and enabled")
}
CFRunLoopRun()
