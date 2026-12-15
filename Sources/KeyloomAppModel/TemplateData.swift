import Foundation
import KeyloomCore
import KeyloomStorage
import KeyloomTemplates

/// Variables and counters for Settings → Templates. Opens the store per operation (the settings window may be open
/// without the main window) and notifies the agent so its next expansion sees the change.
@MainActor @Observable
public final class TemplateData {
    /// Variables with their flags. Sensitive values are masked by the view and left out of exports and backups by default.
    public private(set) var variables: [VariableEntry] = []
    public private(set) var counters: [(name: String, value: Int)] = []
    public var error: String?
    @ObservationIgnored private let storeURL: URL
    @ObservationIgnored private let notifies: Bool

    public init(storeURL: URL = SnippetStore.defaultURL(), notifies: Bool = true) {
        self.storeURL = storeURL
        self.notifies = notifies
    }

    public func load() {
        perform(notify: false) { _ in }
    }

    public func setVariable(_ name: String, _ value: String?) {
        perform { try $0.setVariable(name.trimmingCharacters(in: .whitespaces), to: value) }
    }

    /// `synced`: shared through sync (off by default). `sensitive`: masked, and excluded from exports unless ticked.
    public func setFlags(_ name: String, synced: Bool, sensitive: Bool) {
        perform { try $0.setVariableFlags(name: name, synced: synced, sensitive: sensitive) }
    }

    /// `value` is the last used number; the next expansion inserts value + 1. nil forgets the counter.
    public func setCounter(_ name: String, _ value: Int?) {
        perform { try $0.setCounter(name, to: value) }
    }

    public static func isValidName(_ name: String) -> Bool { TemplateNames.isValid(name) }

    private func perform(notify: Bool = true, _ body: (SnippetStore) throws -> Void) {
        guard !DataOperationLock.isBusy(storeURL) else { error = AppModel.busyMessage; return }
        do {
            let store = try SnippetStore(url: storeURL)
            defer { store.close() }
            try body(store)
            variables = try store.variableEntries()
            counters = try store.counters()
            error = nil
            if notify && notifies { ChangeNotification.post() }
        } catch {
            self.error = UserMessage.text(for: error)
        }
    }
}
