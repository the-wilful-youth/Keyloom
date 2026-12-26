import Foundation
import Testing
@testable import KeyloomTemplates

// Fixed clock: 2026-01-31 10:15:00 UTC (a month end, for calendar arithmetic).
private let fixedNow = Date(timeIntervalSince1970: 1_769_854_500)
private let utc = TimeZone(identifier: "UTC")!
private let enUS = Locale(identifier: "en_US_POSIX")

private func context(_ change: (inout TemplateContext) -> Void = { _ in }) -> TemplateContext {
    var c = TemplateContext(now: fixedNow, locale: enUS, timeZone: utc, randomIndex: { _ in 0 },
                            uuid: { UUID(uuidString: "00000000-0000-4000-8000-000000000001")! })
    change(&c)
    return c
}

private func run(_ source: String, _ ctx: TemplateContext = context()) throws -> TemplateOutput {
    try TemplateEngine.evaluate(try TemplateCompiler.compile(source), context: ctx)
}

private func compileError(_ source: String) -> String? {
    do { _ = try TemplateCompiler.compile(source); return nil } catch let e as TemplateError { return e.message } catch { return "\(error)" }
}

// MARK: parsing and escaping

@Test func parsesTextCallsArgumentsAndNesting() throws {
    let t = try TemplateCompiler.compile("Hi {upper:{var:name|guest}}!")
    #expect(t.nodes.count == 3)
    guard case .call(let upper) = t.nodes[1], case .call(let v) = upper.arguments[0][0] else { Issue.record("shape"); return }
    #expect(upper.name == "upper" && v.name == "var" && v.arguments.count == 2)
    #expect(try run("Hi {upper:{var:name|guest}}!").text == "Hi GUEST!")
}

@Test func escapesAndLiteralCharacters() throws {
    #expect(try run(#"\{literal\} a\|b \\ C:\Users | 100%"#).text == #"{literal} a|b \ C:\Users | 100%"#)
    #expect(try run(#"{upper:a\|b\}c}"#).text == "A|B}C")
    #expect(try run("{time:HH:mm}").text == "10:15")             // ":" inside arguments is text
    #expect(try run("{random:a, b|c}").text == "a, b")           // "," too
}

@Test func syntaxErrorsArePositionedAndHelpful() {
    #expect(compileError("a } b")?.contains("unmatched") == true)
    #expect(compileError("{date") != nil)
    #expect(compileError("{ date}")?.contains("function name") == true)
    #expect(compileError("{Date}")?.contains("function name") == true)
    #expect(compileError("{nope}")?.contains("unknown function") == true)
    #expect(compileError("{uuid:x}")?.contains("no arguments") == true)
    #expect(compileError("{upper}")?.contains("exactly 1") == true)
    #expect(compileError("{var:{uuid}}")?.contains("plain text") == true)
    #expect(compileError("{var:1abc}")?.contains("variable name") == true)
    #expect(compileError("{counter:n|0}")?.contains("width") == true)
    #expect(compileError("{snippet:a b}")?.contains("whitespace") == true)
    #expect(compileError("{date:yyyy|+7x}")?.contains("offset") == true)
    #expect(compileError("{date:yyyy||Mars/Base}")?.contains("time zone") == true)
    do { _ = try TemplateCompiler.compile("ok\n  {bad}") } catch let e as TemplateError {
        #expect(e.located(in: "ok\n  {bad}").hasPrefix("line 2, column 3"))
    } catch { Issue.record("wrong error") }
}

@Test func cursorRulesAreCheckedAtCompileTime() {
    #expect(compileError("{cursor}{cursor}")?.contains("only once") == true)
    #expect(compileError("{upper:{cursor}}")?.contains("inside another function") == true)
}

@Test func nestingAndSourceLimits() {
    let deep = String(repeating: "{upper:", count: 17) + "x" + String(repeating: "}", count: 17)
    #expect(compileError(deep)?.contains("nested") == true)
    let ok = String(repeating: "{upper:", count: 16) + "x" + String(repeating: "}", count: 16)
    #expect(compileError(ok) == nil)
    #expect(compileError(String(repeating: "a", count: TemplateLimits.sourceLength + 1))?.contains("longer") == true)
}

