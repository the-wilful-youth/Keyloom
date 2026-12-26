import AppKit
import KeyloomAppModel
import SwiftUI

/// The "What's New in Keyloom X" window: after an update (AppDelegate) and from Help → What's New in Keyloom.
@MainActor
enum WhatsNewWindow {
    private static var window: NSWindow?

    static func show(_ entry: WhatsNew.Entry) {
        window?.close()
        let view = WhatsNewView(entry: entry) { Self.window?.close() }
        let window = NSWindow(contentViewController: NSHostingController(rootView: view))
        window.title = "What's New"
        window.styleMask = [.titled, .closable]
        window.isReleasedWhenClosed = false
        window.center()
        Self.window = window
        window.makeKeyAndOrderFront(nil)
        NSApp.activate()
    }

    /// Help menu: the saved notes for the running version, else its release page.
    static func showForRunningVersion() {
        let version = UpdateChecker.bundleVersion()
        guard let notes = WhatsNew.notes(for: version) else { NSWorkspace.shared.open(WhatsNew.releasePage(for: version)); return }
        show(.init(version: version, notes: notes))
    }
}

struct WhatsNewView: View {
    let entry: WhatsNew.Entry
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: DesignSpacing.standard) {
            HStack(spacing: DesignSpacing.medium) {
                Image(nsImage: NSApp.applicationIconImage).resizable().frame(width: 48, height: 48)
                VStack(alignment: .leading) {
                    Text("What's New in Keyloom \(entry.version)").font(.title2.bold())
                    Text("Keyloom was updated. Your snippets, settings and permissions were kept.").foregroundStyle(.secondary)
                }
            }
            if let notes = entry.notes, !notes.isEmpty {
                ScrollView {
                    Text(Self.render(notes))
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(DesignSpacing.medium)
                }
                .frame(minHeight: 160, maxHeight: 360)
                .background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: DesignRadius.container))
            } else {
                Text("See the release page for the full list of changes.").foregroundStyle(.secondary)
            }
            HStack {
                Button("View Full Release Notes") { NSWorkspace.shared.open(WhatsNew.releasePage(for: entry.version)) }
                Spacer()
                Button("Continue", action: close).keyboardShortcut(.defaultAction)
            }
        }
        .padding(DesignSpacing.large)
        .frame(width: 520)
    }

    /// Markdown links, bold and code render; line breaks (lists, headings) are kept as written.
    static func render(_ notes: String) -> AttributedString {
        (try? AttributedString(markdown: notes, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)))
            ?? AttributedString(notes)
    }
}
