import KeyloomAppModel
import SwiftUI

/// What the sidebar sync row shows, derived only from in-memory `SyncCoordinator` state (no file I/O).
/// Keyloom has no accounts, so nothing here names a person, email or service.
struct SidebarSyncSummary: Equatable {
    enum Status: Equatable { case off, on, syncing, attention }

    var title: String
    var subtitle: String
    var status: Status
    /// Error, conflict or missing-key text; shown as tooltip and read by VoiceOver.
    var detail: String?

    init(enabled: Bool, folder: String?, otherMacs: Int, hasKey: Bool, isRunning: Bool,
         conflicts: Int, lastError: String?, actionError: String?) {
        if enabled {
            title = "Sync"
            let name = folder.map { URL(fileURLWithPath: $0).lastPathComponent } ?? ""
            let macs = otherMacs == 0 ? nil : otherMacs == 1 ? "1 other Mac" : "\(otherMacs) other Macs"
            subtitle = [name.isEmpty ? nil : name, macs].compactMap { $0 }.joined(separator: " · ")
        } else {
            title = "Local library"
            subtitle = "This Mac only"
        }
        // Same problems SyncSettingsView shows, most actionable first.
        let problem = actionError
            ?? (enabled && !hasKey ? "The sync key isn't on this Mac." : nil)
            ?? (enabled ? lastError : nil)
            ?? (enabled && conflicts > 0 ? (conflicts == 1 ? "1 conflict to resolve" : "\(conflicts) conflicts to resolve") : nil)
        detail = problem
        status = problem != nil ? .attention : !enabled ? .off : isRunning ? .syncing : .on
    }

    @MainActor init(_ sync: SyncCoordinator) {
        self.init(enabled: sync.isEnabled, folder: sync.settings?.folder, otherMacs: sync.peers.filter { !$0.removed }.count,
                  hasKey: sync.hasKey, isRunning: sync.isRunning, conflicts: sync.conflicts.count,
                  lastError: sync.settings?.lastError, actionError: sync.error)
    }

    var stateText: String {
        switch status {
        case .off: return "Off"
        case .on: return "On"
        case .syncing: return "Syncing"
        case .attention: return "Needs attention"
        }
    }

    var accessibilityLabel: String {
        ["Sync", stateText, detail ?? subtitle].filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

/// Sidebar section below Folders: the sync state, opening Settings → Sync. Header is "Sync", not the mockup's
/// "Accounts", because Keyloom has no accounts.
struct SidebarSyncSection: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openSettings) private var openSettings
    @AppStorage(SettingsCategory.storageKey) private var settingsCategory = SettingsCategory.general
    @AppStorage("sidebar.syncExpanded") private var expanded = true
    @Environment(\.interfaceDensity) private var density

    var body: some View {
        let summary = SidebarSyncSummary(model.sync)
        Section(isExpanded: $expanded) {
            Button { settingsCategory = .sync; openSettings() } label: { row(summary) }
                .buttonStyle(.plain)
                .help(summary.detail ?? "Open Sync settings")
                .accessibilityElement(children: .ignore)
                .accessibilityLabel(summary.accessibilityLabel)
                .accessibilityHint("Opens Sync settings")
                .accessibilityAddTraits(.isButton)
        } header: {
            Text("Sync")
        }
    }

    private func row(_ s: SidebarSyncSummary) -> some View {
        HStack(spacing: DesignSpacing.small) {
            Image(systemName: s.status == .off ? "internaldrive" : "icloud")
                .foregroundStyle(DesignColor.accent)
                .frame(width: 28, height: 28)
                .background(DesignColor.accent.opacity(0.15), in: RoundedRectangle(cornerRadius: DesignRadius.compact))
            VStack(alignment: .leading, spacing: 0) {
                Text(s.title).font(DesignType.body)
                if !s.subtitle.isEmpty {
                    Text(s.subtitle).font(DesignType.caption).foregroundStyle(DesignColor.secondary).lineLimit(1).truncationMode(.middle)
                }
            }
            Spacer(minLength: 0)
            switch s.status {
            case .off: EmptyView()
            case .on: Image(systemName: "checkmark.circle.fill").foregroundStyle(DesignColor.success)
            case .syncing: ProgressView().controlSize(.small)
            case .attention: Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(DesignColor.warning)
            }
            Image(systemName: "chevron.right").font(DesignType.caption).foregroundStyle(DesignColor.tertiary)
        }
        .padding(.vertical, density.rowVerticalPadding / 2)
        .contentShape(Rectangle())
    }
}
