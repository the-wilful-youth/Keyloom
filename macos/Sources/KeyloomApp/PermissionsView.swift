import AppKit
import KeyloomAppModel
import KeyloomIPC
import SwiftUI

/// The two permissions as two rows, shared by onboarding and Settings → Permissions. Status comes only from the
/// agent. Detection is automatic: on returning to the app, and (only while a request is pending and this view is
/// visible) on privacy-setting changes plus a fallback check every 5 s for at most 60 s. A grant that needs a
/// relaunch starts or restarts the agent, each at most once per request. A row says "Active" only when the running
/// agent uses the permission; "Allowed, not active yet" when System Settings has it but the agent doesn't yet.
struct PermissionsPanel: View {
    @Environment(AppModel.self) private var model
    @State private var inFlight: Set<PermissionKind> = []
    @State private var pending: Set<PermissionKind> = []
    @State private var activations: Set<AgentMonitor.ActivationAction> = []
    @State private var refreshing = false
    @State private var messages: [PermissionKind: String] = [:]
    @State private var showHelp = false
    @State private var checking = false

    var body: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.medium) {
            ForEach(Array(PermissionKind.allCases.enumerated()), id: \.element) { index, kind in
                if index > 0 { Divider() }
                row(kind)
            }
            // Manual retry next to automatic detection: the permission messages tell users to click it.
            if !PermissionKind.allCases.allSatisfy(model.agent.isVerified) {
                Button(checking ? "Checking…" : "Check Again", action: checkAgain)
                    .disabled(checking)
                    .help("Ask KeyloomAgent for its current permission status")
            }
            DisclosureGroup("Need help?", isExpanded: $showHelp) { help }
                .font(.callout)
        }
        // The drag tile is mouse-only, so a pending request opens the manual "+" steps; the user can still collapse them.
        .onChange(of: pending) { _, now in if !now.isEmpty { showHelp = true } }
        // The fresh check first (rows say "Checking…" until it returns), then every privacy change while visible.
        .task { await refresh(); await model.agent.watchPrivacyChanges { await refresh() } }
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await refresh() }
        }
        // Restarted whenever the pending set changes; cancelled on disappear (window closed included).
        .task(id: pending) { await model.agent.watchWhilePending(pending) { await refresh() } }
    }

    private func row(_ kind: PermissionKind) -> some View {
        let agent = model.agent
        let state = agent.rowState(kind)
        let verified = state == .active
        let waiting = state == .notAllowed && (inFlight.contains(kind) || pending.contains(kind))
        return HStack(alignment: .center, spacing: DesignSpacing.medium) {
            Image(systemName: kind.symbol)
                .font(DesignType.icon)
                .foregroundStyle(DesignColor.secondary)
                .frame(width: 24, height: 24)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(kind.title).font(.headline)
                Text(kind.detail).font(.callout).foregroundStyle(.secondary)
                if let message = messages[kind], !verified {
                    Text(message).font(.caption).foregroundStyle(.secondary)
                } else if waiting, pending.contains(kind) {
                    Text("Turn on KeyloomAgent in System Settings, then return here. If the status stays the same, click Check Again.")
                        .font(.caption).foregroundStyle(.secondary)
                }
                // macOS doesn't list the agent by itself (27.3 experiment), so the drag route is offered in the row.
                if state == .notAllowed, FileManager.default.fileExists(atPath: Self.agentURL.path) {
                    AgentDragSource(url: Self.agentURL).padding(.top, 4)
                }
            }
            Spacer()
            VStack(alignment: .trailing, spacing: DesignSpacing.extraSmall) {
                PermissionStatus(state: state, waiting: waiting, style: .chip)
                    .help(state == .allowedNotActive
                          ? "Keyloom restarts its agent to use this permission. If this doesn't change, click Check Again."
                          : "")
                if state == .notAllowed {
                    Button("Allow Access") { request(kind) }
                        .disabled(!AgentMonitor.allowButtonEnabled(kind, agent.status, inFlight: inFlight.contains(kind)))
                }
            }
        }
        .padding(.vertical, DesignSpacing.small)
        .accessibilityElement(children: .contain)
        .accessibilityLabel(Self.rowAccessibilityLabel(title: kind.title, state: state, waiting: waiting))
    }

    /// The permission and its state in words, never colour alone.
    static func rowAccessibilityLabel(title: String, state: AgentMonitor.PermissionRowState, waiting: Bool) -> String {
        "\(title), \(waiting ? "Waiting…" : InterfaceStatus(permission: state).title)"
    }

    private var help: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(AgentMonitor.permissionHelp(agentPath: Self.agentURL.path))
                .font(.caption).foregroundStyle(.secondary).textSelection(.enabled)
        }
        .padding(.top, 6)
    }

    private func checkAgain() {
        checking = true
        Task { await model.agent.checkAgain(); pending.subtract(PermissionKind.allCases.filter(model.agent.isVerified)); checking = false }
    }

    private func request(_ kind: PermissionKind) {
        inFlight.insert(kind)
        messages[kind] = nil
        Task {
            let outcome = await model.agent.requestAccess(kind)
            inFlight.remove(kind)
            messages[kind] = outcome.message
            if outcome == .openedSettings {
                activations = []
                pending.insert(kind)
            } else {
                pending.remove(kind)
                if case .blocked = outcome { showHelp = true }
            }
        }
    }

    private func refresh() async {
        guard !refreshing else { return }
        refreshing = true
        defer { refreshing = false }
        let action = await model.agent.refreshPermissions(pending: pending, done: activations)
        if action != .none { activations.insert(action) }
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
                Text("KeyloomAgent").font(.callout)
                Text("Drag KeyloomAgent into the list, then switch it on.").font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(DesignSpacing.small)
        .containerSurface(DesignColor.inset)
        // An AppKit drag of a file-URL reference, so the drop names the installed agent. SwiftUI's .onDrag (with
        // NSItemProvider(contentsOf:) and, still, with NSItemProvider(object: NSURL)) copied the bundle into
        // ~/Library/Caches/com.apple.SwiftUI.Drag-*: a second, registered KeyloomAgent that System Settings listed as a
        // separate row (2026-12-08 onboarding: two copies, the toggles that didn't reach the running agent).
        .overlay(FileReferenceDragSource(url: url))
        .accessibilityElement(children: .combine)
        .accessibilityLabel("KeyloomAgent. Drag into the list in System Settings, then switch it on.")
    }
}

