import Foundation
import KeyloomCore

/// Parsing plus semantic validation against the built-in function registry. Everything that can be checked without
/// evaluation (arity, literal-only arguments, names, offsets, time zones, cursor placement) fails here, at save time.
public enum TemplateCompiler {
    public static func compile(_ source: String) throws -> CompiledTemplate {
        let nodes = try TemplateParser.parse(source)
        var info = Info()
        try validate(nodes, Scope(), info: &info)
        if info.cursors > 1 { throw TemplateError("{cursor} can be used only once", at: info.secondCursor) }
        for (name, position) in info.valueReferences where info.fieldIndex[name] == nil {
            throw TemplateError("there is no field named “\(name)”; define it with {field:\(name)} or another field function", at: position)
        }
        try checkConditionCycles(info)
        return CompiledTemplate(source: source, nodes: nodes, snippetReferences: info.references,
                                usesClipboard: info.clipboard, usesCounters: info.counters, hasCursor: info.cursors == 1,
                                fields: info.fields, notes: info.notes)
    }

    struct Info {
        var references: Set<String> = []
        var clipboard = false, counters = false
        var cursors = 0
        var secondCursor: Int?
        var fields: [TemplateField] = []
        var notes: [String] = []
        var fieldIndex: [String: Int] = [:]
        var fieldPositions: [String: Int] = [:]
        var valueReferences: [(String, Int)] = []
        /// Field → fields its `if=` / `requiredif=` conditions read.
        var dependencies: [String: Set<String>] = [:]
    }

    struct Scope {
        var inArgument = false
        /// Inside the body of `{each}`, where `{item}` is defined.
        var inEach = false
        /// Inside the `if=` / `requiredif=` condition of this field.
        var conditionOf: String?
    }

    private static func validate(_ nodes: [TemplateNode], _ scope: Scope, info: inout Info) throws {
        for node in nodes {
            guard case .call(let call) = node else { continue }
            guard let spec = TemplateFunctions.registry[call.name] else {
                throw TemplateError("unknown function “\(call.name)”", at: call.position)
            }
            if scope.conditionOf != nil, !TemplateFunctions.conditionFunctions.contains(call.name) {
                throw TemplateError("field conditions can use only {value}, comparisons, logic, calculations, trim, lower and upper, not {\(call.name)}", at: call.position)
            }
            let n = call.arguments.count
            guard n >= spec.minArguments, n <= spec.maxArguments else {
                throw TemplateError("{\(call.name)} \(spec.arityDescription)", at: call.position)
            }
            for index in spec.literalArguments where index < n && call.literal(index) == nil {
                throw TemplateError("argument \(index + 1) of {\(call.name)} must be plain text, not an expression", at: call.position)
            }
            switch call.name {
            case "cursor":
                if scope.inArgument { throw TemplateError("{cursor} can't be inside another function", at: call.position) }
                info.cursors += 1
                if info.cursors == 2 { info.secondCursor = call.position }
            case "item":
                if !scope.inEach { throw TemplateError("{item} can be used only inside the body of {each}", at: call.position) }
            case "value":
                let name = call.literal(0) ?? ""
                info.valueReferences.append((name, call.position))
                if let owner = scope.conditionOf { info.dependencies[owner, default: []].insert(name) }
            default: break
            }
            do { try spec.check(call, &info) } catch let e as TemplateError where e.position == nil {
                throw TemplateError(e.message, at: call.position)
            }
            if let kind = TemplateFields.kinds[call.name] {
                try defineField(call, kind: kind, info: &info)
                continue
            }
            for (i, argument) in call.arguments.enumerated() {
                var inner = scope
                inner.inArgument = true
                if (call.name == "each" || call.name == "repeat") && i == 1 { inner.inEach = true }
                try validate(argument, inner, info: &info)
            }
        }
    }

    private static func defineField(_ call: TemplateCall, kind: TemplateField.Kind, info: inout Info) throws {
        do {
            let def = try TemplateFields.definition(call, kind: kind)
            let name = def.field.name
            for condition in [def.visibleIf, def.requiredIf].compactMap({ $0 }) {
                try validate(condition, Scope(inArgument: true, inEach: false, conditionOf: name), info: &info)
            }
            if let i = info.fieldIndex[name] {
                info.fields[i] = try TemplateFields.merge(info.fields[i], def.field)
            } else {
                info.fieldIndex[name] = info.fields.count
                info.fieldPositions[name] = call.position
                info.fields.append(def.field)
            }
        } catch let e as TemplateError where e.position == nil {
            throw TemplateError(e.message, at: call.position)
        }
    }

    /// A field whose visibility or requirement depends (directly or indirectly) on itself can't be resolved.
    private static func checkConditionCycles(_ info: Info) throws {
        var done: Set<String> = []
        func visit(_ name: String, _ path: [String]) throws {
            if done.contains(name) { return }
            guard path.count < TemplateLimits.fieldConditionDepth else {
                throw TemplateError("field conditions are chained more than \(TemplateLimits.fieldConditionDepth) fields deep",
                                    at: info.fieldPositions[path[0]])
            }
            if let start = path.firstIndex(of: name) {
                throw TemplateError("circular field conditions: \((path[start...] + [name]).joined(separator: " → "))",
                                    at: info.fieldPositions[path[start]])
            }
            for next in (info.dependencies[name] ?? []).sorted() { try visit(next, path + [name]) }
            done.insert(name)
        }
        for field in info.fields { try visit(field.name, []) }
    }
}

