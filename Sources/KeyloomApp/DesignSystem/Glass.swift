import AppKit
import SwiftUI

// Glass surfaces for Keyloom.
//
// Layering (HIG materials.md › Liquid Glass): bars, sidebars, sheets, popovers and menus are the *functional* layer and
// get their material from the system: on macOS 26 that is Liquid Glass, on 14–15 the classic vibrant materials. Drawing a
// second material over them only muddies them. These helpers cover the gaps the system leaves:
//   • WindowMaterial – behind-window vibrancy, which SwiftUI's `Material` (within-window only) can't produce.
//   • glassBackground / GlassCard – standard materials for grouping in the *content* layer (never Liquid Glass there).
//   • GlassButtonStyle – the system glass button styles on macOS 26, a material fallback on 14–15.
// Every surface becomes opaque under Reduce Transparency and gets a stronger outline under Increase Contrast.

/// The standard material scale, thinnest to thickest. Thicker = better text contrast, thinner = more context shows through.
enum GlassThickness {
    case ultraThin, thin, regular, thick, bar

    var material: Material {
        switch self {
        case .ultraThin: .ultraThinMaterial
        case .thin: .thinMaterial
        case .regular: .regularMaterial
        case .thick: .thickMaterial
        case .bar: .bar
        }
    }
}

enum GlassRadius {
    static let control: CGFloat = 8 // matches macOS 14–15 bordered controls; 26 controls use their own capsule
    static let card: CGFloat = 14
    static let panel: CGFloat = 18
}

// MARK: - Behind-window vibrancy (AppKit)

/// `NSVisualEffectView` for a whole window or column: blends with the desktop *behind* the window, which SwiftUI's
/// `Material` can't do. Use it once per region (window background, a custom sidebar), not per card: each instance blurs
/// its full frame. AppKit already falls back to an opaque fill under Reduce Transparency, so no check is needed here.
struct WindowMaterial: NSViewRepresentable {
    var material: NSVisualEffectView.Material = .underWindowBackground
    var blending: NSVisualEffectView.BlendingMode = .behindWindow

    func makeNSView(context: Context) -> NSVisualEffectView {
        let view = NSVisualEffectView()
        view.state = .followsWindowActiveState // goes flat when the window is inactive, like Finder
        view.isEmphasized = false
        return view
    }

    func updateNSView(_ view: NSVisualEffectView, context: Context) {
        view.material = material
        view.blendingMode = blending
    }
}

// MARK: - Content-layer glass

/// Translucent fill, adaptive hairline, top-edge highlight and a soft two-layer shadow.
struct GlassBackground<S: InsettableShape>: ViewModifier {
    var thickness: GlassThickness = .regular
    var shape: S
    var elevated = true
    var selected = false

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        content
            .background { fill }
            .overlay { border.allowsHitTesting(false).accessibilityHidden(true) }
    }

    @ViewBuilder private var fill: some View {
        let dark = colorScheme == .dark
        Group {
            if reduceTransparency {
                shape.fill(DesignColor.content)
            } else {
                shape.fill(thickness.material)
            }
        }
        // Two soft layers (contact + ambient) read as depth without a hard edge. Kept off the material's own
        // pixels: the shadow is drawn from the shape, so the blur isn't rendered twice.
        .shadow(color: .black.opacity(elevated ? (dark ? 0.30 : 0.08) : 0), radius: 1, y: 0.5)
        .shadow(color: .black.opacity(elevated ? (dark ? 0.35 : 0.10) : 0), radius: 12, y: 6)
    }

    @ViewBuilder private var border: some View {
        if selected {
            shape.strokeBorder(DesignColor.accent, lineWidth: 2)
        } else if contrast == .increased || reduceTransparency {
            shape.strokeBorder(DesignColor.secondary, lineWidth: 1)
        } else {
            GlassRim(shape: shape)
        }
    }
}

/// Adaptive hairline plus, when `bevel`, a light top edge that fades out by mid-height. Raised surfaces only:
/// a bevel on an inset well (preview output, code box, text editor) makes it read as raised.
struct GlassRim<S: InsettableShape>: View {
    let shape: S
    var bevel = true
    @Environment(\.colorScheme) private var colorScheme

    var body: some View {
        let dark = colorScheme == .dark
        ZStack {
            // Outer hairline: separates the surface from a background of similar brightness.
            shape.strokeBorder(dark ? Color.white.opacity(0.10) : Color.black.opacity(0.08), lineWidth: 0.5)
            if bevel {
                shape.inset(by: 0.5).strokeBorder(
                    LinearGradient(colors: [.white.opacity(dark ? 0.22 : 0.70), .white.opacity(0)],
                                   startPoint: .top, endPoint: .center),
                    lineWidth: 1)
            }
        }
    }
}

extension View {
    /// Content-layer glass in a continuous rounded rectangle.
    func glassBackground(_ thickness: GlassThickness = .regular, radius: CGFloat = GlassRadius.card,
                         elevated: Bool = true, selected: Bool = false) -> some View {
        modifier(GlassBackground(thickness: thickness, shape: RoundedRectangle(cornerRadius: radius, style: .continuous),
                                 elevated: elevated, selected: selected))
    }
}

