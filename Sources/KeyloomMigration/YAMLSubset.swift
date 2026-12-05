import Foundation

/// A parsed YAML node with the 0-based line range it came from (for warnings that quote the original source).
struct YAMLNode {
    indirect enum Value {
        case null
        case scalar(String)
        case list([YAMLNode])
        case map([(key: String, value: YAMLNode)])
    }
    var value: Value
    var lines: Range<Int>
    var line: Int { lines.lowerBound + 1 }

    var string: String? { if case .scalar(let s) = value { return s }; return nil }
    var list: [YAMLNode]? { if case .list(let l) = value { return l }; return nil }
    var map: [(key: String, value: YAMLNode)]? { if case .map(let m) = value { return m }; return nil }
    subscript(key: String) -> YAMLNode? { map?.first { $0.key == key }?.value }
}

/// A strictly bounded subset of YAML: block mappings and sequences, plain/single/double-quoted scalars, literal (`|`) and
/// folded (`>`) block scalars with chomping, one-line flow sequences of scalars, and comments. Everything else
/// (anchors, aliases, tags, flow mappings, multi-line plain or quoted scalars, multiple documents) is rejected with
/// the line number, so nothing is ever guessed. Scalars stay strings; callers interpret them.
struct YAMLSubset {
    static let maxDepth = 32
    static let maxLineLength = 100_000
    static let maxNodes = 2_000_000

    let original: [String]
    private var lines: [String]
    private var i = 0
    private var nodes = 0

    static func parse(_ text: String) throws -> (root: YAMLNode, lines: [String]) {
        var p = try YAMLSubset(text)
        let root = try p.parseBlock(minIndent: 0, depth: 0)
        if let j = p.nextSignificant() { throw ImportError("unexpected content", line: j + 1) }
        return (root, p.original)
    }

    private init(_ text: String) throws {
        var ls = text.split(separator: "\n", omittingEmptySubsequences: false).map { $0.hasSuffix("\r") ? String($0.dropLast()) : String($0) }
        for (n, l) in ls.enumerated() {
            if l.count > Self.maxLineLength { throw ImportError("line is longer than \(Self.maxLineLength) characters", line: n + 1) }
        }
        if ls.first == "---" { ls[0] = "" }
        original = ls
        lines = ls
    }

    // MARK: lines

    private static func indent(_ l: String) -> Int { l.prefix { $0 == " " }.count }
    private static func content(_ l: String) -> Substring { l.drop { $0 == " " } }
    private static func isItem(_ c: Substring) -> Bool { c == "-" || c.hasPrefix("- ") }

    /// Skips blank and comment-only lines; returns the index of the next meaningful line.
    private mutating func nextSignificant() -> Int? {
        while i < lines.count {
            let c = Self.content(lines[i])
            if c.isEmpty || c.hasPrefix("#") { i += 1; continue }
            return i
        }
        return nil
    }

    private mutating func node(_ v: YAMLNode.Value, from start: Int) throws -> YAMLNode {
        nodes += 1
        if nodes > Self.maxNodes { throw ImportError("more than \(Self.maxNodes) YAML values") }
        return YAMLNode(value: v, lines: start..<max(start + 1, i))
    }

    private mutating func check(_ j: Int) throws {
        let c = Self.content(lines[j])
        if c.hasPrefix("\t") { throw ImportError("tabs can't be used for indentation in YAML", line: j + 1) }
        if c.hasPrefix("---") || c.hasPrefix("...") { throw ImportError("multiple YAML documents aren't supported", line: j + 1) }
        if c.hasPrefix("%") || c.hasPrefix("? ") { throw ImportError("YAML directives and complex keys aren't supported", line: j + 1) }
    }

    // MARK: blocks

    private mutating func parseBlock(minIndent: Int, depth: Int) throws -> YAMLNode {
        guard depth <= Self.maxDepth else { throw ImportError("nesting is deeper than \(Self.maxDepth) levels", line: i + 1) }
        guard let j = nextSignificant(), Self.indent(lines[j]) >= minIndent else { return try node(.null, from: i) }
        try check(j)
        let n = Self.indent(lines[j])
        return Self.isItem(Self.content(lines[j])) ? try parseList(n, depth: depth) : try parseMap(n, depth: depth)
    }

    private mutating func parseList(_ n: Int, depth: Int) throws -> YAMLNode {
        let start = i
        var items: [YAMLNode] = []
        while let j = nextSignificant(), Self.indent(lines[j]) == n, Self.isItem(Self.content(lines[j])) {
            try check(j)
            let line = lines[j]
            let afterDash = line.dropFirst(n + 1)
            let rest = Self.stripComment(afterDash.drop { $0 == " " })
            let column = n + 1 + afterDash.prefix { $0 == " " }.count
            var item: YAMLNode
            let nested = try Self.isItem(rest[...]) || Self.splitKey(rest[...], line: j) != nil
            if rest.isEmpty {
                i = j + 1
                item = try parseBlock(minIndent: n + 1, depth: depth + 1)
            } else if nested {
                // `- key: v` / `- - x`: blank out the dash so the rest is a block at its own column.
                lines[j] = String(repeating: " ", count: column) + line.dropFirst(column)
                item = try parseBlock(minIndent: column, depth: depth + 1)
            } else {
                i = j + 1
                item = try parseInline(rest, parentIndent: n, line: j, depth: depth + 1)
            }
            item.lines = j..<max(j + 1, i)
            items.append(item)
        }
        if let k = nextSignificant(), Self.indent(lines[k]) > n { throw ImportError("unexpected indentation", line: k + 1) }
        return try node(.list(items), from: start)
    }

