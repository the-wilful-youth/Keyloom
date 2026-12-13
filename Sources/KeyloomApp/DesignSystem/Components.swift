import KeyloomAppModel
import SwiftUI

struct InlineFeedback<Action: View>: View {
    enum Tone {
        case information, warning, error, success

        var symbol: String {
            switch self {
            case .information: return "info.circle"
            case .warning: return "exclamationmark.triangle"
            case .error: return "xmark.circle"
            case .success: return "checkmark.seal"
            }
        }

        var nsTint: NSColor {
            switch self {
            case .information: return .secondaryLabelColor
            case .warning: return .systemOrange
            case .error: return .systemRed
            case .success: return .systemGreen
            }
        }

        var tint: Color { Color(nsColor: nsTint) }

        var accessibilityTitle: String {
            switch self {
            case .information: return "Information"
            case .warning: return "Warning"
            case .error: return "Error"
            case .success: return "Success"
            }
        }
    }

    let message: String
    let tone: Tone
    @ViewBuilder var action: Action
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let dark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: DesignRadius.standard, style: .continuous)
        let foreground = DesignColor.tagForeground(tone.nsTint)
        HStack(alignment: .firstTextBaseline, spacing: DesignSpacing.small) {
            Label {
                Text(message).foregroundStyle(foreground)
                    .accessibilityLabel("\(tone.accessibilityTitle): \(message)")
            } icon: {
                Image(systemName: tone.symbol)
                    .font(DesignType.secondary)
                    .foregroundStyle(foreground)
                    .accessibilityHidden(true)
            }
            .labelStyle(.titleAndIcon)
            .font(DesignType.secondary)
            .fixedSize(horizontal: false, vertical: true)
            action
        }
        .padding(.horizontal, DesignSpacing.medium)
        .padding(.vertical, DesignSpacing.small)
        .background(tone.tint.opacity(dark ? 0.16 : 0.10), in: shape)
        .overlay {
            if contrast == .increased {
                shape.strokeBorder(tone.tint.opacity(0.9), lineWidth: 1)
                    .allowsHitTesting(false).accessibilityHidden(true)
            }
        }
    }
}

extension InlineFeedback where Action == EmptyView {
    init(_ message: String, tone: Tone) {
        self.init(message: message, tone: tone) { EmptyView() }
    }
}

/// Soft pastel tag: pale hue fill with darker blended text and icon in the same hue (status, kind, Off).
/// Borderless at normal contrast; solid outline under Increase Contrast or subtle hairline on a selected row.
/// On a selected list row pass its `ListRowForeground`, so the tag follows the selection colours.
struct TintedChip: View {
    let title: String
    var symbol: String? = nil
    var tint: NSColor = .secondaryLabelColor
    var monospaced = false
    var rowForeground = ListRowForeground.unselected
    /// Lets a long title (a user's shortcut) truncate in the middle instead of overflowing a narrow column.
    var truncates = false
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let dark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: DesignRadius.chip, style: .continuous)
        let selected = rowForeground != .unselected
        let hue = Color(nsColor: tint)
        let foreground = selected ? rowForeground.primary : AnyShapeStyle(DesignColor.tagForeground(tint))
        HStack(spacing: 4) {
            if let symbol {
                Image(systemName: symbol)
                    .font(DesignType.caption.weight(.medium))
                    .accessibilityHidden(true)
            }
            Text(title).lineLimit(1).truncationMode(.middle)
        }
        .font(monospaced ? DesignType.shortcutCompact.weight(.medium) : DesignType.caption.weight(.semibold))
        .foregroundStyle(foreground)
        .padding(.horizontal, 8)
        .padding(.vertical, 3)
        .background(selected ? AnyShapeStyle(.white.opacity(0.18)) : AnyShapeStyle(hue.opacity(dark ? 0.18 : 0.11)), in: shape)
        .overlay {
            // Increase Contrast: a solid outline, since the pale fill alone can vanish.
            if contrast == .increased {
                shape.strokeBorder(selected ? AnyShapeStyle(.white.opacity(0.8))
                                            : AnyShapeStyle(hue.opacity(0.9)), lineWidth: 1)
                    .allowsHitTesting(false).accessibilityHidden(true)
            } else if selected {
                shape.strokeBorder(.white.opacity(0.25), lineWidth: 0.5)
                    .allowsHitTesting(false).accessibilityHidden(true)
            }
        }
        .fixedSize(horizontal: !truncates, vertical: true)
    }
}

