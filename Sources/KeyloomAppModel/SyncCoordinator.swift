import Foundation
import KeyloomCore
import KeyloomStorage
@preconcurrency import KeyloomSync // key stores are thread-safe (lock / Keychain) but not marked Sendable
import notify

/// What one `syncOnce()` did, in app terms (SyncRunResult has no public initializer, so fakes can't build one).
public struct SyncSummary: Equatable, Sendable {
    public var pushed = 0
    public var applied = 0
    public var conflicts = 0
    public var issues: [String] = []
    public var hasMore = false
    public init(pushed: Int = 0, applied: Int = 0, conflicts: Int = 0, issues: [String] = [], hasMore: Bool = false) {
        self.pushed = pushed; self.applied = applied; self.conflicts = conflicts; self.issues = issues; self.hasMore = hasMore
    }
}

/// One sync run's worth of work, created per trigger on the sync queue (owns its own database connection).
public protocol SyncRunner: AnyObject {
    func runOnce() throws -> SyncSummary
    func rotateKey() throws -> String
    func removeDevice(_ deviceID: String) throws -> String
}

extension SyncEngine: SyncRunner {
    public func runOnce() throws -> SyncSummary {
        let r = try syncOnce()
        return SyncSummary(pushed: r.pushedRecords, applied: r.applied, conflicts: r.conflicts.count,
                           issues: r.issues.map { "\($0.deviceID.map { "\($0): " } ?? "")\($0.error)" }, hasMore: r.hasMore)
    }
}

/// A conflict as the resolution sheet shows it: both sides decoded from their payloads.
public struct ConflictItem: Identifiable, Equatable, Sendable {
    public struct Side: Equatable, Sendable {
        public var title: String
        public var lines: [String]
        public var deleted: Bool
        public var device: String
        public var modifiedAt: Date
    }

    public let id: UUID
    public let kind: SyncRecordKind
    public let local: Side?
    public let remote: Side
    /// Keep both exists for snippets only (it adds a disabled `conflict-…` copy of the remote version).
    public var canKeepBoth: Bool { kind == .snippet && !remote.deleted }

    public init(_ c: SyncConflict, deviceNames: [String: String] = [:]) {
        id = c.id
        kind = c.kind
        local = c.local.map { Self.side($0, deviceNames) }
        remote = Self.side(c.remote, deviceNames)
    }

    private struct Named: Decodable { var name: String; var value: String?; var sensitive: Bool? }

    static func side(_ r: SyncRecord, _ names: [String: String]) -> Side {
        let device = names[r.deviceID] ?? r.deviceID
        guard !r.deleted, let payload = r.payload else {
            return Side(title: r.id, lines: ["Deleted"], deleted: true, device: device, modifiedAt: r.modifiedAt)
        }
        let d = JSONDecoder(); d.dateDecodingStrategy = .millisecondsSince1970 // the store's payload encoding
        switch r.kind {
        case .snippet:
            if let s = try? d.decode(Snippet.self, from: payload) {
                return Side(title: s.shortcut, lines: ["Name: \(s.name)", s.isTemplate ? "Template" : "Plain text",
                                                      s.enabled ? "Enabled" : "Disabled", s.content],
                            deleted: false, device: device, modifiedAt: r.modifiedAt)
            }
        case .folder, .variable:
            if let n = try? d.decode(Named.self, from: payload) {
                let value = n.sensitive == true ? "••••••" : n.value
                return Side(title: n.name, lines: value.map { ["Value: \($0)"] } ?? [], deleted: false, device: device, modifiedAt: r.modifiedAt)
            }
        }
        return Side(title: r.id, lines: ["(unreadable)"], deleted: false, device: device, modifiedAt: r.modifiedAt)
    }
}

/// Runs sync in the app (never in the agent): one serial background queue, at most one run active plus one pending.
/// Triggers: launch (if enabled), Sync Now, folder-watcher events and local writes (one-shot debounce, no repeating
/// timer). Nothing syncs while the app is quit.
@MainActor @Observable
public final class SyncCoordinator {
    public private(set) var settings: SyncSettings?
    public private(set) var isRunning = false
    public private(set) var conflicts: [ConflictItem] = []
    public private(set) var peers: [SyncPeer] = []
    public private(set) var deviceName = ""
    public private(set) var deviceID = ""
    public private(set) var hasKey = false
    /// Problems with an action (setup, join, resolve…); run errors are in `settings.lastError`.
    public var error: String?
    public private(set) var runCount = 0

