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

    public init(index: ShortcutIndex = ShortcutIndex([ShortcutIndex.Entry]())) { self.index = index }

    /// Replaces the snippet index; typed characters are kept and nothing is matched until the next keystroke.
    public mutating func install(_ new: ShortcutIndex) { index = new }

    /// Caret moved, focus changed, a command chord, Secure Input…: what was typed no longer precedes the caret.
    public mutating func reset() { buffer.reset() }

    public mutating func backspace() { buffer.deleteLast() }

    /// Keystrokes going to a different process than the previous keystroke mean focus moved: reset.
    public mutating func target(_ pid: Int64) {
        if pid != lastTarget { buffer.reset(); lastTarget = pid }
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
