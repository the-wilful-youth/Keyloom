import Foundation

/// A form field declared by a template (`{field:…}`, `{select:…}`, …). See docs/user-guide/templates.md, "Forms".
public struct TemplateField: Codable, Equatable, Sendable {
    public enum Kind: String, Codable, Sendable, CaseIterable {
        case text, multiline, number, select, radio, checkbox, multiselect, date, time
    }

    public var name: String
    public var kind: Kind
    public var label: String?
    public var placeholder: String?
    public var help: String?
    /// Choices for select, radio and multiselect, in source order.
    public var options: [String]
    /// `.text` for text-like kinds (dates `yyyy-MM-dd`, times `HH:mm`), `.list` for multiselect, `.bool` for checkbox.
    public var defaultValue: TemplateFieldValue?
    public var required: Bool
    /// Source of the `if=` condition: the field is shown, and its value used, only while this is true.
    public var visibleIf: String?
    /// Source of the `requiredif=` condition: the field is required while this is true (and it is visible).
    public var requiredIf: String?

    public init(name: String, kind: Kind, label: String? = nil, placeholder: String? = nil, help: String? = nil,
                options: [String] = [], defaultValue: TemplateFieldValue? = nil, required: Bool = false,
                visibleIf: String? = nil, requiredIf: String? = nil) {
        self.name = name; self.kind = kind; self.label = label; self.placeholder = placeholder; self.help = help
        self.options = options; self.defaultValue = defaultValue; self.required = required
        self.visibleIf = visibleIf; self.requiredIf = requiredIf
    }
}

/// A value entered in a form: text for text, multiline, number, select, radio, date and time; a list for multiselect;
/// a boolean for checkbox.
public enum TemplateFieldValue: Codable, Equatable, Sendable {
    case text(String)
    case list([String])
    case bool(Bool)
}

extension TemplateEngine {
    /// The fields a form should show for these values, in template order (`if=` conditions applied).
    public static func visibleFields(_ template: CompiledTemplate, values: [String: TemplateFieldValue]) -> [TemplateField] {
        visibleFields(template.fields, values: values)
    }

    /// Same as above, for a field list received without its template (e.g. over IPC).
    public static func visibleFields(_ fields: [TemplateField], values: [String: TemplateFieldValue]) -> [TemplateField] {
        var resolver = FieldResolver(fields, values: values, placeholders: false)
        return fields.filter { resolver.state($0.name)?.visible ?? true }
    }

    /// Field name → problem, for visible fields only: required values (including `requiredif=`), numbers, option
    /// membership, date (`yyyy-MM-dd`) and time (`HH:mm`) formats, and the value's type. Empty when all is well.
    public static func validateFields(_ values: [String: TemplateFieldValue], for template: CompiledTemplate) -> [String: String] {
        validateFields(values, for: template.fields)
    }

    public static func validateFields(_ values: [String: TemplateFieldValue], for fields: [TemplateField]) -> [String: String] {
        var resolver = FieldResolver(fields, values: values, placeholders: false)
        var errors: [String: String] = [:]
        for field in fields {
            guard let state = resolver.state(field.name), state.visible else { continue }
            if let value = values[field.name], let problem = TemplateFields.problem(field, value) {
                errors[field.name] = problem
            } else if state.required, field.kind == .checkbox ? state.value != .bool(true) : state.value.isEmpty {
                errors[field.name] = field.kind == .checkbox ? "must be checked" : "a value is required"
            }
        }
        return errors
    }
}

enum TemplateFields {
    /// Function name → field kind.
    static let kinds: [String: TemplateField.Kind] = [
        "field": .text, "textarea": .multiline, "number": .number, "select": .select, "radio": .radio,
        "checkbox": .checkbox, "multiselect": .multiselect, "datefield": .date, "timefield": .time,
    ]
    static let attributes = ["label", "placeholder", "help", "default", "required", "if", "requiredif"]

    struct Definition {
        var field: TemplateField
        var visibleIf: [TemplateNode]?
        var requiredIf: [TemplateNode]?
    }

