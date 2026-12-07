import AppKit
import KeyloomAppModel
import KeyloomIPC
import SwiftUI

/// The two permissions as two rows, shared by onboarding and Settings → Permissions. Status comes only from the
/// agent. Detection is automatic: on returning to the app, and (only while a request is pending and this view is
/// visible) on privacy-setting changes plus a fallback check every 5 s for at most 60 s. A grant that needs a
/// relaunch restarts the agent once.
struct PermissionsPanel: View {
    @Environment(AppModel.self) private var model
    @State private var inFlight: Set<PermissionKind> = []
    @State private var pending: Set<PermissionKind> = []
    @State private var restartedOnce = false
    @State private var refreshing = false
    @State private var messages: [PermissionKind: String] = [:]
    @State private var showHelp = false
    @State private var checking = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ForEach(PermissionKind.allCases, id: \.self) { row($0) }
            DisclosureGroup("Need help?", isExpanded: $showHelp) { help }
                .font(.callout)
        }
        .task { await model.agent.recheck() }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await refresh() }
        }
        // Restarted whenever the pending set changes; cancelled on disappear (window closed included).
        .task(id: pending) { await model.agent.watchWhilePending(pending) { await refresh() } }
    }

    private func row(_ kind: PermissionKind) -> some View {
        let agent = model.agent
        let verified = agent.isVerified(kind)
        let waiting = !verified && (inFlight.contains(kind) || pending.contains(kind))
        return HStack(alignment: .center, spacing: 12) {
            Image(systemName: kind.symbol)
                .font(.title2)
                .foregroundStyle(.tint)
                .frame(width: 28)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(kind.title).font(.headline)
                Text(kind.detail).font(.callout).foregroundStyle(.secondary)
                if let message = messages[kind], !verified {
                    Text(message).font(.caption).foregroundStyle(.secondary)
                }
                // macOS doesn't list the agent by itself (27.3 experiment), so the drag route is offered in the row.
                if !verified, FileManager.default.fileExists(atPath: Self.agentURL.path) {
                    AgentDragSource(url: Self.agentURL).padding(.top, 4)
                }
            }
            Spacer()
            if verified {
                Image(systemName: "checkmark.circle.fill")
                    .font(.title2)
                    .foregroundStyle(.green)
                    .accessibilityLabel("Allowed")
            } else {
                if waiting {
                    Text("Waiting…").font(.caption).foregroundStyle(.secondary)
                }
                Button("Allow Access") { request(kind) }
                    .disabled(!AgentMonitor.allowButtonEnabled(kind, agent.status, inFlight: inFlight.contains(kind)))
            }
        }
        .padding(12)
        .background(.background.secondary, in: RoundedRectangle(cornerRadius: 8))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("\(kind.title): \(verified ? "allowed" : waiting ? "waiting" : "not allowed yet")")
    }

    private var help: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(AgentMonitor.permissionHelp(agentPath: Self.agentURL.path))
                .font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
            Button(checking ? "Checking…" : "Check Again") {
                checking = true
                Task { await model.agent.checkAgain(); pending.subtract(PermissionKind.allCases.filter(model.agent.isVerified)); checking = false }
            }
            .disabled(checking)
        }
        .padding(.top, 6)
    }

    private func request(_ kind: PermissionKind) {
        inFlight.insert(kind)
        messages[kind] = nil
        Task {
            let outcome = await model.agent.requestAccess(kind)
            inFlight.remove(kind)
            messages[kind] = outcome.message
            if outcome == .openedSettings { restartedOnce = false; pending.insert(kind) } else { pending.remove(kind) }
        }
    }

    private func refresh() async {
        guard !refreshing else { return }
        refreshing = true
        defer { refreshing = false }
        if await model.agent.refreshPermissions(pending: pending, alreadyRestarted: restartedOnce) { restartedOnce = true }
        pending.subtract(PermissionKind.allCases.filter(model.agent.isVerified))
    }

    /// Contents/Library/LoginItems/KeyloomAgent.app inside this bundle.
    static var agentURL: URL { AgentIPC.embeddedAgent(inApp: Bundle.main.bundleURL) }
}

private extension PermissionKind {
    var title: String { self == .inputMonitoring ? "Input Monitoring" : "Text Expansion" }
    var detail: String { self == .inputMonitoring ? "Recognise your shortcuts" : "Insert your saved snippets" }
    var symbol: String { self == .inputMonitoring ? "keyboard" : "character.cursor.ibeam" }
}

/// KeyloomAgent's icon as a file drag source, for dropping into the System Settings privacy list.
private struct AgentDragSource: View {
    let url: URL

    var body: some View {
        HStack(spacing: 8) {
            Image(nsImage: NSWorkspace.shared.icon(forFile: url.path))
                .resizable().frame(width: 32, height: 32)
            VStack(alignment: .leading, spacing: 0) {
                Text("Keyloom Agent").font(.callout)
                Text("Drag Keyloom Agent into the list, then switch it on.").font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(6)
        .background(.quaternary, in: RoundedRectangle(cornerRadius: 6))
        .onDrag { NSItemProvider(contentsOf: url) ?? NSItemProvider() }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Keyloom Agent. Drag into the list in System Settings, then switch it on.")
    }
}
