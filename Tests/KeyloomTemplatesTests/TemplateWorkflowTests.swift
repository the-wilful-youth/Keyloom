import Foundation
import Testing
import KeyloomCore
@testable import KeyloomTemplates

// Phase 5: forms, conditionals, calculations, iteration, examples (docs/user-guide/templates.md, docs/user-guide/workflows.md).

private let fixedNow = Date(timeIntervalSince1970: 1_769_854_500) // 2026-01-31 10:15:00 UTC

private func context(_ values: [String: TemplateFieldValue] = [:], _ change: (inout TemplateContext) -> Void = { _ in }) -> TemplateContext {
    var c = TemplateContext(now: fixedNow, locale: Locale(identifier: "en_US_POSIX"), timeZone: TimeZone(identifier: "UTC")!,
                            randomIndex: { _ in 0 }, uuid: { UUID(uuidString: "00000000-0000-4000-8000-000000000001")! },
                            fieldValues: values)
    change(&c)
    return c
}

private func run(_ source: String, _ values: [String: TemplateFieldValue] = [:], preview: Bool = false) throws -> String {
    try TemplateEngine.evaluate(try TemplateCompiler.compile(source), context: context(values),
                                missingFields: preview ? .placeholder : .fail).text
}

private func evalError(_ source: String, _ values: [String: TemplateFieldValue] = [:]) -> String? {
    do { _ = try run(source, values); return nil } catch let e as TemplateError { return e.message } catch { return "\(error)" }
}

private func compileError(_ source: String) -> String? {
    do { _ = try TemplateCompiler.compile(source); return nil } catch let e as TemplateError { return e.message } catch { return "\(error)" }
}

private func t(_ s: String) -> TemplateFieldValue { .text(s) }

// MARK: field grammar

@Test func fieldKindsAttributesAndOrder() throws {
    let tpl = try TemplateCompiler.compile("""
    {field:name|Guest|label=Your name|placeholder=Jane|help=As on your ID}{textarea:message|required}\
    {number:quantity|1}{select:priority|Normal|Urgent|default=Urgent}{radio:department|Sales|Support}\
    {checkbox:followup|default=true}{multiselect:services|Email|Phone|Chat|default=Email|default=Chat}\
    {datefield:appointment|default=2026-02-01}{timefield:meeting|if={value:followup}|requiredif={eq:{value:priority}|Urgent}}\
    {field:name}{value:quantity}
    """)
    #expect(tpl.isInteractive)
    #expect(tpl.fields.map(\.name) == ["name", "message", "quantity", "priority", "department", "followup", "services", "appointment", "meeting"])
    #expect(tpl.fields.map(\.kind) == [.text, .multiline, .number, .select, .radio, .checkbox, .multiselect, .date, .time])
    let name = tpl.fields[0]
    #expect(name == TemplateField(name: "name", kind: .text, label: "Your name", placeholder: "Jane", help: "As on your ID", defaultValue: t("Guest")))
    #expect(tpl.fields[1].required && tpl.fields[2].defaultValue == t("1"))
    #expect(tpl.fields[3].options == ["Normal", "Urgent"] && tpl.fields[3].defaultValue == t("Urgent"))
    #expect(tpl.fields[5].defaultValue == .bool(true))
    #expect(tpl.fields[6].defaultValue == .list(["Email", "Chat"]))
    #expect(tpl.fields[8].visibleIf == "{value:followup}" && tpl.fields[8].requiredIf == "{eq:{value:priority}|Urgent}")
    #expect(try !TemplateCompiler.compile("{date} {var:x|y}").isInteractive)

    // Codable round trip (IPC payloads).
    let data = try JSONEncoder().encode(tpl.fields)
    #expect(try JSONDecoder().decode([TemplateField].self, from: data) == tpl.fields)
}

