import Foundation
import KeyloomCore
import KeyloomTemplates
import Testing
@testable import KeyloomMigration

private func plan(_ text: String, _ format: ImportFormat) throws -> ImportPlan { try Importer.plan(Data(text.utf8), format: format) }

// MARK: CSV / TSV

@Test func csvQuotingMultilineAndBOM() throws {
    let csv = "\u{FEFF}Shortcut,Content,Name,Folder\r\n/a,\"Hello, \"\"world\"\"\",A,Work\r\n/b,\"line 1\r\nline 2\",,\n/c,plain,,\n"
    let p = try plan(csv, .csv)
    #expect(p.snippets.map(\.shortcut) == ["/a", "/b", "/c"])
    #expect(p.snippets[0].content == "Hello, \"world\"")
    #expect(p.snippets[0].folder == "Work")
    #expect(p.snippets[1].content == "line 1\nline 2")
    #expect(p.snippets[1].name == "/b")
    #expect(p.folders == ["Work"])
    #expect(p.warnings.isEmpty)
}

@Test func csvColumnsAndPerRecordRejections() throws {
    let csv = """
    shortcut,content,trigger,template,enabled,extra
    /t,Hi {var:x|there},delimiter,yes,0,z
    /bad,{nope},,true,,
    /tr,x,sometimes,,,
    /short,x
    a b,x,,,,
    """
    let p = try plan(csv, .csv)
    #expect(p.snippets.count == 1)
    let t = try #require(p.snippets.first)
    #expect(t.isTemplate && t.trigger == .delimiter && !t.enabled)
    #expect(p.rejectedCount == 4)
    #expect(p.warnings.contains { $0.message.contains("ignored column(s): extra") })
    let bad = try #require(p.warnings.first { $0.message.hasPrefix("/bad") })
    #expect(bad.rejected && bad.line == 3 && bad.source == "/bad,{nope},,true,,")
}

@Test func csvMalformedInputThrows() {
    #expect(throws: ImportError.self) { try plan("shortcut,content\n/a,\"open", .csv) }
    #expect(throws: ImportError.self) { try plan("shortcut,content\n/a,b\"c", .csv) }
    #expect(throws: ImportError.self) { try plan("shortcut,content\n/a,\"x\"y", .csv) }
    #expect(throws: ImportError.self) { try plan("name,text\nx,y", .csv) }
    #expect(throws: ImportError.self) { try plan("shortcut,content,shortcut\n", .csv) }
    #expect(throws: ImportError.self) { try plan("", .csv) }
}

@Test func csvLimits() {
    let big = "shortcut,content\n/a,\(String(repeating: "x", count: ImportLimits.maxFieldLength + 1))"
    #expect(throws: ImportError.self) { try plan(big, .csv) }
    let many = "shortcut,content\n" + String(repeating: "a,b\n", count: ImportLimits.maxRecords + 1)
    #expect(throws: ImportError.self) { try plan(many, .csv) }
}

@Test func tsvAndUTF16() throws {
    let tsv = "shortcut\tcontent\n/a\tcomma, kept\n"
    #expect(try plan(tsv, .tsv).snippets.first?.content == "comma, kept")
    var data = Data([0xFF, 0xFE])
    data.append(tsv.data(using: .utf16LittleEndian)!)
    #expect(try Importer.plan(data, format: .tsv).snippets.first?.shortcut == "/a")
}

@Test func csvRoundTrip() throws {
    let s = [Snippet(name: "N, \"q\"", shortcut: "/x", content: "a\nb", description: "d", folder: "F", isTemplate: true, trigger: .delimiter, enabled: false),
             Snippet(name: "y", shortcut: "/y", content: "plain")]
    let p = try plan(DelimitedText.encode(s), .csv)
    #expect(p.snippets.map { [$0.shortcut, $0.content, $0.name, $0.folder ?? "", $0.description ?? ""] } ==
            s.map { [$0.shortcut, $0.content, $0.name, $0.folder ?? "", $0.description ?? ""] })
    #expect(p.snippets.map(\.isTemplate) == [true, false] && p.snippets.map(\.enabled) == [false, true])
    #expect(p.snippets.map(\.trigger) == [.delimiter, .immediate])
}

@Test func conflictsAreWarningsNotRejections() throws {
    let p = try plan("shortcut,content\n/a,x\n/a,y\n", .csv)
    #expect(p.snippets.count == 2)
    #expect(p.warnings.contains { $0.message.contains("duplicate shortcut") && !$0.rejected })
}

