// Phase 10 (Agent S): resource limits under adversarial input, and a deterministic fuzzer.
// Default runs are short; `KEYLOOM_FUZZ=100000 swift test --filter fuzzTemplates` runs the full campaign
// (`KEYLOOM_FUZZ_SEED=<n>` changes the seed). Each case: compile, then (if it compiles) evaluate in fail and preview
// modes and resolve its form; asserts no crash, no hang and that every output respects the caps.
import Foundation
import Testing
@testable import KeyloomTemplates

private func ctx(_ change: (inout TemplateContext) -> Void = { _ in }) -> TemplateContext {
    var c = TemplateContext(now: Date(timeIntervalSince1970: 1_800_000_000), locale: Locale(identifier: "en_US_POSIX"),
                            timeZone: TimeZone(identifier: "UTC")!, randomIndex: { _ in 0 })
    change(&c)
    return c
}

private func message(_ body: () throws -> Any) -> String? {
    do { _ = try body(); return nil } catch let e as TemplateError { return e.message } catch { return "\(error)" }
}

private func seconds(_ body: () -> Void) -> Double {
    let s = DispatchTime.now().uptimeNanoseconds
    body()
    return Double(DispatchTime.now().uptimeNanoseconds - s) / 1e9
}

private func withinCaps(_ s: String) -> Bool { s.count <= TemplateLimits.outputLength && s.utf16.count <= TemplateLimits.outputUTF16 }

// MARK: every limit, at and over the edge

@Test func sourceLimitsCountCharactersAndUTF16() {
    #expect(message { try TemplateCompiler.compile(String(repeating: "a", count: TemplateLimits.sourceLength)) } == nil)
    #expect(message { try TemplateCompiler.compile(String(repeating: "a", count: TemplateLimits.sourceLength + 1)) }?.contains("longer") == true)
    let zalgo = "e" + String(repeating: "\u{0301}", count: TemplateLimits.sourceUTF16) // 1 character, 40,001 UTF-16 units
    #expect(message { try TemplateCompiler.compile(zalgo) }?.contains("longer") == true)
}

@Test func outputLimitsCountCharactersAndUTF16() throws {
    let big = String(repeating: "x", count: 15_000)
    #expect(message { try TemplateEngine.evaluate(try TemplateCompiler.compile("{var:a}{var:a}"), context: ctx { $0.variables = ["a": big] }) }?
        .contains("longer") == true)
    let marks = "e" + String(repeating: "\u{0301}", count: 25_000) // 1 character, 25,001 units
    #expect(message { try TemplateEngine.evaluate(try TemplateCompiler.compile("{var:a}{var:a}"), context: ctx { $0.variables = ["a": marks] }) }?
        .contains("longer") == true)
    #expect(message { try TemplateEngine.evaluate(try TemplateCompiler.compile("{clipboard}"),
                                                  context: ctx { $0.clipboard = { marks + marks } }) }?.contains("clipboard") == true)
    let field = try TemplateCompiler.compile("{field:a}")
    #expect(!TemplateEngine.validateFields(["a": .text(marks + marks)], for: field).isEmpty)
}

@Test func structuralLimits() throws {
    #expect(message { try TemplateCompiler.compile("{random:" + Array(repeating: "a", count: TemplateLimits.randomChoices + 1).joined(separator: "|") + "}") } != nil)
    #expect(message { try TemplateCompiler.compile("{random:" + Array(repeating: "a", count: TemplateLimits.randomChoices).joined(separator: "|") + "}") } == nil)
    let options = (0...TemplateLimits.fieldOptions).map { "o\($0)" }
    #expect(message { try TemplateCompiler.compile("{select:s|" + options.joined(separator: "|") + "}") } != nil)
    #expect(message { try TemplateCompiler.compile("{select:s|" + options.dropLast().joined(separator: "|") + "}") } == nil)
    let items = (0...TemplateLimits.eachItems).map(String.init).joined(separator: "\n")
    #expect(message { try TemplateEngine.evaluate(try TemplateCompiler.compile("{each:{var:l}|{item}}"),
                                                  context: ctx { $0.variables = ["l": items] }) }?.contains("limit") == true)
    // Chained field conditions (new in Phase 10): a → b → … deeper than the limit is a compile error.
    let n = TemplateLimits.fieldConditionDepth + 1
    let chain = (0..<n).map { i in i + 1 < n ? "{field:f\(i)|if={value:f\(i + 1)}}" : "{field:f\(i)}" }.joined()
    #expect(message { try TemplateCompiler.compile(chain) }?.contains("chained") == true)
    let okChain = (0..<(n - 1)).map { i in i + 2 < n ? "{field:f\(i)|if={value:f\(i + 1)}}" : "{field:f\(i)}" }.joined()
    #expect(message { try TemplateCompiler.compile(okChain) } == nil)
}

