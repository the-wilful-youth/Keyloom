// The keystrokes one expansion posts, as plain data, so the CGEvent strategy (KeyloomAgent/Insertion.swift) is testable.

/// Erase `backspaces` characters, type `chunks` (one Unicode keyDown/keyUp pair each), then press ← `cursorLeft` times.
///
/// Newlines stay inside the chunks as "\n" Unicode text, not Return keypresses: that is the path verified in TextEdit.
/// Whether chat apps and terminals need a real kVK_Return is open (docs/MACOS_COMPATIBILITY_MATRIX.md E17).
public struct InsertionPlan: Equatable, Sendable {
    /// Conservative chunk size. Not an Apple-documented limit: on macOS 27.3 a CGEvent keeps 200 UTF-16 units through
    /// CGEventKeyboardSetUnicodeString and CGEventCreateData, but what receiving frameworks accept is unverified.
    public static let maxChunkUTF16 = 20

    public let backspaces: Int
    /// Each at most `maxChunkUTF16` units, never splitting a grapheme cluster (so never a surrogate pair); a single
    /// cluster longer than that is its own chunk (`unicodeChunks`).
    public let chunks: [String]
    public let cursorLeft: Int

    /// Negative counts become 0 (a negative range would trap), and the caret never moves left past the inserted text.
    public init(deleting: Int, text: String, cursorLeft: Int) {
        backspaces = max(0, deleting)
        chunks = unicodeChunks(text, maxUTF16: Self.maxChunkUTF16)
        self.cursorLeft = min(max(0, cursorLeft), text.count)
    }

    /// Synthetic events posted: a keyDown and a keyUp per step.
    public var eventCount: Int { 2 * (backspaces + chunks.count + cursorLeft) }
}
