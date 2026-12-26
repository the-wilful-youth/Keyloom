import Foundation
import KeyloomStorage
import Testing
@testable import KeyloomSync

private func sampleRecords(_ n: Int = 3) -> [SyncRecord] {
    (0..<n).map {
        SyncRecord(kind: .snippet, id: "s\($0)", revision: $0 + 1, modifiedAt: Date(timeIntervalSince1970: 1_700_000_000),
                   deviceID: "A", deleted: false, payload: Data(String(repeating: "hello ", count: 50).utf8))
    }
}

private func sealedBundle(_ keyring: SyncKeyring, limits: SyncLimits = SyncLimits()) throws -> Data {
    try SyncBundle.encode(records: sampleRecords(), deviceID: "A", sequence: 7, previous: 3,
                          createdAt: Date(timeIntervalSince1970: 1_700_000_000), keyring: keyring, limits: limits)
}

@Test func bundleRoundTripCompressesAndAuthenticatesHeader() throws {
    let keyring = SyncKeyring.generate()
    let data = try sealedBundle(keyring)
    #expect(data.prefix(4) == Data("KLSB".utf8))
    #expect(data[6] == 1) // repetitive JSON compresses
    #expect(data.count < (try JSONEncoder().encode(sampleRecords())).count)
    let (header, records) = try SyncBundle.decode(data, keyring: keyring)
    #expect(records == sampleRecords())
    #expect(header == SyncEnvelopeHeader(kind: .bundle, keyID: 1, deviceID: "A", sequence: 7, previous: 3,
                                         createdAt: Date(timeIntervalSince1970: 1_700_000_000)))
}

@Test func tamperingAnywhereFailsAuthentication() throws {
    let keyring = SyncKeyring.generate()
    let data = try sealedBundle(keyring)
    let headerEnd = SyncEnvelope.fixedHeader + 1
    for index in [6, 12, 20, 28, headerEnd + 3, headerEnd + 20, data.count - 1] { // flags, seq, prev, date, nonce, ciphertext, tag
        #expect(throws: SyncError.authenticationFailed) { try SyncBundle.decode(flipByte(data, at: index), keyring: keyring) }
    }
    #expect(throws: SyncError.badMagic) { try SyncBundle.decode(flipByte(data, at: 0), keyring: keyring) }
    #expect(throws: SyncError.unsupportedVersion(0)) { try SyncBundle.decode(flipByte(data, at: 4), keyring: keyring) }
    #expect(throws: SyncError.wrongKind) { try SyncBundle.decode(flipByte(data, at: 5), keyring: keyring) }
    var renamed = data; renamed[headerEnd - 1] = UInt8(ascii: "B") // device id is authenticated too
    #expect(throws: SyncError.authenticationFailed) { try SyncBundle.decode(renamed, keyring: keyring) }
    var flags = data; flags[6] |= 2
    #expect(throws: SyncError.malformed("unknown flags")) { try SyncBundle.decode(flags, keyring: keyring) }
    #expect(throws: SyncError.unknownKey(0)) { try SyncBundle.decode(flipByte(data, at: 11), keyring: keyring) }
    #expect(throws: SyncError.malformed("truncated")) { try SyncBundle.decode(data.prefix(headerEnd + 10), keyring: keyring) }
}

@Test func wrongKeyAndUnknownEpochAreRejected() throws {
    let data = try sealedBundle(SyncKeyring.generate())
    #expect(throws: SyncError.authenticationFailed) { try SyncBundle.decode(data, keyring: SyncKeyring.generate()) }
    let rotatedData = try sealedBundle(SyncKeyring.generate().rotated())
    #expect(throws: SyncError.unknownKey(2)) { try SyncBundle.decode(rotatedData, keyring: SyncKeyring.generate()) }
}

@Test func sizeLimitsAreEnforced() throws {
    let keyring = SyncKeyring.generate()
    var small = SyncLimits()
    small.maxRecordsPerBundle = 2
    #expect(throws: SyncError.oversize) { try sealedBundle(keyring, limits: small) }
    let data = try sealedBundle(keyring)
    small = SyncLimits(); small.maxEnvelopeBytes = data.count - 1
    #expect(throws: SyncError.oversize) { try SyncBundle.decode(data, keyring: keyring, limits: small) }
    small = SyncLimits(); small.maxPlaintextBytes = 100 // compressed body would expand beyond this
    #expect(throws: SyncError.oversize) { try SyncBundle.decode(data, keyring: keyring, limits: small) }
}

@Test func recoveryCodeRoundTripAndErrors() throws {
    let keyring = SyncKeyring.generate().rotated()
    let code = keyring.recoveryCode
    #expect(code.count == 64 + 15)
    #expect(code.split(separator: "-").allSatisfy { $0.count == 4 })
    let paired = try SyncKeyring(recoveryCode: code.lowercased().replacingOccurrences(of: "-", with: " "))
    #expect(paired.currentKeyID == 2)
    #expect(paired.secret(2) == keyring.secret(2))
    #expect(paired.description.contains("current: 2"))

    // Crockford aliases: O→0, I/L→1.
    let aliased = code.replacingOccurrences(of: "0", with: "O").replacingOccurrences(of: "1", with: "l")
    #expect(try SyncRecoveryCode.decode(aliased).secret == keyring.secret(2))

    var chars = Array(code)
    let i = chars.firstIndex { $0 != "-" }!
    chars[i] = chars[i] == "A" ? "B" : "A"
    #expect(throws: RecoveryCodeError.checksumMismatch) { try SyncRecoveryCode.decode(String(chars)) }
    #expect(throws: RecoveryCodeError.wrongLength(63)) { try SyncRecoveryCode.decode(String(code.dropLast())) }
    #expect(throws: RecoveryCodeError.invalidCharacter("U")) { try SyncRecoveryCode.decode("U" + code.dropFirst()) }
}

@Test func adoptingRotatedCodeKeepsOldEpochsAndRejectsForeignGroups() throws {
    let a = SyncKeyring.generate()
    let b = try SyncKeyring(recoveryCode: a.recoveryCode)
    let a2 = a.rotated()
    let b2 = try b.adopting(recoveryCode: a2.recoveryCode)
    #expect(b2.currentKeyID == 2 && b2.keyIDs == [1, 2])
    #expect(try b2.adopting(recoveryCode: a.recoveryCode) == b2) // no downgrade
    #expect(throws: SyncError.keyIDCollision(1)) { try b.adopting(recoveryCode: SyncKeyring.generate().recoveryCode) }
}

@Test func keyringDerivesDistinctKeysPerPurposeAndEpoch() throws {
    let k = SyncKeyring.generate().rotated()
    let keys = [k.key(1, purpose: .bundle), k.key(1, purpose: .manifest), k.key(2, purpose: .bundle)]
        .map { $0!.withUnsafeBytes { Data($0) } }
    #expect(Set(keys).count == 3)
    #expect(k.key(3, purpose: .bundle) == nil)
}

@Test func deviceIDValidation() {
    #expect(isValidSyncDeviceID("6F1C2A9E-1B2C-4D5E-8F90-ABCDEF012345"))
    for bad in ["", "..", "a/b", ".hidden", "-x", String(repeating: "a", count: 65), "é"] { #expect(!isValidSyncDeviceID(bad)) }
}