@Test func expressionAndTimeLimitsHoldOnRealClock() throws {
    // 100 × 100 nested each = 10,000+ expressions: the expression cap stops it, quickly.
    let items = (0..<100).map(String.init).joined(separator: "\n")
    let t = try TemplateCompiler.compile("{each:{var:l}|{each:{var:l}|{upper:{item}}}}")
    var error: String?
    let s = seconds { error = message { try TemplateEngine.evaluate(t, context: ctx { $0.variables = ["l": items] }) } }
    #expect(error != nil)
    #expect(s < 1)
    // Heaviest per-expression work within the caps: case mapping of a 20,000-character value, many times.
    let heavy = try TemplateCompiler.compile(String(repeating: "{if:{contains:{upper:{var:v}}|Q}|x}", count: 400))
    let s2 = seconds { _ = message { try TemplateEngine.evaluate(heavy, context: ctx { $0.variables = ["v": String(repeating: "ab", count: 10_000)] }) } }
    #expect(s2 < Double(TemplateLimits.evaluationSeconds) + 0.75) // the deadline is checked every 32 expressions
}

@Test func snippetDepthLimit() throws {
    var sources: [String: TemplateSnippetSource] = [:]
    for i in 0..<20 { sources["/d\(i)"] = .template(try TemplateCompiler.compile("{snippet:/d\(i + 1)}")) }
    sources["/d20"] = .plain("end")
    let deep = message { try TemplateEngine.evaluate(try TemplateCompiler.compile("{snippet:/d0}"), shortcut: "/top",
                                                     context: ctx { $0.snippet = { sources[$0] } }) }
    #expect(deep?.contains("nested more than \(TemplateLimits.snippetDepth)") == true)
}

// MARK: fuzzer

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
    mutating func chance(_ p: Double) -> Bool { Double(next() % 10_000) / 10_000 < p }
    mutating func pick<T>(_ a: [T]) -> T { a[int(a.count)] }
}

private let validNames = TemplateFunctions.registry.keys.sorted()
private let functionNames = validNames + ["nope", "Upper", "x1"]
private let atoms = ["a", "x", "1", "2.5", "-3", "", " ", "/a", "/b", "/loop", "n", "f", "g", "yyyy-MM-dd", "+1d", "UTC", "required",
                     "label=L", "if={value:f}", "default=1", "o1", "o2", "true", "\n", "é", "\u{0301}", "👩🏽‍💻", "\\{", "\\|", "\\\\"]
private let corpus = [
    "Hi {var:name|there}", "{date:yyyy-MM-dd|+1d|UTC} {time}", "{each:{value:l}|- {item}|\n}{multiselect:l|a|b|c}",
    "{field:f|label=Name|required}{select:s|a|b|if={eq:{value:f}|x}}{value:s}", "{if:{gt:{number:n}|10}|big|small}",
    "{round:{div:{add:1|2}|3}|2}", "{snippet:/a}{clipboard:fallback}{counter:inv|5}{cursor}", "{random:a|b|{upper:c}}",
    "{checkbox:c|label=OK}{if:{value:c}|yes}", "{datefield:d|2026-01-01}{timefield:t}", "{textarea:m}{trim:{lower:{value:m}}}",
]

/// Grammar-aware: mostly well-formed calls with random names, arities and nesting (sometimes past the limits).
/// `budget` bounds the number of nodes, so wide calls can't explode exponentially.
private func generate(_ r: inout Rng) -> String {
    var budget = 300
    return generate(&r, depth: 0, budget: &budget)
}

private func generate(_ r: inout Rng, depth: Int, budget: inout Int) -> String {
    var out = ""
    for _ in 0..<(1 + r.int(4)) {
        budget -= 1
        if budget <= 0 || depth > 20 || r.chance(0.35) { out += r.pick(atoms); continue }
        let name = r.chance(0.05) ? r.pick(functionNames) : r.pick(validNames)
        let spec = TemplateFunctions.registry[name]
        let arity: Int
        if let spec, !r.chance(0.05) { arity = spec.minArguments + r.int(min(spec.maxArguments - spec.minArguments, 3) + 1) }
        else { arity = r.chance(0.5) ? r.int(130) : r.int(4) }
        if arity == 0 { out += "{\(name)}"; continue }
        var args: [String] = []
        for i in 0..<arity {
            let literal = spec?.literalArguments.contains(i) == true && !r.chance(0.05)
            if literal { args.append(r.pick(i == 0 ? (name == "snippet" ? ["/a", "/b", "/loop", "/zz"] : ["a", "n", "f", "g", "l"]) : ["", "2", "yyyy", "+1d", "label=L", "x"])) }
            else { args.append(r.chance(0.5) || budget <= 0 ? r.pick(atoms) : generate(&r, depth: depth + 1, budget: &budget)) }
        }
        out += "{\(name):" + args.joined(separator: "|") + "}"
    }
    return out
}

