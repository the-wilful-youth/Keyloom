// Text Blaze parity functions (docs/development/text-blaze-gap-analysis.md): date shifts (C6), {repeat} (C3),
// {format} (C4), {error} (C2), {note} (C1).
import Foundation
import Testing
@testable import KeyloomTemplates

// Saturday 2026-01-31 10:15:00 UTC.
private let fixedNow = Date(timeIntervalSince1970: 1_769_854_500)

private func run(_ source: String, locale: String = "en_US", fields: [String: TemplateFieldValue] = [:]) throws -> String {
    let ctx = TemplateContext(now: fixedNow, locale: Locale(identifier: locale), timeZone: TimeZone(identifier: "UTC")!,
                              randomIndex: { _ in 0 }, fieldValues: fields)
    return try TemplateEngine.evaluate(try TemplateCompiler.compile(source), context: ctx).text
}

private func failure(_ source: String, fields: [String: TemplateFieldValue] = [:]) -> String? {
    do { _ = try run(source, fields: fields); return nil } catch let e as TemplateError { return e.message } catch { return "\(error)" }
}

@Test func dateShiftsToPeriodBoundsAndWeekdays() throws {
    let f = "yyyy-MM-dd HH:mm:ss"
    #expect(try run("{date:\(f)|<M}") == "2026-01-01 00:00:00")
    #expect(try run("{date:\(f)|>M}") == "2026-01-31 23:59:59")
    #expect(try run("{date:\(f)|+1M<M}") == "2026-02-01 00:00:00") // Jan 31 + 1M = Feb 28, then its start
    #expect(try run("{date:\(f)|<w}") == "2026-01-25 00:00:00")    // en_US weeks start on Sunday
    #expect(try run("{date:\(f)|>y}") == "2026-12-31 23:59:59")
    #expect(try run("{date:\(f)|>mon}") == "2026-02-02 10:15:00")  // next Monday keeps the time of day
    #expect(try run("{date:\(f)|<mon}") == "2026-01-26 10:15:00")
    #expect(try run("{date:\(f)|>sat}") == "2026-02-07 10:15:00")  // strictly after today (a Saturday)
    #expect(try run("{date:\(f)|>MON}") == "2026-02-02 10:15:00")  // weekday names ignore case
    #expect(try run("{date:<M}") == "Jan 1, 2026")                 // single-offset shorthand
    #expect(try run("{date:\(f)|+7d}") == "2026-02-07 10:15:00")   // existing offsets unchanged
    #expect(failure("{date:x|<q}")?.contains("isn't a date offset") == true)
    #expect(failure("{date:x|>mo}")?.contains("isn't a date offset") == true)
}

@Test func repeatCountsWithItemNumbers() throws {
    #expect(try run("{repeat:3|R{item}|, }") == "R1, R2, R3")
    #expect(try run("{repeat:0|x}") == "")
    #expect(try run("{number:n}{repeat:{value:n}|#{item}|-}", fields: ["n": .text("4")]) == "4#1-#2-#3-#4")
    #expect(failure("{repeat:1.5|x}")?.contains("whole number") == true)
    #expect(failure("{repeat:101|x}")?.contains("whole number") == true)
    #expect(failure("{repeat:-1|x}")?.contains("whole number") == true)
    #expect((try? TemplateCompiler.compile("{repeat:2|{item}}")) != nil)
    #expect((try? TemplateCompiler.compile("{repeat:2|x}{item}")) == nil) // {item} only inside the body
}

@Test func formatGroupsRoundsAndAddsCurrency() throws {
    #expect(try run("{format:1234567.891|2}") == "1,234,567.89")
    #expect(try run("{format:1234.5}") == "1,234.5")
    #expect(try run("{format:2.5|0}") == "3")       // half away from zero, like {round}
    #expect(try run("{format:-2.5|0}") == "-3")
    #expect(try run("{format:9.99||USD}") == "$9.99")
    #expect(try run("{format:{mul:3|2.5}|2|usd}") == "$7.50")
    let euro = try run("{format:1234.5|2|EUR}", locale: "de_DE")
    #expect(euro.contains("1.234,50") && euro.hasSuffix("€"))
    #expect(failure("{format:abc}")?.contains("isn't a number") == true)
    #expect(failure("{format:1|11}")?.contains("places") == true)
    #expect(failure("{format:1|2|XYZ}")?.contains("currency code") == true)
}

@Test func errorStopsTheExpansionWithTheAuthorsMessage() throws {
    let t = "{number:qty}{if:{gt:{value:qty}|100}|{error:Order at most 100.}}units"
    #expect(try run(t, fields: ["qty": .text("5")]) == "5units")
    #expect(failure(t, fields: ["qty": .text("150")]) == "Order at most 100.")
    #expect(failure("{error:  }") == "the snippet stopped with an error")
    #expect(failure("{field:who}{error:No access for {value:who}}", fields: ["who": .text("Sam")]) == "No access for Sam")
}

@Test func notesAreCollectedAndNeverTyped() throws {
    let t = try TemplateCompiler.compile("{note:Check the name.}Hi {field:name}{note:Be polite.}")
    #expect(t.notes == ["Check the name.", "Be polite."])
    #expect(try run("{note:Only a note}text") == "text")
    #expect((try? TemplateCompiler.compile("{note:{clipboard}}")) == nil) // plain text only
}
