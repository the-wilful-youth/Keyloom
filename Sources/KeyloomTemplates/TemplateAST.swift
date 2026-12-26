import Foundation

/// Syntax tree of a template (docs/user-guide/templates.md). Immutable; built once per snippet by `TemplateCompiler`.
public enum TemplateNode: Equatable, Sendable {
    case text(String)
    case call(TemplateCall)
}

public struct TemplateCall: Equatable, Sendable {
    public let name: String
    /// Each argument is a sequence of nodes (text and nested calls). `{f}` has none; `{f:}` has one empty argument.
    public let arguments: [[TemplateNode]]
    /// Character offset of the opening brace, for error messages.
    public let position: Int

    /// The argument as plain text, if it contains no nested calls.
    func literal(_ i: Int) -> String? {
        guard i < arguments.count else { return nil }
        var s = ""
        for node in arguments[i] {
            guard case .text(let t) = node else { return nil }
            s += t
        }
        return s
    }
}

/// A validated template plus what it needs at evaluation time, so the agent can prepare only that.
public struct CompiledTemplate: Equatable, Sendable {
    public let source: String
    public let nodes: [TemplateNode]
    /// Shortcuts referenced with `{snippet:…}` directly by this template.
    public let snippetReferences: Set<String>
    public let usesClipboard: Bool
    public let usesCounters: Bool
    public let hasCursor: Bool
    /// Form fields, in order of first definition, one per name (repeated definitions are merged).
    public let fields: [TemplateField]
    /// `{note:…}` texts, shown in the form panel above the fields; never typed.
    public var notes: [String] = []
    /// True when evaluating needs form input.
    public var isInteractive: Bool { !fields.isEmpty }
}

public enum TemplateLimits {
    public static let sourceLength = 20_000
    public static let nestingDepth = 16
    public static let snippetDepth = 8
    public static let evaluatedExpressions = 10_000
    public static let outputLength = 20_000
    /// Second cap in UTF-16 units: one grapheme cluster can carry thousands of combining marks (S-02).
    public static let sourceUTF16 = 40_000
    public static let outputUTF16 = 40_000
    public static let evaluationSeconds = 0.25
    public static let randomChoices = 100
    public static let counterWidth = 18
    public static let nameLength = 64
    /// Items one `{each}` may iterate over.
    public static let eachItems = 100
    /// Options of one select, radio or multiselect field.
    public static let fieldOptions = 100
    /// Fields in one chain of `if=` / `requiredif=` dependencies (a → b → c is 3).
    public static let fieldConditionDepth = 32
    /// Decimal places accepted by `{round}`.
    public static let roundPlaces = 10
}

/// A structured error: message plus the character offset it refers to (nil for evaluation-time errors without one).
public struct TemplateError: Error, Equatable, CustomStringConvertible, Sendable {
    public let message: String
    public let position: Int?

    public init(_ message: String, at position: Int? = nil) {
        self.message = message
        self.position = position
    }

    public var description: String { message }

    /// "line 2, column 5: message" for a source text.
    public func located(in source: String) -> String {
        guard let position else { return message }
        var line = 1, column = 1
        for (i, ch) in source.enumerated() {
            if i == position { break }
            if ch == "\n" { line += 1; column = 1 } else { column += 1 }
        }
        return "line \(line), column \(column): \(message)"
    }
}

/// Variable and counter names: a letter, then up to 63 letters, digits, `_`, `-` or `.`.
public enum TemplateNames {
    public static func isValid(_ name: String) -> Bool {
        guard let first = name.unicodeScalars.first, name.count <= TemplateLimits.nameLength,
              first.properties.isAlphabetic, first.isASCII else { return false }
        return name.unicodeScalars.allSatisfy { $0.isASCII && (CharacterSet.alphanumerics.contains($0) || "_-.".unicodeScalars.contains($0)) }
    }
}