    /// `key=…` (lowercase ASCII key) or the bare word `required`; nil for a positional argument.
    static func attribute(_ argument: [TemplateNode]) -> (key: String, value: [TemplateNode])? {
        guard case .text(let t)? = argument.first else { return nil }
        if argument.count == 1, t == "required" { return ("required", []) }
        guard let eq = t.firstIndex(of: "="), eq != t.startIndex,
              t[..<eq].allSatisfy({ $0.isASCII && $0.isLowercase }) else { return nil }
        let rest = String(t[t.index(after: eq)...])
        return (String(t[..<eq]), (rest.isEmpty ? [] : [.text(rest)]) + argument.dropFirst())
    }

    static func literal(_ nodes: [TemplateNode]) -> String? {
        var s = ""
        for node in nodes {
            guard case .text(let t) = node else { return nil }
            s += t
        }
        return s
    }

    /// Parses `{kind:name|positional…|key=value…}`. Errors carry no position; the compiler adds the call's.
    static func definition(_ call: TemplateCall, kind: TemplateField.Kind) throws -> Definition {
        let fn = "{\(call.name)}"
        let name = call.literal(0) ?? ""
        guard TemplateNames.isValid(name) else { throw TemplateError("“\(name)” isn't a valid field name") }
        var def = Definition(field: TemplateField(name: name, kind: kind))
        var positional: [String] = []
        var defaults: [String] = []
        var seen: Set<String> = []
        for (index, argument) in call.arguments.enumerated().dropFirst() {
            guard let (key, value) = attribute(argument) else {
                guard let text = literal(argument) else { throw TemplateError("argument \(index + 1) of \(fn) must be plain text, not an expression") }
                positional.append(text)
                continue
            }
            guard attributes.contains(key) else {
                throw TemplateError("unknown field attribute “\(key)”; use label=, placeholder=, help=, default=, required, if= or requiredif=")
            }
            guard seen.insert(key).inserted || (key == "default" && kind == .multiselect) else {
                throw TemplateError("\(fn) “\(name)” has \(key == "required" ? "required" : key + "=") twice")
            }
            switch key {
            case "required":
                guard value.isEmpty else { throw TemplateError("required takes no value; use requiredif=… for a condition") }
                def.field.required = true
            case "if", "requiredif":
                guard !value.isEmpty else { throw TemplateError("\(key)= needs a condition, e.g. \(key)={value:other}") }
                if key == "if" { def.visibleIf = value; def.field.visibleIf = TemplateNode.source(value) }
                else { def.requiredIf = value; def.field.requiredIf = TemplateNode.source(value) }
            default:
                guard let text = literal(value) else { throw TemplateError("\(key)= of \(fn) must be plain text, not an expression") }
                switch key {
                case "label": def.field.label = text
                case "placeholder": def.field.placeholder = text
                case "help": def.field.help = text
                default: defaults.append(text)
                }
            }
        }
        switch kind {
        case .select, .radio, .multiselect:
            guard !positional.isEmpty else { throw TemplateError("\(fn) needs at least one option: {\(call.name):\(name)|A|B}") }
            guard positional.count <= TemplateLimits.fieldOptions else { throw TemplateError("\(fn) has more than \(TemplateLimits.fieldOptions) options") }
            guard !positional.contains(where: \.isEmpty) else { throw TemplateError("\(fn) has an empty option") }
            guard Set(positional).count == positional.count else { throw TemplateError("\(fn) lists an option twice") }
            def.field.options = positional
        case .checkbox:
            guard positional.isEmpty else { throw TemplateError("{checkbox} takes no options; use label=… for its text") }
        default:
            guard positional.count <= 1 else { throw TemplateError("\(fn) takes a name and an optional default value") }
            if let p = positional.first, !p.isEmpty {
                guard defaults.isEmpty else { throw TemplateError("\(fn) “\(name)” has two default values") }
                defaults = [p]
            }
        }
        def.field.defaultValue = try defaultValue(defaults, def.field)
        return def
    }

    private static func defaultValue(_ defaults: [String], _ field: TemplateField) throws -> TemplateFieldValue? {
        guard !defaults.isEmpty else { return nil }
        let value: TemplateFieldValue
        switch field.kind {
        case .multiselect: value = .list(defaults)
        case .checkbox:
            switch defaults[0] {
            case "true", "yes": value = .bool(true)
            case "false", "no": value = .bool(false)
            default: throw TemplateError("a checkbox default must be true or false")
            }
        default: value = .text(defaults[0])
        }
        if let problem = problem(field, value) { throw TemplateError("default “\(defaults.joined(separator: ", "))”: \(problem)") }
        return value
    }