// MARK: Espanso

@Test func espansoBasicMatches() throws {
    let yaml = """
    # comment
    matches:
      - trigger: ":hi"   # trailing comment
        replace: "Hello\\tthere"
      - triggers: [":a", ':b']
        replace: |
          line 1
          line 2
        label: Two lines
      - trigger: brb
        word: true
        replace: >-
          be right
          back
    """
    let p = try plan(yaml, .espanso)
    #expect(p.snippets.map(\.shortcut) == [":hi", ":a", ":b", "brb"])
    #expect(p.snippets[0].content == "Hello\tthere" && !p.snippets[0].isTemplate)
    #expect(p.snippets[1].content == "line 1\nline 2\n")
    #expect(p.snippets[1].name == "Two lines (:a)")
    #expect(p.snippets[3].content == "be right back" && p.snippets[3].trigger == .delimiter)
    #expect(p.warnings.isEmpty)
}

@Test func espansoListAtKeyIndentAndCursor() throws {
    let yaml = """
    matches:
    - trigger: ":link"
      replace: "<a href='{x}'>$|$</a>"
    """
    let s = try #require(try plan(yaml, .espanso).snippets.first)
    #expect(s.isTemplate && s.content == "<a href='\\{x\\}'>{cursor}</a>")
    let out = try TemplateEngine.evaluate(TemplateCompiler.compile(s.content), context: TemplateContext())
    #expect(out.text == "<a href='{x}'></a>" && out.cursorFromEnd == 4)
}

@Test func espansoMappableVariables() throws {
    let yaml = """
    global_vars:
      - name: who
        type: echo
        params:
          echo: "Ann {x} | y"
    matches:
      - trigger: ":d"
        replace: "{{ today }} by {{who}}: {{pick}} {{clip}}"
        vars:
          - name: today
            type: date
            params:
              format: "%Y-%m-%d at %H:%M"
              offset: 86400
              tz: UTC
          - name: pick
            type: random
            params:
              choices:
                - "a|b"
                - c
          - name: clip
            type: clipboard
    """
    let p = try plan(yaml, .espanso)
    let s = try #require(p.snippets.first)
    #expect(p.warnings.isEmpty)
    #expect(s.isTemplate)
    #expect(s.content == "{date:yyyy-MM-dd' at 'HH:mm|+24h|UTC} by Ann \\{x\\} | y: {random:a\\|b|c} {clipboard}")
    let ctx = TemplateContext(now: Date(timeIntervalSince1970: 0), locale: Locale(identifier: "en_US_POSIX"),
                              timeZone: TimeZone(identifier: "UTC")!, clipboard: { "C" }, randomIndex: { _ in 0 })
    #expect(try TemplateEngine.evaluate(TemplateCompiler.compile(s.content), context: ctx).text == "1970-01-02 at 00:00 by Ann {x} | y: a|b C")
}

@Test func espansoDayOffsetStaysExactAcrossDaylightSaving() throws {
    let yaml = """
    matches:
      - trigger: ":t"
        replace: "{{t}}"
        vars:
          - name: t
            type: date
            params:
              format: "%H"
              offset: 86400
              tz: America/New_York
    """
    let s = try #require(try plan(yaml, .espanso).snippets.first)
    #expect(s.content == "{date:HH|+24h|America/New_York}")
    // 2026-03-07 12:00 EST + 86400 s is 13:00 EDT on the 8th (clocks went forward), as Espanso computes it.
    let ctx = TemplateContext(now: Date(timeIntervalSince1970: 1_772_902_800), locale: Locale(identifier: "en_US_POSIX"))
    #expect(try TemplateEngine.evaluate(TemplateCompiler.compile(s.content), context: ctx).text == "13")
}

@Test func espansoUnmappableVariablesArePreservedAndWarned() throws {
    let yaml = """
    matches:
      - trigger: ":ip"
        replace: "IP {{ip}}"
        vars:
          - name: ip
            type: shell
            params:
              cmd: "curl https://example.com"
      - trigger: ":f"
        replace: "Hi {{form1.name}}"
      - trigger: ":e"
        replace: "{{d}}"
        vars:
          - name: d
            type: date
            params:
              format: "%e %Q"
    """
    let p = try plan(yaml, .espanso)
    #expect(p.snippets.map(\.content) == ["IP {{ip}}", "Hi {{form1.name}}", "{{d}}"])
    #expect(p.snippets.allSatisfy { !$0.isTemplate })
    let w = p.warnings.filter { $0.message.contains("plain text") }
    #expect(w.count == 3 && w.allSatisfy { !$0.rejected })
    #expect(w[0].source?.contains("curl https://example.com") == true)
    #expect(w[0].line == 2)
}