    public typealias RunnerFactory = @Sendable (_ settings: SyncSettings, _ storeURL: URL, _ keys: SyncKeyStore) throws -> SyncRunner
    public typealias WatcherFactory = (URL) -> FolderTransport?

    public nonisolated static let maxRunsPerTrigger = 20
    public static let writeDebounce: TimeInterval = 3
    public static let watcherDebounce: TimeInterval = 1

    @ObservationIgnored private let storeURL: URL
    @ObservationIgnored private let keys: SyncKeyStore
    @ObservationIgnored private let makeRunner: RunnerFactory
    @ObservationIgnored private let makeWatcher: WatcherFactory
    @ObservationIgnored private let notifies: Bool
    @ObservationIgnored private let queue = DispatchQueue(label: "com.keyloom.sync", qos: .utility)
    @ObservationIgnored private var pending = false
    @ObservationIgnored private var watcher: FolderTransport?
    /// The folder `watcher` watches (nil when none).
    @ObservationIgnored private(set) var watchedFolder: String?
    @ObservationIgnored private var debounce: DispatchWorkItem?
    @ObservationIgnored private var changeToken: Int32 = 0
    @ObservationIgnored private var listening = false
    @ObservationIgnored private var ignoreChangesUntil = Date.distantPast
    /// The local change journal's end when `ignoreChangesUntil` was set: a write past it is not our own echo.
    @ObservationIgnored private var sequenceAtIgnore: Int64 = 0
    /// Clock used for the echo quiet window; overridden in tests so slow CI runners can't expire the 1 s window.
    @ObservationIgnored var now: () -> Date = Date.init
    @ObservationIgnored private var idleWaiters: [CheckedContinuation<Void, Never>] = []
    @ObservationIgnored private var maintainingDatabase = false
    /// What sync looked like when maintenance began; the database found afterwards must match it before sync resumes.
    @ObservationIgnored private var baseline: SyncIdentity?

    public init(storeURL: URL = SnippetStore.defaultURL(), keys: SyncKeyStore = SyncCoordinator.defaultKeys(isTestIsolated: TestIsolation.isActive),
                makeRunner: @escaping RunnerFactory = SyncCoordinator.engine,
                makeWatcher: @escaping WatcherFactory = { FolderTransport(url: $0) }, notifies: Bool = true) {
        self.storeURL = storeURL; self.keys = keys; self.makeRunner = makeRunner; self.makeWatcher = makeWatcher; self.notifies = notifies
    }

    /// A test-isolated process keeps its sync key in memory: the real Keychain item is never read, written or deleted.
    public nonisolated static func defaultKeys(isTestIsolated: Bool) -> SyncKeyStore {
        isTestIsolated ? InMemoryKeyStore() : KeychainKeyStore()
    }

    public nonisolated static let engine: RunnerFactory = { settings, storeURL, keys in
        let store = try SnippetStore(url: storeURL)
        // The engine keeps the store; it is released (and closed) with the runner after the run.
        return SyncEngine(store: store, transport: FolderTransport(url: URL(fileURLWithPath: settings.folder)), keys: keys,
                          deviceName: try store.syncDeviceName() ?? "Mac")
    }

    public var isEnabled: Bool { settings?.enabled == true }

    // MARK: lifecycle

    /// App launch: load settings, and if sync is on, watch the folder and run once.
    public func activate() {
        refresh()
        guard isEnabled else { return }
        startWatching()
        requestSync()
    }

    public func refresh() {
        guard !maintainingDatabase else { return }
        do { settings = try SyncSettings.load(storeURL: storeURL) } catch { self.error = UserMessage.text(for: error) }
        hasKey = ((try? keys.load()) ?? nil) != nil
        guard let store = try? SnippetStore(url: storeURL) else { return }
        defer { store.close() }
        deviceID = store.syncDeviceID
        deviceName = (try? store.syncDeviceName()) ?? ""
        peers = (try? store.peers()) ?? []
        var names = Dictionary(peers.map { ($0.deviceID, $0.name) }, uniquingKeysWith: { a, _ in a })
        names[deviceID] = "This Mac"
        conflicts = ((try? store.conflicts()) ?? []).map { ConflictItem($0, deviceNames: names) }
    }

