// `keyloom sync …`: drives KeyloomSync (docs/user-guide/sync.md) from the CLI. Config lives next to the database in sync.json (0600):
// the folder, whether sync is on and the last run's outcome. The keyring lives in the Keychain (KeychainKeyStore); the
// group's key file, locked with the sync password, lives in the sync folder (SyncPassword).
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
        case .noKeys, .keyIDCollision, .wrongPassword, .passwordTooShort, .passwordRequired, .passwordNotSet:
            return Failure(.invalid, s.description)
        case .database(let m): return Failure(.storage, "database error: \(m)")
        default: return Failure(.error, s.description)
        }
    }
    return Failure(.error, "\(e)")
}

/// Never from an argument (shell history, process list): a prompt on a terminal, else one line on standard input.
private func readPassword(_ prompt: String, confirm: Bool = false) throws -> String {
    guard isatty(STDIN_FILENO) == 1 else {
        guard let line = readLine(), !line.isEmpty else { throw Failure(.usage, "no sync password on standard input") }
        return line
    }
    func ask(_ prompt: String) -> String {
        var buffer = [CChar](repeating: 0, count: 1024)
        defer { buffer.withUnsafeMutableBufferPointer { _ = memset_s($0.baseAddress, $0.count, 0, $0.count) } }
        return readpassphrase(prompt, &buffer, buffer.count, RPP_REQUIRE_TTY).map { String(cString: $0) } ?? ""
    }
    let password = ask(prompt)
    guard !password.isEmpty else { throw Failure(.usage, "no sync password entered") }
    if confirm, ask("Confirm password: ") != password { throw Failure(.usage, "the passwords don't match") }
    return password
}

private func folderURL(_ path: String) throws -> URL {
    var isDir: ObjCBool = false
    guard FileManager.default.fileExists(atPath: path, isDirectory: &isDir), isDir.boolValue else {
        throw Failure(.notFound, "sync folder \(path) doesn't exist or isn't a folder")
    }
    return URL(fileURLWithPath: path).standardizedFileURL
}

private func folderTransport(_ config: SyncConfig) throws -> FolderTransport {
    // Sign-in sync needs the app's network code and Keychain sign-in; the CLI has neither.
    if let provider = config.provider {
        throw Failure(.invalid, "this Mac syncs through \(provider == "oneDrive" ? "OneDrive" : "Google Drive"); the Keyloom app runs that sync")
    }
    return FolderTransport(url: try folderURL(config.folder))
}

private func engine(_ store: SnippetStore, _ config: SyncConfig) throws -> SyncEngine {
    SyncEngine(store: store, transport: try folderTransport(config), keys: syncKeyStore(), deviceName: try store.syncDeviceName() ?? "Mac")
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
    let usage = "usage: keyloom sync status | setup FOLDER | join FOLDER | now | conflicts | resolve ID keep-local|keep-remote|keep-both | devices | remove-device ID | change-password | unlock | disable [--forget-key]\nThe sync password is read from a prompt, or one line on standard input."
    guard let action = raw.first else { throw Failure(.usage, usage) }
    let a = try Args(raw.dropFirst(), valued: ["name"], flags: ["forget-key"])
    let p = a.positional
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
            if let c = config { print(c.provider == nil ? "folder:     \(c.folder)" : "provider:   \(c.provider!) (\(c.account ?? "signed in"))") }
            print("device:     \(try store.syncDeviceName() ?? "-") (\(store.syncDeviceID))")
            if let c = config {
                print("last run:   \(c.lastAttempt.map(f.string) ?? "never")\(c.lastError.map { " — \($0)" } ?? "")")
                print("last ok:    \(c.lastSuccess.map(f.string) ?? "never")")
            }
            print("conflicts:  \(try store.conflicts().count)")
            let keyring = try syncKeyStore().load()
            print("password:   \(keyring.map { $0.hasPassword ? "set" : "not set (run `keyloom sync change-password`)" } ?? "not set up on this Mac")")
        case ("setup", 1), ("join", 1):
            if let c = try SyncConfig.load(store), c.enabled { throw Failure(.invalid, "sync is already on (\(c.location)); run `keyloom sync disable` first") }
            let folder = try folderURL(p[0])
            let transport = FolderTransport(url: folder)
            if action == "join", try transport.readKeyFile() == nil, try transport.deviceIDs().isEmpty {
                throw Failure(.notFound, "no sync group in \(folder.path) yet; run `keyloom sync setup` there first")
            }
            let keys = syncKeyStore()
            let password = try readPassword(action == "setup" ? "New sync password: " : "Sync password: ", confirm: action == "setup")
            // setup in a folder that already has a group joins it with the password.
            let (keyring, joined) = try SyncPassword.connect(transport, existing: try keys.load(), password: password)
            try keys.save(keyring)
            if let n = a.options["name"] { try store.setSyncDeviceName(n) } else if try store.syncDeviceName() == nil { try store.setSyncDeviceName(defaultDeviceName()) }
            try SyncConfig(folder: folder.path, enabled: true).save(store)
            print("sync \(joined ? "joined" : "set up") with folder \(folder.path) as \(try store.syncDeviceName() ?? "Mac")")
            print("Run `keyloom sync now` to sync.\(joined ? "" : " On your other devices, join with the same folder and password.")")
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
            guard try syncKeyStore().load()?.hasPassword == true else {
                throw Failure(.invalid, "set a sync password first: `keyloom sync change-password`")
            }
            try engine(store, config).removeDevice(p[0])
            print("removed \(p[0]); now run `keyloom sync change-password` so it can't read new changes")
        case ("change-password", 0):
            let transport = try folderTransport(try enabledConfig(store))
            let keys = syncKeyStore()
            guard let keyring = try keys.load() else { throw SyncError.noKeys }
            try keys.save(SyncPassword.change(transport, keyring: keyring, to: try readPassword("New sync password: ", confirm: true)))
            print("sync password changed; your other devices ask for it once (`keyloom sync unlock`)")
        case ("unlock", 0):
            let transport = try folderTransport(try enabledConfig(store))
            let keys = syncKeyStore()
            try keys.save(SyncPassword.unlock(transport, existing: try keys.load(), password: try readPassword("Sync password: ")))
            print("unlocked; run `keyloom sync now` to sync")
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
