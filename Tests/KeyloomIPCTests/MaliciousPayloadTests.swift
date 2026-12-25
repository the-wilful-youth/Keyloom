// Phase 10 (Agent S): hostile IPC payloads. The XPC peer is authenticated by code signature, so these model a
// compromised or buggy peer: every case must fail cleanly (no crash, bounded time) and never be half-accepted.
import Foundation
import Testing
@testable import KeyloomIPC
@testable import KeyloomTemplates

/// CPU seconds this thread spends in `body` (every body here is synchronous on the calling thread). Wall time also counted
/// waiting for a core, so these bounds failed under load (V-22). Efficiency cores still run slower, so the time bounds are
/// coarse; the budget assertions in `expensiveConditionsShareOneBudget` are the load-independent guard.
private func elapsed(_ body: () throws -> Void) rethrows -> Double {
    let start = clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID)
    try body()
    return Double(clock_gettime_nsec_np(CLOCK_THREAD_CPUTIME_ID) - start) / 1e9
}

private func validRequest(fields: [TemplateField] = [TemplateField(name: "a", kind: .text)]) throws -> FormRequest {
    let now = Date(timeIntervalSince1970: 1_800_000_000)
    return FormRequest(id: UUID().uuidString, shortcut: "/f", title: "/f", templateSource: "{field:a}",
                       fields: try JSONEncoder().encode(fields), createdAt: now, expiresAt: now.addingTimeInterval(120))
}

/// Same decode the agent's submitForm path runs on the `values` blob, with the size check it should do first.
private func decodeValues(_ data: Data) -> [String: TemplateFieldValue]? {
    guard data.count <= AgentIPC.maxPayloadBytes else { return nil }
    return try? JSONDecoder().decode([String: TemplateFieldValue].self, from: data)
}

// MARK: FormRequest

@Test func formRequestRoundTripsAndRejectsOversizedPayloads() throws {
    let r = try validRequest()
    #expect(try FormRequest.decode(try r.encoded()) == r)
    let huge = Data(repeating: 0x20, count: AgentIPC.maxPayloadBytes + 1)
    #expect(throws: (any Error).self) { try FormRequest.decode(huge) }
    // Encoding refuses too: a template with ~300 KB of field labels never becomes a request.
    let big = try validRequest(fields: [TemplateField(name: "a", kind: .text, label: String(repeating: "x", count: 300_000))])
    #expect(throws: (any Error).self) { try big.encoded() }
}

@Test func formRequestTruncatedAndGarbageInputFails() throws {
    let data = try validRequest().encoded()
    for cut in stride(from: 0, to: data.count, by: 3) {
        #expect((try? FormRequest.decode(data.prefix(cut))) == nil)
    }
    var rng = SplitMix(seed: 0xC0FFEE)
    for _ in 0..<2_000 {
        let n = Int(rng.next() % 512)
        let garbage = Data((0..<n).map { _ in UInt8(truncatingIfNeeded: rng.next()) })
        _ = try? FormRequest.decode(garbage) // must not crash
    }
    for _ in 0..<2_000 { // bit flips of a valid request
        var d = data
        for _ in 0..<(1 + Int(rng.next() % 4)) { d[Int(rng.next() % UInt64(d.count))] ^= UInt8(1 << (rng.next() % 8)) }
        _ = try? FormRequest.decode(d)
    }
}

