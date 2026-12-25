import Foundation
import KeyloomCore
import KeyloomTemplates

/// Espanso match files (https://espanso.org/docs/matches/basics/). A match is converted to a Keyloom template only when
/// every `{{variable}}` has an exact equivalent; otherwise its `replace` text is imported as plain text, unchanged,
/// with a warning that keeps the original YAML.
enum Espanso {
    static func candidates(_ text: String, warnings: inout [ImportWarning]) throws -> [Candidate] {
        let (root, lines) = try YAMLSubset.parse(text)
        guard let top = root.map else { throw ImportError("an Espanso match file is a mapping with a “matches:” list") }
        func source(_ n: YAMLNode) -> String { lines[n.lines.clamped(to: 0..<lines.count)].joined(separator: "\n") }

        var globals: [String: YAMLNode] = [:]
        for (key, value) in top {
            switch key {
            case "matches": continue
            case "global_vars":
                for v in value.list ?? [] { if let name = v["name"]?.string { globals[name] = v } }
            case "imports": warnings.append(ImportWarning(line: value.line, message: "“imports” aren't followed; import each file separately"))
            default: warnings.append(ImportWarning(line: value.line, message: "ignored top-level key “\(key)”"))
            }
        }
        guard let matches = top.first(where: { $0.key == "matches" })?.value.list else {
            throw ImportError("no “matches:” list found")
        }

        var out: [Candidate] = []
        for (n, m) in matches.enumerated() {
            let src = source(m)
            func warn(_ msg: String, rejected: Bool = false) {
                warnings.append(ImportWarning(record: n + 1, line: m.line, message: msg, source: src, rejected: rejected))
            }
            guard let entries = m.map else { warn("a match must be a mapping", rejected: true); continue }
            var triggers: [String] = []
            if let t = m["trigger"] { guard let s = t.string else { warn("trigger must be text", rejected: true); continue }; triggers.append(s) }
            if let t = m["triggers"] {
                guard let l = t.list, let s = Optional(l.compactMap(\.string)), s.count == l.count else { warn("triggers must be a list of text", rejected: true); continue }
                triggers += s
            }
            guard !triggers.isEmpty else {
                warn(m["regex"] != nil ? "regex triggers have no Keyloom equivalent" : "match has no trigger", rejected: true); continue
            }
            if m["image_path"] != nil { warn("“image_path” matches have no Keyloom equivalent", rejected: true); continue }
            var form: (String, Bool, String?)?
            if let f = m["form"] {
                guard let text = f.string else { warn("form must be text", rejected: true); continue }
                let converted = convertForm(text, fields: m["form_fields"])
                if let p = converted.2 { warn("form can't be converted faithfully: \(p)", rejected: true); continue }
                form = converted
            } else if m["form_fields"] != nil {
                warn("form_fields without form", rejected: true); continue
            }
            var replace = form?.0 ?? m["replace"]?.string
            if replace == nil, let k = ["markdown", "html"].first(where: { m[$0]?.string != nil }) {
                replace = m[k]!.string
                warn("\(k) formatting isn't supported; the \(k) source is imported as literal text")
            }
            guard let replace else { warn("match has no replace text", rejected: true); continue }

            var trig = Trigger.immediate
            if let w = m["word"] {
                guard let b = bool(w) else { warn("word must be true or false", rejected: true); continue }
                if b { trig = .delimiter }
            }
            if let k = ["left_word", "right_word"].first(where: { m[$0].flatMap(bool) == true }) {
                trig = .delimiter
                warn("\(k) is approximated by Keyloom's delimiter trigger (expands at a word boundary, after a delimiter)")
            }
            let handled: Set = ["trigger", "triggers", "replace", "label", "word", "vars", "left_word", "right_word", "markdown", "html",
                                "form", "form_fields"]
            for (k, _) in entries where !handled.contains(k) { warn("“\(k)” isn't supported and was ignored") }

            var vars = globals
            for v in m["vars"]?.list ?? [] { if let name = v["name"]?.string { vars[name] = v } }
            let (content, isTemplate, problem) = form ?? convert(replace, vars: vars)
            if let problem { warn("imported as plain text (typed exactly as written, {{…}} included): \(problem)") }

            let label = m["label"]?.string
            for t in triggers {
                let name = label.map { triggers.count > 1 ? "\($0) (\(t))" : $0 } ?? t
                out.append(Candidate(snippet: Snippet(name: name, shortcut: t, content: content, isTemplate: isTemplate, trigger: trig),
                                     record: n + 1, line: m.line, source: src))
            }
        }
        return out
    }

