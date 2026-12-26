import Testing
@testable import KeyloomCore

/// SnippetRules.conflicts(for:trigger:in:excluding:) must report the same conflict set as the full
/// conflicts(in:focus:) scan the editor used before, for any library.
@Suite struct FocusedConflictTests {
    /// Deterministic generator (SplitMix64), so a failure reproduces.
    struct SplitMix: RandomNumberGenerator {
        var state: UInt64
        mutating func next() -> UInt64 {
            state &+= 0x9E37_79B9_7F4A_7C15
            var z = state
            z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
            z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
            return z ^ (z >> 31)
        }
    }

    // Few distinct pieces, so prefixes, suffixes, infixes and duplicates are frequent. Includes precomposed and
    // decomposed é (canonically equal), a flag, a skin-tone emoji and CJK.
    static let pieces = ["a", "b", "/", ";", "é", "e\u{301}", "🇺🇸", "👍🏽", "ß", "中"]

    static func key(_ c: SnippetRules.Conflict) -> String { "\(c.shortcut)\u{1}\(c.other)\u{1}\(c.reason)" }

    static func randomShortcut(_ rng: inout SplitMix) -> String {
        (0..<Int.random(in: 1...5, using: &rng)).map { _ in pieces.randomElement(using: &rng)! }.joined()
    }

    @Test func matchesFullScanAsASet() {
        var rng = SplitMix(state: 0x4B45_594C_4F4F_4D)
        var nonEmpty = 0
        for _ in 0..<4_000 {
            var entries: [(shortcut: String, trigger: Trigger)] = []
            for _ in 0..<Int.random(in: 0...12, using: &rng) {
                let shortcut = !entries.isEmpty && Int.random(in: 0..<4, using: &rng) == 0
                    ? entries.randomElement(using: &rng)!.shortcut // duplicate
                    : Self.randomShortcut(&rng)
                entries.append((shortcut, Bool.random(using: &rng) ? .immediate : .delimiter))
            }
            // The edited snippet's stored entry, excluded from "others" (nil: a new snippet).
            let excludedIndex = !entries.isEmpty && Bool.random(using: &rng) ? Int.random(in: 0..<entries.count, using: &rng) : nil
            var others = entries
            let excluded = excludedIndex.map { others.remove(at: $0) }
            // Focus: an existing shortcut, a piece of one (prefix/suffix/infix), or a new one.
            let focus: String
            switch Int.random(in: 0..<3, using: &rng) {
            case 0 where !entries.isEmpty: focus = entries.randomElement(using: &rng)!.shortcut
            case 1 where !entries.isEmpty:
                let chars = Array(entries.randomElement(using: &rng)!.shortcut)
                let start = Int.random(in: 0..<chars.count, using: &rng)
                focus = String(chars[start..<Int.random(in: (start + 1)...chars.count, using: &rng)])
            default: focus = Self.randomShortcut(&rng)
            }
            let trigger: Trigger = Bool.random(using: &rng) ? .immediate : .delimiter

            let expected = SnippetRules.conflicts(in: others + [(focus, trigger)], focus: [focus])
            let actual = SnippetRules.conflicts(for: focus, trigger: trigger, in: SnippetRules.ShortcutTable(entries), excluding: excluded)
            #expect(Set(actual.map(Self.key)) == Set(expected.map(Self.key)),
                    "entries \(entries), excluded \(String(describing: excluded)), focus \(focus) \(trigger)")
            // The editor shows the first one: a duplicate whenever there is one, as before.
            #expect(expected.contains { $0.reason == "duplicate shortcut" } == (actual.first?.reason == "duplicate shortcut"))
            if !expected.isEmpty { nonEmpty += 1 }
        }
        #expect(nonEmpty > 500) // the generator really produces conflicts
    }

    @Test func knownCases() {
        let table = SnippetRules.ShortcutTable([(shortcut: "/email", trigger: .immediate), (shortcut: "/sig", trigger: .delimiter)])
        // An immediate prefix of another shortcut.
        #expect(SnippetRules.conflicts(for: "/e", trigger: .immediate, in: table).map(\.other) == ["/email"])
        // A delimiter shortcut doesn't fire early.
        #expect(SnippetRules.conflicts(for: "/e", trigger: .delimiter, in: table).isEmpty)
        // Editing the stored /email itself: no duplicate with its own stored entry.
        #expect(SnippetRules.conflicts(for: "/email", trigger: .immediate, in: table, excluding: ("/email", .immediate)).isEmpty)
        #expect(SnippetRules.conflicts(for: "/email", trigger: .immediate, in: table).first?.reason == "duplicate shortcut")
        // An immediate suffix of a delimiter shortcut fires on the same keystroke.
        #expect(SnippetRules.conflicts(for: "sig", trigger: .immediate, in: table).map(\.other) == ["/sig"])
    }
}
