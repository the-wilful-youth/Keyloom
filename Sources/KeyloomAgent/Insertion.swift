// How text reaches the focused app. The CGEvent strategy is the only one; see `InsertionStrategy`.
import Carbon.HIToolbox
import CoreGraphics
import KeyloomCore

/// Erase `deleting` characters before the caret, type `text`, then press ← `cursorLeft` times. Runs on the main thread.
///
/// An Accessibility strategy (AXUIElement + kAXSelectedTextAttribute) is deliberately not implemented yet: it needs the
/// Accessibility grant, which is broader than PostEvent (docs/user-guide/permissions.md), there is no setting to opt into it, and
/// it still has to erase the shortcut per app. When it is added it must check AXIsProcessTrusted() and never prompt.
protocol InsertionStrategy {
    func insert(deleting count: Int, text: String, cursorLeft: Int)
}

/// Synthetic keystrokes stamped with `marker`, so the agent's own tap ignores them (no recursive expansion).
/// The plan is posted in one synchronous, unpaced loop; the context was checked just before (`rejection` in main.swift).
/// shortcut: no per-chunk pacing or mid-loop focus check; add them only if the manual matrix shows dropped or misrouted events.
struct CGEventInsertion: InsertionStrategy {
    /// One private-state source for the process lifetime, used only on the main thread.
    /// Suspected cause of a 16 KB VM-region-per-expansion leak when created per call (docs/development/benchmarks.md, "History").
    let source: CGEventSource?
    let marker: Int64

    func insert(deleting count: Int, text: String, cursorLeft: Int) {
        let plan = InsertionPlan(deleting: count, text: text, cursorLeft: cursorLeft)
        for _ in 0..<plan.backspaces { press(kVK_Delete) }
        // Virtual key 0 (kVK_ANSI_A) carries the Unicode payload. Kept until the manual matrix shows an app that reads the
        // keycode instead (JetBrains, remote desktop: docs/MACOS_COMPATIBILITY_MATRIX.md E27/E28).
        for chunk in plan.chunks {
            let units = Array(chunk.utf16)
            for down in [true, false] {
                let e = CGEvent(keyboardEventSource: source, virtualKey: 0, keyDown: down)
                e?.keyboardSetUnicodeString(stringLength: units.count, unicodeString: units)
                post(e)
            }
        }
        for _ in 0..<plan.cursorLeft { press(kVK_LeftArrow) }
    }

    private func press(_ key: Int) {
        post(CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(key), keyDown: true))
        post(CGEvent(keyboardEventSource: source, virtualKey: CGKeyCode(key), keyDown: false))
    }

    private func post(_ event: CGEvent?) {
        guard let event else { return }
        event.flags = [] // don't inherit modifiers the user is still holding
        event.setIntegerValueField(.eventSourceUserData, value: marker)
        event.post(tap: .cghidEventTap)
    }
}
