import KeyloomAppModel
import SwiftUI

/// A Settings category page: a grouped `Form` with the page title aligned to the card edge.
struct SettingsPage<Content: View>: View {
    let title: String
    var subtitle: String? = nil
    @ViewBuilder var content: Content
    @Environment(\.interfaceDensity) private var density

    var body: some View {
        Form { content }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .safeAreaInset(edge: .top, spacing: 0) {
                PageHeader(title: title, subtitle: subtitle)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .padding(.horizontal, DesignSpacing.formInset)
                    .padding(.top, density.contentSpacing + 8)
                    .padding(.bottom, 4)
                    // Opaque: otherwise rows scroll visibly through the title.
                    .background { WindowMaterial(material: .headerView, blending: .withinWindow) }
            }
            .background { WindowMaterial(material: .underWindowBackground) }
    }
}

/// One selectable appearance option: window thumbnail, radio + title, and a caption. The whole tile is one button.
struct AppearanceTile: View {
    let appearance: AppAppearance
    let isSelected: Bool
    let action: () -> Void
    @Environment(\.interfaceDensity) private var density
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.colorSchemeContrast) private var contrast

    var body: some View {
        let cardShape = RoundedRectangle(cornerRadius: GlassRadius.card, style: .continuous)
        let thumbnailShape = RoundedRectangle(cornerRadius: DesignRadius.standard, style: .continuous)
        Button(action: action) {
            VStack(alignment: .leading, spacing: DesignSpacing.small) {
                AppearanceThumbnail(appearance: appearance)
                    .aspectRatio(1.6, contentMode: .fit)
                    .clipShape(thumbnailShape)
                    .overlay {
                        thumbnailShape.strokeBorder(
                            isSelected ? DesignColor.accent.opacity(0.35) : DesignColor.separator.opacity(0.75),
                            lineWidth: 0.75
                        )
                    }
                HStack(alignment: .firstTextBaseline, spacing: DesignSpacing.small) { // M2: caption under the title, not the radio
                    Image(systemName: isSelected ? "largecircle.fill.circle" : "circle")
                        .font(DesignType.body.weight(isSelected ? .medium : .regular))
                        .foregroundStyle(isSelected ? DesignColor.accent : DesignColor.secondary)
                    VStack(alignment: .leading, spacing: 2) {
                        Text(appearance.title).font(DesignType.listTitle)
                        Text(appearance.detail)
                            .font(DesignType.caption)
                            .foregroundStyle(DesignColor.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 2)
                .padding(.bottom, 2)
            }
            .padding(max(6, density.cardPadding - 4))
            .frame(maxWidth: .infinity, alignment: .leading)
            .glassBackground(.regular, radius: GlassRadius.card, elevated: isSelected, selected: false)
            .overlay {
                if isSelected {
                    cardShape
                        .fill(DesignColor.accent.opacity(colorScheme == .dark ? 0.10 : 0.05))
                        .allowsHitTesting(false).accessibilityHidden(true)
                    cardShape
                        .strokeBorder(DesignColor.accent.opacity(contrast == .increased ? 1.0 : 0.75), lineWidth: 1.5)
                        .allowsHitTesting(false).accessibilityHidden(true)
                }
            }
            .contentShape(cardShape)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(appearance.title) appearance")
        .accessibilityValue(appearance.detail)
        .accessibilityAddTraits(isSelected ? [.isButton, .isSelected] : [.isButton])
    }
}

/// Depicts a specific appearance, so it uses fixed greys rather than semantic colours (SPEC §1.4 exception).
private struct AppearanceThumbnail: View {
    let appearance: AppAppearance

    var body: some View {
        switch appearance {
        case .light: MiniWindow(dark: false)
        case .dark: MiniWindow(dark: true)
        case .system:
            MiniWindow(dark: false).overlay { MiniWindow(dark: true).clipShape(TopRightTriangle()) }
        }
    }
}

private struct TopRightTriangle: Shape {
    func path(in rect: CGRect) -> Path {
        Path { path in
            path.move(to: CGPoint(x: rect.minX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.minY))
            path.addLine(to: CGPoint(x: rect.maxX, y: rect.maxY))
            path.closeSubpath()
        }
    }
}

private struct MiniWindow: View {
    let dark: Bool

    var body: some View {
        GeometryReader { geometry in
            let size = geometry.size
            let titleHeight = size.height * 0.14
            let line = Color(white: dark ? 0.35 : 0.75)
            let hairline = Color(white: dark ? 0.25 : 0.86)
            VStack(spacing: 0) {
                HStack(spacing: 3) {
                    ForEach(0..<3, id: \.self) { _ in Circle().fill(Color(white: 0.6)).frame(width: 4, height: 4) }
                    Spacer(minLength: 0)
                }
                .padding(.horizontal, 7)
                .frame(height: titleHeight)
                hairline.frame(height: 0.5)
                HStack(spacing: 0) {
                    VStack(alignment: .leading, spacing: 5) {
                        ForEach(Array([0.6, 0.45, 0.5].enumerated()), id: \.offset) { index, width in
                            Capsule().fill(index == 1 ? Color.accentColor : line)
                                .frame(width: size.width * 0.3 * width, height: 3)
                        }
                        Spacer(minLength: 0)
                    }
                    .padding(6)
                    .frame(width: size.width * 0.3, alignment: .leading)
                    .frame(maxHeight: .infinity)
                    .background(Color(white: dark ? 0.12 : 0.90))
                    hairline.frame(width: 0.5)
                    VStack(alignment: .leading, spacing: 5) {
                        ForEach(Array([0.8, 0.6, 0.7, 0.4].enumerated()), id: \.offset) { _, width in
                            Capsule().fill(line).frame(width: max(0, size.width * 0.7 * width - 12), height: 3)
                        }
                        Spacer(minLength: 0)
                    }
                    .padding(6)
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
                }
            }
            .frame(width: size.width, height: size.height)
            .background(Color(white: dark ? 0.17 : 0.97))
        }
        .accessibilityHidden(true)
    }
}
