import AppKit
import KeyloomTemplates
import SwiftUI

enum DesignSpacing {
    static let extraSmall: CGFloat = 4
    static let small: CGFloat = 8
    static let medium: CGFloat = 12
    static let standard: CGFloat = 16
    static let large: CGFloat = 24
    static let extraLarge: CGFloat = 32
    /// Leading inset of a macOS 14 grouped `Form` card; aligns `PageHeader` with the cards.
    static let formInset: CGFloat = 20
}

enum DesignRadius {
    static let compact: CGFloat = 6
    static let standard: CGFloat = 8
    static let container: CGFloat = 10
    static let panel: CGFloat = 12
}

enum DesignType {
    static let windowHeading: Font = .system(size: 26, weight: .bold)
    static let sectionHeading: Font = .system(size: 14, weight: .semibold)
    static let listTitle: Font = .system(size: 13, weight: .semibold)
    static let body: Font = .system(size: 13)
    static let editorSize: CGFloat = 14
    static let secondary: Font = .system(size: 12)
    static let caption: Font = .system(size: 11)
    static let shortcut: Font = .system(size: 13, design: .monospaced)
    static let shortcutCompact: Font = .system(size: 12, design: .monospaced)
    static let template: Font = .system(size: 14, design: .monospaced)
    static let toolbarTitle: Font = .system(size: 15, weight: .semibold)
}

enum DesignColor {
    static let window = Color(nsColor: .windowBackgroundColor)
    static let sidebar = Color(nsColor: .underPageBackgroundColor) // opaque fallback for custom sidebar surfaces
    static let content = Color(nsColor: .controlBackgroundColor)
    static let editor = NSColor.textBackgroundColor
    static let primary = Color(nsColor: .labelColor)
    static let secondary = Color(nsColor: .secondaryLabelColor)
    static let tertiary = Color(nsColor: .tertiaryLabelColor)
    static let separator = Color(nsColor: .separatorColor)
    static let selection = Color(nsColor: .selectedContentBackgroundColor)
    static let accent = Color.accentColor
    static let success = Color(nsColor: .systemGreen)
    static let warning = Color(nsColor: .systemOrange)
    static let error = Color(nsColor: .systemRed)
    static let disabled = Color(nsColor: .disabledControlTextColor)
    static let hover = Color(nsColor: .quaternaryLabelColor)
    /// Inset fill: preview output, info rows, recovery-code box, code blocks.
    static let inset = HierarchicalShapeStyle.quaternary
}

enum TemplateTokenStyle {
    static func color(for kind: TemplateSyntax.Kind, accent: NSColor = .controlAccentColor) -> NSColor {
        switch kind {
        case .name: return .systemPurple
        case .brace, .separator: return braceColor(accent: accent)
        case .escape: return .secondaryLabelColor
        }
    }

    /// The user's accent, unless it is nearly colourless (Graphite), where braces would match escapes and plain text.
    static func braceColor(accent: NSColor) -> NSColor {
        guard let rgb = accent.usingColorSpace(.sRGB), rgb.saturationComponent >= 0.2 else { return .systemBlue }
        return accent
    }
}
