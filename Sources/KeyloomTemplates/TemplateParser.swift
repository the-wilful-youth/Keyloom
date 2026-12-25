import Foundation

/// Recursive-descent parser (no regular expressions), with escapes and nesting. It reads Unicode scalars, so a brace,
/// pipe or backslash followed by a combining mark or emoji modifier (one grapheme) is still syntax; error positions
/// are character (grapheme) offsets, as `TemplateError.located(in:)` counts them.
struct TemplateParser {
    private let chars: [Unicode.Scalar]
    /// Character offset of each scalar.
    private let positions: [Int]
    private var i = 0

    init(_ source: String) {
        var chars: [Unicode.Scalar] = [], positions: [Int] = []
        for (n, c) in source.enumerated() {
            for scalar in c.unicodeScalars { chars.append(scalar); positions.append(n) }
        }
        self.chars = chars
        self.positions = positions
    }

    static func parse(_ source: String) throws -> [TemplateNode] {
        guard source.utf16.count <= TemplateLimits.sourceUTF16, source.count <= TemplateLimits.sourceLength else {
            throw TemplateError("the template is longer than \(TemplateLimits.sourceLength) characters")
        }
        var p = TemplateParser(source)
        return try p.sequence(inArgument: false, depth: 0)
    }

    private static let escapable: Set<Unicode.Scalar> = ["{", "}", "|", "\\"]

    private mutating func sequence(inArgument: Bool, depth: Int) throws -> [TemplateNode] {
        var nodes: [TemplateNode] = []
        var text = ""
        func flush() { if !text.isEmpty { nodes.append(.text(text)); text = "" } }
        while i < chars.count {
            let c = chars[i]
            if c == "\\", i + 1 < chars.count, Self.escapable.contains(chars[i + 1]) {
                text.unicodeScalars.append(chars[i + 1]); i += 2; continue
            }
            if c == "{" { flush(); nodes.append(.call(try call(depth: depth + 1))); continue }
            if c == "}" {
                if inArgument { break }
                throw TemplateError("unmatched “}”; write \\} for a literal brace", at: positions[i])
            }
            if c == "|" && inArgument { break }
            text.unicodeScalars.append(c); i += 1
        }
        flush()
        return nodes
    }

    private mutating func call(depth: Int) throws -> TemplateCall {
        let position = positions[i]
        guard depth <= TemplateLimits.nestingDepth else {
            throw TemplateError("expressions are nested more than \(TemplateLimits.nestingDepth) levels deep", at: position)
        }
        i += 1 // "{"
        var name = ""
        while i < chars.count, chars[i].isASCII, case let a = chars[i].value, (a >= 97 && a <= 122) || (!name.isEmpty && ((a >= 48 && a <= 57) || a == 95)) {
            name.unicodeScalars.append(chars[i]); i += 1
        }
        guard !name.isEmpty else {
            throw TemplateError("expected a function name after “{”; write \\{ for a literal brace", at: position)
        }
        var arguments: [[TemplateNode]] = []
        if i < chars.count, chars[i] == ":" {
            i += 1
            while true {
                arguments.append(try sequence(inArgument: true, depth: depth))
                if i < chars.count, chars[i] == "|" { i += 1; continue }
                break
            }
        }
        guard i < chars.count else { throw TemplateError("“{\(name)” is never closed with “}”", at: position) }
        guard chars[i] == "}" else {
            throw TemplateError("unexpected “\(chars[i])” after “{\(name)”; expected “:” or “}”", at: positions[i])
        }
        i += 1
        return TemplateCall(name: name, arguments: arguments, position: position)
    }
}

/// Lightweight highlighting spans for the editor, in UTF-16 offsets (NSRange-compatible). Tolerates invalid input.
public enum TemplateSyntax {
    public enum Kind: Sendable { case brace, name, separator, escape }
    public struct Span: Equatable, Sendable {
        public let location: Int
        public let length: Int
        public let kind: Kind
    }

    public static func spans(_ source: String) -> [Span] {
        var spans: [Span] = []
        var depth = 0
        var offset = 0 // UTF-16
        let chars = Array(source.unicodeScalars) // scalars, like the parser
        var i = 0
        while i < chars.count {
            let c = chars[i], len = UTF16.width(c)
            if c == "\\", i + 1 < chars.count, "{}|\\".unicodeScalars.contains(chars[i + 1]) {
                let l = len + UTF16.width(chars[i + 1])
                spans.append(Span(location: offset, length: l, kind: .escape))
                offset += l; i += 2; continue
            }
            if c == "{" {
                depth += 1
                spans.append(Span(location: offset, length: len, kind: .brace))
                offset += len; i += 1
                let nameStart = offset
                while i < chars.count, chars[i].isASCII, chars[i].properties.isAlphabetic || chars[i].properties.numericType != nil || chars[i] == "_" {
                    offset += 1; i += 1
                }
                if offset > nameStart { spans.append(Span(location: nameStart, length: offset - nameStart, kind: .name)) }
                if i < chars.count, chars[i] == ":" { spans.append(Span(location: offset, length: 1, kind: .separator)); offset += 1; i += 1 }
                continue
            }
            if c == "}" && depth > 0 { depth -= 1; spans.append(Span(location: offset, length: len, kind: .brace)) }
            else if c == "|" && depth > 0 { spans.append(Span(location: offset, length: len, kind: .separator)) }
            offset += len; i += 1
        }
        return spans
    }
}