/// Starts a drag of `url` as a plain file reference (`public.file-url`), the way Finder does: nothing is copied.
private struct FileReferenceDragSource: NSViewRepresentable {
    let url: URL
    func makeNSView(context: Context) -> DragView { DragView(url: url) }
    func updateNSView(_ view: DragView, context: Context) { view.url = url }

    final class DragView: NSView, NSDraggingSource {
        var url: URL
        private var down: NSEvent?
        init(url: URL) { self.url = url; super.init(frame: .zero) }
        required init?(coder: NSCoder) { nil }

        override func mouseDown(with event: NSEvent) { down = event }
        override func mouseDragged(with event: NSEvent) {
            guard let start = down else { return }
            down = nil
            let item = NSDraggingItem(pasteboardWriter: url as NSURL)
            let icon = NSWorkspace.shared.icon(forFile: url.path)
            item.setDraggingFrame(NSRect(origin: convert(start.locationInWindow, from: nil), size: NSSize(width: 32, height: 32)), contents: icon)
            beginDraggingSession(with: [item], event: start, source: self)
        }
        func draggingSession(_ session: NSDraggingSession, sourceOperationMaskFor context: NSDraggingContext) -> NSDragOperation {
            context == .outsideApplication ? [.copy, .link, .generic] : []
        }
    }
}
