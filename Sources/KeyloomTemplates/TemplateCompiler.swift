import Foundation
import KeyloomCore

/// Parsing plus semantic validation against the built-in function registry. Everything that can be checked without
/// evaluation (arity, literal-only arguments, names, offsets, time zones, cursor placement) fails here, at save time.
public enum TemplateCompiler {
    public static func compile(_ source: String) throws -> CompiledTemplate {
        let nodes = try TemplateParser.parse(source)
        var info = Info()
        try validate(nodes, inArgument: false, info: &info)
        if info.cursors > 1 { throw TemplateError("{cursor} can be used only once", at: info.secondCursor) }
        return CompiledTemplate(source: source, nodes: nodes, snippetReferences: info.references,
                                usesClipboard: info.clipboard, usesCounters: info.counters, hasCursor: info.cursors == 1)
    }

    struct Info {
        var references: Set<String> = []
        var clipboard = false, counters = false
        var cursors = 0
        var secondCursor: Int?
    }

    private static func validate(_ nodes: [TemplateNode], inArgument: Bool, info: inout Info) throws {
        for node in nodes {
            guard case .call(let call) = node else { continue }
            guard let spec = TemplateFunctions.registry[call.name] else {
                throw TemplateError("unknown function “\(call.name)”", at: call.position)
            }
            let n = call.arguments.count
            guard n >= spec.minArguments, n <= spec.maxArguments else {
                throw TemplateError("{\(call.name)} \(spec.arityDescription)", at: call.position)
            }
            for index in spec.literalArguments where index < n && call.literal(index) == nil {
                throw TemplateError("argument \(index + 1) of {\(call.name)} must be plain text, not an expression", at: call.position)
            }
            if call.name == "cursor" {
                if inArgument { throw TemplateError("{cursor} can't be inside another function", at: call.position) }
                info.cursors += 1
                if info.cursors == 2 { info.secondCursor = call.position }
            }
            do { try spec.check(call, &info) } catch let e as TemplateError where e.position == nil {
                throw TemplateError(e.message, at: call.position)
            }
            for argument in call.arguments { try validate(argument, inArgument: true, info: &info) }
        }
    }
}

/// The built-in functions. Adding one = one registry entry plus an evaluation case; unknown names are rejected.
enum TemplateFunctions {
    struct Spec {
        let minArguments: Int
        let maxArguments: Int
        let literalArguments: [Int]
        let check: (TemplateCall, inout TemplateCompiler.Info) throws -> Void

        var arityDescription: String {
            if maxArguments == 0 { return "takes no arguments" }
            if minArguments == maxArguments { return "takes exactly \(minArguments) argument\(minArguments == 1 ? "" : "s")" }
            return "takes \(minArguments)–\(maxArguments) arguments"
        }
    }

    static let none: (TemplateCall, inout TemplateCompiler.Info) throws -> Void = { _, _ in }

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
    ]

    static func checkDate(_ call: TemplateCall, _ info: inout TemplateCompiler.Info) throws {
        _ = try DateArguments(call.arguments.indices.map { call.literal($0) ?? "" })
    }
}

/// `FORMAT | OFFSET | TIMEZONE` for date/time, with the single-offset shorthand (`{date:+7d}`).
struct DateArguments {
    var format = ""
    var offsets: [(Calendar.Component, Int)] = []
    var timeZone: TimeZone?

    init(_ raw: [String]) throws {
        var args = raw
        if args.count == 1, let parsed = Self.offsets(args[0]), !parsed.isEmpty { args = ["", args[0]] }
        if args.count > 0 { format = args[0] }
        if args.count > 1, !args[1].isEmpty {
            guard let parsed = Self.offsets(args[1]) else {
                throw TemplateError("“\(args[1])” isn't a date offset; use e.g. +7d, -1M, +1y-2d, +90m")
            }
            offsets = parsed
        }
        if args.count > 2, !args[2].isEmpty {
            guard let tz = TimeZone(identifier: args[2]) else { throw TemplateError("unknown time zone “\(args[2])”") }
            timeZone = tz
        }
    }

    /// `(+|-)digits unit` repeated; units y M w d h m. nil if malformed.
    static func offsets(_ s: String) -> [(Calendar.Component, Int)]? {
        var result: [(Calendar.Component, Int)] = []
        var chars = Substring(s)
        while let sign = chars.first {
            guard sign == "+" || sign == "-" else { return nil }
            chars = chars.dropFirst()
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
            result.append((component, sign == "-" ? -value : value))
        }
        return result
    }
}
