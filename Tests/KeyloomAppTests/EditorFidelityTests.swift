import Foundation
import Testing
@testable import KeyloomApp

@Suite @MainActor struct EditorFidelityTests {
    @Test func disabledNoteNamesTheShortcut() {
        #expect(SnippetEditor.disabledNote(shortcut: ";oldsig") == "Disabled: typing ;oldsig does nothing until you turn on Enabled.")
        #expect(SnippetEditor.disabledNote(shortcut: "") == "Disabled: this snippet doesn't expand until you turn on Enabled.")
    }

    @Test func disabledPreviewLabelsAreConditional() {
        #expect(SnippetEditor.plainPreviewLabels(enabled: true) == ("You type", "Keyloom erases", "Then types"))
        #expect(SnippetEditor.plainPreviewLabels(enabled: false) == ("When enabled, you type", "Keyloom erases", "then types"))
    }

    @Test func valuesCaptionNamesTheMode() {
        #expect(SnippetEditor.valuesCaption(live: false).hasPrefix("Example values:"))
        #expect(SnippetEditor.valuesCaption(live: true).hasPrefix("Live values:"))
    }

    @Test func lastModifiedIsRelativeToTheGivenNow() {
        let now = Date(timeIntervalSinceReferenceDate: 800_000_000)
        let text = SnippetEditor.lastModifiedText(now.addingTimeInterval(-120), relativeTo: now)
        #expect(text.contains("2"))
        #expect(SnippetEditor.lastModifiedText(now.addingTimeInterval(-120), relativeTo: now) == text) // deterministic
    }

    @Test func adaptivePreviewHeightReservesSpaceForTextAndMeasuredFeedback() {
        // 760 × 480 window: ≈ 376 pt above the action bar; header ≈ 117 + mode row 40.
        let cap = SnippetEditor.previewContentCap(availableHeight: 376, fixedPartsHeight: 157)
        #expect(cap >= 40 && cap < 132)
        #expect(SnippetEditor.previewContentCap(availableHeight: 1_000, fixedPartsHeight: 157) == 132)
        #expect(SnippetEditor.previewContentCap(availableHeight: 0, fixedPartsHeight: 157) == 24)
        // A warning line in the header or status line takes its height from the preview, not from the text.
        #expect(SnippetEditor.previewContentCap(availableHeight: 400, fixedPartsHeight: 200)
                < SnippetEditor.previewContentCap(availableHeight: 400, fixedPartsHeight: 157))
    }

    @Test func adaptivePreviewHeightAccountsForDensity() {
        let compact = SnippetEditor.previewContentCap(availableHeight: 376, fixedPartsHeight: 157, density: .compact)
        let balanced = SnippetEditor.previewContentCap(availableHeight: 376, fixedPartsHeight: 157, density: .balanced)
        let spacious = SnippetEditor.previewContentCap(availableHeight: 376, fixedPartsHeight: 157, density: .spacious)
        #expect(compact > balanced)
        #expect(balanced > spacious)
        #expect(spacious >= 24)
    }

    @Test func shortEditorOffersPreviewInSheetWhenWarningsCrowdInlineCard() {
        #expect(SnippetEditor.previewFitsInline(availableHeight: 360, fixedPartsHeight: 170, density: .spacious))
        #expect(!SnippetEditor.previewFitsInline(availableHeight: 360, fixedPartsHeight: 220, density: .spacious))
        #expect(SnippetEditor.previewFitsInline(availableHeight: 560, fixedPartsHeight: 220, density: .spacious))
    }

    @Test func emptyEditorGuidanceDependsOnMode() {
        #expect(SnippetEditor.emptyGuidance(isTemplate: false) == "Type the text Keyloom should insert.")
        #expect(SnippetEditor.emptyGuidance(isTemplate: true) == "Type text and add {expressions} with Insert.")
    }

    @Test func trialFooterCopy() {
        #expect(FormSections.trialFooter == "Sample input. Nothing is typed; counters and variables stay unchanged.")
    }
}