    /// Type and format problems of a submitted value (not requiredness). Empty text is always well-formed.
    static func problem(_ field: TemplateField, _ value: TemplateFieldValue) -> String? {
        let texts: [String]
        switch value {
        case .text(let s): texts = [s]
        case .list(let l): texts = l
        case .bool: texts = []
        }
        if oversized(value) { return "the value is too long" }
        switch (field.kind, value) {
        case (.text, .text), (.multiline, .text), (.checkbox, .bool):
            return nil
        case (.number, .text(let s)):
            return s.isEmpty || TemplateNumber.parse(s) != nil ? nil : "“\(s)” isn't a number (use digits and an optional “.”)"
        case (.select, .text(let s)), (.radio, .text(let s)):
            return s.isEmpty || field.options.contains(s) ? nil : "“\(s)” isn't one of the options"
        case (.multiselect, .list(let l)):
            return l.first { !field.options.contains($0) }.map { "“\($0)” isn't one of the options" }
        case (.date, .text(let s)):
            return s.isEmpty || isDate(s) ? nil : "“\(s)” isn't a date; use YYYY-MM-DD"
        case (.time, .text(let s)):
            return s.isEmpty || isTime(s) ? nil : "“\(s)” isn't a time; use 24-hour HH:MM"
        case (.multiselect, _): return "expected a list of options"
        case (.checkbox, _): return "expected true or false"
        default: return "expected text"
        }
    }

    /// More list items than options allowed, or a text over the output caps (characters or UTF-16, S-02).
    static func oversized(_ value: TemplateFieldValue) -> Bool {
        switch value {
        case .text(let s): return Evaluator.tooLong(s)
        case .list(let l): return l.count > TemplateLimits.fieldOptions || l.contains(where: Evaluator.tooLong)
        case .bool: return false
        }
    }

    private static func digits(_ s: Substring) -> Int? {
        s.allSatisfy({ $0.isASCII && $0.isNumber }) ? Int(s) : nil
    }

    static func isDate(_ s: String) -> Bool {
        let parts = s.split(separator: "-", omittingEmptySubsequences: false)
        guard s.count == 10, parts.count == 3, parts[0].count == 4, parts[1].count == 2, parts[2].count == 2,
              let y = digits(parts[0]), let m = digits(parts[1]), let d = digits(parts[2]) else { return false }
        return DateComponents(calendar: Calendar(identifier: .gregorian), year: y, month: m, day: d).isValidDate
    }

    static func isTime(_ s: String) -> Bool {
        let parts = s.split(separator: ":", omittingEmptySubsequences: false)
        guard s.count == 5, parts.count == 2, parts[0].count == 2, parts[1].count == 2,
              let h = digits(parts[0]), let m = digits(parts[1]) else { return false }
        return h < 24 && m < 60
    }

    /// Repeated definitions share one value: kind and options must match; other attributes may be omitted, but
    /// two different values for the same attribute are an error.
    static func merge(_ a: TemplateField, _ b: TemplateField) throws -> TemplateField {
        guard a.kind == b.kind else {
            throw TemplateError("field “\(a.name)” is defined twice with different kinds (\(a.kind.rawValue) and \(b.kind.rawValue)); use {value:\(a.name)} to repeat it")
        }
        guard a.options == b.options else { throw TemplateError("field “\(a.name)” is defined twice with different options") }
        func pick<T: Equatable>(_ x: T?, _ y: T?, _ attr: String) throws -> T? {
            if let x, let y, x != y { throw TemplateError("field “\(a.name)” is defined twice with different \(attr)= values") }
            return x ?? y
        }
        var m = a
        m.label = try pick(a.label, b.label, "label")
        m.placeholder = try pick(a.placeholder, b.placeholder, "placeholder")
        m.help = try pick(a.help, b.help, "help")
        m.defaultValue = try pick(a.defaultValue, b.defaultValue, "default")
        m.visibleIf = try pick(a.visibleIf, b.visibleIf, "if")
        m.requiredIf = try pick(a.requiredIf, b.requiredIf, "requiredif")
        m.required = a.required || b.required
        return m
    }