/// A floating card that groups related content. Title is optional; content is laid out top-leading.
struct GlassCard<Content: View>: View {
    var title: String?
    var systemImage: String?
    var thickness: GlassThickness = .regular
    var selected = false
    @ViewBuilder var content: Content

    var body: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.small) {
            if let title {
                Group {
                    if let systemImage { Label(title, systemImage: systemImage) } else { Text(title) }
                }
                .font(DesignType.sectionHeading)
                .accessibilityAddTraits(.isHeader)
            }
            content
        }
        .padding(DesignSpacing.standard)
        .frame(maxWidth: .infinity, alignment: .topLeading)
        .glassBackground(thickness, selected: selected)
        .accessibilityElement(children: .contain)
    }
}

// MARK: - Buttons

/// `.primary` colours the background with the accent (the system's own rule for prominent actions: one per view);
/// `.secondary` is neutral glass. On macOS 26 both defer to the system glass styles, which add the interactive
/// highlight and respect the user's Liquid Glass preference.
enum GlassButtonRole { case primary, secondary }

extension View {
    @ViewBuilder func glassButtonStyle(_ role: GlassButtonRole = .secondary) -> some View {
        #if compiler(>=6.2)
        if #available(macOS 26, *) {
            switch role {
            case .primary: buttonStyle(.glassProminent)
            case .secondary: buttonStyle(.glass)
            }
        } else {
            buttonStyle(GlassButtonStyle(role: role))
        }
        #else
        buttonStyle(GlassButtonStyle(role: role))
        #endif
    }
}

/// Fallback for macOS 14–15. Stays a real Button: keyboard focus, Space/Return, VoiceOver "button".
struct GlassButtonStyle: ButtonStyle {
    var role: GlassButtonRole = .secondary

    func makeBody(configuration: Configuration) -> some View {
        GlassButtonBody(configuration: configuration, role: role)
    }
}

private struct GlassButtonBody: View {
    let configuration: ButtonStyleConfiguration
    let role: GlassButtonRole
    @State private var hovering = false
    @Environment(\.isEnabled) private var isEnabled
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: GlassRadius.control, style: .continuous)
        configuration.label
            .font(.body.weight(role == .primary ? .semibold : .regular))
            // White on the accent fill is what AppKit's own default button uses (alternateSelectedControlTextColor).
            .foregroundStyle(role == .primary ? Color(nsColor: .alternateSelectedControlTextColor) : DesignColor.primary)
            .padding(.horizontal, 12)
            .padding(.vertical, 5)
            .background { background(shape) }
            .overlay {
                // Hover and press: a translucent label-colour wash, so it works on any fill and both appearances.
                shape.fill(DesignColor.primary.opacity(configuration.isPressed ? 0.14 : hovering ? 0.06 : 0))
                    .allowsHitTesting(false)
            }
            .overlay {
                shape.strokeBorder(contrast == .increased ? DesignColor.secondary : DesignColor.separator,
                                   lineWidth: role == .primary && contrast != .increased ? 0 : 0.5)
                    .allowsHitTesting(false)
            }
            .contentShape(shape)
            .opacity(isEnabled ? 1 : 0.45)
            .onHover { hovering = $0 && isEnabled }
    }

    @ViewBuilder private func background(_ shape: RoundedRectangle) -> some View {
        switch role {
        case .primary: shape.fill(DesignColor.accent)
        case .secondary:
            if reduceTransparency { shape.fill(DesignColor.content) } else { shape.fill(GlassThickness.thin.material) }
        }
    }
}

/// Miniature rounded-squircle glass icon badge for sidebars (Apple macOS 26 / Reminders / Settings style).
/// Uses a translucent tinted gradient, subtle vertical depth, and a crisp `GlassRim` specular top edge.
/// Becomes solid/higher-contrast under Reduce Transparency or Increase Contrast.
struct SidebarGlassIcon: View {
    let symbol: String
    var tint: Color = .accentColor
    var size: CGFloat = 22
    var isSelected = false

    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let dark = colorScheme == .dark
        let radius = (size * 0.30).rounded()
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)

        ZStack {
            if reduceTransparency {
                shape.fill(isSelected ? tint : tint.opacity(dark ? 0.32 : 0.18))
            } else {
                shape.fill(
                    LinearGradient(
                        colors: [
                            tint.opacity(isSelected ? 0.95 : (dark ? 0.34 : 0.22)),
                            tint.opacity(isSelected ? 0.78 : (dark ? 0.18 : 0.10))
                        ],
                        startPoint: .top,
                        endPoint: .bottom
                    )
                )
            }
            Image(systemName: symbol)
                .font(.system(size: size * 0.52, weight: .semibold))
                .symbolRenderingMode(.hierarchical)
                .foregroundStyle(isSelected ? Color.white : (dark ? tint.opacity(0.95) : tint))
        }
        .frame(width: size, height: size)
        .overlay {
            if contrast == .increased {
                shape.strokeBorder(tint.opacity(0.85), lineWidth: 1)
                    .allowsHitTesting(false).accessibilityHidden(true)
            } else {
                GlassRim(shape: shape, bevel: true)
                    .allowsHitTesting(false).accessibilityHidden(true)
            }
        }
        .shadow(color: tint.opacity(dark ? 0.18 : 0.12), radius: isSelected ? 3 : 1.5, y: 1)
        .accessibilityHidden(true)
    }
}

