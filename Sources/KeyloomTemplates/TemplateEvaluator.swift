import Foundation

/// Everything a template may observe or change, injected so evaluation is deterministic in tests and side-effect free
/// in the editor preview. Closures are called only when the template needs them (the clipboard at most once).
public struct TemplateContext {
    public var now: Date
    public var locale: Locale
    public var timeZone: TimeZone
    public var variables: [String: String]
    public var clipboard: () -> String?
    public var snippet: (String) -> TemplateSnippetSource?
    /// Reserves the next value of a counter. The agent wraps this in a database transaction it commits only after the
    /// whole evaluation succeeds; the preview returns the would-be value without writing.
    public var counter: (String) throws -> Int
    /// A uniformly random index in 0..<n.
    public var randomIndex: (Int) -> Int
    public var uuid: () -> UUID
    /// Monotonic nanoseconds, for the evaluation time limit.
    public var clock: () -> UInt64

    public init(now: Date = Date(), locale: Locale = .current, timeZone: TimeZone = .current, variables: [String: String] = [:],
                clipboard: @escaping () -> String? = { nil },
                snippet: @escaping (String) -> TemplateSnippetSource? = { _ in nil },
                counter: @escaping (String) throws -> Int = { _ in throw TemplateError("counters are not available here") },
                randomIndex: @escaping (Int) -> Int = { Int.random(in: 0..<$0) },
                uuid: @escaping () -> UUID = UUID.init,
                clock: @escaping () -> UInt64 = { DispatchTime.now().uptimeNanoseconds }) {
        self.now = now; self.locale = locale; self.timeZone = timeZone; self.variables = variables
        self.clipboard = clipboard; self.snippet = snippet; self.counter = counter
        self.randomIndex = randomIndex; self.uuid = uuid; self.clock = clock
    }
}

public enum TemplateSnippetSource: Sendable {
    case plain(String)
    case template(CompiledTemplate)
}

public struct TemplateOutput: Equatable, Sendable {
    public let text: String
    /// Characters (grapheme clusters) between `{cursor}` and the end of `text`; nil without a cursor.
    public let cursorFromEnd: Int?
}

public enum TemplateEngine {
    /// Evaluates a compiled template, all or nothing: either the full output or an error, never a partial result.
    public static func evaluate(_ template: CompiledTemplate, shortcut: String? = nil, context: TemplateContext) throws -> TemplateOutput {
        var evaluator = Evaluator(context: context)
        if let shortcut { evaluator.stack = [shortcut] }
        let (text, cursor) = try evaluator.sequence(template.nodes, cursorAllowed: true)
        return TemplateOutput(text: text, cursorFromEnd: cursor.map { evaluator.length(of: text) - $0 })
    }
}

private struct Evaluator {
    let context: TemplateContext
    var stack: [String] = []
    var steps = 0
    var deadline: UInt64
    var clipboardRead = false
    var clipboardValue: String?

    init(context: TemplateContext) {
        self.context = context
        deadline = context.clock() + UInt64(TemplateLimits.evaluationSeconds * 1e9)
    }

    func length(of s: String) -> Int { s.count }

    /// Evaluates a node sequence. Returns the text and, if `{cursor}` occurred (only where allowed), its character index.
    mutating func sequence(_ nodes: [TemplateNode], cursorAllowed: Bool) throws -> (String, Int?) {
        var out = ""
        var count = 0
        var cursor: Int?
        func append(_ s: String, _ n: Int) throws {
            count += n
            guard count <= TemplateLimits.outputLength else {
                throw TemplateError("the expansion would be longer than \(TemplateLimits.outputLength) characters")
            }
            out += s
        }
        for node in nodes {
            switch node {
            case .text(let t):
                try append(t, t.count)
            case .call(let call) where call.name == "cursor":
                guard cursorAllowed else { throw TemplateError("{cursor} can't be inside another function", at: call.position) }
                guard cursor == nil else { throw TemplateError("{cursor} can be used only once", at: call.position) }
                cursor = count
            case .call(let call):
                let (text, nestedCursor) = try evaluate(call, cursorAllowed: cursorAllowed && cursor == nil)
                if let nestedCursor {
                    guard cursor == nil else { throw TemplateError("{cursor} can be used only once", at: call.position) }
                    cursor = count + nestedCursor
                }
                try append(text, text.count)
            }
        }
        return (out, cursor)
    }

    mutating func argument(_ call: TemplateCall, _ i: Int) throws -> String {
        try sequence(call.arguments[i], cursorAllowed: false).0
    }

