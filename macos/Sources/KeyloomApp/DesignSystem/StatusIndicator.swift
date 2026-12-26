import AppKit
import KeyloomAppModel
import KeyloomCore
import KeyloomService
import SwiftUI

enum InterfaceStatus: Equatable {
    case active, paused, stopped, starting, checking
    case permissionRequired, allowedNotActive, secureInput, error

    init(agent status: AgentStatus, lifecycle: AgentState) {
        if status.crashLoop {
            self = .error
        } else if status.inputMonitoringDenied || (status.running && status.postEventDenied) {
            self = .permissionRequired
        } else {
            switch lifecycle {
            case .permissionDenied: self = .permissionRequired
            case .starting: self = .starting
            case .startupFailed, .terminated, .reconciliationRequired: self = .error
            case .stopped: self = .stopped
            case .running:
                if !status.running || status.pid <= 0 { self = .checking }
                else if status.paused { self = .paused }
                else if status.secureInputActive { self = .secureInput }
                else { self = .active }
            }
        }
    }

    init(permission state: AgentMonitor.PermissionRowState) {
        switch state {
        case .active: self = .active
        case .checking: self = .checking
        case .notAllowed: self = .permissionRequired
        case .allowedNotActive: self = .allowedNotActive
        }
    }

    var title: String {
        switch self {
        case .active: return "Active"
        case .paused: return "Paused"
        case .stopped: return "Stopped"
        case .starting: return "Starting…"
        case .checking: return "Checking…"
        case .permissionRequired: return "Permission required"
        case .allowedNotActive: return "Allowed, not active yet"
        case .secureInput: return "Secure Input active"
        case .error: return "Error"
        }
    }

    var symbol: String {
        switch self {
        case .active: return "checkmark.seal"
        case .paused: return "pause.circle"
        case .stopped: return "stop.circle"
        case .starting, .checking, .allowedNotActive: return "clock"
        case .permissionRequired: return "exclamationmark.triangle"
        case .secureInput: return "lock"
        case .error: return "xmark.circle"
        }
    }

    var tint: Color { Color(nsColor: chipTint) }

    /// The same hue as `tint`, for `TintedChip`.
    var chipTint: NSColor {
        switch self {
        case .active: return .systemGreen
        case .paused, .stopped: return .systemGray
        case .starting, .checking: return .systemBlue
        case .permissionRequired, .allowedNotActive: return .systemOrange
        case .secureInput: return .systemPurple
        case .error: return .systemRed
        }
    }
}

struct StatusIndicator: View {
    /// `.inline`: tinted icon + plain text. `.chip`: a `TintedChip` tag, for a status beside a row title.
    enum Style { case inline, chip }

    let state: InterfaceStatus
    var title: String? = nil
    var style: Style = .inline

    var body: some View {
        if style == .chip {
            TintedChip(title: title ?? state.title, symbol: state.symbol, tint: state.chipTint)
        } else {
            inline
        }
    }

    private var inline: some View {
        Label {
            Text(title ?? state.title).foregroundStyle(DesignColor.primary)
        } icon: {
            Image(systemName: state.symbol)
                .font(DesignType.secondary)
                .foregroundStyle(DesignColor.tagForeground(state.chipTint))
                .accessibilityHidden(true)
        }
        .labelStyle(.titleAndIcon)
        .font(DesignType.secondary)
    }
}

struct PermissionStatus: View {
    let state: AgentMonitor.PermissionRowState
    var waiting = false
    var style: StatusIndicator.Style = .inline

    var body: some View {
        StatusIndicator(state: InterfaceStatus(permission: state), title: waiting ? "Waiting…" : nil, style: style)
    }
}
