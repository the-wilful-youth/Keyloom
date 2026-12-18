// `keyloom sync …`: drives KeyloomSync (docs/user-guide/sync.md) from the CLI. Config lives next to the database in sync.json (0600):
// the folder, whether sync is on and the last run's outcome. The keyring lives in the Keychain (KeychainKeyStore).
import Foundation
import KeyloomCore
import KeyloomStorage
import KeyloomSync

/// The shared sync settings (KeyloomSync/SyncSettings.swift, also used by the app), with CLI error messages.
typealias SyncConfig = SyncSettings

extension SyncSettings {
    static func load(_ store: SnippetStore) throws -> SyncSettings? {
        do { return try load(storeURL: store.url) } catch {
            throw Failure(.error, "\(url(forStore: store.url).path) is unreadable; fix or delete it and run `keyloom sync setup` again")
        }
    }

    func save(_ store: SnippetStore) throws {
        do { try save(storeURL: store.url) } catch { throw Failure(.error, "cannot save sync settings: \(error)") }
    }
}

#if DEBUG
/// Test-only (debug builds): `KEYLOOM_SYNC_KEYSTORE=file:/path` keeps the keyring in a 0600 file instead of the Keychain,
/// so Scripts/test-cli.sh never touches the real Keychain. Release builds ignore the variable.
final class FileKeyStore: SyncKeyStore {
    let url: URL
    init(url: URL) { self.url = url }
    func load() throws -> SyncKeyring? {
        guard let data = try? Data(contentsOf: url) else { return nil }
        return try JSONDecoder().decode(SyncKeyring.self, from: data)
    }
    func save(_ keyring: SyncKeyring) throws { try OwnerOnlyFile.write(try JSONEncoder().encode(keyring), to: url) }
    func delete() throws { try? FileManager.default.removeItem(at: url) }
}
#endif

/// Under test isolation the real Keychain keyring is never read, overwritten or deleted (IsolationPolicy.syncKeyStore).
func syncKeyStore() -> SyncKeyStore {
    var file: String?
    #if DEBUG
    if let v = ProcessInfo.processInfo.environment["KEYLOOM_SYNC_KEYSTORE"], v.hasPrefix("file:") { file = String(v.dropFirst(5)) }
    #endif
    switch IsolationPolicy.syncKeyStore(fileOverride: file != nil, isolated: TestIsolation.isActive) {
    case .file:
        #if DEBUG
        return FileKeyStore(url: URL(fileURLWithPath: file!))
        #else
        return InMemoryKeyStore() // unreachable: release builds never set an override
        #endif
    case .memory: return InMemoryKeyStore()
    case .keychain: return KeychainKeyStore()
    }
}

private func syncFailure(_ e: Error) -> Failure {
    if let f = e as? Failure { return f }
    if let s = e as? StoreError { return storeFailure(s) }
    if let s = e as? SyncError {
        switch s {
        case .noKeys, .keyIDCollision: return Failure(.invalid, s.description)
        case .database(let m): return Failure(.storage, "database error: \(m)")
        default: return Failure(.error, s.description)
        }
    }
    if e is RecoveryCodeError { return Failure(.invalid, "invalid recovery code (\(e)); check it and try again") }
    return Failure(.error, "\(e)")
}

private func readRecoveryCode(_ value: String) throws -> String {
    guard value == "-" else { return value }
    // Read from stdin so the code stays out of shell history.
    if isatty(STDIN_FILENO) == 1 { fputs("Recovery code: ", stderr) }
    guard let line = readLine(), !line.isEmpty else { throw Failure(.usage, "no recovery code on standard input") }
    return line
}

private func folderURL(_ path: String) throws -> URL {
    var isDir: ObjCBool = false
    guard FileManager.default.fileExists(atPath: path, isDirectory: &isDir), isDir.boolValue else {
        throw Failure(.notFound, "sync folder \(path) doesn't exist or isn't a folder")
    }
    return URL(fileURLWithPath: path).standardizedFileURL
}

private func printCode(_ code: String, show: Bool, what: String) {
    if show {
        print("\(what): \(code)")
        print("Treat it like a password: anyone with it can read and change your synced snippets.")
    } else {
        print("Show the \(what.lowercased()) with `keyloom sync status --show-recovery-code` (enter it on your other Macs).")
    }
}

