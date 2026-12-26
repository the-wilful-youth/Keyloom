import Foundation
import Testing
@testable import KeyloomIPC

/// The shipped chime (Scripts/make-expansion-chime.swift → Resources/ExpansionChime.wav), as the agent loads it.
@Suite struct ExpansionChimeTests {
    @Test func agentLooksForTheChimeInTheAppResources() {
        let app = URL(fileURLWithPath: "/Applications/Keyloom.app")
        #expect(AgentIPC.expansionChime(inApp: app).path == "/Applications/Keyloom.app/Contents/Resources/ExpansionChime.wav")
    }

    @Test func soundsArePreferredSystemThenOwnChimeThenTink() {
        let app = URL(fileURLWithPath: "/Applications/Keyloom.app")
        let names = AgentIPC.expansionSounds(inApp: app).map(\.lastPathComponent)
        #expect(names == ["acknowledgment_sent.caf", "ExpansionChime.wav", "Tink.aiff"])
        #expect(AgentIPC.expansionSounds(inApp: nil).map(\.lastPathComponent) == ["acknowledgment_sent.caf", "Tink.aiff"])
    }

    @Test func shippedChimeIsShortQuietPCMWithoutAClick() throws {
        let data = try Data(contentsOf: URL(fileURLWithPath: #filePath).deletingLastPathComponent()
            .appendingPathComponent("../../Resources/ExpansionChime.wav").standardized)
        func u16(_ at: Int) -> Int { Int(data[at]) | Int(data[at + 1]) << 8 }
        func u32(_ at: Int) -> Int { u16(at) | u16(at + 2) << 16 }
        #expect(data.prefix(4) == Data("RIFF".utf8) && data[8..<12] == Data("WAVE".utf8) && data[36..<40] == Data("data".utf8))
        #expect(u16(20) == 1 && u16(22) == 1 && u32(24) == 44_100 && u16(34) == 16) // PCM, mono, 44.1 kHz, 16-bit
        let samples = stride(from: 44, to: 44 + u32(40), by: 2).map { Int16(bitPattern: UInt16(u16($0))) }
        let seconds = Double(samples.count) / 44_100
        #expect(seconds > 0.2 && seconds < 0.6, "\(seconds) s")
        let peak = Double(samples.map { abs(Int($0)) }.max() ?? 0) / Double(Int16.max)
        #expect(peak > 0.25 && peak < 0.5, "peak \(peak)") // about -9 dBFS: audible, below alert level
        #expect(samples.first == 0 && samples.last == 0) // starts and ends in silence: no click
    }
}
