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

/// Card / container: rounded fill with a hairline border; 2 pt accent border when selected.
private struct ContainerSurface<S: ShapeStyle>: ViewModifier {
    @Environment(\.colorSchemeContrast) private var contrast
    let fill: S
    let radius: CGFloat
    let selected: Bool

    func body(content: Content) -> some View {
        let shape = RoundedRectangle(cornerRadius: radius)
        content
            .background(fill, in: shape)
            .overlay {
                Group {
                    if selected {
                        shape.strokeBorder(DesignColor.accent, lineWidth: 2)
                    } else {
                        shape.strokeBorder(contrast == .increased ? DesignColor.secondary : DesignColor.separator, lineWidth: 1)
                    }
                }
                .allowsHitTesting(false)
                .accessibilityHidden(true)
            }
    }
}

extension View {
    func containerSurface<S: ShapeStyle>(_ fill: S = DesignColor.content, radius: CGFloat = DesignRadius.container,
                                         selected: Bool = false) -> some View {
        modifier(ContainerSurface(fill: fill, radius: radius, selected: selected))
    }
}
