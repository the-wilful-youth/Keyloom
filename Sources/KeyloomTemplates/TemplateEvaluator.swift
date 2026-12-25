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
    /// Values entered in the template's form, by field name.
    public var fieldValues: [String: TemplateFieldValue]

    public init(now: Date = Date(), locale: Locale = .current, timeZone: TimeZone = .current, variables: [String: String] = [:],
                clipboard: @escaping () -> String? = { nil },
                snippet: @escaping (String) -> TemplateSnippetSource? = { _ in nil },
                counter: @escaping (String) throws -> Int = { _ in throw TemplateError("counters are not available here") },
                randomIndex: @escaping (Int) -> Int = { Int.random(in: 0..<$0) },
                uuid: @escaping () -> UUID = UUID.init,
                clock: @escaping () -> UInt64 = { DispatchTime.now().uptimeNanoseconds },
                fieldValues: [String: TemplateFieldValue] = [:]) {
        self.now = now; self.locale = locale; self.timeZone = timeZone; self.variables = variables
        self.clipboard = clipboard; self.snippet = snippet; self.counter = counter
        self.randomIndex = randomIndex; self.uuid = uuid; self.clock = clock; self.fieldValues = fieldValues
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
    /// What evaluation does with a field that has no value and no default.
    public enum MissingFieldBehavior: Sendable {
        /// Validate all fields first (`validateFields`); any problem, such as a missing required value, is an error.
        /// Optional fields without a value are empty.
        case fail
        /// For previews: no validation; fields without a value or default render as `‹label›`.
        case placeholder
    }

    /// Evaluates a compiled template, all or nothing: either the full output or an error, never a partial result.
    public static func evaluate(_ template: CompiledTemplate, shortcut: String? = nil, context: TemplateContext,
                                missingFields: MissingFieldBehavior = .fail) throws -> TemplateOutput {
        var fields: [String: Value] = [:]
        if template.isInteractive {
            if missingFields == .fail {
                let errors = validateFields(context.fieldValues, for: template.fields)
                if let field = template.fields.first(where: { errors[$0.name] != nil }) {
                    throw TemplateError("field “\(field.label ?? field.name)”: \(errors[field.name] ?? "")")
                }
            }
            var resolver = FieldResolver(template.fields, values: context.fieldValues, placeholders: missingFields == .placeholder)
            fields = resolver.allValues()
        }
        var evaluator = Evaluator(context: context, fields: fields, placeholders: missingFields == .placeholder)
        if let shortcut { evaluator.stack = [shortcut] }
        let (text, cursor) = try evaluator.sequence(template.nodes, cursorAllowed: true)
        return TemplateOutput(text: text, cursorFromEnd: cursor.map { charactersAfter(utf16Offset: $0, in: text) })
    }

    /// Characters from a UTF-16 offset to the end; an offset inside a character (pieces that merged into one grapheme,
    /// such as two flag halves) counts that whole character, so the cursor lands before it.
    static func charactersAfter(utf16Offset: Int, in text: String) -> Int {
        let target = String.Index(utf16Offset: utf16Offset, in: text)
        var i = text.endIndex, n = 0
        while i > target { text.formIndex(before: &i); n += 1 }
        return n
    }
}

struct Evaluator {
    let context: TemplateContext
    /// Effective field values (visibility and defaults applied) of the template being evaluated.
    let fields: [String: Value]
    let placeholders: Bool
    /// Field conditions: only pure functions may run (re-checked here because condition sources may come over IPC).
    let conditionMode: Bool
    var stack: [String] = []
    var items: [String] = []
    var steps = 0
    var deadline: UInt64
    var clipboardRead = false
    var clipboardValue: String?

    /// For field conditions: no clipboard, counters, snippets or locale-dependent behaviour.
    static let pureContext = TemplateContext(now: Date(timeIntervalSince1970: 0), locale: Locale(identifier: "en_US_POSIX"),
                                             timeZone: TimeZone(identifier: "UTC")!, randomIndex: { _ in 0 },
                                             uuid: { UUID(uuid: UUID_NULL) }, clock: { 0 })

    init(context: TemplateContext, fields: [String: Value] = [:], placeholders: Bool = false, conditionMode: Bool = false) {
        self.context = context
        self.fields = fields
        self.placeholders = placeholders
        self.conditionMode = conditionMode
        deadline = context.clock() + UInt64(TemplateLimits.evaluationSeconds * 1e9)
    }

