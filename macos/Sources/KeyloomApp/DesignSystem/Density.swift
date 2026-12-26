import KeyloomAppModel
import SwiftUI

extension EnvironmentValues {
    /// Injected by root view bodies only (never App/Scene/Commands: App.body must not observe settings).
    @Entry var interfaceDensity: InterfaceDensity = .balanced
}

/// Shared spacing tokens per density; `.balanced` equals the pre-density values, so the default changes nothing.
extension InterfaceDensity {
    var title: String {
        switch self {
        case .compact: return "Compact"
        case .balanced: return "Balanced"
        case .spacious: return "Spacious"
        }
    }

    var rowVerticalPadding: CGFloat { pick(3, 6, 10) }
    var sidebarRowSize: SidebarRowSize { self == .compact ? .medium : .large }
    var contentSpacing: CGFloat { pick(8, 12, 16) }
    var cardPadding: CGFloat { pick(10, 12, 16) }

    private func pick(_ compact: CGFloat, _ balanced: CGFloat, _ spacious: CGFloat) -> CGFloat {
        switch self {
        case .compact: return compact
        case .balanced: return balanced
        case .spacious: return spacious
        }
    }
}