    private func startWatching() {
        guard watcher == nil, let folder = settings?.folder, let w = makeWatcher(URL(fileURLWithPath: folder)) else { return }
        do {
            try w.startWatching { [weak self] in
                DispatchQueue.main.async { MainActor.assumeIsolated { self?.schedule(after: Self.watcherDebounce) } }
            }
            watcher = w
            watchedFolder = folder
        } catch {
            self.error = "Can't watch the sync folder: \(error)"
        }
        if notifies, !listening {
            // Local writes (app, CLI) post this; our own posts after applying remote changes are ignored briefly.
            notify_register_dispatch(ChangeNotification.snippetsChanged, &changeToken, .main) { [weak self] _ in
                MainActor.assumeIsolated { _ = self?.localChangeNotified() }
            }
            listening = true
        }
    }

    private func stopWatching() {
        watcher?.stopWatching()
        watcher = nil
        watchedFolder = nil
        debounce?.cancel()
        debounce = nil
        if listening { notify_cancel(changeToken); listening = false }
    }

    /// A local write (app, CLI) or our own post after applying remote changes; true when a sync was scheduled.
    @discardableResult
    func localChangeNotified() -> Bool {
        if now() <= ignoreChangesUntil, latestLocalSequence() <= sequenceAtIgnore { return false }
        schedule(after: Self.writeDebounce)
        return true
    }

    private func latestLocalSequence() -> Int64 {
        guard let store = try? SnippetStore(url: storeURL) else { return .max } // unreadable: sync rather than drop
        defer { store.close() }
        return (try? store.latestLocalSequence()) ?? .max
    }

