import Foundation

/// Internal typed value of an expression (docs/user-guide/templates.md, "Values and coercion").
/// Every expression produces one; output is always its text form.
enum Value: Equatable {
    case text(String)
    /// `places` is set by `round` so `{round:2.5|2}` prints `2.50`; other arithmetic clears it.
    case number(Decimal, places: Int?)
    case bool(Bool)
    case list([String])
    /// A field without a value in placeholder (preview) mode. Renders as `‹label›`, acts like empty text in
    /// conditions and propagates through arithmetic.
    case missing(String)

    init(_ value: TemplateFieldValue) {
        switch value {
        case .text(let s): self = .text(s)
        case .list(let l): self = .list(l)
        case .bool(let b): self = .bool(b)
        }
    }

    /// The text that is inserted.
    var text: String {
        switch self {
        case .text(let s): return s
        case .number(let d, let places): return TemplateNumber.format(d, places: places)
        case .bool(let b): return b ? "yes" : "no"
        case .list(let l): return l.joined(separator: ", ")
        case .missing(let label): return "‹\(label)›"
        }
    }

    /// The text seen by comparisons and string tests: a missing value is empty text.
    var operand: String {
        if case .missing = self { return "" }
        return text
    }

    var isMissing: Bool {
        if case .missing = self { return true }
        return false
    }

    /// Text and lists are empty when they have no content (whitespace-only text counts as empty). Numbers and
    /// booleans are never empty.
    var isEmpty: Bool {
        switch self {
        case .text(let s): return s.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        case .list(let l): return l.isEmpty
        case .missing: return true
        case .number, .bool: return false
        }
    }

    var isTruthy: Bool {
        switch self {
        case .number(let d, _): return !d.isZero
        case .bool(let b): return b
        default: return !isEmpty
        }
    }

    /// Numbers, and text that is a valid number. Booleans and lists are never numbers.
    var number: Decimal? {
        switch self {
        case .number(let d, _): return d
        case .text(let s): return TemplateNumber.parse(s)
        default: return nil
        }
    }
}

/// Decimal parsing and formatting, independent of the user's locale: `.` is the decimal point, no grouping.
enum TemplateNumber {
    private static let posix = Locale(identifier: "en_US_POSIX")

    /// `[+|-] digits [. digits]` (or `.5`), surrounding spaces allowed, at most 38 digits. Anything else is nil.
    static func parse(_ raw: String) -> Decimal? {
        let s = raw.trimmingCharacters(in: .whitespaces)
        guard !s.isEmpty, s.count <= 40 else { return nil }
        var digits = 0, dots = 0
        for (i, c) in s.enumerated() {
            if c == "+" || c == "-" {
                guard i == 0 else { return nil }
            } else if c == "." {
                dots += 1
                guard dots == 1 else { return nil }
            } else if c.isASCII, c.isNumber {
                digits += 1
            } else {
                return nil
            }
        }
        guard digits > 0, digits <= 38 else { return nil }
        return Decimal(string: s, locale: posix)
    }

    static func format(_ d: Decimal, places: Int?) -> String {
        var s = d.description
        guard let places, places > 0 else { return s }
        if let dot = s.firstIndex(of: ".") {
            let fraction = s.distance(from: dot, to: s.endIndex) - 1
            if fraction < places { s += String(repeating: "0", count: places - fraction) }
        } else {
            s += "." + String(repeating: "0", count: places)
        }
        return s
    }

    /// Decimal arithmetic yields NaN on overflow; turn that into an evaluation error.
    static func checked(_ d: Decimal, _ call: TemplateCall) throws -> Decimal {
        guard !d.isNaN else { throw TemplateError("{\(call.name)}: the result is out of range", at: call.position) }
        return d
    }
}
