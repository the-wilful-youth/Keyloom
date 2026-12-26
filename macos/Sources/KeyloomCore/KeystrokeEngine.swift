/// The agent's per-keystroke state: the current snippet index and the characters typed since the last reset.
///
/// The two have separate lifecycles. `install` swaps the index and keeps the typed characters, so a reload never
/// loses a half-typed shortcut, and it never expands anything by itself: matching happens only in `type`, against
/// whatever index is current when that keystroke arrives. Not thread-safe; the agent uses it on the main thread only.
public struct KeystrokeEngine: Sendable {
    public private(set) var index: ShortcutIndex
    /// Sized for the longest possible shortcut + delimiter + boundary character, so an index swap that changes the
    /// longest shortcut never has to resize or truncate it.
    private var buffer = TypingBuffer(capacity: ShortcutIndex.maxShortcutLength + 2)
    private var lastTarget: Int64?
    /// A dead key was pressed and its accent is still pending in the field: the next text key completes it.
    private var deadKeyPending = false

    public init(index: ShortcutIndex = ShortcutIndex([ShortcutIndex.Entry]())) { self.index = index }

    /// Replaces the snippet index; typed characters are kept and nothing is matched until the next keystroke.
    public mutating func install(_ new: ShortcutIndex) { index = new }

    /// Caret moved, focus changed, a command chord, Secure Input…: what was typed no longer precedes the caret.
    public mutating func reset() { buffer.reset(); deadKeyPending = false }

    public mutating func backspace() { buffer.deleteLast() }

    /// One user keyDown (simulated event tests drive this directly): classifies it (`KeyEffect.classify`) and applies
    /// the effect. `text` is the event's Unicode string. Returns the match it completes, if any.
    public mutating func key(code: Int, flags: UInt64, text: ArraySlice<UInt16>) -> ShortcutIndex.Match? {
        switch KeyEffect.classify(code: code, flags: flags, text: text) {
        case .reset: reset(); return nil
        case .deadKey: deadKeyPending = true; return nil // typed nothing yet; the composed text arrives with the next key
        // Delete right after a dead key cancels the pending accent in most apps, not the character before it; how many
        // characters it removes varies, so start over.
        case .backspace: if deadKeyPending { reset() } else { backspace() }; return nil
        case .append: deadKeyPending = false; return type(String(decoding: text, as: UTF16.self))
        }
    }

    /// Keystrokes going to a different process than the previous keystroke mean focus moved: reset.
    public mutating func target(_ pid: Int64) {
        if pid != lastTarget { reset(); lastTarget = pid }
    }

    /// Appends typed text and returns the match it completes, if any (the buffer is then cleared).
    public mutating func type(_ text: String) -> ShortcutIndex.Match? {
        for ch in text { buffer.append(ch) }
        guard let hit = index.match(buffer) else { return nil }
        buffer.reset()
        return hit
    }

    public var typedCount: Int { buffer.count }
}

/// What one keyDown does to the typing buffer. The buffer must only ever hold text that still precedes the caret, so
/// any key whose effect on the field can't be modelled exactly resets it: a reset only loses a pending match, a wrong
/// trim makes a later match erase text the user didn't type as the shortcut (K-01: ⌥⌫ deletes a word, not a character).
public enum KeyEffect: Equatable, Sendable {
    case append, backspace, reset
    /// A dead key (⌥E, ´ on many layouts): no text yet. The buffer is kept, so a shortcut with an accented character
    /// after its first character still matches when the composed character arrives with the next key.
    case deadKey

    // CGEventFlags raw values (KeyloomCore doesn't link CoreGraphics). Caps Lock and device bits are ignored.
    public static let maskShift: UInt64 = 0x2_0000, maskControl: UInt64 = 0x4_0000
    public static let maskAlternate: UInt64 = 0x8_0000, maskCommand: UInt64 = 0x10_0000
    public static let maskSecondaryFn: UInt64 = 0x80_0000
    /// Carbon virtual key codes (kVK_*).
    public static let keyDelete = 0x33

    /// Keys that move the caret, commit, or delete forward: Return, keypad Enter, Tab, Escape, Forward Delete, Help/Insert,
    /// keypad Clear, Home, End, Page Up/Down and the arrows.
    private static func isResetKey(_ code: Int) -> Bool {
        switch code {
        case 0x24, 0x4C, 0x30, 0x35, 0x75, 0x72, 0x47, 0x73, 0x77, 0x74, 0x79, 0x7B, 0x7C, 0x7D, 0x7E: return true
        default: return false
        }
    }

