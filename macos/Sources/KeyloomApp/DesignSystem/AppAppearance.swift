import AppKit
import KeyloomAppModel

extension AppAppearance {
    var nativeName: NSAppearance.Name? {
        switch self {
        case .system: return nil
        case .light: return .aqua
        case .dark: return .darkAqua
        }
    }

    @MainActor
    func apply(to application: NSApplication) {
        application.appearance = nativeName.flatMap { NSAppearance(named: $0) }
    }
}

extension AppAppearance {
    var title: String {
        switch self {
        case .system: return "System"
        case .light: return "Light"
        case .dark: return "Dark"
        }
    }

    var detail: String {
        switch self {
        case .system: return "Follows your Mac's appearance"
        case .light: return "Always use a light appearance"
        case .dark: return "Always use a dark appearance"
        }
    }

    var selectionNote: String {
        switch self {
        case .system: return "Keyloom follows your Mac's appearance."
        case .light: return "Keyloom will always use the Light appearance."
        case .dark: return "Keyloom will always use the Dark appearance."
        }
    }
}
