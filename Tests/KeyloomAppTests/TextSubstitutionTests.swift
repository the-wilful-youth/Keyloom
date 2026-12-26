import AppKit
import Testing
@testable import KeyloomApp

@Suite @MainActor struct TextSubstitutionTests {
    /// Writes into a throwaway suite, never .standard.
    @Test func disablingWritesFalseForEverySubstitutionKey() throws {
        let suite = "keyloom-test-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        for key in KeyloomApp.textSubstitutionKeys { defaults.set(true, forKey: key) }
        KeyloomApp.disableTextSubstitution(in: defaults)
        for key in ["NSAutomaticQuoteSubstitutionEnabled", "NSAutomaticDashSubstitutionEnabled",
                    "NSAutomaticTextReplacementEnabled", "NSAutomaticSpellingCorrectionEnabled"] {
            #expect(defaults.object(forKey: key) as? Bool == false, "\(key)")
        }
        for key in KeyloomApp.textSubstitutionKeys { #expect(defaults.object(forKey: key) as? Bool == false, "\(key)") }
    }

    /// V-08 static half: the template editor is plain text with every substitution off, and stores input verbatim.
    @MainActor @Test func templateEditorKeepsTypedTextVerbatim() {
        let view = NSTextView(frame: NSRect(x: 0, y: 0, width: 400, height: 200))
        view.isAutomaticQuoteSubstitutionEnabled = true
        view.isAutomaticDashSubstitutionEnabled = true
        view.isAutomaticTextReplacementEnabled = true
        view.isAutomaticLinkDetectionEnabled = true
        TemplateTextView.configureVerbatim(view)
        #expect(!view.isRichText && view.allowsUndo)
        #expect(!view.isAutomaticQuoteSubstitutionEnabled && !view.isAutomaticDashSubstitutionEnabled)
        #expect(!view.isAutomaticTextReplacementEnabled && !view.isAutomaticSpellingCorrectionEnabled)
        #expect(!view.isAutomaticLinkDetectionEnabled && !view.isAutomaticDataDetectionEnabled)
        #expect(!view.isAutomaticTextCompletionEnabled && !view.smartInsertDeleteEnabled)
        let literal = #""x" -- https://a.b {"k":1}"#
        view.insertText(literal, replacementRange: NSRange(location: 0, length: 0))
        #expect(view.string == literal)
    }

    /// UI-3: replacing the text from outside (Revert, snippet switch) leaves no undo that would replay old edits.
    @MainActor @Test func externalReplaceClearsUndoHistory() {
        let undo = UndoManager()
        undo.groupsByEvent = false // no run loop events in a unit test
        let owner = UndoOwner(undo)
        let view = NSTextView(frame: NSRect(x: 0, y: 0, width: 400, height: 200))
        TemplateTextView.configureVerbatim(view)
        view.delegate = owner
        TemplateTextView.replaceText(of: view, with: "first snippet")
        undo.beginUndoGrouping()
        view.insertText(" edited", replacementRange: NSRange(location: 13, length: 0))
        view.breakUndoCoalescing()
        undo.endUndoGrouping()
        #expect(undo.canUndo) // the edit itself is undoable
        TemplateTextView.replaceText(of: view, with: "other snippet")
        #expect(!undo.canUndo)
        #expect(view.string == "other snippet")
    }
}

/// Supplies the undo manager a window would (the test view has none).
private final class UndoOwner: NSObject, NSTextViewDelegate {
    let undo: UndoManager
    init(_ undo: UndoManager) { self.undo = undo }
    func undoManager(for view: NSTextView) -> UndoManager? { undo }
}