    /// Longer than the output limits in characters or UTF-16 units (S-02).
    static func tooLong(_ s: String) -> Bool {
        s.utf16.count > TemplateLimits.outputUTF16 || s.count > TemplateLimits.outputLength
    }

    /// Evaluates a node sequence. Returns the text and, if `{cursor}` occurred (only where allowed), its UTF-16 offset
    /// (pieces may merge into one grapheme when joined, so character counts of the pieces don't add up).
    mutating func sequence(_ nodes: [TemplateNode], cursorAllowed: Bool) throws -> (String, Int?) {
        var out = ""
        var count = 0, units = 0
        var cursor: Int?
        func append(_ s: String, _ n: Int) throws {
            count += n
            units += s.utf16.count
            guard count <= TemplateLimits.outputLength, units <= TemplateLimits.outputUTF16 else {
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
                cursor = units
            case .call(let call):
                let (value, nestedCursor) = try evaluate(call, cursorAllowed: cursorAllowed && cursor == nil)
                if let nestedCursor {
                    guard cursor == nil else { throw TemplateError("{cursor} can be used only once", at: call.position) }
                    cursor = units + nestedCursor
                }
                let text = value.text
                try append(text, text.count)
            }
        }
        return (out, cursor)
    }

    /// A node sequence as a value: exactly one expression keeps its type; anything else is text.
    mutating func value(_ nodes: [TemplateNode]) throws -> Value {
        if nodes.count == 1, case .call(let call) = nodes[0], call.name != "cursor" {
            return try evaluate(call, cursorAllowed: false).0
        }
        return .text(try sequence(nodes, cursorAllowed: false).0)
    }

    mutating func argument(_ call: TemplateCall, _ i: Int) throws -> String {
        try sequence(call.arguments[i], cursorAllowed: false).0
    }

    mutating func argValue(_ call: TemplateCall, _ i: Int) throws -> Value {
        try value(call.arguments[i])
    }

    mutating func evaluate(_ call: TemplateCall, cursorAllowed: Bool) throws -> (Value, Int?) {
        steps += 1
        guard steps <= TemplateLimits.evaluatedExpressions else {
            throw TemplateError("the template evaluates more than \(TemplateLimits.evaluatedExpressions) expressions")
        }
        if steps % 32 == 0, context.clock() > deadline {
            throw TemplateError("the template took longer than \(Int(TemplateLimits.evaluationSeconds * 1000)) ms to evaluate")
        }
        if conditionMode, !TemplateFunctions.conditionFunctions.contains(call.name) {
            throw TemplateError("{\(call.name)} can't be used in a field condition", at: call.position)
        }
        // Condition sources may be uncompiled (IPC), so the arity compile() enforces is re-checked before indexing arguments.
        if conditionMode, let spec = TemplateFunctions.registry[call.name],
           !(spec.minArguments...spec.maxArguments).contains(call.arguments.count) {
            throw TemplateError("{\(call.name)} \(spec.arityDescription)", at: call.position)
        }
        let locale = context.locale
        func text(_ s: String) -> (Value, Int?) { (.text(s), nil) }
        switch call.name {
        case "date", "time":
            return text(try formatDate(call, time: call.name == "time"))
        case "clipboard":
            if !clipboardRead {
                clipboardValue = context.clipboard()
                clipboardRead = true
                if let v = clipboardValue, Evaluator.tooLong(v) {
                    throw TemplateError("the clipboard text is longer than the expansion limit", at: call.position)
                }
            }
            if let value = clipboardValue, !value.isEmpty { return text(value) }
            if !call.arguments.isEmpty { return text(try argument(call, 0)) }
            throw TemplateError("the clipboard has no text", at: call.position)
        case "var":
            let name = call.literal(0) ?? ""
            if let value = context.variables[name] {
                if Evaluator.tooLong(value) { throw TemplateError("variable “\(name)” is longer than the expansion limit", at: call.position) }
                return text(value)
            }
            if call.arguments.count > 1 { return text(try argument(call, 1)) }
            throw TemplateError("variable “\(name)” isn't set and has no default", at: call.position)
        case "uuid":
            return text(context.uuid().uuidString)
        case "random":
            let index = context.randomIndex(call.arguments.count)
            return (try argValue(call, min(max(index, 0), call.arguments.count - 1)), nil)
        case "upper": return text(try argument(call, 0).uppercased(with: locale))
        case "lower": return text(try argument(call, 0).lowercased(with: locale))
        case "title": return text(try argument(call, 0).capitalized(with: locale))
        case "trim": return text(try argument(call, 0).trimmingCharacters(in: .whitespacesAndNewlines))
        case "snippet":
            let (s, cursor) = try nestedSnippet(call, cursorAllowed: cursorAllowed)
            return (.text(s), cursor)
        case "counter":
            let value = try context.counter(call.literal(0) ?? "")
            let width = Int(call.literal(1) ?? "") ?? 0
            let digits = String(abs(value))
            let padded = String(repeating: "0", count: max(0, width - digits.count)) + digits
            return text((value < 0 ? "-" : "") + padded)
        case "value", "field", "textarea", "number", "select", "radio", "checkbox", "multiselect", "datefield", "timefield":
            return (try fieldValue(call), nil)
        case "item":
            guard let item = items.last else { throw TemplateError("{item} can be used only inside {each}", at: call.position) }
            return text(item)
        case "each":
            return text(try each(call))
        case "repeat":
            return text(try repeatBody(call))
        case "note":
            return text("")
        case "error": // stops the whole expansion with the author's message (e.g. inside {if}: validation)
            let message = try argument(call, 0).trimmingCharacters(in: .whitespacesAndNewlines)
            throw TemplateError(message.isEmpty ? "the snippet stopped with an error" : message, at: call.position)
        case "format":
            return text(try formatNumber(call))
        default:
            if let result = try logic(call) { return (.bool(result), nil) }
            return (try arithmetic(call), nil)
        }
    }

