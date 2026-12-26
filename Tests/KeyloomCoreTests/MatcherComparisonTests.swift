import Foundation
import Testing
@testable import KeyloomCore

/// Reverse trie used only for this comparison (not shipped): walk the buffer backwards from the last character.
private final class ReverseTrie {
    final class Node { var next: [Character: Node] = [:]; var value: String? }
    let root = Node()
    init(_ entries: [String: String]) {
        for (k, v) in entries {
            var n = root
            for c in k.reversed() { if let m = n.next[c] { n = m } else { let m = Node(); n.next[c] = m; n = m } }
            n.value = v
        }
    }
    func match(_ chars: [Character]) -> String? {
        var n = root, best: String?
        for c in chars.reversed() {
            guard let m = n.next[c] else { break }
            n = m
            if let v = n.value { best = v } // keep walking: longest wins
        }
        return best
    }
}

/// Run with: KEYLOOM_PERF=1 swift test -c release --filter MatcherComparison
@Test(.enabled(if: ProcessInfo.processInfo.environment["KEYLOOM_PERF"] != nil))
func matcherComparison() {
    var rng = SystemRandomNumberGenerator()
    let alphabet = Array("abcdefghijklmnopqrstuvwxyz ;/.,é日👩🏽‍💻")
    // ~1 MB of typing: mostly prose, with real shortcuts mixed in so both hit and miss paths are exercised.
    for count in [10, 100, 1_000, 10_000] {
        var map: [String: String] = [:]
        for i in 0..<count { map[String(format: ";g%05d", i)] = "body \(i)" }
        let idx = ShortcutIndex(map), trie = ReverseTrie(map)
        var typed: [Character] = []
        for _ in 0..<200_000 {
            if Int.random(in: 0..<40, using: &rng) == 0 { typed += Array(String(format: ";g%05d", Int.random(in: 0..<count, using: &rng))) }
            else { typed.append(alphabet.randomElement(using: &rng)!) }
        }
        var buf = TypingBuffer(capacity: idx.bufferCapacity), window: [Character] = []
        var hitsA = 0, hitsB = 0
        let clock = ContinuousClock()
        let tA = clock.measure {
            for c in typed { buf.append(c); if idx.match(buf) != nil { hitsA += 1; buf.reset() } }
        }
        let tB = clock.measure {
            for c in typed {
                window.append(c); if window.count > idx.bufferCapacity { window.removeFirst() }
                if trie.match(window) != nil { hitsB += 1; window.removeAll(keepingCapacity: true) }
            }
        }
        let perA = tA / typed.count, perB = tB / typed.count
        print("MATCHER snippets=\(count) keystrokes=\(typed.count) hash-per-length=\(perA) reverse-trie=\(perB) hits=\(hitsA)/\(hitsB)")
        #expect(hitsA == hitsB)
    }
}