    /// One-shot delay that restarts on each new event, so a burst becomes one request.
    private func schedule(after delay: TimeInterval) {
        debounce?.cancel()
        let item = DispatchWorkItem { [weak self] in MainActor.assumeIsolated { self?.requestSync() } }
        debounce = item
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: item)
    }

    // MARK: runs

    /// Sync Now and every trigger. While a run is active, further requests collapse into one pending run.
    public func requestSync() {
        guard !maintainingDatabase else { return }
        if isRunning { pending = true; return }
        // The CLI may have disabled sync or moved it to another folder since we last looked (I-4): never run on stale settings.
        do { settings = try SyncSettings.load(storeURL: storeURL) } catch { self.error = UserMessage.text(for: error); return }
        if let watchedFolder, settings?.enabled != true || settings?.folder != watchedFolder { stopWatching() }
        guard let settings, settings.enabled else { return }
        startWatching() // no-op while already watching this folder
        isRunning = true
        pending = false
        let (storeURL, keys, makeRunner) = (self.storeURL, self.keys, self.makeRunner)
        queue.async {
            var total = SyncSummary()
            var failure: String?
            do {
                let runner = try makeRunner(settings, storeURL, keys)
                var runs = 0
                repeat {
                    let r = try runner.runOnce()
                    runs += 1
                    total.pushed += r.pushed; total.applied += r.applied; total.conflicts += r.conflicts; total.issues += r.issues
                    total.hasMore = r.hasMore
                } while total.hasMore && runs < Self.maxRunsPerTrigger
            } catch {
                failure = String(describing: error)
            }
            let result = total
            DispatchQueue.main.async { MainActor.assumeIsolated { self.finish(result, failure: failure) } }
        }
    }

    public private(set) var lastSummary: SyncSummary?

    private func finish(_ r: SyncSummary, failure: String?) {
        lastSummary = failure == nil ? r : nil
        runCount += 1
        if var s = try? SyncSettings.load(storeURL: storeURL) ?? settings {
            s.lastAttempt = Date()
            s.lastError = failure ?? r.issues.first
            if failure == nil, r.issues.isEmpty { s.lastSuccess = s.lastAttempt }
            try? s.save(storeURL: storeURL)
        }
        if r.applied > 0 || r.conflicts > 0 {
            sequenceAtIgnore = latestLocalSequence()
            ignoreChangesUntil = now().addingTimeInterval(1)
            if notifies { ChangeNotification.post() } // the agent and open windows reload
        }
        refresh()
        isRunning = false
        if pending, isEnabled { requestSync(); return }
        idleWaiters.forEach { $0.resume() }
        idleWaiters.removeAll()
    }

    /// Returns once no run is active or pending (tests, and actions that must not overlap a run).
    public func waitUntilIdle() async {
        guard isRunning else { return }
        await withCheckedContinuation { idleWaiters.append($0) }
    }

    /// Sync configuration that maintenance must not change: `sync.json` (next to the database, never part of a backup)
    /// and the sync key itself (a digest, so a replaced key is a change, not just a missing one). The device identity is not part of it: a restored database always gets a new device ID
    /// by design (SnippetStore restore) and is reloaded before any run.
    struct SyncIdentity: Equatable {
        var enabled: Bool
        var folder: String?
        var keyDigest: Data?
    }

    private func currentKeyDigest() -> Data? { ((try? keys.load()) ?? nil)?.comparisonDigest }

    static let configurationChangedMessage = "Sync is paused because its settings changed while Keyloom was replacing its data. Check Settings → Sync, then choose Sync Now."

    /// Before the app replaces or removes the database:
    /// 1. record the current configuration;
    /// 2. stop watching and discard queued work (pending request, debounce, change notifications);
    /// 3. let in-flight runs and key operations finish, then record the key they leave behind (a merge or rotation by
    ///    this process is not a change made during maintenance).
    ///
    /// New requests are refused until `endDatabaseMaintenance`.
    func beginDatabaseMaintenance() async {
        if !maintainingDatabase { refresh() }
        baseline = SyncIdentity(enabled: isEnabled, folder: settings?.folder, keyDigest: nil)
        maintainingDatabase = true
        pending = false
        stopWatching() // also cancels the debounce and the change-notification registration
        await waitUntilIdle()
        // Key rotation and device removal use this same queue.
        await withCheckedContinuation { continuation in
            queue.async { continuation.resume() }
        }
        baseline?.keyDigest = currentKeyDigest() // new key operations are refused from here on (maintainingDatabase)
        pending = false
    }

    /// Runs after every outcome (success, failure, interruption), synchronously on the main actor, so no queued work
    /// can run in between:
    /// 1. forget everything read before maintenance;
    /// 2. reload from the database now on disk (a deleted database is not recreated);
    /// 3. resume only if the configuration still matches the one recorded at the start.
    ///
    /// On a mismatch, sync stays paused with a message until the user chooses Sync Now or changes the setup.
    /// Encryption and the recovery-code design are unchanged.
    func endDatabaseMaintenance() {
        maintainingDatabase = false
        pending = false
        debounce?.cancel()
        debounce = nil
        let before = baseline
        baseline = nil
        settings = nil; deviceID = ""; deviceName = ""; peers = []; conflicts = []; hasKey = false
        guard FileManager.default.fileExists(atPath: storeURL.path) else { return } // Delete All: nothing to reload or resume
        refresh()
        guard let current = settings, current.enabled else { return } // off or unreadable: nothing resumes
        let now = SyncIdentity(enabled: true, folder: current.folder, keyDigest: currentKeyDigest())
        guard now == before, !deviceID.isEmpty else {
            error = Self.configurationChangedMessage
            return
        }
        startWatching()
        requestSync()
    }

    // MARK: setup and management

    /// Starts a new sync group. Returns the recovery code, to show once.
    public func setUp(folder: URL, deviceName: String) throws -> String {
        let keyring = SyncKeyring.generate()
        try configure(folder: folder, deviceName: deviceName, keyring: keyring)
        return keyring.recoveryCode
    }

    /// Joins an existing group with a recovery code from another Mac.
    public func join(folder: URL, recoveryCode: String, deviceName: String) throws {
        let code = recoveryCode.trimmingCharacters(in: .whitespacesAndNewlines)
        let keyring = try keys.load().map { try $0.adopting(recoveryCode: code) } ?? SyncKeyring(recoveryCode: code)
        try configure(folder: folder, deviceName: deviceName, keyring: keyring)
    }

    private func configure(folder: URL, deviceName: String, keyring: SyncKeyring) throws {
        guard !maintainingDatabase else { throw ValidationError("Finish the current data operation before setting up sync.") }
        guard !isEnabled else { throw ValidationError("sync is already on; disable it first") }
        var isDir: ObjCBool = false
        guard FileManager.default.fileExists(atPath: folder.path, isDirectory: &isDir), isDir.boolValue else {
            throw ValidationError("\(folder.path) isn't a folder")
        }
        try keys.save(keyring)
        let store = try SnippetStore(url: storeURL)
        defer { store.close() }
        let name = deviceName.trimmingCharacters(in: .whitespacesAndNewlines)
        try store.setSyncDeviceName(name.isEmpty ? "Mac" : name)
        let s = SyncSettings(folder: folder.standardizedFileURL.path, enabled: true)
        try s.save(storeURL: storeURL)
        settings = s
        error = nil
        refresh()
        startWatching()
        requestSync()
    }

    /// Turns sync off; local data stays. `forgetKey` also removes the key from this Mac.
    public func disable(forgetKey: Bool) throws {
        stopWatching()
        pending = false
        if var s = settings {
            s.enabled = false
            try s.save(storeURL: storeURL)
            if maintainingDatabase { settings = s }
        }
        if forgetKey {
            try keys.delete()
            if maintainingDatabase { hasKey = false }
        }
        refresh() // During Delete All, keep the state above without reopening the database.
    }

    public func rotateKey() async throws -> String { try await onSyncQueue { try $0.rotateKey() } }

    /// Marks the device removed and rotates the key. Returns the new recovery code.
    public func removeDevice(_ deviceID: String) async throws -> String {
        guard deviceID != self.deviceID else { throw ValidationError("can't remove this Mac; disable sync instead") }
        return try await onSyncQueue { try $0.removeDevice(deviceID) }
    }

    /// Key operations wait for any active run (same queue), so they never block the UI.
    private func onSyncQueue(_ body: @escaping @Sendable (SyncRunner) throws -> String) async throws -> String {
        guard !maintainingDatabase else { throw ValidationError("Finish the current data operation before changing sync.") }
        guard let settings else { throw ValidationError("sync isn't set up") }
        let (storeURL, keys, makeRunner) = (self.storeURL, self.keys, self.makeRunner)
        let code: String = try await withCheckedThrowingContinuation { c in
            queue.async { c.resume(with: Result { try body(try makeRunner(settings, storeURL, keys)) }) }
        }
        refresh()
        return code
    }

    public func resolve(_ id: UUID, _ resolution: SyncConflictResolution) {
        guard !maintainingDatabase else {
            error = "Finish the current data operation before resolving conflicts."
            return
        }
        do {
            let store = try SnippetStore(url: storeURL)
            defer { store.close() }
            try store.resolveConflict(id, resolution: resolution)
            error = nil
            if notifies { ChangeNotification.post() } // the resolution is a local write: it syncs on the next run
        } catch {
            self.error = Self.resolutionMessage(error, resolution, kind: conflicts.first { $0.id == id }?.kind)
        }
        refresh()
    }

    /// Keep Theirs can clash with a shortcut or folder name that exists on this Mac; say what to do about it.
    static func resolutionMessage(_ error: Error, _ resolution: SyncConflictResolution, kind: SyncRecordKind?) -> String {
        switch error {
        case StoreError.conflict(let clash) where resolution == .keepRemote:
            let what = kind == .folder ? "folder" : "snippet"
            return "Can't keep the other Mac's version: \(clash). Rename or delete the clashing \(what) on this Mac, then choose Keep Theirs again"
                + (kind == .snippet ? ", or choose Keep Both to compare them side by side." : ".")
        case StoreError.notFound:
            return "This conflict was already resolved (perhaps in another window or with the keyloom command)."
        default:
            return UserMessage.text(for: error)
        }
    }

    /// The current recovery code (for "Show Recovery Code"); nil without a key.
    public func recoveryCode() -> String? { ((try? keys.load()) ?? nil)?.recoveryCode }
}