    /// Field functions insert the field's effective value; `{value}` reads it without declaring the field.
    mutating func fieldValue(_ call: TemplateCall) throws -> Value {
        let name = call.literal(0) ?? ""
        if let value = fields[name] { return value }
        if conditionMode { return .text("") }
        // Not a field of the template being evaluated: a field used inside a nested snippet.
        if let value = context.fieldValues[name], !Value(value).isEmpty { return Value(value) }
        if placeholders { return .missing(name) }
        throw TemplateError("field “\(name)” has no value; fields used in nested snippets must also be defined in the main template",
                            at: call.position)
    }

    /// Conditionals that return a boolean; nil when `call` isn't one. Arguments are evaluated lazily, left to right.
    mutating func logic(_ call: TemplateCall) throws -> Bool? {
        switch call.name {
        case "eq", "neq":
            let a = try argValue(call, 0), b = try argValue(call, 1)
            let equal: Bool
            if let x = a.number, let y = b.number { equal = x == y } else { equal = a.operand == b.operand }
            return call.name == "eq" ? equal : !equal
        case "gt", "gte", "lt", "lte":
            let a = try argValue(call, 0), b = try argValue(call, 1)
            if a.isMissing || b.isMissing { return false }
            let x = try number(a, call), y = try number(b, call)
            switch call.name {
            case "gt": return x > y
            case "gte": return x >= y
            case "lt": return x < y
            default: return x <= y
            }
        case "contains":
            let a = try argValue(call, 0), b = try argValue(call, 1).operand
            if case .list(let l) = a { return l.contains(b) }
            return b.isEmpty || a.operand.contains(b)
        case "startswith": return try argValue(call, 0).operand.hasPrefix(try argValue(call, 1).operand)
        case "endswith": return try argValue(call, 0).operand.hasSuffix(try argValue(call, 1).operand)
        case "empty": return try argValue(call, 0).isEmpty
        case "not": return !(try argValue(call, 0).isTruthy)
        case "and":
            for i in call.arguments.indices where !(try argValue(call, i).isTruthy) { return false }
            return true
        case "or":
            for i in call.arguments.indices where try argValue(call, i).isTruthy { return true }
            return false
        default:
            return nil
        }
    }

