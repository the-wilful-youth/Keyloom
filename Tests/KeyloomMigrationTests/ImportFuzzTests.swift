// Phase 10 (Agent S): malformed, truncated and oversized imports for every adapter. Each case must either throw
// ImportError (nothing in the plan) or yield only snippets that pass SnippetRules and template compilation, in
// bounded time. `KEYLOOM_FUZZ_IMPORT=<n>` raises the per-adapter mutation count (default 300).
import Foundation
import KeyloomCore
import KeyloomTemplates
import Testing
@testable import KeyloomMigration

private struct Rng {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
    mutating func int(_ n: Int) -> Int { n <= 0 ? 0 : Int(next() % UInt64(n)) }
}

private let seeds: [(ImportFormat, Data)] = {
    let csv = "shortcut,content,name,folder,template\r\n/a,\"Hello, \"\"x\"\"\r\nline\",A,Work,no\r\n/t,{upper:{var:n|x}},T,,yes\r\n"
    let yaml = """
    global_vars:
      - name: g
        type: echo
        params:
          echo: hi
    matches:
      - trigger: ":a"
        replace: "Hello {{g}}"
      - triggers: [":b", ":c"]
        replace: |
          multi
          line
        word: true
      - trigger: ":f"
        form: "Hi [[name]]"
        form_fields:
          name:
            default: x
    """
    let plist = try! PropertyListSerialization.data(fromPropertyList: [["shortcut": "omw", "phrase": "On my way!"], ["shortcut": "x1", "phrase": "y"]],
                                                    format: .xml, options: 0)
    let binary = try! PropertyListSerialization.data(fromPropertyList: [["shortcut": "omw", "phrase": "On my way!"]], format: .binary, options: 0)
    let json = #"{"format":"keyloom","version":2,"folders":["F"],"snippets":[{"shortcut":"/j","content":"{date}","isTemplate":true,"folder":"F"}],"variables":{"n":"1"},"counters":{"c":3}}"#
    return [(.csv, Data(csv.utf8)), (.tsv, Data(csv.replacingOccurrences(of: ",", with: "\t").utf8)), (.espanso, Data(yaml.utf8)),
            (.macos, plist), (.macos, binary), (.keyloom, Data(json.utf8))]
}()

private func mutate(_ d: Data, _ r: inout Rng) -> Data {
    var b = [UInt8](d)
    let interesting: [UInt8] = Array("\",\t\n\r{}[]:|-#'\\<>/ ".utf8) + [0, 0xFF, 0xC3, 0xA9, 0xCC, 0x81]
    for _ in 0..<(1 + r.int(8)) {
        let i = r.int(b.count + 1)
        switch r.int(6) {
        case 0: b.insert(interesting[r.int(interesting.count)], at: i)
        case 1: if i < b.count { b.remove(at: i) }
        case 2: if i < b.count { b[i] ^= UInt8(1 << r.int(8)) }
        case 3: b = Array(b.prefix(i)) // truncate
        case 4: let j = min(b.count, i + r.int(64)); b.insert(contentsOf: b[i..<j], at: i)
        default: if i < b.count { b[i] = interesting[r.int(interesting.count)] }
        }
    }
    return Data(b)
}

/// The adapter's contract: an error, or a plan in which every snippet is valid.
private func check(_ data: Data, _ format: ImportFormat) {
    let start = DispatchTime.now().uptimeNanoseconds
    defer {
        let s = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e9
        #expect(s < 5, "\(format) case took \(s) s")
    }
    guard let plan = try? Importer.plan(data, format: format) else { return }
    for s in plan.snippets {
        #expect((try? SnippetRules.validate(s)) != nil, "invalid snippet in plan: \(s.shortcut)")
        if s.isTemplate { #expect((try? TemplateCompiler.compile(s.content)) != nil) }
    }
    #expect(plan.snippets.count <= ImportLimits.maxRecords)
}

@Test func fuzzImportAdapters() {
    let n = Int(ProcessInfo.processInfo.environment["KEYLOOM_FUZZ_IMPORT"] ?? "") ?? 300
    var r = Rng(state: 0x494D_504F_5254)
    for (format, seed) in seeds {
        for cut in stride(from: 0, through: seed.count, by: max(1, seed.count / 64)) { check(seed.prefix(cut), format) }
        var current = seed
        for i in 0..<n {
            current = i % 20 == 0 ? seed : mutate(current, &r)
            check(current, format)
        }
    }
}

@Test func hugeAndDegenerateImportsAreBounded() throws {
    let deep = 100_000
    // Nesting past the parsers' limits: errors, never a stack overflow.
    check(Data(("<plist version=\"1.0\">" + String(repeating: "<array>", count: deep) + String(repeating: "</array>", count: deep) + "</plist>").utf8), .macos)
    check(Data(("{\"format\":\"keyloom\",\"version\":1,\"x\":" + String(repeating: "[", count: deep) + String(repeating: "]", count: deep) + ",\"snippets\":[]}").utf8), .keyloom)
    let yamlDeep = "matches:\n" + (0..<200).map { String(repeating: "  ", count: $0 + 1) + "k\($0):" }.joined(separator: "\n")
    #expect(throws: ImportError.self) { try Importer.plan(Data(yamlDeep.utf8), format: .espanso) }
    let flowDeep = "matches:\n  - trigger: x\n    replace: " + String(repeating: "- ", count: 5_000) + "x\n"
    check(Data(flowDeep.utf8), .espanso)
    // Width and length limits.
    #expect(throws: ImportError.self) { try Importer.plan(Data(("shortcut,content," + Array(repeating: "c", count: 300).joined(separator: ",") + "\n").utf8), format: .csv) }
    #expect(throws: ImportError.self) { try Importer.plan(Data(("matches:\n  - trigger: \"" + String(repeating: "x", count: ImportLimits.maxLineLength + 1) + "\"\n").utf8), format: .espanso) }
    // One grapheme of 300,000 combining marks in a CSV field: bounded, and the snippet limit (UTF-16) rejects it.
    let marks = "e" + String(repeating: "\u{0301}", count: 300_000)
    let p = try Importer.plan(Data("shortcut,content\n/z,\(marks)\n".utf8), format: .csv)
    #expect(p.snippets.isEmpty && p.rejectedCount == 1)
    // Many records: 100,001 rows is over the limit.
    #expect(throws: ImportError.self) { try Importer.plan(Data(("shortcut,content\n" + String(repeating: "/a,b\n", count: ImportLimits.maxRecords + 1)).utf8), format: .csv) }
    // Invalid encodings.
    #expect(throws: ImportError.self) { try Importer.plan(Data([0x73, 0x68, 0xFF, 0xFE, 0x0A]), format: .csv) }
    #expect(throws: ImportError.self) { try Importer.plan(Data([0xFF, 0xFE, 0x00, 0xD8]), format: .tsv) }
}

@Test func invalidRecordsAreNeverHalfImported() throws {
    // A plan never contains a record that failed validation; the CLI refuses the whole import while any were skipped.
    let csv = "shortcut,content,template\n/ok,fine,no\n/bad,{nope},yes\n,empty shortcut,no\n"
    let p = try Importer.plan(Data(csv.utf8), format: .csv)
    #expect(p.snippets.map(\.shortcut) == ["/ok"] && p.rejectedCount == 2)
}