@Test func metadataDescribesWhatEvaluationNeeds() throws {
    let t = try TemplateCompiler.compile("{snippet:/sig}{clipboard:x}{counter:inv}{cursor}")
    #expect(t.snippetReferences == ["/sig"] && t.usesClipboard && t.usesCounters && t.hasCursor)
    let plain = try TemplateCompiler.compile("just text {date}")
    #expect(!plain.usesClipboard && !plain.usesCounters && !plain.hasCursor && plain.snippetReferences.isEmpty)
}

// MARK: dates and time zones

@Test func dateFormatsOffsetsAndTimeZones() throws {
    #expect(try run("{date:yyyy-MM-dd}").text == "2026-01-31")
    #expect(try run("{date:+7d}").text == "Feb 7, 2026")                  // shorthand: default format + offset
    #expect(try run("{date:yyyy-MM-dd|+1M}").text == "2026-02-28")        // calendar month, clamped
    #expect(try run("{date:yyyy-MM-dd|+1y-2d}").text == "2027-01-29")
    #expect(try run("{time:HH:mm|+90m}").text == "11:45")
    #expect(try run("{time:HH:mm||Asia/Kolkata}").text == "15:45")        // explicit zone
    #expect(try run("{date:iso}").text == "2026-01-31")
    #expect(try run("{time:iso}").text == "2026-01-31T10:15:00Z")
    #expect(try run("{date:yyyy-MM-dd|+0d}", context { $0.timeZone = TimeZone(identifier: "Pacific/Kiritimati")! }).text == "2026-02-01")
    #expect(try run("{date}").text == "Jan 31, 2026")
}

// MARK: variables, transformations, random, uuid, Unicode

@Test func variablesDefaultsAndMissing() throws {
    #expect(try run("{var:name}", context { $0.variables = ["name": "Anu"] }).text == "Anu")
    #expect(try run("{var:name|Guest}").text == "Guest")
    #expect(try run("{var:name|}").text == "")
    #expect(throws: TemplateError.self) { try run("{var:name}") }
}

@Test func transformationsRandomAndUUID() throws {
    #expect(try run("{upper:straße}").text == "STRASSE")
    #expect(try run("{title:hello wORLD}").text == "Hello World")
    #expect(try run("{trim:  x \n}").text == "x")
    #expect(try run("{random:a|b|c}", context { $0.randomIndex = { _ in 2 } }).text == "c")
    #expect(try run("{uuid}").text == "00000000-0000-4000-8000-000000000001")
}

@Test func unicodeAndCursorCountGraphemeClusters() throws {
    let out = try run("👩🏽‍💻 café{cursor}é\n☕️!")
    #expect(out.text == "👩🏽‍💻 caféé\n☕️!")
    #expect(out.cursorFromEnd == 4) // "é", "\n", "☕️", "!": not UTF-16 or byte counts
    #expect(try run("no cursor").cursorFromEnd == nil)
    #expect(try run("{cursor}abc").cursorFromEnd == 3)
}

@Test func cursorCountsCharactersOfTheJoinedText() throws {
    // 🇮 and 🇳 come from different pieces but join into one flag: the cursor is one character (the "!") from the end.
    let flag = try run("{if:1|🇮}🇳{cursor}!")
    #expect(flag.text == "🇮🇳!" && flag.cursorFromEnd == 1)
    #expect(try run("ab{cursor}c{upper:d}").cursorFromEnd == 2)
}