    private mutating func parseMap(_ n: Int, depth: Int) throws -> YAMLNode {
        let start = i
        var entries: [(key: String, value: YAMLNode)] = []
        var seen: Set<String> = []
        while let j = nextSignificant(), Self.indent(lines[j]) == n, !Self.isItem(Self.content(lines[j])) {
            try check(j)
            let c = Self.stripComment(Self.content(lines[j]))
            guard let (key, rest) = try Self.splitKey(c[...], line: j) else {
                throw ImportError("expected “key: value” (multi-line plain values aren't supported)", line: j + 1)
            }
            guard seen.insert(key).inserted else { throw ImportError("duplicate key “\(key)”", line: j + 1) }
            i = j + 1
            let value: YAMLNode
            if rest.isEmpty {
                if let k = nextSignificant(), Self.indent(lines[k]) > n {
                    value = try parseBlock(minIndent: n + 1, depth: depth + 1)
                } else if let k = nextSignificant(), Self.indent(lines[k]) == n, Self.isItem(Self.content(lines[k])) {
                    value = try parseList(n, depth: depth + 1)
                } else {
                    value = try node(.null, from: j)
                }
            } else {
                value = try parseInline(rest, parentIndent: n, line: j, depth: depth + 1)
            }
            entries.append((key, value))
        }
        if let k = nextSignificant(), Self.indent(lines[k]) > n {
            throw ImportError("unexpected indentation (multi-line plain values aren't supported; use | or quotes)", line: k + 1)
        }
        return try node(.map(entries), from: start)
    }

    // MARK: inline values

    private mutating func parseInline(_ v: String, parentIndent n: Int, line j: Int, depth: Int) throws -> YAMLNode {
        guard depth <= Self.maxDepth else { throw ImportError("nesting is deeper than \(Self.maxDepth) levels", line: j + 1) }
        switch v.first {
        case "|", ">": return try node(.scalar(try blockScalar(header: v, parentIndent: n, line: j)), from: j)
        case "\"", "'":
            let (s, end) = try Self.quoted(v[...], line: j)
            guard v[end...].allSatisfy({ $0 == " " }) else { throw ImportError("unexpected text after a quoted value", line: j + 1) }
            return try node(.scalar(s), from: j)
        case "[":
            guard v.hasSuffix("]") else { throw ImportError("flow sequences must be on one line", line: j + 1) }
            return try node(.list(try Self.flowItems(v.dropFirst().dropLast(), line: j).map { try node(.scalar($0), from: j) }), from: j)
        case "{": throw ImportError("flow mappings ({…}) aren't supported; quote the value if it is text", line: j + 1)
        case "&", "*", "!": throw ImportError("YAML anchors, aliases and tags aren't supported", line: j + 1)
        case "%", "@", "`": throw ImportError("a plain value can't start with “\(v.first!)”; quote it", line: j + 1)
        default: return try node(.scalar(v), from: j)
        }
    }

    private mutating func blockScalar(header: String, parentIndent n: Int, line j: Int) throws -> String {
        let folded = header.first == ">"
        let chomp = header.dropFirst()
        guard chomp.isEmpty || chomp == "-" || chomp == "+" else {
            throw ImportError("block scalar indicator “\(header)” isn't supported (use |, |-, |+, >, >- or >+)", line: j + 1)
        }
        var raw: [String] = []
        var blockIndent: Int?
        while i < lines.count {
            let l = lines[i]
            if l.allSatisfy({ $0 == " " || $0 == "\t" }) { raw.append(""); i += 1; continue }
            let ind = Self.indent(l)
            if blockIndent == nil { if ind <= n { break }; blockIndent = ind }
            if ind < blockIndent! { break }
            raw.append(String(l.dropFirst(blockIndent!)))
            i += 1
        }
        var trailing = 0
        while raw.last == "" { raw.removeLast(); trailing += 1 }
        var out = ""
        if folded {
            var prevNormal = false, breaks = 0, started = false
            for l in raw {
                if l.isEmpty { breaks += 1; continue }
                let normal = !l.hasPrefix(" ") && !l.hasPrefix("\t")
                if started {
                    out += breaks > 0 ? String(repeating: "\n", count: prevNormal && normal ? breaks : breaks + 1) : (prevNormal && normal ? " " : "\n")
                } else {
                    out += String(repeating: "\n", count: breaks)
                }
                out += l; prevNormal = normal; breaks = 0; started = true
            }
        } else {
            out = raw.joined(separator: "\n")
        }
        if raw.isEmpty { return chomp == "+" ? String(repeating: "\n", count: trailing) : "" }
        switch chomp {
        case "-": return out
        case "+": return out + String(repeating: "\n", count: trailing + 1)
        default: return out + "\n"
        }
    }

