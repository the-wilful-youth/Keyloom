import AppKit
import Testing
@testable import KeyloomApp

@Suite @MainActor struct LineNumberTests {
    @Test func emptyTextHasOneLine() {
        let index = LineIndex("")
        #expect(index.starts == [0])
        #expect(index.line(containing: 0) == 0 && index.isLineStart(0))
    }

    @Test func trailingBreakAddsAnEmptyLastLine() {
        #expect(LineIndex("a\nb").starts == [0, 2])
        #expect(LineIndex("a\nb\n").starts == [0, 2, 4])
        #expect(LineIndex("\n\n").lineCount == 3)
    }

    @Test func crlfCountsOnceAndOtherBreaksCount() {
        #expect(LineIndex("a\r\nb\r\n").starts == [0, 3, 6])
        #expect(LineIndex("a\rb").starts == [0, 2])
        #expect(LineIndex("a\u{2029}b").starts == [0, 2])
        #expect(LineIndex("a\u{2028}b").starts == [0]) // line separator stays in its paragraph
        // "\r" at the end of a chunk followed by "\n": one break, and the "\n" is not a line start.
        let index = LineIndex("x\r\ny")
        #expect(!index.isLineStart(2) && index.isLineStart(3))
    }

    @Test func offsetsAreUTF16ForEmojiAndCombiningMarks() {
        // 👩‍💻 is 5 UTF-16 units, "é" as e + U+0301 is 2.
        let text = "👩‍💻\ne\u{301}\nz" as NSString
        let index = LineIndex(text)
        #expect(index.starts == [0, 6, 9])
        #expect(index.line(containing: 4) == 0 && index.line(containing: 7) == 1 && index.line(containing: 9) == 2)
        #expect(index.line(containing: text.length) == 2)
    }

    @Test func veryLongLineIsOneLine() {
        let long = String(repeating: "x", count: 200_000)
        let index = LineIndex((long + "\nend") as NSString)
        #expect(index.lineCount == 2)
        #expect(index.line(containing: 199_999) == 0 && index.line(containing: 200_001) == 1)
    }

    @Test func manyLinesBinarySearch() {
        let index = LineIndex(String(repeating: "ab\n", count: 10_000) as NSString)
        #expect(index.lineCount == 10_001)
        for line in [0, 1, 4_999, 10_000] { #expect(index.line(containing: line * 3) == line) }
        #expect(index.line(containing: 4_999 * 3 + 2) == 4_999)
    }

    @Test func gutterGrowsWithDigits() {
        #expect(LineNumberRuler.thickness(lineCount: 1) == LineNumberRuler.thickness(lineCount: 99))
        #expect(LineNumberRuler.thickness(lineCount: 1_000) > LineNumberRuler.thickness(lineCount: 99))
    }

    /// Offscreen text view (never shown): numbers only the first visual line of a wrapped paragraph, and the empty
    /// last line after a final break.
    @MainActor @Test func rulerNumbersVisibleLogicalLines() throws {
        let scroll = NSTextView.scrollableTextView()
        scroll.frame = NSRect(x: 0, y: 0, width: 240, height: 400)
        let view = try #require(scroll.documentView as? NSTextView)
        view.font = .monospacedSystemFont(ofSize: 14, weight: .regular)
        view.string = "one\n" + String(repeating: "wrap ", count: 40) + "\nthree\n"
        TemplateTextView.setLineNumbers(true, scroll: scroll, view: view)
        let ruler = try #require(scroll.verticalRulerView as? LineNumberRuler)
        scroll.tile()
        let labels = ruler.visibleLabels()
        #expect(labels.map(\.number) == [1, 2, 3, 4])
        // Line 2 wraps, so line 3 sits several visual lines below it.
        #expect(labels[2].rect.minY - labels[1].rect.minY > 2 * labels[1].rect.height)
        #expect(labels[3].rect.minY == labels[2].rect.maxY) // the empty last line directly follows line 3
        view.setSelectedRange(NSRange(location: 2, length: 3)) // selection changes must not force TextKit 1
        #expect(view.textLayoutManager != nil)
        #expect(ruler.visibleLabels().map(\.number) == [1, 2, 3, 4])
        view.string = "a\r\nb"
        #expect(ruler.visibleLabels().map(\.number) == [1, 2])
        view.string = ""
        #expect(ruler.visibleLabels().map(\.number) == [1])
        TemplateTextView.setLineNumbers(false, scroll: scroll, view: view)
        #expect(scroll.verticalRulerView == nil && !scroll.rulersVisible)
    }
}