    /// ⌘/⌃ chords are commands (cut, paste, undo, select all, ⌘⌫, ⌃H, emacs keys…); Globe/fn chords open the emoji
    /// viewer, dictation and other system actions (fn also marks arrows, F-keys, Home/End, which reset anyway).
    /// Option is text on many layouts, except with Delete (word delete).
    public static func classify(code: Int, flags: UInt64, text: ArraySlice<UInt16>) -> KeyEffect {
        if flags & (maskCommand | maskControl | maskSecondaryFn) != 0 { return .reset }
        if code == keyDelete {
            return flags & maskAlternate == 0 ? .backspace : .reset // ⇧⌫ deletes one character in macOS text views
        }
        if isResetKey(code) { return .reset }
        // Empty = dead key (IME composition never gets here: the agent resets on every key while an input method is
        // active). Control characters and AppKit function-key code points (U+F700–U+F74F: F-keys, arrows, Insert…)
        // aren't text. U+F8FF (Apple logo) is.
        if text.isEmpty { return .deadKey }
        for u in text where u < 0x20 || u == 0x7F || (0xF700...0xF74F).contains(u) { return .reset }
        return .append
    }
}

/// Re-enable delay after the system disables the event tap: immediate the first time, then doubling from 100 ms up to
/// 5 s while disables keep coming less than 10 s apart, so a disable storm can't spin the agent (K-29).
public struct TapReenableBackoff: Sendable {
    private var streak = 0
    private var last: UInt64?
    public init() {}

    /// Delay in nanoseconds before re-enabling, for a disable at monotonic time `now` (ns).
    public mutating func delay(now: UInt64) -> UInt64 {
        if let last, now &- last < 10_000_000_000 { streak = min(streak + 1, 7) } else { streak = 0 }
        last = now
        return streak == 0 ? 0 : min(5_000_000_000, 100_000_000 << UInt64(streak - 1))
    }
}

/// What a template match looked like, captured on the main thread when it matched. The result is inserted only if
/// the same snapshot, taken again right before posting, still agrees (see `rejection`).
public struct InsertionContext: Equatable, Sendable {
    /// The agent's typing generation: bumped by every keystroke, click and context reset (sleep/wake, input source).
    public var typingGeneration: UInt64
    /// Owner of the frontmost window. nil = unknown: focus is then guarded by `typingGeneration` alone.
    public var frontPID: Int32?
    /// Body of the matched snippet in the current index; nil if a reload removed it.
    public var body: String?

    public init(typingGeneration: UInt64, frontPID: Int32?, body: String?) {
        self.typingGeneration = typingGeneration; self.frontPID = frontPID; self.body = body
    }

    /// The pid the focus check is armed with: the matched key's target process, if it also owns the front window (so
    /// re-reading the front window later describes the same thing). Otherwise nil: unknown, typing generation only.
    public static func focusPID(keyTarget: Int64, frontOwner: Int32?) -> Int32? {
        guard keyTarget != 0, let frontOwner, Int64(frontOwner) == keyTarget else { return nil }
        return frontOwner
    }

    public enum Rejection: String, Sendable {
        case paused, secureInput, typingContinued, focusChanged, snippetChanged
    }

    /// Why a result captured as `self` must not be inserted into `now`, or nil if it may.
    /// A front app known at match time but unknown now counts as changed: erasing nothing is the safe default.
    public func rejection(now: InsertionContext, paused: Bool, secureInput: Bool) -> Rejection? {
        if paused { return .paused }
        if secureInput { return .secureInput }
        if now.typingGeneration != typingGeneration { return .typingContinued }
        if let frontPID, now.frontPID != frontPID { return .focusChanged }
        if now.body != body { return .snippetChanged }
        return nil
    }
}

/// The listen-only tap can neither hold keys back nor see keys still queued in the window server. A key typed within a
/// few milliseconds after a match can therefore reach the app after the agent decided to erase the shortcut, so the
/// expansion erases the wrong characters (V-03).
///
/// This guard compares how many keyDowns the HID layer has counted since the match with how many the tap has seen. Until
/// the tap has caught up, the agent waits briefly; once it has, the usual `typingContinued` rejection applies to the new
/// key. If it never catches up (for example, another event tap swallowed the key), the expansion is dropped instead of
/// risking a wrong erase. Without an active tap (Accessibility), it can't close the race completely: keys reaching the
/// HID layer before the matched key was handled are already in the baseline.
public struct PendingKeys: Equatable, Sendable {
    /// `CGEventSourceCounterForEventType(.hidSystemState, .keyDown)` at match time (wraps).
    public var hidKeyDowns: UInt32
    /// keyDowns the tap had delivered at match time, the agent's own included.
    public var tapKeyDowns: UInt64

    public init(hidKeyDowns: UInt32, tapKeyDowns: UInt64) { self.hidKeyDowns = hidKeyDowns; self.tapKeyDowns = tapKeyDowns }

    public enum Verdict: Equatable, Sendable { case caughtUp, wait, giveUp }

    public static let maxWaits = 5
    public static let waitMilliseconds = 4

    public func verdict(hidNow: UInt32, tapNow: UInt64, waits: Int) -> Verdict {
        let pressed = UInt64(hidNow &- hidKeyDowns)
        if pressed <= tapNow &- tapKeyDowns { return .caughtUp } // posted or session-level keys only make the tap count higher
        return waits < Self.maxWaits ? .wait : .giveUp
    }
}