/// Small all-caps group label with an optional count: "FOLDERS 4".
struct GroupLabel: View {
    let title: String
    var count: Int? = nil

    var body: some View {
        HStack(spacing: DesignSpacing.extraSmall) {
            Text(title.uppercased()).tracking(0.6)
            if let count { Text("\(count)").monospacedDigit() }
        }
        .font(DesignType.groupLabel)
        .foregroundStyle(DesignColor.secondary)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

struct SectionHeading<Action: View>: View {
    let title: String
    var description: String? = nil
    @ViewBuilder var action: Action

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: DesignSpacing.medium) {
            VStack(alignment: .leading, spacing: DesignSpacing.extraSmall) {
                Text(title).font(DesignType.sectionHeading).accessibilityAddTraits(.isHeader)
                if let description {
                    Text(description).font(DesignType.secondary).foregroundStyle(DesignColor.secondary)
                }
            }
            Spacer(minLength: 0)
            action
        }
    }
}

extension SectionHeading where Action == EmptyView {
    init(_ title: String, description: String? = nil) {
        self.init(title: title, description: description) { EmptyView() }
    }
}

struct EmptyState<Actions: View>: View {
    let title: String
    let symbol: String
    var description: String? = nil
    // Pass native buttons here in primary-first order.
    @ViewBuilder var actions: Actions

    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: symbol)
        } description: {
            if let description { Text(description) }
        } actions: {
            actions
        }
    }
}

struct ShortcutLabel: View {
    enum State { case normal, selected, disabled }

    let shortcut: String
    var state: State = .normal
    var rowForeground = ListRowForeground.unselected

    var body: some View {
        Text(shortcut)
            .font(DesignType.shortcutCompact)
            .foregroundStyle(rowForeground.secondary)
            .fontWeight(state == .selected ? .semibold : .regular)
            .lineLimit(1)
    }
}

struct SettingsRow<Control: View>: View {
    let title: String
    var description: String? = nil
    @ViewBuilder var control: Control
    @Environment(\.interfaceDensity) private var density

    var body: some View {
        LabeledContent {
            control
        } label: {
            Text(title)
            if let description { Text(description) }
        }
        // Grouped Form rows already carry the balanced inset; only add (never subtract) so separators stay native.
        .padding(.vertical, max(0, density.rowVerticalPadding - InterfaceDensity.balanced.rowVerticalPadding))
    }
}

struct KeyboardShortcutIndicator: View {
    let shortcut: KeyboardShortcut

    var body: some View {
        Text(notation)
            .font(DesignType.shortcut)
            .accessibilityLabel(spoken)
    }

    var notation: String { modifiers.map(\.symbol).joined() + key.symbol }
    var spoken: String { (modifiers.map(\.name) + [key.name]).joined(separator: " ") }

    private var modifiers: [(symbol: String, name: String)] {
        let order: [(EventModifiers, String, String)] = [
            (.control, "⌃", "Control"), (.option, "⌥", "Option"),
            (.shift, "⇧", "Shift"), (.command, "⌘", "Command")
        ]
        return order.compactMap { shortcut.modifiers.contains($0.0) ? ($0.1, $0.2) : nil }
    }