@Test func fieldDefinitionErrors() {
    #expect(compileError("{field:1x}")?.contains("field name") == true)
    #expect(compileError("{field:a|lable=Name}")?.contains("unknown field attribute") == true)
    #expect(compileError("{field:a|label=x|label=y}")?.contains("twice") == true)
    #expect(compileError("{field:a|label={var:x}}")?.contains("plain text") == true)
    #expect(compileError("{field:a|x|y}")?.contains("optional default") == true)
    #expect(compileError("{field:a|x|default=y}")?.contains("two default") == true)
    #expect(compileError("{select:a}")?.contains("at least one option") == true)
    #expect(compileError("{select:a|x|x}")?.contains("twice") == true)
    #expect(compileError("{select:a|x|default=y}")?.contains("isn't one of the options") == true)
    #expect(compileError("{number:a|ten}")?.contains("isn't a number") == true)
    #expect(compileError("{datefield:a|default=2026-02-30}")?.contains("YYYY-MM-DD") == true)
    #expect(compileError("{timefield:a|default=24:00}")?.contains("HH:MM") == true)
    #expect(compileError("{checkbox:a|x}")?.contains("no options") == true)
    #expect(compileError("{checkbox:a|default=maybe}")?.contains("true or false") == true)
    #expect(compileError("{field:a|required=yes}")?.contains("no value") == true)
    #expect(compileError("{field:a|if=}")?.contains("needs a condition") == true)
    #expect(compileError("{value:nope}")?.contains("no field named") == true)
    #expect(compileError("{field:a|if={counter:x}}")?.contains("field conditions") == true)
    #expect(compileError("{field:a|if={clipboard}}")?.contains("field conditions") == true)
    #expect(compileError("{item}")?.contains("inside the body of {each}") == true)
    #expect(compileError("{each:{item}|x}")?.contains("inside the body") == true)
    #expect(compileError("{round:1|11}")?.contains("0 to 10") == true)
    #expect(compileError("{if:x}")?.contains("2–3") == true)
}

@Test func repeatedFieldsShareOneValueAndConflictsFail() throws {
    #expect(try run("{field:n} and {field:n|label=Name} = {value:n}", ["n": t("Ann")]) == "Ann and Ann = Ann")
    let tpl = try TemplateCompiler.compile("{field:n}{field:n|label=Name|Guest}")
    #expect(tpl.fields == [TemplateField(name: "n", kind: .text, label: "Name", defaultValue: t("Guest"))])
    #expect(compileError("{field:n}{number:n}")?.contains("different kinds") == true)
    #expect(compileError("{select:p|A|B}{select:p|A|C}")?.contains("different options") == true)
    #expect(compileError("{field:n|label=A}{field:n|label=B}")?.contains("different label") == true)
}

@Test func circularConditionsAreCompileErrors() {
    #expect(compileError("{field:a|if={value:a}}")?.contains("circular field conditions: a → a") == true)
    #expect(compileError("{field:a|if={value:b}}{field:b|requiredif={value:c}}{field:c|if={not:{value:a}}}")?
        .contains("a → b → c → a") == true)
    #expect(compileError("{field:a|if={value:b}}{field:b}{field:c|if={and:{value:a}|{value:b}}}") == nil) // a DAG is fine
}