    mutating func evaluate(_ call: TemplateCall, cursorAllowed: Bool) throws -> (String, Int?) {
        steps += 1
        guard steps <= TemplateLimits.evaluatedExpressions else {
            throw TemplateError("the template evaluates more than \(TemplateLimits.evaluatedExpressions) expressions")
        }
        if steps % 32 == 0, context.clock() > deadline {
            throw TemplateError("the template took longer than \(Int(TemplateLimits.evaluationSeconds * 1000)) ms to evaluate")
        }
        let locale = context.locale
        switch call.name {
        case "date", "time":
            return (try formatDate(call, time: call.name == "time"), nil)
        case "clipboard":
            if !clipboardRead { clipboardValue = context.clipboard(); clipboardRead = true }
            if let text = clipboardValue, !text.isEmpty { return (text, nil) }
            if !call.arguments.isEmpty { return (try argument(call, 0), nil) }
            throw TemplateError("the clipboard has no text", at: call.position)
        case "var":
            let name = call.literal(0) ?? ""
            if let value = context.variables[name] { return (value, nil) }
            if call.arguments.count > 1 { return (try argument(call, 1), nil) }
            throw TemplateError("variable “\(name)” isn't set and has no default", at: call.position)
        case "uuid":
            return (context.uuid().uuidString, nil)
        case "random":
            let index = context.randomIndex(call.arguments.count)
            return (try argument(call, min(max(index, 0), call.arguments.count - 1)), nil)
        case "upper": return (try argument(call, 0).uppercased(with: locale), nil)
        case "lower": return (try argument(call, 0).lowercased(with: locale), nil)
        case "title": return (try argument(call, 0).capitalized(with: locale), nil)
        case "trim": return (try argument(call, 0).trimmingCharacters(in: .whitespacesAndNewlines), nil)
        case "snippet":
            return try nestedSnippet(call, cursorAllowed: cursorAllowed)
        case "counter":
            let value = try context.counter(call.literal(0) ?? "")
            let width = Int(call.literal(1) ?? "") ?? 0
            let digits = String(abs(value))
            let padded = String(repeating: "0", count: max(0, width - digits.count)) + digits
            return ((value < 0 ? "-" : "") + padded, nil)
        default:
            throw TemplateError("unknown function “\(call.name)”", at: call.position) // compile() rejects these first
        }
    }

    mutating func nestedSnippet(_ call: TemplateCall, cursorAllowed: Bool) throws -> (String, Int?) {
        let shortcut = call.literal(0) ?? ""
        if stack.contains(shortcut) {
            throw TemplateError("circular snippet reference: \((stack + [shortcut]).joined(separator: " → "))", at: call.position)
        }
        guard stack.count < TemplateLimits.snippetDepth else {
            throw TemplateError("snippets are nested more than \(TemplateLimits.snippetDepth) levels deep", at: call.position)
        }
        guard let source = context.snippet(shortcut) else {
            throw TemplateError("snippet “\(shortcut)” doesn't exist", at: call.position)
        }
        switch source {
        case .plain(let text):
            return (text, nil)
        case .template(let template):
            stack.append(shortcut)
            defer { stack.removeLast() }
            do { return try sequence(template.nodes, cursorAllowed: cursorAllowed) } catch let e as TemplateError {
                throw TemplateError("in \(shortcut): \(e.message)", at: call.position)
            }
        }
    }

    func formatDate(_ call: TemplateCall, time: Bool) throws -> String {
        let args = try DateArguments(call.arguments.indices.map { call.literal($0) ?? "" })
        let zone = args.timeZone ?? context.timeZone
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        var date = context.now
        for (component, value) in args.offsets {
            guard let moved = calendar.date(byAdding: component, value: value, to: date) else {
                throw TemplateError("date offset out of range", at: call.position)
            }
            date = moved
        }
        if args.format == "iso" {
            let f = ISO8601DateFormatter()
            f.timeZone = zone
            f.formatOptions = time ? [.withInternetDateTime] : [.withFullDate]
            return f.string(from: date)
        }
        let f = DateFormatter()
        f.locale = context.locale
        f.timeZone = zone
        if args.format.isEmpty {
            if time { f.dateStyle = .none; f.timeStyle = .short } else { f.dateStyle = .medium; f.timeStyle = .none }
        } else {
            f.dateFormat = args.format
        }
        return f.string(from: date)
    }
}