private func engine(_ store: SnippetStore, _ config: SyncConfig) throws -> SyncEngine {
    SyncEngine(store: store, transport: FolderTransport(url: try folderURL(config.folder)), keys: syncKeyStore(),
               deviceName: try store.syncDeviceName() ?? "Mac")
}

private func enabledConfig(_ store: SnippetStore) throws -> SyncConfig {
    guard let c = try SyncConfig.load(store), c.enabled else { throw Failure(.error, "sync isn't set up; run `keyloom sync setup FOLDER` or `keyloom sync join FOLDER`") }
    return c
}

private func defaultDeviceName() -> String { Host.current().localizedName ?? "Mac" }

private func conflictRef(_ ref: String, _ store: SnippetStore) throws -> SyncConflict {
    let hits = try store.conflicts().filter { $0.id.uuidString.lowercased().hasPrefix(ref.lowercased()) }
    guard ref.count >= 4, !hits.isEmpty else { throw Failure(.notFound, "no conflict \(ref)") }
    guard hits.count == 1 else { throw Failure(.usage, "conflict id \(ref) is ambiguous") }
    return hits[0]
}

func sync(_ raw: ArraySlice<String>) throws {
    let usage = "usage: keyloom sync status | setup FOLDER | join FOLDER --recovery-code CODE|- | now | conflicts | resolve ID keep-local|keep-remote|keep-both | devices | remove-device ID | rotate-key | disable [--forget-key]"
    guard let action = raw.first else { throw Failure(.usage, usage) }
    let a = try Args(raw.dropFirst(), valued: ["name", "recovery-code"], flags: ["show-recovery-code", "forget-key"])
    let p = a.positional
    let show = a.flags.contains("show-recovery-code")
    let readOnly = ["status", "devices", "conflicts"].contains(action)
    if action == "status", !FileManager.default.fileExists(atPath: SnippetStore.defaultURL().path) {
        print("sync:       not set up (no database yet)")
        return
    }
    let store = try openStore(readOnly ? .readOnly : .readWrite)
    do {
        switch (action, p.count) {
        case ("status", 0):
            let config = try SyncConfig.load(store)
            let f = ISO8601DateFormatter()
            print("sync:       \(config?.enabled == true ? "on" : config == nil ? "not set up" : "off")")
            if let c = config { print("folder:     \(c.folder)") }
            print("device:     \(try store.syncDeviceName() ?? "-") (\(store.syncDeviceID))")
            if let c = config {
                print("last run:   \(c.lastAttempt.map(f.string) ?? "never")\(c.lastError.map { " — \($0)" } ?? "")")
                print("last ok:    \(c.lastSuccess.map(f.string) ?? "never")")
            }
            print("conflicts:  \(try store.conflicts().count)")
            let keyring = try syncKeyStore().load()
            print("key:        \(keyring.map { "epoch \($0.currentKeyID)" } ?? "none on this Mac")")
            if show, let k = keyring { printCode(k.recoveryCode, show: true, what: "Recovery code") }
        case ("setup", 1), ("join", 1):
            if let c = try SyncConfig.load(store), c.enabled { throw Failure(.invalid, "sync is already on (folder \(c.folder)); run `keyloom sync disable` first") }
            let folder = try folderURL(p[0])
            let keys = syncKeyStore()
            let keyring: SyncKeyring
            if action == "setup" {
                guard a.options["recovery-code"] == nil else { throw Failure(.usage, "setup creates a new group; use `sync join` with a recovery code") }
                keyring = SyncKeyring.generate()
            } else {
                guard let v = a.options["recovery-code"] else { throw Failure(.usage, "join needs --recovery-code CODE (or - to read it from standard input)") }
                let code = try readRecoveryCode(v)
                keyring = try keys.load().map { try $0.adopting(recoveryCode: code) } ?? SyncKeyring(recoveryCode: code)
            }
            try keys.save(keyring)
            if let n = a.options["name"] { try store.setSyncDeviceName(n) } else if try store.syncDeviceName() == nil { try store.setSyncDeviceName(defaultDeviceName()) }
            try SyncConfig(folder: folder.path, enabled: true).save(store)
            print("sync \(action == "setup" ? "set up" : "joined") with folder \(folder.path) as \(try store.syncDeviceName() ?? "Mac")")
            if action == "setup" { printCode(keyring.recoveryCode, show: show, what: "Recovery code") }
            print("Run `keyloom sync now` to sync.")
        case ("now", 0):
            var config = try enabledConfig(store)
            let e = try engine(store, config)
            var total: SyncRunResult! = nil, runs = 0
            defer { config.lastAttempt = Date(); try? config.save(store) }
            do {
                repeat {
                    let r = try e.syncOnce()
                    runs += 1
                    if total == nil { total = r; continue }
                    total.pushedBundles += r.pushedBundles; total.pushedRecords += r.pushedRecords; total.applied += r.applied
                    total.unchanged += r.unchanged; total.ignored += r.ignored; total.conflicts += r.conflicts; total.issues += r.issues
                    total.hasMore = r.hasMore
                } while total.hasMore && runs < 50
            } catch {
                config.lastError = "\(error)"
                throw error
            }
            config.lastError = total.issues.first.map { "\($0.error)" }
            if total.issues.isEmpty { config.lastSuccess = Date() }
            if total.applied > 0 { ChangeNotification.post() }
            print("pushed \(total.pushedRecords) change(s) in \(total.pushedBundles) bundle(s); applied \(total.applied), unchanged \(total.unchanged), ignored \(total.ignored)")
            if !total.conflicts.isEmpty { print("\(total.conflicts.count) new conflict(s); see `keyloom sync conflicts`") }
            if total.hasMore { print("more changes are waiting; run `keyloom sync now` again") }
            for i in total.issues { fputs("issue: \(i.deviceID.map { "\($0): " } ?? "")\(i.error)\n", stderr) }
            if !total.issues.isEmpty { throw Failure(.error, "\(total.issues.count) issue(s) during sync") }
        case ("conflicts", 0):
            let all = try store.conflicts()
            if all.isEmpty { print("(no conflicts)") }
            let f = ISO8601DateFormatter()
            for c in all {
                let local = c.local.map { "local rev \($0.revision)\($0.deleted ? " (deleted)" : "")" } ?? "no local copy"
                print("\(String(c.id.uuidString.lowercased().prefix(8)))  \(pad(c.kind.rawValue, 8))  \(c.recordID)  \(local) vs remote rev \(c.remote.revision)\(c.remote.deleted ? " (deleted)" : "") from \(c.remote.deviceID)  \(f.string(from: c.detectedAt))")
            }
        case ("resolve", 2):
            let map: [String: SyncConflictResolution] = ["keep-local": .keepLocal, "keep-remote": .keepRemote, "keep-both": .keepBoth]
            guard let r = map[p[1]] else { throw Failure(.usage, "resolution must be keep-local, keep-remote or keep-both") }
            let c = try conflictRef(p[0], store)
            try store.resolveConflict(c.id, resolution: r)
            changed("resolved conflict \(String(c.id.uuidString.lowercased().prefix(8))) (\(p[1]))")
        case ("devices", 0):
            print("\(pad(store.syncDeviceID, 36))  \(try store.syncDeviceName() ?? "-") (this Mac)")
            let f = ISO8601DateFormatter()
            for peer in try store.peers() {
                print("\(pad(peer.deviceID, 36))  \(peer.name)  seq \(peer.lastSequence)  seen \(peer.lastSeen.map(f.string) ?? "never")\(peer.removed ? "  [removed]" : "")")
            }
        case ("remove-device", 1):
            let config = try enabledConfig(store)
            guard p[0] != store.syncDeviceID else { throw Failure(.usage, "can't remove this Mac; use `keyloom sync disable`") }
            guard try store.peers().contains(where: { $0.deviceID == p[0] }) else { throw Failure(.notFound, "no device \(p[0]) (see `keyloom sync devices`)") }
            let code = try engine(store, config).removeDevice(p[0])
            print("removed \(p[0]) and rotated the sync key; enter the new code on every remaining Mac")
            printCode(code, show: show, what: "New recovery code")
        case ("rotate-key", 0):
            let config = try enabledConfig(store)
            let code = try engine(store, config).rotateKey()
            print("rotated the sync key; enter the new code on every other Mac (`keyloom sync join FOLDER --recovery-code -`)")
            printCode(code, show: show, what: "New recovery code")
        case ("disable", 0):
            guard var c = try SyncConfig.load(store) else { throw Failure(.error, "sync isn't set up") }
            c.enabled = false
            try c.save(store)
            if a.flags.contains("forget-key") { try syncKeyStore().delete() }
            print("sync is off; your snippets stay on this Mac\(a.flags.contains("forget-key") ? " and the sync key was removed" : "")")
        default: throw Failure(.usage, usage)
        }
    } catch { throw syncFailure(error) }
}