@Test func espansoUnsupportedMatchesAndKeys() throws {
    let yaml = """
    matches:
      - regex: "(?P<n>\\\\d+)x"
        replace: "{{n}}"
      - trigger: ":img"
        image_path: "/tmp/x.png"
      - trigger: ":pc"
        replace: hello
        propagate_case: true
    imports:
      - other.yml
    """
    let p = try plan(yaml, .espanso)
    #expect(p.snippets.map(\.shortcut) == [":pc"])
    #expect(p.rejectedCount == 2)
    #expect(p.warnings.contains { $0.message.contains("propagate_case") })
    #expect(p.warnings.contains { $0.message.contains("imports") })
}

@Test func yamlSubsetRejectsWhatItDoesNotSupport() {
    for bad in ["matches:\n  - trigger: &a x", "matches:\n  - trigger: *a", "matches: {a: b}", "matches:\n\t- trigger: x",
                "matches:\n  - trigger: \"open", "matches:\n  - trigger: x\n    replace: a\n      b", "a: 1\na: 2",
                "matches:\n  - trigger: x\n---\nmatches: []", "matches:\n  - trigger: x\n    replace: |2\n      y"] {
        #expect(throws: ImportError.self, "\(bad)") { try plan(bad, .espanso) }
    }
    let deep = (0..<40).map { String(repeating: "  ", count: $0) + "k\($0):" }.joined(separator: "\n") + " x"
    #expect(throws: ImportError.self) { try plan(deep, .espanso) }
}

@Test func yamlBlockScalarChomping() throws {
    let (root, _) = try YAMLSubset.parse("a: |-\n  x\n\nb: |+\n  y\n\nc: >\n  p\n  q\n\n  r\n  s\nd: 'it''s'\ne: it's # c\n")
    #expect(root["a"]?.string == "x")
    #expect(root["b"]?.string == "y\n\n")
    #expect(root["c"]?.string == "p q\nr s\n")
    #expect(root["d"]?.string == "it's")
    #expect(root["e"]?.string == "it's")
}

@Test func strftimeConversion() {
    #expect(Espanso.strftimeToICU("%d/%m/%Y") == "dd/MM/yyyy")
    #expect(Espanso.strftimeToICU("%-d %B, it's %H:%M") == "d MMMM', it''s 'HH:mm")
    #expect(Espanso.strftimeToICU("%e") == nil)
    #expect(Espanso.strftimeToICU("100%%") == "100%")
}

// MARK: macOS Text Replacements

@Test func macOSPlist() throws {
    let xml = """
    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
    <plist version="1.0">
    <array>
        <dict><key>phrase</key><string>On my way!</string><key>shortcut</key><string>omw</string></dict>
        <dict><key>phrase</key><string>missing shortcut</string></dict>
    </array>
    </plist>
    """
    #expect(try ImportFormat.detect(Data(xml.utf8), fileExtension: nil) == .macos)
    let p = try plan(xml, .macos)
    #expect(p.snippets.map(\.shortcut) == ["omw"])
    #expect(p.snippets[0].content == "On my way!" && p.snippets[0].trigger == .delimiter)
    #expect(p.rejectedCount == 1)
    let binary = try PropertyListSerialization.data(fromPropertyList: [["shortcut": "x1", "phrase": "y"]], format: .binary, options: 0)
    #expect(try ImportFormat.detect(binary, fileExtension: "dat") == .macos)
    #expect(try Importer.plan(binary, format: .macos).snippets.count == 1)
    #expect(throws: ImportError.self) { try plan("<plist version=\"1.0\"><dict/></plist>", .macos) }
}

// MARK: Keyloom, Text Blaze, detection