    // MARK: lexical helpers

    /// Removes a trailing comment: `#` at the start or after whitespace, outside quotes. Quotes count only where a value starts.
    static func stripComment(_ s: Substring) -> String {
        var out = ""
        var quote: Character?
        var prev: Character = " "
        var lastNonSpace: Character?
        var it = Array(s).makeIterator()
        while let c = it.next() {
            if let q = quote {
                out.append(c)
                if q == "\"" && c == "\\" { if let n = it.next() { out.append(n) }; continue }
                if c == q { quote = nil }
            } else if c == "#" && (prev == " " || prev == "\t") {
                break
            } else {
                if (c == "\"" || c == "'") && (lastNonSpace == nil || ":-[,".contains(lastNonSpace!)) { quote = c }
                out.append(c)
            }
            prev = c
            if c != " " { lastNonSpace = c }
        }
        while out.last == " " || out.last == "\t" { out.removeLast() }
        return out
    }

    /// `key: rest` → (key, rest) or nil if the text isn't a mapping entry.
    static func splitKey(_ s: Substring, line j: Int) throws -> (String, String)? {
        var key: String, after: Substring
        if s.first == "\"" || s.first == "'" {
            guard let (k, end) = try? quoted(s, line: j) else { return nil }
            key = k; after = s[end...].drop { $0 == " " }
            guard after.first == ":" else { return nil }
            after = after.dropFirst()
        } else {
            var idx = s.startIndex
            while true {
                guard let colon = s[idx...].firstIndex(of: ":") else { return nil }
                let next = s.index(after: colon)
                if next == s.endIndex || s[next] == " " { key = String(s[..<colon]); after = s[next...]; break }
                idx = next
            }
            key = key.trimmingCharacters(in: .whitespaces)
            if key.isEmpty || key.hasPrefix("[") || key.hasPrefix("{") { return nil }
        }
        guard after.isEmpty || after.first == " " else { return nil }
        return (key, after.trimmingCharacters(in: .whitespaces))
    }

    /// A quoted scalar starting at `s.startIndex`; returns the value and the index after the closing quote.
    static func quoted(_ s: Substring, line j: Int) throws -> (String, Substring.Index) {
        let q = s.first!
        var out = ""
        var idx = s.index(after: s.startIndex)
        while idx < s.endIndex {
            let c = s[idx]
            idx = s.index(after: idx)
            if c == q {
                if q == "'", idx < s.endIndex, s[idx] == "'" { out.append("'"); idx = s.index(after: idx); continue }
                return (out, idx)
            }
            guard q == "\"", c == "\\" else { out.append(c); continue }
            guard idx < s.endIndex else { break }
            let e = s[idx]
            idx = s.index(after: idx)
            switch e {
            case "\\", "\"", "/", " ": out.append(e)
            case "n": out.append("\n")
            case "t": out.append("\t")
            case "r": out.append("\r")
            case "0": out.append("\0")
            case "a": out.append("\u{07}")
            case "b": out.append("\u{08}")
            case "e": out.append("\u{1B}")
            case "f": out.append("\u{0C}")
            case "v": out.append("\u{0B}")
            case "x", "u", "U":
                let len = e == "x" ? 2 : e == "u" ? 4 : 8
                guard s.distance(from: idx, to: s.endIndex) >= len, let v = UInt32(s[idx..<s.index(idx, offsetBy: len)], radix: 16),
                      let scalar = Unicode.Scalar(v) else { throw ImportError("invalid \\\(e) escape", line: j + 1) }
                out.unicodeScalars.append(scalar)
                idx = s.index(idx, offsetBy: len)
            default: throw ImportError("unsupported escape \\\(e) in a double-quoted value", line: j + 1)
            }
        }
        throw ImportError("unterminated quoted value (multi-line quoted values aren't supported; use |)", line: j + 1)
    }

    static func flowItems(_ s: Substring, line j: Int) throws -> [String] {
        var items: [String] = []
        var rest = s.drop { $0 == " " }
        while !rest.isEmpty {
            var item: String
            if rest.first == "\"" || rest.first == "'" {
                let (v, end) = try quoted(rest, line: j)
                item = v; rest = rest[end...].drop { $0 == " " }
                guard rest.isEmpty || rest.first == "," else { throw ImportError("expected “,” in a flow sequence", line: j + 1) }
            } else {
                let end = rest.firstIndex(of: ",") ?? rest.endIndex
                item = rest[..<end].trimmingCharacters(in: .whitespaces)
                if item.contains(where: { "[]{}".contains($0) }) { throw ImportError("nested flow collections aren't supported", line: j + 1) }
                rest = rest[end...]
            }
            items.append(item)
            if rest.first == "," { rest = rest.dropFirst().drop { $0 == " " } }
        }
        return items
    }
}
