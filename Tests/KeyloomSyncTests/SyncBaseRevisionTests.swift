import Foundation
import KeyloomStorage
import Testing
@testable import KeyloomSync

private func pairAB(_ folder: URL) throws -> (Device, Device) {
    let code = SyncKeyring.generate().recoveryCode
    return (Device("A", folder: folder, keyring: try SyncKeyring(recoveryCode: code)),
            Device("B", folder: folder, keyring: try SyncKeyring(recoveryCode: code)))
}

private func bundleRecords(_ folder: URL, _ device: Device, _ id: String) throws -> [SyncRecord] {
    let seq = try #require(try device.transport.bundleSequences(deviceID: id).max())
    let data = try #require(try device.transport.readBundle(deviceID: id, sequence: seq))
    return try SyncBundle.decode(data, keyring: try #require(try device.keys.load())).records
}

@Test func moreEditsElsewhereNoLongerWinSilently() throws {
    let (a, b) = try pairAB(makeTempFolder())
    a.db.edit("x", "base")
    try a.engine.syncOnce(); try b.engine.syncOnce()
    a.db.edit("x", "A once")                                     // rev 2, base 1
    for i in 1...3 { b.db.edit("x", "B edit \(i)") }              // rev 4, base 1
    try a.engine.syncOnce()
    let rb = try b.engine.syncOnce()
    let ra = try a.engine.syncOnce()
    #expect(rb.conflicts.count == 1 && ra.conflicts.count == 1)
    #expect(a.db.text("x") == "A once" && b.db.text("x") == "B edit 3") // each side keeps its own…
    #expect(try a.db.conflicts().first?.remote.payload == Data("B edit 3".utf8)) // …and holds the other's
    #expect(try b.db.conflicts().first?.remote.payload == Data("A once".utf8))
    #expect(try a.engine.syncOnce().conflicts.isEmpty && (try b.engine.syncOnce()).conflicts.isEmpty) // no duplicates
}

@Test func sequentialEditsStillApplyCleanly() throws {
    let (a, b) = try pairAB(makeTempFolder())
    a.db.edit("x", "one")
    try a.engine.syncOnce(); try b.engine.syncOnce()
    for i in 1...3 { b.db.edit("x", "B \(i)") }
    try b.engine.syncOnce(); try a.engine.syncOnce()
    #expect(a.db.text("x") == "B 3")
    a.db.edit("x", "A again")
    a.db.delete("x")
    try a.engine.syncOnce(); try b.engine.syncOnce()
    #expect(b.db.text("x") == nil && b.db.records["snippet/x"]?.deleted == true)
    #expect(try a.db.conflicts().isEmpty && (try b.db.conflicts()).isEmpty)
}

@Test func baseRevisionTravelsInsideBundles() throws {
    let folder = makeTempFolder()
    let (a, b) = try pairAB(folder)
    a.db.edit("x", "one")
    try a.engine.syncOnce()
    #expect(try bundleRecords(folder, a, "A").map(\.baseRevision) == [nil]) // never synced yet
    try b.engine.syncOnce()
    b.db.edit("x", "two")
    try b.engine.syncOnce()
    let sent = try bundleRecords(folder, b, "B")
    #expect(sent.map(\.baseRevision) == [1] && sent.map(\.revision) == [2])
    let applied = try a.engine.syncOnce()
    #expect(applied.applied == 1 && a.db.records["snippet/x"]?.baseRevision == 1)
}

@Test func descendantArrivingBeforeAncestorFastForwards() throws {
    let folder = makeTempFolder()
    let code = SyncKeyring.generate().recoveryCode
    let (a, b, c) = (Device("A", folder: folder, keyring: try SyncKeyring(recoveryCode: code)),
                     Device("B", folder: folder, keyring: try SyncKeyring(recoveryCode: code)),
                     Device("C", folder: folder, keyring: try SyncKeyring(recoveryCode: code)))
    a.db.edit("x", "v1")
    for d in [a, b, c] { try d.engine.syncOnce() }
    a.db.edit("x", "v2 by A")
    try a.engine.syncOnce(); try b.engine.syncOnce()
    b.db.edit("x", "v3 by B")                                        // rev 3, base 2
    try b.engine.syncOnce()
    // The provider hasn't delivered A's bundle 2 to C yet.
    let aBundle = deviceDir(folder, "A").appendingPathComponent("bundles/2.klsb")
    let aside = folder.appendingPathComponent("held.klsb")
    try FileManager.default.moveItem(at: aBundle, to: aside)
    try c.engine.syncOnce()
    #expect(c.db.text("x") == "v3 by B")
    try FileManager.default.moveItem(at: aside, to: aBundle)
    let late = try c.engine.syncOnce()
    #expect(late.ignored == 1 && late.conflicts.isEmpty && c.db.text("x") == "v3 by B")
}