@Test func keyloomArchiveAndDetection() throws {
    let json = #"{"format":"keyloom","version":1,"folders":["Empty"],"snippets":[{"shortcut":"/j","content":"json","folder":"F"}]}"#
    #expect(try ImportFormat.detect(Data(json.utf8), fileExtension: nil) == .keyloom)
    let p = try plan(json, .keyloom)
    #expect(p.snippets.map(\.shortcut) == ["/j"] && p.folders == ["Empty", "F"])
    #expect(throws: ImportError.self) { try plan("nope", .keyloom) }
    #expect(try ImportFormat.detect(Data("matches:\n".utf8), fileExtension: nil) == .espanso)
    #expect(try ImportFormat.detect(Data(), fileExtension: "CSV") == .csv)
    #expect(throws: ImportError.self) { try ImportFormat.detect(Data("hello".utf8), fileExtension: "txt") }
}

@Test func textBlazeExportsDetectAndImportPlainText() throws {
    let json = #"""
    {
      "version": 7,
      "folders": [
        {
          "name": "Work",
          "info": "",
          "app": "TEXT",
          "snippets": [
            { "name": "Greeting", "shortcut": "/hi", "type": "text", "text": "Hello!", "html": "Hello!" },
            { "name": "Link", "shortcut": "/site", "type": "html", "text": "https://example.com", "html": "<a href=\"https://example.com\">https://example.com</a>" },
            { "name": "", "shortcut": "/emptyname", "type": "text", "text": "ok", "html": "ok" },
            { "name": "Broken", "shortcut": "/bad" }
          ]
        }
      ]
    }
    """#
    #expect(try ImportFormat.detect(Data(json.utf8), fileExtension: "json") == .textblaze)
    #expect(try ImportFormat.detect(Data(json.utf8), fileExtension: nil) == .textblaze)
    let p = try plan(json, .textblaze)
    #expect(p.folders == ["Work"])
    #expect(p.snippets.map(\.shortcut) == ["/hi", "/site", "/emptyname"])
    #expect(p.snippets.map(\.name) == ["Greeting", "Link", "/emptyname"])
    #expect(p.snippets.allSatisfy { $0.folder == "Work" })
    #expect(p.snippets[1].content == "https://example.com")
    #expect(p.warnings.contains { !$0.rejected && $0.message.contains("HTML formatting stripped") })
    #expect(p.rejectedCount == 1)
    #expect(throws: ImportError.self) { try plan("{}", .textblaze) }
}

@Test func oversizedDataIsRejected() {
    #expect(throws: ImportError.self) { try Importer.plan(Data(count: Int(ImportLimits.maxBytes) + 1), format: .csv) }
}

// MARK: Espanso forms

@Test func espansoFormsMapToFields() throws {
    let yaml = """
    matches:
      - trigger: ":greet"
        form: |
          Hey [[name]], {ok}
          [[text]] -- [[name]]
          [[pick]] [[many]]
        form_fields:
          text:
            multiline: true
            default: "Happy birthday"
          pick:
            type: choice
            values:
              - First
              - "a|b"
            default: First
          many:
            type: list
            values: |
              One
              Two
      - trigger: ":sep"
        form: "[[x]]"
        form_fields:
          x:
            type: list
            separator: "-"
            values: [a, b]
      - trigger: ":plain"
        form: "no fields here {x}"
    """
    let p = try plan(yaml, .espanso)
    #expect(p.snippets.map(\.shortcut) == [":greet", ":plain"])
    let s = p.snippets[0]
    #expect(s.isTemplate)
    #expect(s.content == "Hey {field:name}, \\{ok\\}\n{textarea:text|Happy birthday} -- {value:name}\n{select:pick|First|a\\|b|default=First} {multiselect:many|One|Two}\n")
    let t = try TemplateCompiler.compile(s.content)
    #expect(t.fields.map(\.name) == ["name", "text", "pick", "many"])
    #expect(t.fields.map(\.kind) == [.text, .multiline, .select, .multiselect])
    let out = try TemplateEngine.evaluate(t, context: TemplateContext(fieldValues: ["name": .text("Ann"), "many": .list(["One", "Two"])]))
    #expect(out.text == "Hey Ann, {ok}\nHappy birthday -- Ann\nFirst One, Two\n")
    #expect(p.snippets[1].content == "no fields here {x}" && !p.snippets[1].isTemplate)
    #expect(p.warnings.contains { $0.rejected && $0.message.contains("separator") })
}

// MARK: macOS Text Replacements: real export (Phase 10)

/// Byte-for-byte copy of the maintainer's dummy export (macOS 27.3, Finder file "property list.plist", 314 bytes).
private let realMacOSExport = """
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<array>
\t<dict>
\t\t<key>phrase</key>
\t\t<string>Keyloom test phrase</string>
\t\t<key>shortcut</key>
\t\t<string>kltest</string>
\t</dict>
</array>
</plist>

"""

private func macPlist(_ entries: [[String: Any]], _ format: PropertyListSerialization.PropertyListFormat = .xml) throws -> Data {
    try PropertyListSerialization.data(fromPropertyList: entries, format: format, options: 0)
}

@Test func macOSRealExportImportsExactly() throws {
    let data = Data(realMacOSExport.utf8)
    #expect(data.count == 314)
    #expect(try ImportFormat.detect(data, fileExtension: "plist") == .macos)
    #expect(try ImportFormat.detect(data, fileExtension: nil) == .macos)
    let p = try Importer.plan(data, format: .macos)
    #expect(p.warnings.isEmpty && p.snippets.count == 1)
    let s = try #require(p.snippets.first)
    #expect(s.shortcut == "kltest" && s.name == "kltest")
    #expect(Array(s.content.utf8) == Array("Keyloom test phrase".utf8))
    #expect(s.trigger == .delimiter && !s.isTemplate && s.enabled && s.folder == nil)
    // The same entry as a binary plist imports identically.
    let binary = try macPlist([["phrase": "Keyloom test phrase", "shortcut": "kltest"]], .binary)
    #expect(try ImportFormat.detect(binary, fileExtension: "plist") == .macos)
    let b = try Importer.plan(binary, format: .macos)
    #expect(b.warnings.isEmpty && b.snippets.map(\.shortcut) == ["kltest"] && b.snippets[0].content == s.content)
}

@Test func macOSMalformedFiles() throws {
    let bad = ["not a plist at all", String(realMacOSExport.prefix(200)),
               "<plist version=\"1.0\"><dict><key>phrase</key><string>x</string></dict></plist>",
               "<plist version=\"1.0\"><string>x</string></plist>"]
    for b in bad { #expect(throws: ImportError.self) { try Importer.plan(Data(b.utf8), format: .macos) } }
    let empty = try Importer.plan(try macPlist([]), format: .macos)
    #expect(empty.snippets.isEmpty && empty.warnings.isEmpty)
    let entries: [[String: Any]] = [["phrase": "no shortcut"], ["shortcut": "nophrase"], ["shortcut": 5, "phrase": "x"],
                                    ["shortcut": "num", "phrase": 42], ["shortcut": "d", "phrase": Date()], ["shortcut": "ok", "phrase": "fine"]]
    let p = try Importer.plan(try macPlist(entries), format: .macos)
    #expect(p.snippets.map(\.shortcut) == ["ok"] && p.rejectedCount == 5)
}

@Test func macOSDuplicatesAreReportedNotMerged() throws {
    let p = try Importer.plan(try macPlist([["shortcut": "dup", "phrase": "one"], ["shortcut": "dup", "phrase": "two"]]), format: .macos)
    // Both kept unchanged in the plan; the conflict is a warning and the store's all-or-nothing import refuses it.
    #expect(p.snippets.map(\.content) == ["one", "two"])
    #expect(p.warnings.contains { $0.message.hasPrefix("conflict:") })
}

@Test func macOSPhrasesArePreservedExactly() throws {
    let phrases = ["Café ☕️ 👩🏽‍💻", "e\u{0301}\u{0302} combining", "שלום עולם \u{202B}rtl\u{202C}", "line 1\nline 2",
                   "crlf 1\r\ncrlf 2\r\n", "Hi {clipboard} {{name}} \\{x}", "  spaced  "]
    let entries = phrases.enumerated().map { ["shortcut": "p\($0.offset)", "phrase": $0.element] }
    for format in [PropertyListSerialization.PropertyListFormat.xml, .binary] {
        let p = try Importer.plan(try macPlist(entries, format), format: .macos)
        #expect(p.rejectedCount == 0)
        #expect(p.snippets.map { Array($0.content.utf8) } == phrases.map { Array($0.utf8) })
        #expect(p.snippets.allSatisfy { !$0.isTemplate })
    }
}

@Test func macOSShortcutWithSpacesIsRejectedWithWarning() throws {
    let p = try Importer.plan(try macPlist([["shortcut": "on my way", "phrase": "x"], ["shortcut": "omw", "phrase": "On my way!"]]), format: .macos)
    #expect(p.snippets.map(\.shortcut) == ["omw"])
    let w = try #require(p.warnings.first { $0.rejected })
    #expect(w.message.hasPrefix("on my way") && w.source?.contains("phrase: x") == true)
}
