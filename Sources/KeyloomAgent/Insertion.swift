// How text reaches the focused app. The CGEvent strategy is the only one; see `InsertionStrategy`.
import Carbon.HIToolbox
import CoreGraphics
import KeyloomCore
import KeyloomTemplates

/// Erase `deleting` characters before the caret, type `text`, then press ← `cursorLeft` times. Runs on the main thread.
///
/// An Accessibility strategy (AXUIElement + kAXSelectedTextAttribute) is deliberately not implemented yet: it needs the
/// Accessibility grant, which is broader than PostEvent (docs/user-guide/permissions.md), there is no setting to opt into it, and
/// it still has to erase the shortcut per app. When it is added it must check AXIsProcessTrusted() and never prompt.
protocol InsertionStrategy {
    func insert(deleting count: Int, text: String, cursorLeft: Int)
}

/// Synthetic keystrokes stamped with `marker`, so the agent's own tap ignores them (no recursive expansion).
struct CGEventInsertion: InsertionStrategy {
    /// One private-state source for the process lifetime, used only on the main thread.
    /// Suspected cause of a 16 KB VM-region-per-expansion leak when created per call (docs/development/benchmarks.md, "History").
    let source: CGEventSource?
    let marker: Int64

    func insert(deleting count: Int, text: String, cursorLeft: Int) {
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
        for _ in 0..<min(cursorLeft, TemplateLimits.outputLength) {
            post(CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_LeftArrow), keyDown: true))
            post(CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(kVK_LeftArrow), keyDown: false))
        }
    }

    private func post(_ event: CGEvent?) {
        guard let event else { return }
        event.flags = [] // don't inherit modifiers the user is still holding
        event.setIntegerValueField(.eventSourceUserData, value: marker)
        event.post(tap: .cghidEventTap)
    }
}
