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
        // Provider sync: the account ("Google Drive (a@…)") stands in for the folder name.
        self.init(enabled: sync.isEnabled, folder: sync.settings.map { CloudSync.displayName($0) ?? $0.folder }, otherMacs: sync.peers.filter { !$0.removed }.count,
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

/// Native sidebar row under Sync: opens Settings → Sync.
struct SidebarSyncSection: View {
    @Environment(AppModel.self) private var model
    @Environment(\.openSettings) private var openSettings
    @AppStorage(SettingsCategory.storageKey) private var settingsCategory = SettingsCategory.general

    var body: some View {
        let summary = SidebarSyncSummary(model.sync)
        Button { settingsCategory = .sync; openSettings() } label: { row(summary) }
            .buttonStyle(.plain)
            .help(summary.detail ?? "Open Sync settings")
            .accessibilityElement(children: .ignore)
            .accessibilityLabel(summary.accessibilityLabel)
            .accessibilityHint("Opens Sync settings")
            .accessibilityAddTraits(.isButton)
    }

    private func row(_ s: SidebarSyncSummary) -> some View {
        let stateColor: Color = s.status == .attention ? DesignColor.warning
            : s.status == .on ? DesignColor.success
            : DesignColor.secondary

        return HStack(spacing: DesignSpacing.small) {
            SidebarGlassIcon(
                symbol: s.status == .off ? "internaldrive.fill" : "icloud.fill",
                tint: s.status == .attention ? Color(nsColor: .systemOrange) : Color(nsColor: .systemCyan)
            )
            Text(s.title)
                .lineLimit(1)
                .truncationMode(.tail)
            Spacer(minLength: DesignSpacing.extraSmall)
            if s.status == .syncing {
                ProgressView()
                    .controlSize(.mini)
                    .accessibilityHidden(true) // the row's label already says "Syncing"
            } else {
                Circle()
                    .fill(stateColor)
                    .frame(width: 6, height: 6)
                    .accessibilityHidden(true)
            }
            Text(s.status == .attention ? "Attention" : s.stateText)
                .font(DesignType.caption)
                .foregroundStyle(stateColor)
        }
        .contentShape(Rectangle())
    }
}
