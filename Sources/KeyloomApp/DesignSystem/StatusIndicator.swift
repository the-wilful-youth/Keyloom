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
        case .active: return "checkmark.circle.fill"
        case .paused: return "pause.circle"
        case .stopped: return "stop.circle"
        case .starting, .checking, .allowedNotActive: return "clock"
        case .permissionRequired: return "lock.shield"
        case .secureInput: return "lock"
        case .error: return "exclamationmark.triangle.fill"
        }
    }

    var tint: Color {
        switch self {
        case .active: return DesignColor.success
        case .permissionRequired, .allowedNotActive, .secureInput: return DesignColor.warning
        case .error: return DesignColor.error
        default: return DesignColor.secondary
        }
    }
}

struct StatusIndicator: View {
    let state: InterfaceStatus
    var title: String? = nil

    var body: some View {
        Label {
            Text(title ?? state.title).foregroundStyle(DesignColor.primary)
        } icon: {
            Image(systemName: state.symbol).foregroundStyle(state.tint)
                .accessibilityHidden(true)
        }
        .labelStyle(.titleAndIcon)
        .font(DesignType.secondary)
    }
}

struct PermissionStatus: View {
    let state: AgentMonitor.PermissionRowState
    var waiting = false

    var body: some View {
        StatusIndicator(state: InterfaceStatus(permission: state), title: waiting ? "Waiting…" : nil)
    }
}
