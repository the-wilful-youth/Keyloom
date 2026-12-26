import CryptoKit
import Foundation
@testable import KeyloomStorage
@testable import KeyloomSync
import Testing

/// Fixed vectors for docs/sync-format.md at the repository root, so another implementation (e.g. a Windows app) can check
/// itself byte for byte. If one of these fails, the on-disk format changed: bump the format version and update the spec.
struct SyncFormatVectorTests {
    static let secret = Data(0..<32)
    static let code = "0400-0001-000G-40R4-0M30-E209-185G-R38E-1W81-24GK-2GAH-C5RR-34D1-P70X-3RFX-2C76"
    static let deviceID = "0123456789abcdef0123456789abcdef"
    static let created = Date(timeIntervalSince1970: 1_767_225_600) // 2026-01-01T00:00:00Z
    static let snippetPayload = #"{"content":"Best wishes,\nAda / Keyloom ✓","createdAt":1767225600000,"enabled":true,"folderID":"11111111-2222-3333-4444-555555555555","id":"AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE","isTemplate":false,"modifiedAt":1767225600000,"name":"Sign-off","revision":2,"shortcut":";sig","trigger":"immediate"}"#
    /// A bundle (sequence 7, previous 3) holding one snippet record; LZFSE-compressed (flags = 1).
    static let bundle = "S0xTQgEBASAAAAABAAAAAAAAAAcAAAAAAAAAAwAAAZt22qgAMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWY6Poh+rOAjdY8euqk522+P5CeZneMUdVPe0SURVIs5ueLqRkzbEU6lDymfyGu7W09ttbdrgJgl78gwkzckicb/gcibyC5c6i+mP+hBZOiCOb0T7/aGHh8bRAxCZ0kfkexEXDogu1GbiuaQMzKysAyASk7fyzWXo1m/vChY87rECppkZIzZnNgtkgHFD1Jmsr45gJZCaWzHo5CEQw7O4wUwfEe6GiOXRQvhkHBGFjQLThEs2Q+vmOr0plSYd+WfQSdmHWik0fvP0t/B/Sc/eouIwlsfvz/JJ2wimZn1ZAOdlyjOsWtDlLwhrpxXgQkRGFe5KKUQ8sSDeQEyb3aOA2CJCmVSpkZ8MLRwQX26xxJB/7DtAO5I7JFmQxD10m8QEMkB0NiblfgCJdeT/d/QNxkMvX6L0XjlqdqUaYk+AyY1HFQRTmnUBS7B9vlNvrcNgzJxZlogtmplnt/E38IFHiUpCoL8jWmfdQNzo8uRg0DNTneTz+IrvHQCWOCZpiYFemQxOEQSZxkX4XTsMiAF6edFASwzzvDlV3SFyQJFkt0uk2G6N6Zic8peuwfQmzEo7Mei58MqUhKdp3Ffmg6PXV70iT3qA74nywnW+7q538bV0LCUk1Yrenb35CKDwJuToQ2Ip22EXPBdAerAOsbJDpLcDC1ZeOrbypjgnJTfMkxzSPxpWQ7Nc9cVpHTO+D2j8o+riBKhICKLgvelDFNCRQ0OaTD5tJFSfB7nKZX+jP23x43KU3PqIw=="
    /// A manifest (latestSequence 8, name "Example Mac"); uncompressed (flags = 0).
    static let manifest = "S0xTQgECACAAAAABAAAAAAAAAAgAAAAAAAAAAAAAAZt22qgAMDEyMzQ1Njc4OWFiY2RlZjAxMjM0NTY3ODlhYmNkZWYgzrjiqIdVeNQ5IVxTqeARyArxg+u8NLaG9BEDVV/9Vl7H5UNTZubDvc4gBxAOOnoycWs+qatmqmlYlmTwDCRfOGQ2NTtBiiMBM6bb3MR2BSqYmGUlcnNe1q4NrTVJ8tvI0okUI3axqlvb0H32qegs/jIKwaPZCcfVVsA/YOakoXwb5Qo="

    static func hex(_ d: Data) -> String { d.map { String(format: "%02x", $0) }.joined() }

    @Test func recoveryCode() throws {
        #expect(SyncRecoveryCode.encode(keyID: 1, secret: Self.secret) == Self.code)
        let (id, secret) = try SyncRecoveryCode.decode(Self.code.lowercased().replacingOccurrences(of: "0", with: "o"))
        #expect(id == 1 && secret == Self.secret) // case-insensitive, O read as 0
    }