    private var key: (symbol: String, name: String) {
        switch shortcut.key {
        case .return: return ("↩", "Return")
        case .escape: return ("⎋", "Escape")
        case .delete: return ("⌫", "Delete")
        case .deleteForward: return ("⌦", "Forward Delete")
        case .tab: return ("⇥", "Tab")
        case .space: return ("␣", "Space")
        case .upArrow: return ("↑", "Up Arrow")
        case .downArrow: return ("↓", "Down Arrow")
        case .leftArrow: return ("←", "Left Arrow")
        case .rightArrow: return ("→", "Right Arrow")
        case .home: return ("↖", "Home")
        case .end: return ("↘", "End")
        case .pageUp: return ("⇞", "Page Up")
        case .pageDown: return ("⇟", "Page Down")
        case .clear: return ("⌧", "Clear")
        default:
            let character = shortcut.key.character.uppercased()
            return (character, character)
        }
    }
}

/// Copy button that writes through `copyConcealed` and then shows a static "Copied" label (no timer, no animation).
struct CopyFeedbackButton: View {
    let text: String
    var title: String = "Copy"
    @State private var copied = false

    var body: some View {
        HStack(spacing: DesignSpacing.small) {
            if copied {
                Label("Copied", systemImage: "checkmark")
                    .font(DesignType.secondary)
                    .foregroundStyle(DesignColor.secondary)
            }
            Button(title) { copyConcealed(text); copied = true }
        }
    }
}

/// Primary action: filled while enabled, plain bordered while disabled (a disabled `.borderedProminent` stays filled in light mode).
private struct ProminentButtonStyle: ViewModifier {
    let enabled: Bool

    func body(content: Content) -> some View {
        if enabled {
            content.buttonStyle(.borderedProminent)
        } else {
            content.buttonStyle(.bordered).disabled(true)
        }
    }
}

extension View {
    func prominentButton(enabled: Bool = true) -> some View {
        modifier(ProminentButtonStyle(enabled: enabled))
    }
}

struct PageHeader: View {
    let title: String
    var subtitle: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.extraSmall) {
            Text(title).font(DesignType.windowHeading).accessibilityAddTraits(.isHeader)
            if let subtitle {
                Text(subtitle).font(DesignType.body).foregroundStyle(DesignColor.secondary)
            }
        }
    }
}

struct ActionBar<Leading: View, Trailing: View>: View {
    @ViewBuilder var leading: Leading
    @ViewBuilder var trailing: Trailing
    @Environment(\.interfaceDensity) private var density

    var body: some View {
        HStack(spacing: DesignSpacing.small) {
            leading
            Spacer(minLength: DesignSpacing.small)
            trailing
        }
        .padding(.horizontal, DesignSpacing.standard)
        .frame(minHeight: 40 + density.contentSpacing) // 52 pt at balanced
        .background(.bar)
        .overlay(alignment: .top) { Divider() }
    }
}

/// Collapsible card. `content` is built only while expanded, so a collapsed preview evaluates nothing. No animation.
struct PreviewCard<Accessory: View, Content: View>: View {
    let title: String
    @Binding var isExpanded: Bool
    var maxContentHeight: CGFloat = 132
    @ViewBuilder var accessory: Accessory
    @ViewBuilder var content: Content
    @Environment(\.interfaceDensity) private var density

    var body: some View {
        VStack(alignment: .leading, spacing: density.contentSpacing) {
            HStack(spacing: DesignSpacing.small) {
                Button { isExpanded.toggle() } label: {
                    Image(systemName: "chevron.right")
                        .rotationEffect(.degrees(isExpanded ? 90 : 0))
                        .frame(width: 16, height: 16)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.borderless)
                .accessibilityLabel(isExpanded ? "Hide preview" : "Show preview")
                Text(title).font(DesignType.sectionHeading).accessibilityAddTraits(.isHeader)
                Spacer(minLength: DesignSpacing.small)
                accessory
            }
            if isExpanded {
                ScrollView {
                    content
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(DesignSpacing.medium)
                }
                .frame(minHeight: 0, maxHeight: maxContentHeight)
                .fixedSize(horizontal: false, vertical: true)
                .containerSurface(DesignColor.inset, radius: DesignRadius.compact)
            }
        }
        .transaction { $0.animation = nil }
        .padding(density.cardPadding)
        .containerSurface()
    }
}
