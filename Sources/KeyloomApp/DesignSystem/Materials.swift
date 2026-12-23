import SwiftUI

/// For standalone controls over content. Standard lists and toolbars supply their own native materials.
struct FloatingControlSurface: ViewModifier {
    @Environment(\.accessibilityReduceTransparency) private var reduceTransparency
    @Environment(\.colorSchemeContrast) private var contrast

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: DesignRadius.panel)
        if reduceTransparency || contrast == .increased {
            content.background(DesignColor.window, in: shape)
                .overlay { shape.strokeBorder(DesignColor.separator).allowsHitTesting(false).accessibilityHidden(true) }
        } else {
            #if compiler(>=6.2)
            if #available(macOS 26, *) {
                content.glassEffect(.regular, in: shape)
            } else {
                content.background(.regularMaterial, in: shape)
            }
            #else
            content.background(.regularMaterial, in: shape)
            #endif
        }
    }
}

/// Card / container: continuous rounded fill with an adaptive hairline and 2 pt accent border when selected.
/// Raised containers (the default content fill) add the glass bevel; filled wells stay flat.
private struct ContainerSurface<S: ShapeStyle>: ViewModifier {
    @Environment(\.colorSchemeContrast) private var contrast
    let fill: S
    let radius: CGFloat
    let selected: Bool
    let raised: Bool

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        content
            .background(fill, in: shape)
            .overlay {
                Group {
                    if selected {
                        shape.strokeBorder(DesignColor.accent, lineWidth: 2)
                    } else if contrast == .increased {
                        shape.strokeBorder(DesignColor.secondary, lineWidth: 1)
                    } else {
                        GlassRim(shape: shape, bevel: raised)
                    }
                }
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
    }
}

extension View {
    /// A raised card on the content background.
    func containerSurface(radius: CGFloat = DesignRadius.container, selected: Bool = false) -> some View {
        modifier(ContainerSurface(fill: DesignColor.content, radius: radius, selected: selected, raised: true))
    }

    /// A flat well with `fill` (inset previews, code boxes, the editor).
    func containerSurface<S: ShapeStyle>(_ fill: S, radius: CGFloat = DesignRadius.container,
                                         selected: Bool = false) -> some View {
        modifier(ContainerSurface(fill: fill, radius: radius, selected: selected, raised: false))
    }
}