    mutating func arithmetic(_ call: TemplateCall) throws -> Value {
        if call.name == "if" { // lazy: only the chosen branch is evaluated
            if try argValue(call, 0).isTruthy { return try argValue(call, 1) }
            return call.arguments.count > 2 ? try argValue(call, 2) : .text("")
        }
        var values: [Value] = []
        for i in call.arguments.indices where call.name != "round" || i == 0 { values.append(try argValue(call, i)) }
        if let missing = values.first(where: \.isMissing) { return missing }
        var numbers: [Decimal] = []
        for v in values { numbers.append(try number(v, call)) }
        let result: Decimal
        switch call.name {
        case "add": result = numbers.dropFirst().reduce(numbers[0], +)
        case "mul": result = numbers.dropFirst().reduce(numbers[0], *)
        case "sub": result = numbers[0] - numbers[1]
        case "div":
            guard !numbers[1].isZero else { throw TemplateError("{div}: division by zero", at: call.position) }
            result = numbers[0] / numbers[1]
        case "min": result = numbers.min() ?? 0
        case "max": result = numbers.max() ?? 0
        case "num": result = numbers[0]
        case "round":
            let places = Int(call.literal(1) ?? "") ?? 0
            var x = numbers[0], rounded = Decimal()
            NSDecimalRound(&rounded, &x, places, .plain) // half away from zero
            return .number(try TemplateNumber.checked(rounded, call), places: places)
        default:
            throw TemplateError("unknown function “\(call.name)”", at: call.position) // compile() rejects these first
        }
        return .number(try TemplateNumber.checked(result, call), places: nil)
    }

    func number(_ value: Value, _ call: TemplateCall) throws -> Decimal {
        guard let d = value.number else {
            throw TemplateError("{\(call.name)}: “\(value.operand)” isn't a number", at: call.position)
        }
        return d
    }

    /// `{each:LIST|BODY|SEPARATOR}`: BODY once per item (a list, or the non-empty lines of text), `{item}` bound.
    mutating func each(_ call: TemplateCall) throws -> String {
        let list: [String]
        switch try argValue(call, 0) {
        case .list(let l): list = l
        case .text(let s): list = s.split(whereSeparator: \.isNewline).map(String.init).filter { !$0.allSatisfy(\.isWhitespace) }
        case .missing: list = []
        case .number, .bool: throw TemplateError("{each} needs a list or lines of text", at: call.position)
        }
        guard list.count <= TemplateLimits.eachItems else {
            throw TemplateError("{each}: the list has \(list.count) items; the limit is \(TemplateLimits.eachItems)", at: call.position)
        }
        return try joined(list, call)
    }

    /// `{repeat:COUNT|BODY|SEPARATOR}`: BODY COUNT times (0…100), `{item}` bound to 1, 2, 3…
    mutating func repeatBody(_ call: TemplateCall) throws -> String {
        let raw = try argValue(call, 0)
        if raw.isMissing { return "" }
        let count = try number(raw, call)
        var c = count, whole = Decimal()
        NSDecimalRound(&whole, &c, 0, .plain)
        guard count >= 0, count <= Decimal(TemplateLimits.eachItems), count == whole else {
            throw TemplateError("{repeat} needs a whole number from 0 to \(TemplateLimits.eachItems)", at: call.position)
        }
        let n = NSDecimalNumber(decimal: count).intValue
        return try joined(n == 0 ? [] : (1...n).map(String.init), call)
    }