    /// Shorthand `form:` (https://espanso.org/docs/matches/forms/): the text is both layout and output, `[[name]]` is a
    /// field. First use → its definition ({field}/{textarea}/{select}/{multiselect}), later uses → {value:name}.
    /// The longer `vars: type: form` syntax still imports as plain text (see `variable`).
    static func convertForm(_ form: String, fields: YAMLNode?) -> (String, Bool, String?) {
        func fail(_ p: String) -> (String, Bool, String?) { (form, false, p) }
        if form.contains("{{") || form.contains("$|$") { return fail("{{…}} variables or $|$ inside a form") }
        if fields != nil && fields?.map == nil { return fail("form_fields must be a mapping") }
        func attributeLike(_ s: String) -> Bool { s == "required" || s.range(of: "^[a-z]+=", options: .regularExpression) != nil }
        var out = "", seen: Set<String> = []
        var rest = Substring(form)
        while let open = rest.range(of: "[[") {
            out += escapeText(rest[..<open.lowerBound])
            guard let close = rest[open.upperBound...].range(of: "]]") else { return fail("unclosed [[") }
            let name = String(rest[open.upperBound..<close.lowerBound])
            rest = rest[close.upperBound...]
            guard TemplateNames.isValid(name) else { return fail("field name “\(name)” isn't a valid Keyloom field name") }
            guard seen.insert(name).inserted else { out += "{value:\(name)}"; continue }
            let def = fields?[name]
            if let k = def?.map?.first(where: { !["type", "multiline", "default", "values", "trim_string_values", "separator"].contains($0.key) }) {
                return fail("field “\(name)” uses “\(k.key)”, which has no equivalent")
            }
            let defaultValue = def?["default"]?.string
            if let d = defaultValue, attributeLike(d) { return fail("default “\(d)” would read as a Keyloom attribute") }
            switch def?["type"]?.string ?? "text" {
            case "text":
                guard def?["values"] == nil, def?["separator"] == nil else { return fail("field “\(name)”: values on a text field") }
                var multiline = false
                if let m = def?["multiline"] {
                    guard let b = bool(m) else { return fail("field “\(name)”: multiline must be true or false") }
                    multiline = b
                }
                out += "{\(multiline ? "textarea" : "field"):\(name)" + (defaultValue.map { "|" + escapeArg($0[...]) } ?? "") + "}"
            case let type where type == "choice" || type == "list":
                if type == "list", let sep = def?["separator"]?.string, sep != ", " { return fail("field “\(name)”: separator “\(sep)” (Keyloom joins with “, ”)") }
                if type == "choice", def?["separator"] != nil { return fail("field “\(name)”: separator on a choice") }
                var options: [String]
                if let l = def?["values"]?.list {
                    options = l.compactMap(\.string)
                    guard options.count == l.count else { return fail("field “\(name)”: values must be text") }
                } else if let s = def?["values"]?.string {
                    guard def?["trim_string_values"].flatMap(bool) ?? true else { return fail("field “\(name)”: untrimmed values") }
                    options = s.split(separator: "\n").map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty }
                } else { return fail("field “\(name)” has no values") }
                guard (1...TemplateLimits.randomChoices).contains(options.count), !options.contains(where: attributeLike) else {
                    return fail("field “\(name)”: 1–100 options, none looking like a Keyloom attribute")
                }
                if let d = defaultValue, !options.contains(d) { return fail("field “\(name)”: default isn't one of the values") }
                let args = options.map { escapeArg($0[...]) } + (defaultValue.map { ["default=" + escapeArg($0[...])] } ?? [])
                out += "{\(type == "choice" ? "select" : "multiselect"):\(name)|" + args.joined(separator: "|") + "}"
            case let other:
                return fail("field “\(name)” has type “\(other)”")
            }
        }
        out += escapeText(rest)
        if seen.isEmpty { return (form, false, nil) }  // no fields: plain text, exactly as written
        do { _ = try TemplateCompiler.compile(out) } catch { return fail("the converted template is invalid: \(error)") }
        return (out, true, nil)
    }

    static func bool(_ n: YAMLNode) -> Bool? {
        switch n.string { case "true", "True", "TRUE": return true; case "false", "False", "FALSE": return false; default: return nil }
    }

    /// (content, isTemplate, problem). With a problem, content is the original text and isTemplate is false.
    static func convert(_ replace: String, vars: [String: YAMLNode]) -> (String, Bool, String?) {
        let cursorCount = replace.components(separatedBy: "$|$").count - 1
        guard replace.contains("{{") || cursorCount > 0 else { return (replace, false, nil) }
        func fail(_ p: String) -> (String, Bool, String?) { (replace, false, p) }
        if cursorCount > 1 { return fail("more than one $|$ cursor marker") }

        var out = ""
        var rest = Substring(replace)
        while !rest.isEmpty {
            let open = rest.range(of: "{{"), cursor = rest.range(of: "$|$")
            guard let next = [open, cursor].compactMap({ $0 }).min(by: { $0.lowerBound < $1.lowerBound }) else { out += escapeText(rest); break }
            out += escapeText(rest[..<next.lowerBound])
            if next == cursor { out += "{cursor}"; rest = rest[next.upperBound...]; continue }
            guard let close = rest[next.upperBound...].range(of: "}}") else { return fail("unclosed {{") }
            let name = rest[next.upperBound..<close.lowerBound].trimmingCharacters(in: .whitespaces)
            rest = rest[close.upperBound...]
            switch variable(name, vars) {
            case .success(let t): out += t
            case .failure(let e): return fail(e.description)
            }
        }
        do { _ = try TemplateCompiler.compile(out) } catch let e as TemplateError { return fail("the converted template is invalid: \(e)") } catch { return fail("\(error)") }
        return (out, true, nil)
    }

    static func variable(_ name: String, _ vars: [String: YAMLNode]) -> Result<String, ImportError> {
        guard let def = vars[name] else {
            return .failure(ImportError("{{\(name)}} isn't defined in this file (a form field, or a global variable from another file?)"))
        }
        let type = def["type"]?.string ?? "?"
        let params = def["params"]
        if let extra = def.map?.first(where: { !["name", "type", "params"].contains($0.key) }) {
            return .failure(ImportError("{{\(name)}} uses “\(extra.key)”, which has no equivalent"))
        }
        func scalars(_ n: YAMLNode?) -> [String] {
            guard let n else { return [] }
            if let s = n.string { return [s] }
            return (n.list ?? []).flatMap(scalars) + (n.map ?? []).flatMap { scalars($0.value) }
        }
        if scalars(params).contains(where: { $0.contains("{{") }) { return .failure(ImportError("{{\(name)}} refers to other variables")) }
        let unsupported = ImportError("{{\(name)}} is an Espanso “\(type)” variable, which has no exact Keyloom equivalent")
        switch type {
        case "echo":
            guard let v = params?["echo"]?.string else { return .failure(unsupported) }
            return .success(escapeText(v[...]))
        case "clipboard":
            return .success("{clipboard}")
        case "random":
            guard let l = params?["choices"]?.list, (1...TemplateLimits.randomChoices).contains(l.count) else { return .failure(unsupported) }
            let choices = l.compactMap(\.string)
            guard choices.count == l.count else { return .failure(unsupported) }
            return .success("{random:" + choices.map { escapeArg($0[...]) }.joined(separator: "|") + "}")
        case "date":
            guard let p = params, let f = p["format"]?.string, let format = strftimeToICU(f) else {
                return .failure(ImportError("{{\(name)}}: date format \(params?["format"]?.string.map { "“\($0)”" } ?? "missing") has no exact Keyloom equivalent"))
            }
            if p["locale"] != nil { return .failure(ImportError("{{\(name)}}: a per-variable locale has no Keyloom equivalent")) }
            if let k = p.map?.first(where: { !["format", "offset", "tz"].contains($0.key) }) {
                return .failure(ImportError("{{\(name)}}: date parameter “\(k.key)” has no equivalent"))
            }
            var offset = ""
            if let o = p["offset"]?.string {
                guard let secs = Int(o) else { return .failure(ImportError("{{\(name)}}: offset “\(o)” isn't a number of seconds")) }
                if secs != 0 {
                    // Espanso adds exact seconds, so never calendar days: +1d would be an hour off across a DST change.
                    let unit = [(3_600, "h"), (60, "m")].first { secs % $0.0 == 0 }
                    guard let unit, abs(secs / unit.0) <= 999_999 else {
                        return .failure(ImportError("{{\(name)}}: offset \(secs) s isn't a whole number of minutes"))
                    }
                    offset = (secs < 0 ? "-" : "+") + "\(abs(secs / unit.0))\(unit.1)"
                }
            }
            var tz = ""
            if let z = p["tz"]?.string {
                guard TimeZone(identifier: z) != nil else { return .failure(ImportError("{{\(name)}}: unknown time zone “\(z)”")) }
                tz = z
            }
            let args = [escapeArg(format[...]), offset, tz]
            return .success("{date:" + args.prefix(tz.isEmpty ? (offset.isEmpty ? 1 : 2) : 3).joined(separator: "|") + "}")
        default:
            return .failure(unsupported)
        }
    }

    /// strftime (Espanso uses chrono) → ICU pattern, only for directives with an exact equivalent; nil otherwise.
    static func strftimeToICU(_ f: String) -> String? {
        let map: [String: String] = [
            "Y": "yyyy", "y": "yy", "m": "MM", "-m": "M", "d": "dd", "-d": "d", "H": "HH", "-H": "H", "I": "hh", "-I": "h",
            "M": "mm", "-M": "m", "S": "ss", "-S": "s", "p": "a", "A": "EEEE", "a": "EEE", "B": "MMMM", "b": "MMM", "h": "MMM",
            "j": "DDD", "F": "yyyy-MM-dd", "T": "HH:mm:ss", "R": "HH:mm", "D": "MM/dd/yy", "z": "xx",
        ]
        var out = "", literal = ""
        func flush() {
            let q = literal.replacingOccurrences(of: "'", with: "''")
            out += literal.contains(where: { $0.isASCII && $0.isLetter }) ? "'\(q)'" : q
            literal = ""
        }
        var it = Array(f).makeIterator()
        while let c = it.next() {
            guard c == "%" else { literal.append(c); continue }
            guard var d = it.next().map(String.init) else { return nil }
            if d == "%" { literal.append("%"); continue }
            if d == "-" { guard let e = it.next() else { return nil }; d += String(e) }
            guard let icu = map[d] else { return nil }
            flush()
            out += icu
        }
        flush()
        return out.isEmpty ? nil : out
    }

    static func escapeText(_ s: Substring) -> String {
        var o = ""
        for c in s { if c == "\\" || c == "{" || c == "}" { o.append("\\") }; o.append(c) }
        return o
    }

    static func escapeArg(_ s: Substring) -> String {
        var o = ""
        for c in s { if c == "\\" || c == "{" || c == "}" || c == "|" { o.append("\\") }; o.append(c) }
        return o
    }
}
