import Foundation
import Testing
@testable import KeyloomSync

/// The sync password and the key file next to the synced files (SyncPassword, SyncEngine.reconcileKeyFile).
struct SyncPasswordTests {
    static let password = "correct horse battery"
    static let fast = SyncPassword.iterationRange.lowerBound // tests don't need production rounds

    @Test func keyFileStartsAGroupJoinsWithThePasswordAndRejectsBadInput() throws {
        let folder = makeTempFolder()
        let storage = FolderTransport(url: folder)
        #expect(throws: SyncError.passwordTooShort(SyncPassword.minimumLength)) {
            try SyncPassword.connect(storage, existing: nil, password: "short", iterations: Self.fast)
        }
        #expect(try storage.readKeyFile() == nil) // nothing written for a rejected password

        let (a, joinedA) = try SyncPassword.connect(storage, existing: nil, password: Self.password, iterations: Self.fast)
        #expect(!joinedA && a.hasPassword)
        let file = try #require(try storage.readKeyFile())
        let text = String(decoding: file, as: UTF8.self)
        #expect(!text.contains(Self.password) && !text.contains(a.recoveryCode) && text.contains("\"iterations\":\(Self.fast)"))

        #expect(throws: SyncError.wrongPassword) { try SyncPassword.connect(storage, existing: nil, password: "not the password", iterations: Self.fast) }
        // A leftover key from another group doesn't block joining.
        let (b, joinedB) = try SyncPassword.connect(storage, existing: SyncKeyring.generate(), password: Self.password)
        #expect(joinedB && b.recoveryCode == a.recoveryCode && b.hasPassword)

        // Hostile file: a round count outside the bounds is refused before any work.
        var json = try JSONSerialization.jsonObject(with: file) as! [String: Any]
        json["iterations"] = 1
        try storage.writeKeyFile(try JSONSerialization.data(withJSONObject: json))
        #expect(throws: SyncError.malformed("sync key file")) { try SyncPassword.connect(storage, existing: nil, password: Self.password) }
    }

    @Test func aGroupFromBeforePasswordsIsNotSplit() throws {
        let folder = makeTempFolder()
        try FileManager.default.createDirectory(at: deviceDir(folder, "old"), withIntermediateDirectories: true)
        #expect(throws: SyncError.passwordNotSet) {
            try SyncPassword.connect(FolderTransport(url: folder), existing: nil, password: Self.password, iterations: Self.fast)
        }
    }

    @Test func passwordsNormalizeUnicode() {
        let salt = Data(repeating: 7, count: 16)
        let composed = SyncPassword.derive("caf\u{E9} au lait!", salt: salt, iterations: Self.fast)
        let decomposed = SyncPassword.derive("cafe\u{301} au lait!", salt: salt, iterations: Self.fast)
        #expect(composed == decomposed)
    }

    @Test func runsKeepTheKeyFileInStepAndAskOnceAfterAPasswordChange() throws {
        let folder = makeTempFolder()
        let storage = FolderTransport(url: folder)
        let (group, _) = try SyncPassword.connect(storage, existing: nil, password: Self.password, iterations: Self.fast)
        let a = Device("a", folder: folder, keyring: group)
        let (joined, _) = try SyncPassword.connect(storage, existing: nil, password: Self.password)
        let b = Device("b", folder: folder, keyring: joined)
        a.db.edit("s1", "one")
        try a.engine.syncOnce()
        try b.engine.syncOnce()
        #expect(b.db.text("s1") == "one")

        // A replaced key reaches the other device through the file: no password needed.
        try a.engine.rotateKey()
        a.db.edit("s1", "two")
        try a.engine.syncOnce()
        try b.engine.syncOnce()
        let adopted = try b.keys.load()
        #expect(b.db.text("s1") == "two" && adopted?.keyIDs == [1, 2])

        // A deleted key file is restored by the next run.
        try FileManager.default.removeItem(at: folder.appendingPathComponent("keyloom-sync/v1/sync-key"))
        try b.engine.syncOnce()
        #expect(try storage.readKeyFile() != nil)

        // New password: the key changes too; the other device is asked once, then catches up.
        let changed = try SyncPassword.change(storage, keyring: try #require(try a.keys.load()), to: "a brand new password", iterations: Self.fast)
        try a.keys.save(changed)
        a.db.edit("s1", "three")
        try a.engine.syncOnce()
        #expect(throws: SyncError.passwordRequired) { try b.engine.syncOnce() }
        #expect(throws: SyncError.wrongPassword) { try SyncPassword.unlock(storage, existing: try b.keys.load(), password: Self.password) }
        try b.keys.save(try SyncPassword.unlock(storage, existing: try b.keys.load(), password: "a brand new password"))
        try b.engine.syncOnce()
        #expect(b.db.text("s1") == "three")

        // A device from before passwords is asked for it once the group has one.
        let legacy = Device("c", folder: folder, keyring: try SyncKeyring(recoveryCode: group.recoveryCode))
        #expect(throws: SyncError.passwordRequired) { try legacy.engine.syncOnce() }
    }
}