/// Per-application exclusions, consulted on every keystroke. The pid → bundle id lookup runs only when the target
/// process changes, so a keystroke usually costs one pid comparison.
public struct AppExclusions: Sendable {
    /// Always excluded: a shortcut typed into Keyloom's own editor or form would otherwise expand there (D-IPC-9).
    public static let keyloomApp = "com.keyloom.app"
    /// The user's list (Settings → Exclusions); `keyloomApp` is excluded on top of it.
    public var excludedBundleIDs: Set<String> = [] { didSet { lastPID = nil } }
    private var lastPID: Int64?
    private var lastExcluded = false

    public init(excludedBundleIDs: Set<String> = []) { self.excludedBundleIDs = excludedBundleIDs }

    /// shortcut: one-entry cache; a pid reused by a new process while it keeps focus keeps the old answer until focus moves.
    public mutating func isExcluded(pid: Int64, resolve: (Int64) -> String?) -> Bool {
        if pid == lastPID { return lastExcluded }
        lastPID = pid
        lastExcluded = resolve(pid).map { $0 == Self.keyloomApp || excludedBundleIDs.contains($0) } ?? false
        return lastExcluded
    }

    /// `/A.app/Contents/MacOS/A` → `/A.app` (the innermost enclosing `.app`), nil if the executable isn't in an app.
    public static func appBundlePath(forExecutable path: String) -> String? {
        let parts = path.split(separator: "/", omittingEmptySubsequences: false)
        guard let i = parts.dropLast().lastIndex(where: { $0.hasSuffix(".app") }) else { return nil }
        return parts[...i].joined(separator: "/")
    }
}

/// Which target processes' input invalidates a form result (bumps the agent's `formGeneration`): the open form's
/// target, plus targets of submitted forms still evaluating or waiting for focus (pid → count). Without the counts, a
/// second form opened during that wait replaced the open target, so typing back in the first app no longer invalidated
/// its result, which could then erase the newly typed characters instead of the shortcut. Times: monotonic ns.
public struct FormInputTargets: Sendable {
    /// Target of the open form, 0 when none: the only per-event cost while no form is open is this comparison.
    public private(set) var openTarget: Int64 = 0
    private var openExpiresAt: UInt64 = 0
    private var submitted: [Int64: Int] = [:]

    public init() {}

    public mutating func opened(target: Int64, expiresAt: UInt64) { openTarget = target; openExpiresAt = expiresAt }
    /// The open form was cancelled, or finished with no other form waiting.
    public mutating func closed() { openTarget = 0 }
    public mutating func submitted(target: Int64) { submitted[target, default: 0] += 1 }
    /// A submitted form finished; `formPending` = another form is still waiting.
    public mutating func finished(target: Int64, formPending: Bool) {
        if let n = submitted[target] { submitted[target] = n > 1 ? n - 1 : nil }
        if !formPending { openTarget = 0 }
    }

    /// Whether a user keystroke or click aimed at `target` (0 = unknown) counts as input to a form's original app.
    /// `now` is read only while a form is open.
    public mutating func countsInput(target: Int64, now: () -> UInt64) -> Bool {
        if openTarget != 0, now() >= openExpiresAt { openTarget = 0 } // expired unanswered: stop tracking its app
        guard openTarget != 0 || !submitted.isEmpty else { return false }
        return target == 0 || target == openTarget || submitted[target] != nil
    }
}

/// The one interactive-form request the agent keeps waiting for the app (IPC v2). Opening a new request replaces the
/// previous one, whose id then answers as unknown. Times are monotonic nanoseconds, injected for tests.
/// Lifecycle: open → (claim → finish | reopen) | cancel | expire. `claim` marks the request answered before any
/// evaluation, so a duplicate submission of the same id is rejected.
public struct PendingForm<Payload> {
    private struct Entry {
        let id: String
        let payload: Payload
        let expiresAt: UInt64
        var answered = false
    }
    private var entry: Entry?

    public init() {}

    public mutating func open(id: String, payload: Payload, now: UInt64, timeoutNs: UInt64) {
        entry = Entry(id: id, payload: payload, expiresAt: now &+ timeoutNs)
    }

    private func live(_ now: UInt64) -> Entry? {
        guard let entry, !entry.answered, now < entry.expiresAt else { return nil }
        return entry
    }

    /// The request still waiting for an answer, if any.
    public func pending(now: UInt64) -> Payload? { live(now)?.payload }

    /// Marks `id` answered and returns its payload; nil if unknown, expired, replaced or already answered.
    public mutating func claim(_ id: String, now: UInt64) -> Payload? {
        guard let e = live(now), e.id == id else { return nil }
        entry?.answered = true
        return e.payload
    }

    /// Validation failed: the claimed request waits for another submission (its expiry is unchanged).
    public mutating func reopen(_ id: String) { if entry?.id == id { entry?.answered = false } }

    /// Done with a claimed request (inserted, failed or context lost).
    public mutating func finish(_ id: String) { if entry?.id == id { entry = nil } }

    /// Cancels a waiting request; false if `id` isn't the waiting one (unknown, expired or being evaluated).
    public mutating func cancel(_ id: String, now: UInt64) -> Bool {
        guard live(now)?.id == id else { return false }
        entry = nil
        return true
    }
}