@Test func conditionSourcesRoundTripEscapes() throws {
    let tpl = try TemplateCompiler.compile(#"{select:s|a\|b|c|default=c}{field:x|if={eq:{value:s}|a\|b}}"#)
    #expect(tpl.fields[1].visibleIf == #"{eq:{value:s}|a\|b}"#)
    #expect(TemplateEngine.visibleFields(tpl, values: ["s": t("a|b")]).map(\.name) == ["s", "x"])
    #expect(TemplateEngine.visibleFields(tpl, values: [:]).map(\.name) == ["s"])
}

// MARK: validation, visibility, preview

@Test func validateFieldsAppliesVisibilityRequirementsAndFormats() throws {
    let tpl = try TemplateCompiler.compile("""
    {field:name|required}{number:qty}{select:p|Low|High}{multiselect:m|A|B}{checkbox:agree|required}\
    {datefield:d}{timefield:tm}{field:why|if={eq:{value:p}|High}|required}{field:extra|requiredif={gt:{value:qty}|10}}
    """)
    let bad: [String: TemplateFieldValue] = ["qty": t("1,5"), "p": t("Mid"), "m": .list(["A", "Z"]), "agree": .bool(false),
                                             "d": t("2026-13-01"), "tm": t("9:30")]
    let errors = TemplateEngine.validateFields(bad, for: tpl)
    #expect(errors["name"] == "a value is required")
    #expect(errors["qty"]?.contains("isn't a number") == true)
    #expect(errors["p"]?.contains("options") == true && errors["m"]?.contains("“Z”") == true)
    #expect(errors["agree"] == "must be checked")
    #expect(errors["d"]?.contains("YYYY-MM-DD") == true && errors["tm"]?.contains("HH:MM") == true)
    #expect(errors["why"] == nil && errors["extra"] == nil) // hidden / not required
    #expect(TemplateEngine.validateFields(["name": .bool(true)], for: tpl)["name"] == "expected text")

    let good: [String: TemplateFieldValue] = ["name": t("A"), "qty": t("12"), "p": t("High"), "m": .list(["B"]),
                                              "agree": .bool(true), "d": t("2028-02-29"), "tm": t("23:59")]
    let e2 = TemplateEngine.validateFields(good, for: tpl)
    #expect(Set(e2.keys) == ["why", "extra"]) // now visible-and-required, and required-if
    #expect(TemplateEngine.validateFields(good.merging(["why": t("x"), "extra": t("y")]) { a, _ in a }, for: tpl).isEmpty)
    #expect(TemplateEngine.visibleFields(tpl, values: good).map(\.name).contains("why"))
    #expect(!TemplateEngine.visibleFields(tpl, values: [:]).map(\.name).contains("why"))
}

@Test func evaluationRequiresValidFieldsAndHidesHiddenOnes() throws {
    #expect(evalError("Hi {field:name|required|label=Name}")?.contains("field “Name”: a value is required") == true)
    #expect(try run("Hi {field:name}!") == "Hi !")                             // optional, no default: empty
    #expect(try run("Hi {field:name|Guest}!") == "Hi Guest!")                  // default
    #expect(try run("Hi {field:name|Guest}!", ["name": t("")]) == "Hi Guest!") // empty falls back to the default
    #expect(try run("{checkbox:c}/{multiselect:m|A|B}") == "no/")
    #expect(try run("{checkbox:c}/{multiselect:m|A|B}", ["c": .bool(true), "m": .list(["A", "B"])]) == "yes/A, B")
    // A hidden field's value is not used even if submitted.
    #expect(try run("{checkbox:c}{field:x|if={value:c}}[{value:x}]", ["x": t("secret")]) == "no[]")
}

@Test func placeholderPreviewRendersMissingValues() throws {
    let src = "Dear {field:prof|label=Professor|required}, {number:days|label=Days} day{if:{neq:{value:days}|1}|s|}: {mul:{value:days}|2} {field:x|Guest}"
    #expect(try run(src, preview: true) == "Dear ‹Professor›, ‹Days› days: ‹Days› Guest")
    #expect(try run(src, ["prof": t("Rao"), "days": t("1")], preview: true) == "Dear Rao, 1 day: 2 Guest")
    #expect(throws: TemplateError.self) { try run(src) } // real evaluation: missing required value
    #expect(try run("{each:{multiselect:m|A}|<{item}>}", preview: true) == "")
    #expect(try run("{gt:{number:n}|1}", preview: true) == "no")
}

// MARK: conditionals

@Test func conditionalsAndCoercion() throws {
    #expect(try run("{if:x|yes|no}{if:|yes|no}{if: |yes|no}{if:x|only}") == "yesnonoonly")
    #expect(try run("{eq:1.0|1}{eq:a|A}{neq:a|b}{eq:{checkbox:c}|no}") == "yesnoyesyes")
    #expect(try run("{gt:10|9}{gte:2|2.0}{lt:-1|0}{lte:3|2}") == "yesyesyesno")
    #expect(evalError("{gt:abc|1}")?.contains("isn't a number") == true)
    #expect(try run("{contains:hello|ell}{contains:{multiselect:m|Email|Phone}|Email}{contains:x|}", ["m": .list(["Email"])]) == "yesyesyes")
    #expect(try run("{contains:{multiselect:m|Email|Phone}|Mail}", ["m": .list(["Email"])]) == "no") // list membership, not substring
    #expect(try run("{startswith:Keyloom|Key}{endswith:Keyloom|loom}{endswith:a|b}") == "yesyesno")
    #expect(try run("{empty:}{empty:  }{empty:x}{empty:{num:0}}") == "yesyesnono")
    #expect(try run("{and:a|b}{and:a|}{or:|b}{or:|}{not:}{not:x}") == "yesnoyesnoyesno")
    #expect(try run("{if:{num:0}|t|f}{if:0|t|f}{if:{checkbox:c}|t|f}") == "ftf") // number 0 false; text "0" true
}

@Test func conditionalsAreLazy() throws {
    var counterCalls = 0, clipboardCalls = 0
    let ctx = context { c in
        c.counter = { _ in counterCalls += 1; return 1 }
        c.clipboard = { clipboardCalls += 1; return "clip" }
    }
    func eval(_ s: String) throws -> String { try TemplateEngine.evaluate(try TemplateCompiler.compile(s), context: ctx).text }
    #expect(try eval("{if:|{counter:a}{clipboard}|else}") == "else")
    #expect(try eval("{if:x|then|{counter:a}{clipboard}}") == "then")
    #expect(try eval("{and:|{counter:a}}{or:x|{clipboard}}") == "noyes")
    #expect(try eval("{each:{multiselect:m|A}|{counter:a}|{clipboard}}") == "")       // zero items: body and separator unused
    #expect(try eval("{if:{eq:a|b}|{snippet:/missing}|ok}") == "ok")                 // an inactive missing snippet doesn't fail
    #expect(counterCalls == 0 && clipboardCalls == 0)
    #expect(try eval("{if:x|{counter:a}}") == "1" && counterCalls == 1)
}

// MARK: calculations

@Test func decimalArithmetic() throws {
    #expect(try run("{add:0.1|0.2}") == "0.3")                   // decimal, not binary floating point
    #expect(try run("{add:1|2|3.5}{sub:1|3}{mul:2|0.5|3}") == "6.5-23")
    #expect(try run("{div:1|8}") == "0.125")
    #expect(try run("{min:3|-1|2}{max:3|-1|2}{num: 42 }") == "-1342")
    #expect(try run("{round:2.675|2}{round:-2.5}{round:2.5|2}{round:10|1}") == "2.68-32.5010.0")
    #expect(try run("{round:{div:10|3}|4}") == "3.3333")
    #expect(try run("{mul:{number:q}|{number:p}}", ["q": t("3"), "p": t("19.99")]) == "59.97")
    #expect(evalError("{div:1|0}")?.contains("division by zero") == true)
    #expect(evalError("{div:1|0.000}")?.contains("division by zero") == true)
    #expect(evalError("{add:1|1,000}")?.contains("“1,000” isn't a number") == true)
    #expect(evalError("{num:}")?.contains("isn't a number") == true)
    #expect(evalError("{add:{checkbox:c}|1}")?.contains("“no” isn't a number") == true)
    #expect(evalError("{mul:1e5|2}")?.contains("isn't a number") == true)  // no exponent notation
    let huge = String(repeating: "9", count: 38)
    #expect(evalError("{mul:\(huge)|\(huge)|\(huge)|\(huge)|\(huge)}")?.contains("out of range") == true)
}

// MARK: iteration

@Test func eachIteratesListsAndLinesWithinBounds() throws {
    #expect(try run("{each:{multiselect:s|Email|Phone|Chat}|- {item}|\n}", ["s": .list(["Email", "Chat"])]) == "- Email\n- Chat")
    #expect(try run("{each:{textarea:t}|[{upper:{item}}]}", ["t": t("a\n\n  \nb\r\nc")]) == "[A][B][C]")
    #expect(try run("{each:{multiselect:s|A|B}|{each:{multiselect:s|A|B}|{item}}/}", ["s": .list(["A", "B"])]) == "AB/AB/")
    #expect(evalError("{each:{num:3}|x}")?.contains("needs a list") == true)
    let options = (1...100).map { "o\($0)" }
    let src = "{each:{multiselect:s|" + options.joined(separator: "|") + "}|{item},}"
    #expect(try run(src, ["s": .list(options)]).count == options.map { $0.count + 1 }.reduce(0, +))
    let lines = (1...101).map(String.init).joined(separator: "\n")
    #expect(evalError("{each:{textarea:t}|x}", ["t": t(lines)])?.contains("limit is 100") == true)
    // Nested iteration is bounded by the expression limit.
    let hundred = (1...100).map(String.init).joined(separator: "\n")
    #expect(evalError("{each:{textarea:t}|{each:{value:t}|{each:{value:t}|{item}}}}", ["t": t(hundred)]) != nil)
}

// MARK: examples

@Test func examplesCompileAndEvaluate() throws {
    #expect(TemplateExamples.all.count >= 6)
    #expect(Set(TemplateExamples.all.map(\.shortcut)).count == TemplateExamples.all.count)
    let samples: [String: [String: TemplateFieldValue]] = [
        ";reply": ["name": t("Priya"), "topic": t("the March invoice"), "attached": .bool(true)],
        ";extension": ["professor": t("Prof. Rao"), "student": t("Anurag"), "course": t("CS 301"), "assignment": t("Lab 4"),
                       "due": t("2026-02-10"), "reason": t("Other"), "details": t("a hackathon"), "days": t("2"), "evidence": .bool(true)],
        ";support": ["customer": t("Sam"), "ticket": t("4821"), "status": t("Investigating"), "hours": t("12")],
        ";notes": ["title": t("Sprint review"), "date": t("2026-02-02"), "attendees": t("Asha\nBen"), "topics": .list(["Budget"]),
                   "actions": t("Send recap\nBook room"), "followup": .bool(true), "next": t("2026-02-09")],
        ";bug": ["summary": t("Crash on save"), "severity": t("Critical"), "platforms": .list(["macOS"]), "steps": t("Open\nSave")],
        ";line": ["item": t("Consulting"), "qty": t("3"), "price": t("19.99"), "tax": .bool(true)],
    ]
    for example in TemplateExamples.all {
        #expect(SnippetRules.shortcutProblem(example.shortcut) == nil, "\(example.title)")
        let tpl = try TemplateCompiler.compile(example.source)
        #expect(tpl.isInteractive, "\(example.title)")
        let values = try #require(samples[example.shortcut], "\(example.title) has no sample")
        #expect(TemplateEngine.validateFields(values, for: tpl).isEmpty, "\(example.title)")
        let out = try TemplateEngine.evaluate(tpl, context: context(values)).text
        #expect(!out.contains("{") && !out.contains("‹"), "\(example.title): \(out)")
        _ = try TemplateEngine.evaluate(tpl, context: context(), missingFields: .placeholder) // preview with no input
    }
    func out(_ shortcut: String) throws -> String {
        let ex = try #require(TemplateExamples.all.first { $0.shortcut == shortcut })
        return try TemplateEngine.evaluate(try TemplateCompiler.compile(ex.source), context: context(samples[shortcut]!)).text
    }
    #expect(try out(";line") == "Consulting: 3 × 19.99 = 59.97 + 18% tax = 70.76")
    #expect(try out(";extension").contains("The reason is: Other (a hackathon). I would be grateful for 2 more days, and I can provide"))
    #expect(try out(";support").contains("update you within 12 hours."))
    #expect(try out(";notes").contains("- Asha\n- Ben") && out(";notes").contains("Next meeting: 2026-02-09"))
    #expect(try out(";bug").contains("1. Open\n1. Save") && out(";bug").contains("**Escalation:**"))
}

// MARK: fuzz

/// Deterministic SplitMix64, so failures reproduce.
private struct SeededGenerator: RandomNumberGenerator {
    var state: UInt64
    mutating func next() -> UInt64 {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        return z ^ (z >> 31)
    }
}

@Test func fuzzCompileAndEvaluateNeverCrashesOrHangs() throws {
    var rng = SeededGenerator(state: 0x5EED_2026)
    let names = ["if", "eq", "neq", "gt", "lt", "contains", "empty", "and", "or", "not", "add", "sub", "mul", "div", "round",
                 "min", "max", "num", "each", "item", "value", "field", "number", "select", "checkbox", "multiselect", "textarea",
                 "upper", "trim", "random", "var", "clipboard", "counter", "date", "cursor", "snippet"]
    let atoms = ["a", "b", "0", "1", "2.5", "-3", "x", " ", "\n", "\\", "\\|", "\\{", "|", ":", "}", "{", "=", "label=L",
                 "required", "if=", "default=1", "é", "👩🏽‍💻", "1e9", "99999999999999999999"]
    func gen(_ depth: Int) -> String {
        var s = ""
        for _ in 0..<Int.random(in: 1...4, using: &rng) {
            if depth < 6, Int.random(in: 0..<3, using: &rng) == 0 {
                let name = names.randomElement(using: &rng)!
                let args = (0..<Int.random(in: 0...3, using: &rng)).map { i in
                    i == 0 && ["value", "field", "number", "select", "checkbox", "multiselect", "textarea"].contains(name)
                        ? ["a", "b"].randomElement(using: &rng)! : gen(depth + 1)
                }
                s += "{" + name + (args.isEmpty ? "" : ":" + args.joined(separator: "|")) + "}"
            } else {
                s += atoms.randomElement(using: &rng)!
            }
        }
        return s
    }
    let seeds = TemplateExamples.all.map(\.source)
    let values: [String: TemplateFieldValue] = ["a": t("1\n2"), "b": .list(["x", "y"])]
    let ctx = context(values) { c in
        c.counter = { _ in 7 }
        c.clipboard = { "clip" }
        c.variables = ["a": "v"]
    }
    let start = Date()
    var compiled = 0
    for i in 0..<2_000 {
        var source: String
        if i % 4 == 0, var chars = Optional(Array(seeds[i / 4 % seeds.count])) {
            // Mutate an example: delete, duplicate or insert syntax characters.
            for _ in 0..<Int.random(in: 1...5, using: &rng) where !chars.isEmpty {
                let at = Int.random(in: 0..<chars.count, using: &rng)
                switch Int.random(in: 0..<3, using: &rng) {
                case 0: chars.remove(at: at)
                case 1: chars.insert(chars[at], at: at)
                default: chars.insert(["{", "}", "|", "\\", ":"].randomElement(using: &rng)!, at: at)
                }
            }
            source = String(chars)
        } else {
            source = gen(0)
        }
        guard let tpl = try? TemplateCompiler.compile(source) else { continue }
        compiled += 1
        for mode in [TemplateEngine.MissingFieldBehavior.fail, .placeholder] {
            do { _ = try TemplateEngine.evaluate(tpl, context: ctx, missingFields: mode) } catch is TemplateError {}
        }
        _ = TemplateEngine.visibleFields(tpl, values: values)
        _ = TemplateEngine.validateFields(values, for: tpl)
        _ = TemplateSyntax.spans(source)
    }
    #expect(compiled > 200) // the generator must reach evaluation, not only syntax errors
    #expect(Date().timeIntervalSince(start) < 10)
}

// MARK: untrusted field lists (IPC)

@Test func fieldListsFromOutsideAreHandledSafely() {
    // A tampered list with a cycle, a side-effect function and garbage must not hang or crash.
    let fields = [
        TemplateField(name: "a", kind: .text, visibleIf: "{value:b}"),
        TemplateField(name: "b", kind: .text, visibleIf: "{value:a}"),
        TemplateField(name: "c", kind: .text, visibleIf: "{counter:x}"),
        TemplateField(name: "d", kind: .text, requiredIf: "{unclosed"),
    ]
    let visible = TemplateEngine.visibleFields(fields, values: ["a": t("1"), "b": t("1")])
    #expect(!visible.map(\.name).contains("c"))
    #expect(TemplateEngine.validateFields([:], for: fields)["d"] == nil)
}

// MARK: S-02: UTF-16 caps beside grapheme-cluster limits

@Test func combiningMarkHeavyTextHitsUTF16Caps() throws {
    // One grapheme cluster: "a" plus 5,000 combining acute accents (5,001 UTF-16 units).
    let heavy = "a" + String(repeating: "\u{0301}", count: 5_000)
    #expect(heavy.count == 1)
    #expect(compileError(String(repeating: heavy, count: 9))?.contains("longer") == true)  // 9 characters, 45,009 units
    #expect(compileError(String(repeating: heavy, count: 7)) == nil)
    func evalWith(_ source: String, _ change: (inout TemplateContext) -> Void) -> String? {
        do { _ = try TemplateEngine.evaluate(try TemplateCompiler.compile(source), context: context([:], change)); return nil }
        catch let e as TemplateError { return e.message } catch { return "\(error)" }
    }
    let big = String(repeating: heavy, count: 9)
    #expect(evalWith("{clipboard}") { $0.clipboard = { big } }?.contains("clipboard") == true)
    #expect(evalWith("{var:v}") { $0.variables = ["v": big] }?.contains("variable") == true)
    let half = String(repeating: heavy, count: 5)                                         // 25,005 units each: fine alone
    #expect(evalWith("{var:v}") { $0.variables = ["v": half] } == nil)
    #expect(evalWith("{var:v}{var:v}") { $0.variables = ["v": half] }?.contains("longer than") == true) // output cap
    #expect(evalWith("{each:{multiselect:m|A|B}|{var:v}}") { $0.variables = ["v": half]; $0.fieldValues = ["m": .list(["A", "B"])] }?
        .contains("longer than") == true)
    let tpl = try TemplateCompiler.compile("{field:f}")
    #expect(TemplateEngine.validateFields(["f": .text(big)], for: tpl)["f"] == "the value is too long")
    #expect(throws: TemplateError.self) { try TemplateEngine.evaluate(tpl, context: context(["f": .text(big)])) }
}