@Test func syntaxFollowedByACombiningMarkOrModifierIsStillSyntax() throws {
    let ctx = context { $0.fieldValues = ["f": .text("A"), "a": .text("A"), "x": .text("क")] }
    #expect(try run("{field:f}🏽 done", ctx).text == "A🏽 done")
    #expect(try run("{field:a}\u{301}x", ctx).text == "A\u{301}x")
    #expect(try run("{field:x}ा", ctx).text == "का")
    // Positions stay character offsets: "a\u{301}" is one character, so the stray brace is character 1.
    #expect(throws: TemplateError("unmatched “}”; write \\} for a literal brace", at: 1)) { try TemplateCompiler.compile("a\u{301}}\u{301}") }
    // Escapes too, and condition sources re-escape them so they parse back the same.
    #expect(try run("\\}\u{301}").text == "}\u{301}")
    let tpl = try TemplateCompiler.compile("{field:a|if={eq:{value:b}|\\}\u{301}}}{field:b}")
    #expect(TemplateEngine.visibleFields(tpl, values: ["b": .text("}\u{301}")]).map(\.name) == ["a", "b"])
    #expect(TemplateEngine.visibleFields(tpl, values: ["b": .text("}")]).map(\.name) == ["b"])
}

// MARK: clipboard

@Test func clipboardIsReadOnlyWhenUsedAndAtMostOnce() throws {
    var reads = 0
    let ctx = context { $0.clipboard = { reads += 1; return "copied" } }
    #expect(try run("no clipboard here", ctx).text == "no clipboard here" && reads == 0)
    #expect(try run("{clipboard} {upper:{clipboard}}", ctx).text == "copied COPIED" && reads == 1)
    #expect(try run("{clipboard:none}", context { $0.clipboard = { nil } }).text == "none")
    #expect(throws: TemplateError.self) { try run("{clipboard}", context { $0.clipboard = { "" } }) }
}

// MARK: nested snippets

@Test func nestedSnippetsCyclesDepthAndMissing() throws {
    let sig = try TemplateCompiler.compile("— {var:name|Anu}{cursor}")
    var sources: [String: TemplateSnippetSource] = ["/plain": .plain("{not a template}"), "/sig": .template(sig)]
    let ctx = { context { $0.snippet = { sources[$0] } } }
    #expect(try run("A {snippet:/plain}", ctx()).text == "A {not a template}") // plain bodies are literal
    let out = try run("Hi{snippet:/sig}!", ctx())
    #expect(out.text == "Hi— Anu!" && out.cursorFromEnd == 1)               // nested cursor at top level
    #expect(throws: TemplateError.self) { try run("{upper:{snippet:/sig}}", ctx()) } // nested cursor inside an argument
    #expect(throws: TemplateError.self) { try run("{snippet:/missing}", ctx()) }

    sources["/a"] = .template(try TemplateCompiler.compile("a{snippet:/b}"))
    sources["/b"] = .template(try TemplateCompiler.compile("b{snippet:/a}"))
    do { _ = try TemplateEngine.evaluate(try TemplateCompiler.compile("{snippet:/a}"), shortcut: "/top", context: ctx()) } catch let e as TemplateError {
        #expect(e.message.contains("circular") && e.message.contains("/a → /b → /a"))
    }
    for i in 0..<10 { sources["/d\(i)"] = .template(try TemplateCompiler.compile("{snippet:/d\(i + 1)}")) }
    sources["/d10"] = .plain("end")
    #expect(throws: TemplateError.self) { try run("{snippet:/d0}", ctx()) }  // depth > 8
}

@Test func exponentialGrowthIsStoppedByLimits() throws {
    // Each level references the previous one twice: 2^n growth. The output or expression limit must stop it.
    // 1,000 × 2^6 = 64,000 characters within the nesting limit of 8.
    var sources: [String: TemplateSnippetSource] = ["/x0": .plain(String(repeating: "x", count: 1_000))]
    for i in 1...6 { sources["/x\(i)"] = .template(try TemplateCompiler.compile("{snippet:/x\(i - 1)}{snippet:/x\(i - 1)}")) }
    do {
        _ = try run("{snippet:/x6}", context { $0.snippet = { sources[$0] } })
        Issue.record("should have hit the output limit")
    } catch let e as TemplateError {
        #expect(e.message.contains("longer than") || e.message.contains("expressions"))
    }
}

