import AppKit
import SwiftUI

/// The list retains its native selection, focus ring, and keyboard behavior.
/// Use the matching foreground palette for custom text and symbols inside its rows.
enum ListRowForeground: Equatable {
    case unselected, activeSelection, inactiveSelection

    init(isSelected: Bool, prominence: BackgroundProminence) {
        if !isSelected {
            self = .unselected
        } else {
            self = prominence == .increased ? .activeSelection : .inactiveSelection
        }
    }

    var primary: AnyShapeStyle { selectedStyle ?? AnyShapeStyle(.primary) }
    var secondary: AnyShapeStyle { selectedStyle ?? AnyShapeStyle(.secondary) }
    var success: AnyShapeStyle { selectedStyle ?? AnyShapeStyle(DesignColor.success) }

    private var selectedStyle: AnyShapeStyle? {
        switch self {
        case .unselected: return nil
        case .activeSelection: return AnyShapeStyle(Color(nsColor: Self.activeColor))
        case .inactiveSelection: return AnyShapeStyle(Color(nsColor: Self.inactiveColor))
        }
    }

    private static let activeColor = dynamicColor(text: .alternateSelectedControlTextColor,
                                                   background: .selectedContentBackgroundColor)
    private static let inactiveColor = dynamicColor(text: .labelColor,
                                                     background: .unemphasizedSelectedContentBackgroundColor)

    private static func dynamicColor(text: NSColor, background: NSColor) -> NSColor {
        NSColor(name: nil) { appearance in
            var result = text
            appearance.performAsCurrentDrawingAppearance {
                // Resolve the appearance and accent together when AppKit draws the row.
                result = readableColor(preferred: text, background: background)
            }
            return result
        }
    }

    static func readableColor(preferred: NSColor, background: NSColor) -> NSColor {
        guard let background = background.usingColorSpace(.sRGB) else { return preferred }
        let backgroundLuminance = luminance(of: background)
        if let foreground = preferred.usingColorSpace(.sRGB) {
            if contrast(backgroundLuminance, luminance(of: foreground, over: background)) >= 4.5 { return foreground }
        }
        return contrast(backgroundLuminance, 0) >= contrast(backgroundLuminance, 1) ? .black : .white
    }

    private static func contrast(_ lhs: CGFloat, _ rhs: CGFloat) -> CGFloat {
        (max(lhs, rhs) + 0.05) / (min(lhs, rhs) + 0.05)
    }

    private static func luminance(of color: NSColor, over background: NSColor? = nil) -> CGFloat {
        func linear(_ component: CGFloat) -> CGFloat {
            component <= 0.04045 ? component / 12.92 : pow((component + 0.055) / 1.055, 2.4)
        }
        let alpha = background == nil ? 1 : color.alphaComponent
        let red = alpha * color.redComponent + (1 - alpha) * (background?.redComponent ?? 0)
        let green = alpha * color.greenComponent + (1 - alpha) * (background?.greenComponent ?? 0)
        let blue = alpha * color.blueComponent + (1 - alpha) * (background?.blueComponent ?? 0)
        return 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue)
    }
}