/// Suppresses the enclosing sidebar `NSTableView`'s solid accent-color selection bar so rows can render a
/// neutral frosted glass pill instead — preventing bright system accents (e.g. Orange) from clashing with
/// tinted `SidebarGlassIcon` badges. Strictly stops before `NSSplitView` so sibling columns are untouched.
struct SidebarSelectionSuppressor: NSViewRepresentable {
    func makeNSView(context: Context) -> NSView {
        let view = NSView()
        DispatchQueue.main.async { Self.configure(from: view) }
        return view
    }

    func updateNSView(_ nsView: NSView, context: Context) {
        DispatchQueue.main.async { Self.configure(from: nsView) }
    }

    private static func configure(from view: NSView) {
        var ancestor: NSView? = view.superview
        while let current = ancestor {
            if current is NSSplitView { return }
            if let table = firstTableView(in: current) {
                if table.selectionHighlightStyle != .none { table.selectionHighlightStyle = .none }
                if table.backgroundColor != .clear { table.backgroundColor = .clear }
                if table.enclosingScrollView?.drawsBackground == true { table.enclosingScrollView?.drawsBackground = false }
                return
            }
            ancestor = current.superview
        }
    }

    private static func firstTableView(in root: NSView) -> NSTableView? {
        if let table = root as? NSTableView { return table }
        for subview in root.subviews where !(subview is NSSplitView) {
            if let found = firstTableView(in: subview) { return found }
        }
        return nil
    }
}

/// Neutral frosted glass row highlight for sidebars — lets tinted `SidebarGlassIcon` badges read cleanly
/// under any macOS system accent color, in both Light and Dark mode.
struct SidebarGlassRowBackground: View {
    let isSelected: Bool
    let isHovered: Bool
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let dark = colorScheme == .dark
        let shape = RoundedRectangle(cornerRadius: 8, style: .continuous)
        let fill: Color = isSelected
            ? (dark ? Color.white.opacity(0.115) : Color.black.opacity(0.065))
            : (isHovered ? Color.primary.opacity(dark ? 0.055 : 0.04) : .clear)
        shape
            .fill(fill)
            .overlay {
                if isSelected {
                    if contrast == .increased {
                        shape.strokeBorder(DesignColor.secondary, lineWidth: 1)
                            .allowsHitTesting(false).accessibilityHidden(true)
                    } else {
                        GlassRim(shape: shape, bevel: true)
                            .allowsHitTesting(false).accessibilityHidden(true)
                    }
                }
            }
    }
}

// MARK: - Sample window

#if DEBUG
/// Sidebar, toolbar and a content area of cards. Static data; no app model.
struct GlassShowcase: View {
    @State private var selection: String? = "All Snippets"
    @State private var query = ""
    private let items = ["All Snippets", "Enabled", "Templates", "Unfiled"]

    var body: some View {
        NavigationSplitView {
            // System sidebar: already vibrant (and Liquid Glass on 26). Nothing to add.
            List(items, id: \.self, selection: $selection) { Label($0, systemImage: "doc.text") }
                .navigationSplitViewColumnWidth(min: 180, ideal: 210)
        } detail: {
            ScrollView {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 240), spacing: DesignSpacing.standard)],
                          spacing: DesignSpacing.standard) {
                    GlassCard(title: "Email signature", systemImage: "signature") {
                        Text(";sig").font(DesignType.shortcut).foregroundStyle(.secondary)
                        Text("Best regards,\nJane").foregroundStyle(.secondary)
                    }
                    GlassCard(title: "Invoice line", systemImage: "curlybraces", selected: true) {
                        Text(";line").font(DesignType.shortcut).foregroundStyle(.secondary)
                        Text("{number:qty|1} × {field:item}").font(DesignType.template).foregroundStyle(.secondary)
                    }
                    GlassCard(title: "Expansion", systemImage: "keyboard") {
                        StatusIndicator(state: .active)
                        HStack {
                            Button("Pause") {}.glassButtonStyle()
                            Button("Open Settings") {}.glassButtonStyle(.primary)
                        }
                    }
                }
                .padding(DesignSpacing.large)
            }
            // The content needs something behind it for the cards' material to pick up.
            .background(WindowMaterial())
            .navigationTitle(selection ?? "Keyloom")
            .searchable(text: $query, placement: .toolbar, prompt: "Search names, shortcuts and text")
            .toolbar {
                ToolbarItem { Button("New Snippet", systemImage: "plus") {} } // toolbar items take the system bar material
            }
        }
        .frame(width: 900, height: 560)
    }
}

#Preview("Glass – Light") { GlassShowcase().preferredColorScheme(.light) }
#Preview("Glass – Dark") { GlassShowcase().preferredColorScheme(.dark) }
#endif