/// The built-in functions. Adding one = one registry entry plus an evaluation case; unknown names are rejected.
enum TemplateFunctions {
    struct Spec: Sendable {
        let minArguments: Int
        let maxArguments: Int
        let literalArguments: [Int]
        let check: @Sendable (TemplateCall, inout TemplateCompiler.Info) throws -> Void

        var arityDescription: String {
            if maxArguments == 0 { return "takes no arguments" }
            if minArguments == maxArguments { return "takes exactly \(minArguments) argument\(minArguments == 1 ? "" : "s")" }
            return "takes \(minArguments)–\(maxArguments) arguments"
        }
    }

    static let none: @Sendable (TemplateCall, inout TemplateCompiler.Info) throws -> Void = { _, _ in }

    /// Pure functions allowed inside field conditions (`if=`, `requiredif=`).
    static let conditionFunctions: Set<String> = [
        "value", "if", "eq", "neq", "gt", "gte", "lt", "lte", "contains", "startswith", "endswith", "empty", "and", "or", "not",
        "add", "sub", "mul", "div", "round", "min", "max", "num", "trim", "lower", "upper",
    ]

    private static func spec(_ min: Int, _ max: Int, literal: [Int] = [], check: @escaping @Sendable (TemplateCall, inout TemplateCompiler.Info) throws -> Void = none) -> Spec {
        Spec(minArguments: min, maxArguments: max, literalArguments: literal, check: check)
    }

    private static let many = 100
    private static let fieldSpec = spec(1, 1 + TemplateLimits.fieldOptions + 20, literal: [0]) // attributes are checked by TemplateFields

    static let registry: [String: Spec] = [
        "date": Spec(minArguments: 0, maxArguments: 3, literalArguments: [0, 1, 2], check: checkDate),
        "time": Spec(minArguments: 0, maxArguments: 3, literalArguments: [0, 1, 2], check: checkDate),
        "clipboard": Spec(minArguments: 0, maxArguments: 1, literalArguments: [], check: { _, info in info.clipboard = true }),
        "cursor": Spec(minArguments: 0, maxArguments: 0, literalArguments: [], check: none),
        "var": Spec(minArguments: 1, maxArguments: 2, literalArguments: [0], check: { call, _ in
            guard TemplateNames.isValid(call.literal(0) ?? "") else { throw TemplateError("“\(call.literal(0) ?? "")” isn't a valid variable name") }
        }),
        "uuid": Spec(minArguments: 0, maxArguments: 0, literalArguments: [], check: none),
        "random": Spec(minArguments: 1, maxArguments: TemplateLimits.randomChoices, literalArguments: [], check: none),
        "upper": Spec(minArguments: 1, maxArguments: 1, literalArguments: [], check: none),
        "lower": Spec(minArguments: 1, maxArguments: 1, literalArguments: [], check: none),
        "title": Spec(minArguments: 1, maxArguments: 1, literalArguments: [], check: none),
        "trim": Spec(minArguments: 1, maxArguments: 1, literalArguments: [], check: none),
        "snippet": Spec(minArguments: 1, maxArguments: 1, literalArguments: [0], check: { call, info in
            let shortcut = call.literal(0) ?? ""
            if let problem = SnippetRules.shortcutProblem(shortcut) { throw TemplateError("{snippet:\(shortcut)}: \(problem)") }
            info.references.insert(shortcut)
        }),
        "counter": Spec(minArguments: 1, maxArguments: 2, literalArguments: [0, 1], check: { call, info in
            guard TemplateNames.isValid(call.literal(0) ?? "") else { throw TemplateError("“\(call.literal(0) ?? "")” isn't a valid counter name") }
            if let width = call.literal(1), !width.isEmpty {
                guard let w = Int(width), (1...TemplateLimits.counterWidth).contains(w) else {
                    throw TemplateError("counter width must be a number from 1 to \(TemplateLimits.counterWidth)")
                }
            }
            info.counters = true
        }),
        "value": spec(1, 1, literal: [0], check: { call, _ in
            guard TemplateNames.isValid(call.literal(0) ?? "") else { throw TemplateError("“\(call.literal(0) ?? "")” isn't a valid field name") }
        }),
        "field": fieldSpec, "textarea": fieldSpec, "number": fieldSpec, "select": fieldSpec, "radio": fieldSpec,
        "checkbox": fieldSpec, "multiselect": fieldSpec, "datefield": fieldSpec, "timefield": fieldSpec,
        // Conditionals
        "if": spec(2, 3),
        "eq": spec(2, 2), "neq": spec(2, 2), "gt": spec(2, 2), "gte": spec(2, 2), "lt": spec(2, 2), "lte": spec(2, 2),
        "contains": spec(2, 2), "startswith": spec(2, 2), "endswith": spec(2, 2), "empty": spec(1, 1),
        "and": spec(1, many), "or": spec(1, many), "not": spec(1, 1),
        // Calculations
        "add": spec(1, many), "mul": spec(1, many), "min": spec(1, many), "max": spec(1, many),
        "sub": spec(2, 2), "div": spec(2, 2), "num": spec(1, 1),
        "round": spec(1, 2, literal: [1], check: { call, _ in
            if let raw = call.literal(1), !raw.isEmpty {
                guard let p = Int(raw), (0...TemplateLimits.roundPlaces).contains(p) else {
                    throw TemplateError("{round} places must be a number from 0 to \(TemplateLimits.roundPlaces)")
                }
            }
        }),
        // Iteration
        "each": spec(2, 3),
        "repeat": spec(2, 3),
        "item": spec(0, 0),
        // Text Blaze parity (docs/development/text-blaze-gap-analysis.md: C1, C2, C4)
        "note": spec(1, 1, literal: [0], check: { call, info in info.notes.append(call.literal(0) ?? "") }),
        "error": spec(1, 1),
        "format": spec(1, 3, literal: [1, 2], check: { call, _ in
            if let raw = call.literal(1), !raw.isEmpty {
                guard let p = Int(raw), (0...TemplateLimits.roundPlaces).contains(p) else {
                    throw TemplateError("{format} places must be a number from 0 to \(TemplateLimits.roundPlaces)")
                }
            }
            if let code = call.literal(2), !code.isEmpty, !Locale.commonISOCurrencyCodes.contains(code.uppercased()) {
                throw TemplateError("“\(code)” isn't a currency code; use e.g. USD, EUR, INR")
            }
        }),
    ]

