import AppKit
import SwiftUI
import Testing
@testable import KeyloomApp

@Suite
struct ListRowForegroundTests {
    @Test func selectionUsesNativeBackgroundProminence() {
        #expect(ListRowForeground(isSelected: false, prominence: .standard) == .unselected)
        #expect(ListRowForeground(isSelected: false, prominence: .increased) == .unselected)
        #expect(ListRowForeground(isSelected: true, prominence: .standard) == .inactiveSelection)
        #expect(ListRowForeground(isSelected: true, prominence: .increased) == .activeSelection)
    }

    @Test func brightAccentUsesDarkTextWhenLightTextWouldFail() {
        let yellow = NSColor(srgbRed: 1, green: 0.82, blue: 0.14, alpha: 1)
        let orange = NSColor(srgbRed: 1, green: 0.53, blue: 0.15, alpha: 1)
        #expect(ListRowForeground.readableColor(preferred: .white, background: yellow) == .black)
        #expect(ListRowForeground.readableColor(preferred: .white, background: orange) == .black)
    }

    @Test func highContrastSemanticForegroundIsRetained() {
        let graphite = NSColor(srgbRed: 0.29, green: 0.30, blue: 0.32, alpha: 1)
        let foreground = NSColor(srgbRed: 0.95, green: 0.95, blue: 0.95, alpha: 1)
        #expect(ListRowForeground.readableColor(preferred: foreground, background: graphite) == foreground)
    }

    @Test func translucentTextIsCheckedAfterCompositing() {
        let dimBlack = NSColor(srgbRed: 0, green: 0, blue: 0, alpha: 0.2)
        let grey = NSColor(srgbRed: 0.75, green: 0.75, blue: 0.75, alpha: 1)
        #expect(ListRowForeground.readableColor(preferred: dimBlack, background: grey) == .black)
    }
}