@Test func evaluationTimeLimit() throws {
    var t: UInt64 = 0
    let slowClock = context { $0.clock = { t += 100_000_000; return t } } // 100 ms per reading (read every 32 expressions)
    let many = String(repeating: "{uuid}", count: 200)
    #expect(throws: TemplateError.self) { try run(many, slowClock) }
}

// MARK: counters and side-effect isolation

@Test func countersArePaddedAndFailuresPropagate() throws {
    var value = 41
    let ctx = context { $0.counter = { _ in value += 1; return value } }
    #expect(try run("INV-{counter:invoice|5}", ctx).text == "INV-00042")
    #expect(throws: TemplateError.self) { try run("{counter:x}") } // default context: counters unavailable
}

@Test func failedEvaluationProducesNoOutputAndReportsTheCause() throws {
    var reserved: [String] = []
    let ctx = context { $0.counter = { reserved.append($0); return reserved.count } }
    // The counter is reserved before the missing variable fails: the caller must roll back (the agent does).
    do { _ = try run("{counter:inv}{var:missing}", ctx); Issue.record("expected failure") } catch let e as TemplateError {
        #expect(e.message.contains("missing"))
    }
    #expect(reserved == ["inv"])
}

@Test func previewContextHasNoSideEffects() throws {
    // The preview's counter peeks (no write) and its clipboard is a mock; evaluating twice gives the same result.
    let store = ["inv": 7]
    let preview = context { c in
        c.counter = { (store[$0] ?? 0) + 1 }
        c.clipboard = { "‹clipboard›" }
    }
    let a = try run("{counter:inv} {clipboard}", preview)
    let b = try run("{counter:inv} {clipboard}", preview)
    #expect(a == b && a.text == "8 ‹clipboard›" && store["inv"] == 7)
}

// MARK: highlighting

@Test func highlightSpansUseUTF16Offsets() {
    let spans = TemplateSyntax.spans("é{date:x|y}\\{")
    #expect(spans.first == TemplateSyntax.Span(location: 1, length: 1, kind: .brace))
    #expect(spans.contains(TemplateSyntax.Span(location: 2, length: 4, kind: .name)))
    #expect(spans.contains { $0.kind == .escape && $0.location == 11 })
}

@Test func highlightSpansSeeSyntaxFollowedByACombiningMark() {
    // Same scalar-level reading as the parser: the closing brace is highlighted although "}🏽" is one character.
    let spans = TemplateSyntax.spans("{field:f}🏽|\\}\u{301}")
    #expect(spans == [TemplateSyntax.Span(location: 0, length: 1, kind: .brace), TemplateSyntax.Span(location: 1, length: 5, kind: .name),
                      TemplateSyntax.Span(location: 6, length: 1, kind: .separator), TemplateSyntax.Span(location: 8, length: 1, kind: .brace),
                      TemplateSyntax.Span(location: 12, length: 2, kind: .escape)])
}

// PERF-9: configured formatters are reused, keyed by everything that shapes the output, and dropped on locale changes.
@Test func dateFormattersAreReusedWithoutChangingOutput() throws {
    // The cache is process-wide and other tests format dates in parallel, so a global count races with them: check reuse
    // and the locale-change reset through a key only this test uses, and the evaluator path through its output.
    let first = try run("{date:yyyy-MM-dd} {date} {time} {date:iso}").text
    #expect(try run("{date:yyyy-MM-dd} {date} {time} {date:iso}").text == first)
    let key = "test-\(UUID().uuidString)"
    var made = 0
    let a = DateFormatterCache.shared.formatter(key) { made += 1; return DateFormatter() }
    let b = DateFormatterCache.shared.formatter(key) { made += 1; return DateFormatter() }
    #expect(a === b && made == 1) // reused, not rebuilt
    let paris = try run("{time}", context { $0.timeZone = TimeZone(identifier: "Europe/Paris")! }).text
    #expect(paris != (try run("{time}").text)) // another zone is another formatter
    NotificationCenter.default.post(name: NSLocale.currentLocaleDidChangeNotification, object: nil)
    _ = DateFormatterCache.shared.formatter(key) { made += 1; return DateFormatter() }
    #expect(made == 2) // dropped on the locale change
}