@Test func formRequestWrongTypesFail() {
    let cases = [
        #"{"id":1,"shortcut":"/f","title":"t","templateSource":"","fields":"","createdAt":"2027-01-01T00:00:00Z","expiresAt":"2027-01-01T00:00:00Z"}"#,
        #"{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":[1,2],"createdAt":"2027-01-01T00:00:00Z","expiresAt":"2027-01-01T00:00:00Z"}"#,
        #"{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":"!!notbase64","createdAt":"2027-01-01T00:00:00Z","expiresAt":"2027-01-01T00:00:00Z"}"#,
        #"{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":"","createdAt":12,"expiresAt":"2027-01-01T00:00:00Z"}"#,
        #"{"id":"x","shortcut":"/f","title":"t","templateSource":"","fields":"","createdAt":"yesterday","expiresAt":"2027-01-01T00:00:00Z"}"#,
        #"{"id":"x"}"#, "[]", "null", "\"x\"", "",
    ]
    for c in cases { #expect((try? FormRequest.decode(Data(c.utf8))) == nil, "accepted: \(c)") }
}

@Test func deeplyNestedJSONIsRejectedWithoutCrashing() {
    // Within the payload limit, as deep as it gets: the decoder's own depth limit must stop it (no stack overflow).
    let depth = 120_000
    let arrays = Data((String(repeating: "[", count: depth) + String(repeating: "]", count: depth)).utf8)
    #expect(arrays.count <= AgentIPC.maxPayloadBytes)
    #expect((try? FormRequest.decode(arrays)) == nil)
    #expect(decodeValues(arrays) == nil)
    // Hidden in an unknown key of an otherwise valid object.
    let objects = Data(("{\"x\":" + String(repeating: "{\"a\":", count: 40_000) + "1" + String(repeating: "}", count: 40_001)).utf8)
    #expect(objects.count <= AgentIPC.maxPayloadBytes)
    #expect((try? FormRequest.decode(objects)) == nil)
    #expect(decodeValues(objects) == nil)
    // Nested inside a field value list.
    let values = Data(("{\"a\":{\"list\":{\"_0\":" + String(repeating: "[", count: 60_000) + String(repeating: "]", count: 60_000) + "}}}").utf8)
    #expect(decodeValues(values) == nil)
}

@Test func hugeFieldArraysInARequestStayBounded() throws {
    // 10,000 fields fit in 256 KB only barely; whatever decodes must be resolvable quickly.
    let fields = (0..<10_000).map { TemplateField(name: "f\($0)", kind: .text) }
    let data = try JSONEncoder().encode(fields)
    let decoded = try JSONDecoder().decode([TemplateField].self, from: data)
    let t = elapsed {
        #expect(TemplateEngine.visibleFields(decoded, values: [:]).count == 10_000)
        #expect(TemplateEngine.validateFields([:], for: decoded).isEmpty)
    }
    #expect(t < 2)
}

// MARK: field values

@Test func fieldValuePayloadsWithWrongShapesFail() {
    let bad = [
        #"{"a":5}"#, #"{"a":"plain"}"#, #"{"a":{"number":{"_0":"1"}}}"#, #"{"a":{"text":{"_0":5}}}"#,
        #"{"a":{"list":{"_0":"x"}}}"#, #"{"a":{"bool":{"_0":"yes"}}}"#, #"{"a":{"text":{"_0":"x"},"bool":{"_0":true}}}"#,
        #"["a"]"#, "null", "",
    ]
    for b in bad { #expect(decodeValues(Data(b.utf8)) == nil, "accepted: \(b)") }
    #expect(decodeValues(Data(repeating: 0x7B, count: AgentIPC.maxPayloadBytes + 1)) == nil)
}

@Test func oversizedAndMistypedFieldValuesAreRejectedByValidation() throws {
    let t = try TemplateCompiler.compile("{field:a} {multiselect:m|x|y} {checkbox:c} {number:n}")
    let tooLong = String(repeating: "x", count: TemplateLimits.outputLength + 1)
    // One grapheme carrying 50,000 UTF-16 units (S-02): passes a character count, fails the UTF-16 cap.
    let zalgo = "e" + String(repeating: "\u{0301}", count: 50_000)
    #expect(zalgo.count == 1)
    let cases: [[String: TemplateFieldValue]] = [
        ["a": .text(tooLong)], ["a": .text(zalgo)], ["a": .list(["x"])], ["a": .bool(true)],
        ["m": .list(Array(repeating: "x", count: 10_000))], ["m": .list(["z"])], ["m": .text("x")],
        ["c": .text("true")], ["n": .text("1e9")], ["n": .text(zalgo)],
    ]
    for values in cases {
        let errors = TemplateEngine.validateFields(values, for: t)
        #expect(!errors.isEmpty, "accepted \(values.keys.sorted())")
        // Evaluation applies the same validation: nothing is produced.
        #expect(throws: TemplateError.self) { try TemplateEngine.evaluate(t, context: TemplateContext(fieldValues: values)) }
    }
}

@Test func unknownFieldNamesNeverReachOutputOrValidation() throws {
    let t = try TemplateCompiler.compile("[{field:a}]")
    let values: [String: TemplateFieldValue] = ["a": .text("ok"), "zz": .text(String(repeating: "x", count: 100_000)),
                                                "{clipboard}": .text("x")]
    #expect(TemplateEngine.validateFields(values, for: t).isEmpty)
    #expect(try TemplateEngine.evaluate(t, context: TemplateContext(fieldValues: values)).text == "[ok]")
}

// MARK: tampered field lists (as received by the app in FormRequest.fields)

@Test func conditionCyclesInTamperedFieldListsTerminate() {
    let fields = [
        TemplateField(name: "a", kind: .text, visibleIf: "{value:b}"),
        TemplateField(name: "b", kind: .text, visibleIf: "{value:c}", requiredIf: "{value:a}"),
        TemplateField(name: "c", kind: .text, visibleIf: "{not:{value:a}}"),
        TemplateField(name: "self", kind: .text, required: true, visibleIf: "{empty:{value:self}}"),
    ]
    let values: [String: TemplateFieldValue] = ["a": .text("1"), "b": .text("1"), "c": .text("1")]
    let t = elapsed {
        _ = TemplateEngine.visibleFields(fields, values: values)
        _ = TemplateEngine.validateFields(values, for: fields)
        _ = TemplateEngine.validateFields([:], for: fields)
    }
    #expect(t < 1)
}

@Test func sideEffectFunctionsInTamperedConditionsNeverRun() {
    // The pure condition context has no clipboard, counters or snippets, and condition mode rejects the calls.
    for condition in ["{clipboard}", "{clipboard:x}", "{counter:n}", "{snippet:/x}", "{var:secret|x}", "{uuid}", "{random:a|b}",
                      "{date}", "{each:a\nb|{item}}", "{field:z}", "{if:{clipboard}|1|1}", "{and:1|{counter:n}}", "{cursor}"] {
        let fields = [TemplateField(name: "a", kind: .text, required: true, visibleIf: condition)]
        #expect(TemplateEngine.visibleFields(fields, values: [:]).isEmpty, "\(condition) made the field visible")
        #expect(TemplateEngine.validateFields([:], for: fields).isEmpty)
    }
}

@Test func unparseableConditionSourcesAreFalse() {
    for condition in ["{", "}", "{value:", "{nope}", String(repeating: "{not:", count: 40) + "1" + String(repeating: "}", count: 40),
                      String(repeating: "x", count: TemplateLimits.sourceLength + 1), "{value:a|b|c}", "{value:a}",
                      "{not}", "{eq:x}", "{if:1}", "{sub:1}", "{empty}", "{round}"] { // too few arguments: false, not a crash
        let fields = [TemplateField(name: "a", kind: .text, visibleIf: condition)]
        #expect(TemplateEngine.visibleFields(fields, values: [:]).isEmpty)
    }
}

@Test func tenThousandChainedConditionsStayBoundedAndDoNotOverflowTheStack() {
    // f0 depends on f1 … on f9999: a compiled template can't be like this (chain depth limit), a tampered list can.
    let n = 10_000
    let fields = (0..<n).map { i in
        TemplateField(name: "f\(i)", kind: .text, required: true, visibleIf: i + 1 < n ? "{empty:{value:f\(i + 1)}}" : nil)
    }
    let t = elapsed {
        _ = TemplateEngine.visibleFields(fields, values: [:])
        _ = TemplateEngine.validateFields([:], for: fields)
    }
    #expect(t < 5) // reaching here proves no stack overflow; the bound only catches a pathological blowup
}

@Test func expensiveConditionsShareOneBudget() {
    // Each condition alone stays under the expression limit; together they must not multiply it by the field count.
    let heavy = "{and:" + Array(repeating: "{contains:{upper:{value:big}}|ZZZ}", count: 90).joined(separator: "|") + "}"
    let fields = [TemplateField(name: "big", kind: .text)] + (0..<10_000).map { TemplateField(name: "f\($0)", kind: .text, visibleIf: heavy) }
    let values: [String: TemplateFieldValue] = ["big": .text(String(repeating: "zzz ", count: 5_000))]
    let t = elapsed { _ = TemplateEngine.validateFields(values, for: fields) }
    #expect(t < 10) // coarse: without the shared budget this is minutes of CPU
    // Load-independent proof of the shared budget: every condition is true and costs 271 of the
    // TemplateLimits.evaluatedExpressions steps, so only about 36 fields pass before it runs out (per-condition: 10,001).
    let visible = TemplateEngine.visibleFields(fields, values: values).count
    #expect(visible > 1)   // conditions really evaluate
    #expect(visible < 100)
}

@Test func oversizedValuesAreIgnoredByConditions() {
    // A value over the cap counts as empty in conditions (and is reported by validation where the field is visible).
    let fields = [TemplateField(name: "big", kind: .text), TemplateField(name: "x", kind: .text, visibleIf: "{value:big}")]
    let values: [String: TemplateFieldValue] = ["big": .text(String(repeating: "y", count: TemplateLimits.outputUTF16 + 1))]
    #expect(TemplateEngine.visibleFields(fields, values: values).map(\.name) == ["big"])
    #expect(TemplateEngine.validateFields(values, for: fields)["big"] != nil)
}

// MARK: helpers

/// Deterministic PRNG (SplitMix64), so failures reproduce.
struct SplitMix: RandomNumberGenerator {
    var state: UInt64
    init(seed: UInt64) { state = seed }
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}