    @Test func derivedKeys() {
        let bundle = SyncKeyring.derive(secret: Self.secret, keyID: 1, purpose: .bundle).withUnsafeBytes { Data($0) }
        let manifest = SyncKeyring.derive(secret: Self.secret, keyID: 1, purpose: .manifest).withUnsafeBytes { Data($0) }
        #expect(Self.hex(bundle) == "cbba90ff2ef3d1b7d7d7ad5ba05580233e48b5f3336bc3b60d49c4e30fee9db8")
        #expect(Self.hex(manifest) == "faea813acff452182053dd053c87033d61f4e6e90dd346c932c47d4a726df42e")
    }

    @Test func bundleOpens() throws {
        let data = try #require(Data(base64Encoded: Self.bundle))
        #expect(data[6] == 1) // LZFSE
        let (header, records) = try SyncBundle.decode(data, keyring: try SyncKeyring(recoveryCode: Self.code))
        #expect(header.keyID == 1 && header.deviceID == Self.deviceID && header.sequence == 7 && header.previous == 3 && header.createdAt == Self.created)
        let r = try #require(records.first)
        #expect(records.count == 1 && r.kind == .snippet && r.id == "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE" && r.revision == 2)
        #expect(r.modifiedAt == Self.created && r.deviceID == Self.deviceID && !r.deleted && r.baseRevision == 1 && r.baseHash == nil)
        #expect(r.payload == Data(Self.snippetPayload.utf8))
    }

    @Test func manifestOpens() throws {
        let data = try #require(Data(base64Encoded: Self.manifest))
        #expect(data[6] == 0)
        let (keyID, m) = try SyncManifest.open(data, deviceID: Self.deviceID, keyring: try SyncKeyring(recoveryCode: Self.code), limits: SyncLimits())
        #expect(keyID == 1 && m == SyncManifest(deviceID: Self.deviceID, name: "Example Mac", latestSequence: 8, retiredKeys: []))
    }

    /// Password "correct horse battery", salt bytes 00…0f, 100 000 rounds, nonce 2a×12, sealing `code`.
    static let keyFile = #"{"iterations":100000,"kdf":"pbkdf2-sha256","salt":"AAECAwQFBgcICQoLDA0ODw==","sealed":"KioqKioqKioqKioqqBZD3SR+xHzfiTrg29nQdKWfQgeoDwOOnSorMpEZ1Qq7aL/xdO3ZxTnvt02IHBZ2HesCDnb/nTUHOSGT7KISBILw+ykcaCm0UEavx55/s6Epbdqjdgnh+g+7tYKHNu4=","version":1}"#

    @Test func keyFileOpensWithThePassword() throws {
        let key = SyncPassword.derive("correct horse battery", salt: Data(0..<16), iterations: 100_000)
        #expect(key.key.map { String(format: "%02x", $0) }.joined() == "c8d122ecdb9477cd48a6b1750c5985c0b8b05158d040d20517ccdb49865de436")
        let (code, opened) = try SyncPassword.open(Data(Self.keyFile.utf8), password: "correct horse battery")
        #expect(code == Self.code && opened == key)
        #expect(throws: SyncError.wrongPassword) { try SyncPassword.open(Data(Self.keyFile.utf8), password: "correct horse battery!") }
    }

    @Test func tamperedBundleIsRejected() throws {
        var data = try #require(Data(base64Encoded: Self.bundle))
        data[12] ^= 1 // sequence is authenticated
        #expect(throws: SyncError.authenticationFailed) { try SyncBundle.decode(data, keyring: try SyncKeyring(recoveryCode: Self.code)) }
    }

    @Test func contentHashAndJSONEscaping() throws {
        let record = SyncRecord(kind: .snippet, id: "AAAAAAAA-BBBB-CCCC-DDDD-EEEEEEEEEEEE", revision: 2, modifiedAt: Self.created,
                                deviceID: Self.deviceID, deleted: false, payload: Data(Self.snippetPayload.utf8))
        #expect(try SnippetStore.contentHash(record) == "310b1676aad6d531d7e846a03f87951534da625c9f129fdb7e4a641dda4fc360")
        let tombstone = SyncRecord(kind: .folder, id: "x", revision: 1, modifiedAt: Self.created, deviceID: "a", deleted: true, payload: nil)
        #expect(try SnippetStore.contentHash(tombstone) == "e8078f5a6be4c077aa2236c78564ce5882de35fb7db8ac64231dfdd7cd0ec163")
        let escaped = try SnippetStore.payloadEncoder().encode(["a": "x/y\n\t\"✓\u{1}\u{1f}\u{7f}é\u{8}\u{c}\r"])
        #expect(String(decoding: escaped, as: UTF8.self) == "{\"a\":\"x\\/y\\n\\t\\\"✓\\u0001\\u001f\u{7f}é\\b\\f\\r\"}")
    }
}