    static func emptyValue(_ kind: TemplateField.Kind) -> Value {
        switch kind {
        case .checkbox: return .bool(false)
        case .multiselect: return .list([])
        default: return .text("")
        }
    }
}

/// Resolves visibility, requiredness and the effective value of each field. Conditions are evaluated from their
/// source with a side-effect-free context, in dependency order (the compiler rejects cycles; a cycle in an untrusted
/// field list is broken by treating the inner reference as empty).
struct FieldResolver {
    struct State {
        var visible: Bool
        var required: Bool
        var value: Value
    }

    private let byName: [String: TemplateField]
    private let values: [String: TemplateFieldValue]
    private let placeholders: Bool
    private var memo: [String: State] = [:]
    private var visiting: Set<String> = []
    /// Expressions evaluated by all conditions together: an untrusted field list can't multiply the limit by its size.
    private var steps = 0

    init(_ fields: [TemplateField], values: [String: TemplateFieldValue], placeholders: Bool) {
        var byName: [String: TemplateField] = [:]
        for f in fields where byName[f.name] == nil { byName[f.name] = f }
        self.byName = byName
        self.values = values
        self.placeholders = placeholders
    }

    mutating func state(_ name: String) -> State? {
        if let s = memo[name] { return s }
        // Deeper chains only come from untrusted lists (the compiler rejects them): treated like a cycle, no stack overflow.
        guard let field = byName[name], visiting.count < TemplateLimits.fieldConditionDepth, visiting.insert(name).inserted else { return nil }
        defer { visiting.remove(name) }
        let visible = field.visibleIf.map { condition($0) } ?? true
        let required = visible && (field.required || (field.requiredIf.map { condition($0) } ?? false))
        let s = State(visible: visible, required: required, value: visible ? effectiveValue(field) : TemplateFields.emptyValue(field.kind))
        memo[name] = s
        return s
    }

    /// Effective values of all fields, for evaluation.
    mutating func allValues() -> [String: Value] {
        var result: [String: Value] = [:]
        for name in byName.keys { result[name] = state(name)?.value }
        return result
    }

    /// The submitted value unless it is empty or over the size caps (validation reports those), then the default, then
    /// empty (or a placeholder in preview mode).
    private func effectiveValue(_ field: TemplateField) -> Value {
        if let raw = values[field.name], !TemplateFields.oversized(raw), case let v = Value(raw), !v.isEmpty { return v }
        if let d = field.defaultValue { return Value(d) }
        return placeholders ? .missing(field.label ?? field.name) : TemplateFields.emptyValue(field.kind)
    }

    /// A condition that fails to parse or evaluate (e.g. comparing a non-number) is false.
    private mutating func condition(_ source: String) -> Bool {
        guard steps < TemplateLimits.evaluatedExpressions, let nodes = try? TemplateParser.parse(source) else { return false }
        var refs: Set<String> = []
        TemplateNode.collectValueReferences(nodes, into: &refs)
        var fieldValues: [String: Value] = [:]
        for ref in refs { fieldValues[ref] = state(ref)?.value ?? .text("") }
        var evaluator = Evaluator(context: Evaluator.pureContext, fields: fieldValues, placeholders: false, conditionMode: true)
        evaluator.steps = steps
        defer { steps = evaluator.steps }
        return (try? evaluator.value(nodes).isTruthy) ?? false
    }
}

extension TemplateNode {
    /// Source text that parses back to `nodes` (used for condition sources).
    static func source(_ nodes: [TemplateNode]) -> String {
        var s = ""
        for node in nodes {
            switch node {
            case .text(let t):
                for c in t {
                    if "{}|\\".contains(c) { s.append("\\") }
                    s.append(c)
                }
            case .call(let call):
                s += "{" + call.name
                if !call.arguments.isEmpty { s += ":" + call.arguments.map(source).joined(separator: "|") }
                s += "}"
            }
        }
        return s
    }

    static func collectValueReferences(_ nodes: [TemplateNode], into refs: inout Set<String>) {
        for case .call(let call) in nodes {
            if call.name == "value", let name = call.literal(0) { refs.insert(name) }
            for argument in call.arguments { collectValueReferences(argument, into: &refs) }
        }
    }
}