    static func checkDate(_ call: TemplateCall, _ info: inout TemplateCompiler.Info) throws {
        _ = try DateArguments(call.arguments.indices.map { call.literal($0) ?? "" })
    }
}

/// One step of a date offset: `+7d`, `<M` (start of month), `>w` (end of week), `>mon` (next Monday).
enum DateShift: Equatable {
    case add(Calendar.Component, Int)
    case start(Calendar.Component)
    case end(Calendar.Component)
    /// Weekday 1 (Sunday)…7; `next` is strictly after today, otherwise strictly before.
    case weekday(Int, next: Bool)

    static let weekdays = ["sun", "mon", "tue", "wed", "thu", "fri", "sat"]
}

/// `FORMAT | OFFSET | TIMEZONE` for date/time, with the single-offset shorthand (`{date:+7d}`).
struct DateArguments {
    var format = ""
    var offsets: [DateShift] = []
    var timeZone: TimeZone?

    init(_ raw: [String]) throws {
        var args = raw
        if args.count == 1, let parsed = Self.offsets(args[0]), !parsed.isEmpty { args = ["", args[0]] }
        if args.count > 0 { format = args[0] }
        if args.count > 1, !args[1].isEmpty {
            guard let parsed = Self.offsets(args[1]) else {
                throw TemplateError("“\(args[1])” isn't a date offset; use e.g. +7d, -1M, +1y-2d, +90m, <M (start of month), >w (end of week), >mon (next Monday)")
            }
            offsets = parsed
        }
        if args.count > 2, !args[2].isEmpty {
            guard let tz = TimeZone(identifier: args[2]) else { throw TemplateError("unknown time zone “\(args[2])”") }
            timeZone = tz
        }
    }

    /// Steps, applied left to right: `(+|-)digits unit` (units y M w d h m), `<unit`/`>unit` start/end of that period
    /// (y M w d h), `>mon`…`>sun` next weekday, `<mon`…`<sun` previous weekday. nil if malformed.
    static func offsets(_ s: String) -> [DateShift]? {
        var result: [DateShift] = []
        var chars = Substring(s)
        while let sign = chars.first {
            chars = chars.dropFirst()
            if sign == "<" || sign == ">" {
                if let day = DateShift.weekdays.firstIndex(where: { chars.lowercased().hasPrefix($0) }) {
                    result.append(.weekday(day + 1, next: sign == ">"))
                    chars = chars.dropFirst(3)
                    continue
                }
                let periods: [Character: Calendar.Component] = ["y": .year, "M": .month, "w": .weekOfYear, "d": .day, "h": .hour]
                guard let unit = chars.first, let component = periods[unit] else { return nil }
                chars = chars.dropFirst()
                result.append(sign == "<" ? .start(component) : .end(component))
                continue
            }
            guard sign == "+" || sign == "-" else { return nil }
            let digits = chars.prefix(while: \.isASCII).prefix(while: \.isNumber)
            guard !digits.isEmpty, digits.count <= 6, let value = Int(digits) else { return nil }
            chars = chars.dropFirst(digits.count)
            guard let unit = chars.first else { return nil }
            chars = chars.dropFirst()
            let component: Calendar.Component
            switch unit {
            case "y": component = .year
            case "M": component = .month
            case "w": component = .weekOfYear
            case "d": component = .day
            case "h": component = .hour
            case "m": component = .minute
            default: return nil
            }
            result.append(.add(component, sign == "-" ? -value : value))
        }
        return result
    }
}