private func mutate(_ s: String, _ r: inout Rng) -> String {
    var chars = Array(s)
    for _ in 0..<(1 + r.int(6)) {
        let i = r.int(chars.count + 1)
        switch r.int(7) {
        case 0: chars.insert(r.pick(Array("{}|\\:=\n")), at: i)
        case 1: if i < chars.count { chars.remove(at: i) }
        case 2: if i < chars.count { chars[i] = r.pick(Array("{}|\\:x0é")) }
        case 3: chars.insert(contentsOf: Array(r.pick(corpus)), at: i)
        case 4: let j = min(chars.count, i + r.int(40)); chars.insert(contentsOf: chars[i..<j], at: i) // duplicate a slice
        case 5: chars.insert(contentsOf: Array(String(repeating: "\u{0301}", count: r.int(2_000))), at: i) // S-02 bloat
        default: chars.insert(contentsOf: Array(String(repeating: "{upper:", count: r.int(24))), at: i)
        }
    }
    return String(chars)
}

private func randomValue(_ field: TemplateField, _ r: inout Rng) -> TemplateFieldValue {
    switch r.int(6) {
    case 0: return .text(r.pick(atoms))
    case 1: return .list((0..<r.int(5)).map { _ in field.options.isEmpty ? r.pick(atoms) : r.pick(field.options) })
    case 2: return .bool(r.chance(0.5))
    case 3: return .text(field.options.isEmpty ? String(r.int(1_000)) : r.pick(field.options))
    case 4: return .text(String(repeating: "y", count: r.chance(0.5) ? 20_001 : 300))
    default: return .text("2026-0\(1 + r.int(9))-1\(r.int(10))")
    }
}

@Test func fuzzTemplates() throws {
    let env = ProcessInfo.processInfo.environment
    let total = Int(env["KEYLOOM_FUZZ"] ?? "") ?? 1_000
    let seed = UInt64(env["KEYLOOM_FUZZ_SEED"] ?? "") ?? 0x4B45_594C_4F4F_4D00
    var r = Rng(state: seed)
    var sources: [String: TemplateSnippetSource] = ["/b": .plain(String(repeating: "b", count: 5_000))]
    sources["/a"] = .template(try TemplateCompiler.compile("{snippet:/b}{snippet:/b}{snippet:/b}{snippet:/b}{snippet:/b}"))
    sources["/loop"] = .template(try TemplateCompiler.compile("x{snippet:/loop}"))
    var compiled = 0, compileErrors = 0, evaluated = 0, evalErrors = 0, interactive = 0, slowest = 0.0
    let start = DispatchTime.now().uptimeNanoseconds
    for n in 0..<total {
        let source = r.chance(0.6) ? generate(&r) : mutate(r.chance(0.3) ? generate(&r) : r.pick(corpus), &r)
        let caseStart = DispatchTime.now().uptimeNanoseconds
        guard let t = try? TemplateCompiler.compile(source) else {
            compileErrors += 1
            continue
        }
        compiled += 1
        #expect(source.count <= TemplateLimits.sourceLength && source.utf16.count <= TemplateLimits.sourceUTF16)
        #expect(t.fields.allSatisfy { $0.options.count <= TemplateLimits.fieldOptions })
        var values: [String: TemplateFieldValue] = [:]
        for f in t.fields where r.chance(0.8) { values[f.name] = randomValue(f, &r) }
        if t.isInteractive {
            interactive += 1
            _ = TemplateEngine.visibleFields(t, values: values)
            _ = TemplateEngine.validateFields(values, for: t)
        }
        var counter = 0
        let clip = r.chance(0.1) ? String(repeating: "c", count: 50_000) : "clip"
        let context = ctx {
            $0.variables = ["a": "1", "n": "2", "name": String(repeating: "v", count: r.int(3) == 0 ? 25_000 : 5)]
            $0.clipboard = { clip }
            $0.snippet = { sources[$0] }
            $0.counter = { _ in counter += 1; return counter }
            $0.fieldValues = values
            $0.randomIndex = { [s = r.next()] in Int(s % UInt64($0)) }
        }
        for mode in [TemplateEngine.MissingFieldBehavior.fail, .placeholder] {
            do {
                let out = try TemplateEngine.evaluate(t, shortcut: "/top", context: context, missingFields: mode)
                evaluated += 1
                #expect(withinCaps(out.text), "case \(n): output over the caps")
                if let c = out.cursorFromEnd { #expect(c >= 0 && c <= out.text.count) }
            } catch is TemplateError {
                evalErrors += 1
            }
        }
        let elapsed = Double(DispatchTime.now().uptimeNanoseconds - caseStart) / 1e9
        slowest = max(slowest, elapsed)
        #expect(elapsed < 2, "case \(n) took \(elapsed) s: \(source.prefix(200))")
    }
    let duration = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e9
    print("fuzzTemplates: seed \(seed), \(total) cases, \(compiled) compiled (\(interactive) with forms), \(compileErrors) rejected at compile, "
          + "\(evaluated) evaluations ok, \(evalErrors) evaluation errors, slowest case \(String(format: "%.3f", slowest)) s, "
          + "total \(String(format: "%.1f", duration)) s")
    #expect(compiled > 0 && compileErrors > 0)
}