    /// BODY (argument 1) once per item with `{item}` bound, joined with SEPARATOR (argument 2), within the output limits.
    private mutating func joined(_ list: [String], _ call: TemplateCall) throws -> String {
        let separator = list.count > 1 && call.arguments.count > 2 ? try argument(call, 2) : ""
        var out = ""
        var length = 0, units = 0
        for (i, item) in list.enumerated() {
            items.append(item)
            defer { items.removeLast() }
            let part = (i > 0 ? separator : "") + (try argument(call, 1))
            length += part.count
            units += part.utf16.count
            guard length <= TemplateLimits.outputLength, units <= TemplateLimits.outputUTF16 else {
                throw TemplateError("the expansion would be longer than \(TemplateLimits.outputLength) characters")
            }
            out += part
        }
        return out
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

    /// `{format:NUMBER|PLACES|CURRENCY}`: grouped digits in the user's locale; PLACES fixed (default: the currency's own,
    /// else as many as needed, up to 10); rounding half away from zero, like {round}.
    mutating func formatNumber(_ call: TemplateCall) throws -> String {
        let raw = try argValue(call, 0)
        if case .missing = raw { return raw.text }
        let value = try number(raw, call)
        let places = (call.literal(1)).flatMap { Int($0) }
        let currency = call.literal(2).flatMap { $0.isEmpty ? nil : $0.uppercased() }
        let locale = context.locale
        let key = "nf|\(locale.identifier)|\(places.map(String.init) ?? "-")|\(currency ?? "-")"
        let f = DateFormatterCache.shared.formatter(key) { () -> NumberFormatter in
            let f = NumberFormatter()
            f.locale = locale
            f.numberStyle = currency == nil ? .decimal : .currency
            if let currency { f.currencyCode = currency }
            f.roundingMode = .halfUp
            f.usesGroupingSeparator = true
            if let places { f.minimumFractionDigits = places; f.maximumFractionDigits = places }
            else if currency == nil { f.minimumFractionDigits = 0; f.maximumFractionDigits = TemplateLimits.roundPlaces }
            return f
        }
        guard let s = f.string(from: NSDecimalNumber(decimal: value)) else {
            throw TemplateError("{format}: can't format “\(raw.operand)”", at: call.position)
        }
        return s
    }

    func formatDate(_ call: TemplateCall, time: Bool) throws -> String {
        let args = try DateArguments(call.arguments.indices.map { call.literal($0) ?? "" })
        let zone = args.timeZone ?? context.timeZone
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = zone
        calendar.locale = context.locale // first day of the week for <w and >w
        var date = context.now
        for shift in args.offsets {
            guard let moved = Self.apply(shift, to: date, in: calendar) else {
                throw TemplateError("date offset out of range", at: call.position)
            }
            date = moved
        }
        if args.format == "iso" {
            let f = DateFormatterCache.shared.formatter("iso|\(time)|\(zone.identifier)") { () -> ISO8601DateFormatter in
                let f = ISO8601DateFormatter()
                f.timeZone = zone
                f.formatOptions = time ? [.withInternetDateTime] : [.withFullDate]
                return f
            }
            return f.string(from: date)
        }
        let locale = context.locale
        let key = "df|\(time)|\(locale.identifier)|\(zone.identifier)|\(args.format)"
        let f = DateFormatterCache.shared.formatter(key) { () -> DateFormatter in
            let f = DateFormatter()
            f.locale = locale
            f.timeZone = zone
            if args.format.isEmpty {
                if time { f.dateStyle = .none; f.timeStyle = .short } else { f.dateStyle = .medium; f.timeStyle = .none }
            } else {
                f.dateFormat = args.format
            }
            return f
        }
        return f.string(from: date)
    }
}

extension Evaluator {
    static func apply(_ shift: DateShift, to date: Date, in calendar: Calendar) -> Date? {
        switch shift {
        case .add(let component, let value):
            return calendar.date(byAdding: component, value: value, to: date)
        case .start(let component):
            return calendar.dateInterval(of: component, for: date)?.start
        case .end(let component): // the last second of the period
            return calendar.dateInterval(of: component, for: date).map { $0.end.addingTimeInterval(-1) }
        case .weekday(let weekday, let next):
            // Whole days, so the time of day is kept (and DST doesn't shift it).
            let today = calendar.startOfDay(for: date)
            guard let target = calendar.nextDate(after: today, matching: DateComponents(weekday: weekday), matchingPolicy: .nextTime,
                                                 direction: next ? .forward : .backward),
                  let days = calendar.dateComponents([.day], from: today, to: target).day else { return nil }
            return calendar.date(byAdding: .day, value: days, to: date)
        }
    }
}

/// Configured date formatters, reused (PERF-9): creating one costs far more than formatting with it, and a configured
/// formatter is safe to use from several threads. Bounded; emptied when the user's locale, its preferences (such as
/// 24-hour time) or the system time zone change, so output never goes stale.
final class DateFormatterCache: @unchecked Sendable {
    static let shared = DateFormatterCache()
    static let limit = 32

    private let lock = NSLock()
    private var formatters: [String: Formatter] = [:]

    private init() {
        for name in [NSLocale.currentLocaleDidChangeNotification, .NSSystemTimeZoneDidChange] {
            NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { [weak self] _ in self?.removeAll() }
        }
    }

    func formatter<F: Formatter>(_ key: String, make: () -> F) -> F {
        lock.withLock {
            if let cached = formatters[key] as? F { return cached }
            if formatters.count >= Self.limit { formatters.removeAll() }
            let made = make()
            formatters[key] = made
            return made
        }
    }

    var count: Int { lock.withLock { formatters.count } }
    func removeAll() { lock.withLock { formatters.removeAll() } }
}
