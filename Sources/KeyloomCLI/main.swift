// keyloom — short-lived snippet management CLI. Opens the database, runs one command, notifies the agent, exits.
import Foundation
import KeyloomCore
import KeyloomMigration
import KeyloomService
import KeyloomStorage
import KeyloomTemplates
import notify

// Before anything opens a database: an invalid test-isolation marker stops the CLI (fail closed).
TestIsolation.enforce("keyloom")

// The bundled CLI reports its Keyloom.app's version; a bare development build has no bundle to read.
let version = Bundle.main.object(forInfoDictionaryKey: "KeyloomVersion") as? String ?? "development build"

enum ExitCode: Int32 { case ok = 0, error = 1, usage = 2, notFound = 3, invalid = 4, storage = 5 }

struct Failure: Error {
    let code: ExitCode
    let message: String
    init(_ code: ExitCode, _ message: String) { self.code = code; self.message = message }
}

let help = """
keyloom \(version) — manage Keyloom snippets

USAGE: keyloom <command> [arguments]

COMMANDS
  add --shortcut S (--content TEXT | --content-file PATH | --content -) [--name N]
      [--description D] [--folder F] [--trigger immediate|delimiter] [--disabled] [--template]
  list [--folder F]                 List snippets
  show <ref>                        Show one snippet (ref = shortcut, id or id prefix)
  edit <ref> [--shortcut S] [--content… ] [--name N] [--description D] [--folder F] [--trigger T]
      [--template | --plain]            (templates: docs/user-guide/templates.md; --folder "" unfiles)
  delete <ref>                      Delete (the content is erased; not undoable)
  enable <ref>… | disable <ref>…
  search <text>                     Case-insensitive search in all text fields
  move <ref> <folder> | move <ref> --unfiled
  folder list | add NAME | rename NAME NEW | delete NAME
                                    Deleting a folder keeps its snippets (they become unfiled)
  var list | set NAME VALUE [--synced|--no-synced] [--sensitive|--no-sensitive] | unset NAME
                                    Template variables ({var:NAME}). VALUE - reads it from standard input
                                    (keeps secrets out of shell history). Flags left out keep their value;
                                    sensitive variables stay out of exports and backups unless named
  counter list | set NAME VALUE | reset NAME
                                    Template counters; the next use inserts VALUE + 1
  template check <ref> | template check --file PATH
                                    Compile a template; errors show line and column; lists form fields
  exclude list | add BUNDLE_ID [NAME] | remove BUNDLE_ID
                                    Apps in which snippets never expand
  import [--format auto|keyloom|csv|tsv|espanso|macos|textblaze] [--dry-run] [--skip-invalid]
      [--include-variables] [--include-counters] FILE
                                    All-or-nothing import with warnings (docs/user-guide/migration.md). Records that
                                    can't be imported fail the import unless --skip-invalid is given.
                                    Variables/counters in Keyloom archives are imported only when asked
  export [--format keyloom|csv] [FILE] [--snippets REF…] [--variables NAME…] [--counters]
                                    Export snippets (all by default; stdout if no file). Put FILE before
                                    the lists. Variables are exported only when named, counters when asked.
                                    CSV is exact: spreadsheet apps may run cells starting with = + - @
                                    as formulas, so don't open CSV from untrusted sources in one
  backup FILE [--include-sensitive] Consistent copy of the database (0600; FILE must not exist).
                                    Sensitive variables are left out unless --include-sensitive
  restore FILE [--yes]              Replace the database with a backup (validated first; the current
                                    database is kept as .before-restore-<time>). Stop the agent first
  sync status [--show-recovery-code] | setup FOLDER [--name N] [--show-recovery-code]
     | join FOLDER --recovery-code CODE|- [--name N] | now | conflicts
     | resolve ID keep-local|keep-remote|keep-both | devices | remove-device ID [--show-recovery-code]
     | rotate-key [--show-recovery-code] | disable [--forget-key]
                                    Experimental encrypted folder sync, not part of the supported 1.0 features
                                    (docs/user-guide/sync.md). The recovery code is printed only
                                    with --show-recovery-code; `--recovery-code -` reads it from stdin
  status                            Database and agent status
  doctor [--repair]                 Check database health; --repair recovers a corrupt database
  reload [--wait [seconds]]         Ask the running agent to reload (and wait for it)
  agent status|start|stop|restart|enable|disable|uninstall
                                    Agent control. enable/disable = start at login; uninstall removes
                                    the background job. Login items need the keyloom inside Keyloom.app
                                    (Keyloom.app/Contents/MacOS/keyloom)
  help | version

  --content - reads the content from standard input (use for multiline text).
  In --content TEXT, \\n is a newline, \\t a tab and \\\\ a backslash (C:\\\\new types C:\\new); any
  other backslash is kept as typed.
  Database: ~/Library/Application Support/Keyloom/keyloom.sqlite3 (override with KEYLOOM_DB).

EXIT CODES
  0 ok, 1 error, 2 usage, 3 not found, 4 invalid/conflict, 5 storage/corruption
"""

// MARK: argument parsing

struct Args {
    var options: [String: String] = [:]
    var flags: Set<String> = []
    var positional: [String] = []
    /// `--name V1 V2 …`: values up to the next `--option`.
    var lists: [String: [String]] = [:]

    init(_ raw: ArraySlice<String>, valued: Set<String>, flags allowedFlags: Set<String> = [], lists multi: Set<String> = []) throws {
        var rest = raw
        while let a = rest.popFirst() {
            guard a.hasPrefix("--"), a != "--" else { positional.append(a); continue }
            var name = String(a.dropFirst(2)), value: String?
            if let eq = name.firstIndex(of: "=") { value = String(name[name.index(after: eq)...]); name = String(name[..<eq]) }
            if multi.contains(name), value == nil {
                let values = rest.prefix { !$0.hasPrefix("--") }
                guard !values.isEmpty else { throw Failure(.usage, "--\(name) needs at least one value") }
                lists[name, default: []] += values
                rest = rest.dropFirst(values.count)
            } else if valued.contains(name) {
                guard let v = value ?? rest.popFirst() else { throw Failure(.usage, "--\(name) needs a value") }
                options[name] = v
            } else if allowedFlags.contains(name), value == nil {
                flags.insert(name)
            } else {
                throw Failure(.usage, "unknown option --\(name)")
            }
        }
    }

    func one(_ what: String) throws -> String {
        guard positional.count == 1 else { throw Failure(.usage, "expected exactly one \(what)") }
        return positional[0]
    }
}

func readContent(_ a: Args) throws -> String? {
    if let path = a.options["content-file"] {
        guard a.options["content"] == nil else { throw Failure(.usage, "use either --content or --content-file") }
        do { return try String(contentsOfFile: path, encoding: .utf8) } catch { throw Failure(.error, "cannot read \(path): \(error.localizedDescription)") }
    }
    guard let c = a.options["content"] else { return nil }
    if c == "-" {
        let data = FileHandle.standardInput.readDataToEndOfFile()
        guard let s = String(data: data, encoding: .utf8) else { throw Failure(.invalid, "standard input is not UTF-8") }
        return s
    }
    return decodeEscapes(c)
}

/// Shells can't easily pass real newlines: in --content, \n is a newline, \t a tab and \\ one backslash (read left
/// to right); any other backslash is kept as typed.
func decodeEscapes(_ s: String) -> String {
    var out = "", escaped = false
    for c in s {
        if escaped {
            switch c {
            case "n": out.append("\n")
            case "t": out.append("\t")
            case "\\": out.append("\\")
            default: out.append("\\"); out.append(c)
            }
            escaped = false
        } else if c == "\\" {
            escaped = true
        } else {
            out.append(c)
        }
    }
    if escaped { out.append("\\") }
    return out
}

func trigger(_ a: Args) throws -> Trigger? {
    guard let t = a.options["trigger"] else { return nil }
    guard let v = Trigger(rawValue: t) else { throw Failure(.usage, "--trigger must be immediate or delimiter") }
    return v
}

func emptyToNil(_ s: String?) -> String?? { s.map { $0.isEmpty ? nil : $0 } }

// MARK: helpers

/// Commands that only read use `.readOnly`: the file is never created, migrated or written (an older schema is read
/// through an in-memory upgrade). Writes migrate in place, keeping the original as `.before-v<N>-<time>`.
/// The exclusive maintenance lock (DatabaseMaintenanceLock) for `restore` and `doctor --repair`, held until this
/// short-lived process exits. Ordinary writes hold the shared lock through their read-write SnippetStore. Neither
/// waits: a conflict is reported and nothing is written.
var databaseAccess: DatabaseMaintenanceLock?

func holdExclusiveDatabaseAccess() throws {
    let lock: DatabaseMaintenanceLock?
    do { lock = try DatabaseMaintenanceLock.tryAcquire(forDatabase: SnippetStore.defaultURL(), .exclusive) } catch let e as StoreError { throw storeFailure(e) }
    guard let lock else {
        throw Failure(.storage, "another Keyloom process is using the database (a keyloom command, the agent, or Keyloom itself); try again when it has finished")
    }
    databaseAccess = lock
}

func openStore(_ mode: SnippetStore.OpenMode = .readWrite) throws -> SnippetStore {
    let store: SnippetStore
    do { store = try SnippetStore(mode: mode) } catch let e as StoreError { throw storeFailure(e) }
    if let kept = store.keptBeforeMigration {
        fputs("note: upgraded the database to schema v\(SnippetStore.schemaVersion); the original is kept at \(kept.path)\n", stderr)
    }
    return store
}

/// Subcommands named `list` only read.
func listMode(_ raw: ArraySlice<String>) -> SnippetStore.OpenMode { raw.first == "list" ? .readOnly : .readWrite }

func storeFailure(_ e: StoreError) -> Failure {
    switch e {
    case .notFound: return Failure(.notFound, e.description)
    case .conflict, .invalid: return Failure(.invalid, e.description)
    case .corrupt: return Failure(.storage, "\(e.description)\nRun `keyloom doctor --repair` to recover readable snippets.")
    case .sqlite(let code, _) where code & 0xFF == 8: // SQLITE_READONLY*: e.g. a hot journal a read-only open can't roll back
        return Failure(.storage, "\(e.description)\nA previous change was interrupted; run any change (or open Keyloom) to recover it first.")
    case .newerSchema, .sqlite: return Failure(.storage, e.description)
    }
}

/// Shortcut, full id, or unique id prefix (≥ 4 characters, as printed by `list`).
func resolve(_ ref: String, in store: SnippetStore) throws -> Snippet {
    if let s = try store.find(ref) { return s }
    if ref.count >= 4, ref.allSatisfy({ $0.isHexDigit || $0 == "-" }) {
        let hits = try store.all().filter { $0.id.uuidString.lowercased().hasPrefix(ref.lowercased()) }
        if hits.count == 1 { return hits[0] }
        if hits.count > 1 { throw Failure(.usage, "id prefix \(ref) is ambiguous (\(hits.count) matches)") }
    }
    throw Failure(.notFound, "no snippet \(ref)")
}

func shortID(_ s: Snippet) -> String { String(s.id.uuidString.lowercased().prefix(8)) }

func preview(_ text: String, _ n: Int = 40) -> String {
    let line = text.replacingOccurrences(of: "\n", with: "⏎").replacingOccurrences(of: "\t", with: "⇥")
    return line.count > n ? String(line.prefix(n - 1)) + "…" : line
}

func pad(_ s: String, _ n: Int) -> String { s.count >= n ? s : s + String(repeating: " ", count: n - s.count) }

func printTable(_ rows: [Snippet]) {
    guard !rows.isEmpty else { print("(no snippets)"); return }
    let w = min(24, max(8, rows.map(\.shortcut.count).max() ?? 8))
    print("\(pad("ID", 8))  \(pad("SHORTCUT", w))  ON  TRIGGER    \(pad("FOLDER", 12))  NAME / CONTENT")
    for s in rows {
        print("\(shortID(s))  \(pad(s.shortcut, w))  \(s.enabled ? "✓ " : "– ")  \(pad(s.trigger.rawValue, 9))  \(pad(preview(s.folder ?? "", 12), 12))  \(preview(s.name, 24)) — \(preview(s.content))")
    }
}

func changed(_ what: String) {
    ChangeNotification.post()
    print(what)
}

/// The agent's state from its own published status (Darwin notify state; no launchctl, no connection), the same source
/// the app uses. `status`, `doctor`, `reload` and `restore` report it; `keyloom agent …` asks launchd instead.
func publishedAgentState() -> AgentState {
    var token: Int32 = 0, state: UInt64 = 0
    guard notify_register_check(AgentStatus.notificationName, &token) == NOTIFY_STATUS_OK else { return .stopped }
    defer { notify_cancel(token) }
    notify_get_state(token, &state)
    let s = AgentStatus(state: state)
    // Spoofable and not republished after a crash: only a live pid counts as running (pid ≤ 0 would address groups).
    let alive = s.running && s.pid > 0 && kill(s.pid, 0) == 0
    return .published(running: alive, pid: s.pid, inputMonitoringDenied: s.inputMonitoringDenied, crashLoop: s.crashLoop)
}

func fileSize(_ url: URL) -> Int64 { (try? FileManager.default.attributesOfItem(atPath: url.path)[.size] as? Int64) ?? 0 }

// MARK: commands

func add(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: ["shortcut", "content", "content-file", "name", "description", "folder", "trigger"], flags: ["disabled", "template"])
    guard a.positional.isEmpty else { throw Failure(.usage, "unexpected argument \(a.positional[0])") }
    guard let shortcut = a.options["shortcut"] else { throw Failure(.usage, "--shortcut is required") }
    guard let content = try readContent(a) else { throw Failure(.usage, "--content, --content-file or --content - is required") }
    let s = Snippet(name: a.options["name"] ?? shortcut, shortcut: shortcut, content: content,
                    description: a.options["description"], folder: a.options["folder"],
                    isTemplate: a.flags.contains("template"), trigger: try trigger(a) ?? .immediate, enabled: !a.flags.contains("disabled"))
    let store = try openStore()
    try store.insert(s)
    changed("added \(s.shortcut) (\(shortID(s)))")
}

func list(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: ["folder"])
    guard a.positional.isEmpty else { throw Failure(.usage, "unexpected argument \(a.positional[0])") }
    printTable(try openStore(.readOnly).all(folder: a.options["folder"]))
}

func show(_ raw: ArraySlice<String>) throws {
    let s = try resolve(try Args(raw, valued: []).one("snippet reference"), in: openStore(.readOnly))
    let f = ISO8601DateFormatter()
    print("""
    id:          \(s.id.uuidString.lowercased())
    shortcut:    \(s.shortcut)
    name:        \(s.name)
    trigger:     \(s.trigger.rawValue)
    type:        \(s.isTemplate ? "template" : "plain text")
    enabled:     \(s.enabled ? "yes" : "no")
    folder:      \(s.folder ?? "-")
    description: \(s.description ?? "-")
    created:     \(f.string(from: s.createdAt))
    modified:    \(f.string(from: s.modifiedAt))
    revision:    \(s.revision)
    content (\(s.content.count) characters):
    \(s.content)
    """)
}

func edit(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: ["shortcut", "content", "content-file", "name", "description", "folder", "trigger"],
                     flags: ["template", "plain"])
    guard !(a.flags.contains("template") && a.flags.contains("plain")) else { throw Failure(.usage, "--template and --plain are exclusive") }
    let store = try openStore()
    var s = try resolve(try a.one("snippet reference"), in: store)
    let before = s
    if let v = a.options["shortcut"] { s.shortcut = v }
    if let v = try readContent(a) { s.content = v }
    if let v = a.options["name"] { s.name = v }
    if let v = emptyToNil(a.options["description"]) { s.description = v }   // --description "" clears it
    if let v = a.options["folder"] { s.folderID = nil; s.folder = v.isEmpty ? nil : v } // --folder "" moves it out of its folder
    if let v = try trigger(a) { s.trigger = v }
    if a.flags.contains("template") { s.isTemplate = true }
    if a.flags.contains("plain") { s.isTemplate = false }
    guard s != before else { throw Failure(.usage, "nothing to change (pass at least one option)") }
    let saved = try store.update(s)
    changed("updated \(saved.shortcut) (revision \(saved.revision))")
}

func delete(_ raw: ArraySlice<String>) throws {
    let store = try openStore()
    let s = try resolve(try Args(raw, valued: []).one("snippet reference"), in: store)
    try store.delete(id: s.id)
    changed("deleted \(s.shortcut) (\(shortID(s)))")
}

func setEnabled(_ raw: ArraySlice<String>, _ on: Bool) throws {
    let a = try Args(raw, valued: [])
    guard !a.positional.isEmpty else { throw Failure(.usage, "expected at least one snippet reference") }
    let store = try openStore()
    var done: [String] = []
    for ref in a.positional {
        var s = try resolve(ref, in: store)
        guard s.enabled != on else { continue }
        s.enabled = on
        try store.update(s)
        done.append(s.shortcut)
    }
    if done.isEmpty { print("nothing to change") } else { changed("\(on ? "enabled" : "disabled") \(done.joined(separator: ", "))") }
}

func search(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: [])
    guard !a.positional.isEmpty else { throw Failure(.usage, "expected search text") }
    printTable(try openStore(.readOnly).search(a.positional.joined(separator: " ")))
}

func importFile(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: ["format"], flags: ["dry-run", "skip-invalid", "include-variables", "include-counters"])
    let path = try a.one("file")
    let url = URL(fileURLWithPath: path)
    guard fileSize(url) <= ImportLimits.maxBytes else { throw Failure(.invalid, "\(path) is larger than 50 MB") }
    let data: Data
    do { data = try Data(contentsOf: url) } catch { throw Failure(.error, "cannot read \(path): \(error.localizedDescription)") }
    let plan: ImportPlan
    do {
        let name = a.options["format"] ?? "auto"
        let format: ImportFormat
        if name == "auto" { format = try ImportFormat.detect(data, fileExtension: url.pathExtension) }
        else if let f = ImportFormat(rawValue: name) { format = f }
        else { throw Failure(.usage, "--format must be auto, \(ImportFormat.allCases.map(\.rawValue).joined(separator: ", "))") }
        plan = try Importer.plan(data, format: format)
    } catch let e as ImportError { throw Failure(.invalid, e.description) }
    for w in plan.warnings {
        fputs("warning: \(w)\n", stderr)
        if w.rejected, let src = w.source { fputs(src.split(separator: "\n", omittingEmptySubsequences: false).map { "  | \($0)" }.joined(separator: "\n") + "\n", stderr) }
    }
    // S-14: say which imported templates read the clipboard, change counters or pull in other snippets.
    for s in plan.snippets where s.isTemplate {
        guard let t = try? TemplateCompiler.compile(s.content) else { continue }
        let uses = [t.usesClipboard ? "reads the clipboard" : nil, t.usesCounters ? "changes counters" : nil,
                    t.snippetReferences.isEmpty ? nil : "inserts other snippets (\(t.snippetReferences.sorted().joined(separator: ", ")))"].compactMap { $0 }
        if !uses.isEmpty { print("note: template \(s.shortcut) \(uses.joined(separator: ", "))") }
    }
    let withVars = a.flags.contains("include-variables"), withCounters = a.flags.contains("include-counters")
    if !withVars && !plan.variables.isEmpty { print("note: the archive has \(plan.variables.count) variable(s), not imported (pass --include-variables)") }
    if !withCounters && !plan.counters.isEmpty { print("note: the archive has \(plan.counters.count) counter(s), not imported (pass --include-counters)") }
    if withVars { for name in plan.variables.keys.sorted() { print("note: variable \(name) will be set (replacing any existing value)") } }
    var summary = "\(plan.snippets.count) snippet(s), \(plan.folders.count) folder(s)"
    if withVars { summary += ", \(plan.variables.count) variable(s)" }
    if withCounters { summary += ", \(plan.counters.count) counter(s)" }
    summary += ", \(plan.warnings.count) warning(s), \(plan.rejectedCount) skipped"
    if plan.rejectedCount > 0 && !a.flags.contains("skip-invalid") {
        throw Failure(.invalid, "\(plan.rejectedCount) record(s) can't be imported; nothing was imported (\(summary)). Fix them, or pass --skip-invalid")
    }
    let archive = SnippetArchive(snippets: plan.snippets, folders: plan.folders, variables: plan.variables, counters: plan.counters)
    let dry = a.flags.contains("dry-run")
    let store = try openStore(dry ? .scratchCopy : .readWrite) // a dry run works on a discarded in-memory copy
    try store.importArchive(archive, includeVariables: withVars, includeCounters: withCounters, dryRun: dry)
    if dry { print("ok: would import \(summary)") } else { changed("imported \(summary)") }
}

func exportFile(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: ["format"], flags: ["counters"], lists: ["snippets", "variables"])
    guard a.positional.count <= 1 else { throw Failure(.usage, "expected at most one file (put FILE before --snippets/--variables)") }
    let store = try openStore(.readOnly)
    let ids = try a.lists["snippets"].map { refs in Set(try refs.map { try resolve($0, in: store).id }) }
    let names = Set(a.lists["variables"] ?? [])
    let known = Set(try store.variables().keys)
    if let missing = names.subtracting(known).sorted().first { throw Failure(.notFound, "no variable \(missing)") }
    let data: Data
    switch a.options["format"] ?? "keyloom" {
    case "keyloom":
        data = try store.exportArchive(snippetIDs: ids, includeEmptyFolders: ids == nil, variableNames: names,
                                       includeCounters: a.flags.contains("counters")).encode()
    case "csv":
        guard names.isEmpty, !a.flags.contains("counters") else { throw Failure(.usage, "CSV holds snippets only (no --variables/--counters)") }
        data = Data(DelimitedText.encode(try store.all().filter { ids?.contains($0.id) ?? true }).utf8)
    default: throw Failure(.usage, "--format must be keyloom or csv")
    }
    guard let path = a.positional.first else { FileHandle.standardOutput.write(data); print(); return }
    try writeOwnerOnly(data, to: path)
    print("exported to \(path)")
}

func backup(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: [], flags: ["include-sensitive"])
    let path = try a.one("backup file")
    try openStore(.readOnly).backup(to: URL(fileURLWithPath: path), includeSensitiveVariables: a.flags.contains("include-sensitive"))
    print("backed up to \(path)\(a.flags.contains("include-sensitive") ? " (sensitive variables included)" : "")")
}

func restore(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: [], flags: ["yes"])
    let url = URL(fileURLWithPath: try a.one("backup file"))
    let info: (snippets: Int, folders: Int, schema: Int)
    do { info = try SnippetStore.validateBackup(at: url) } catch StoreError.corrupt(let m) {
        throw Failure(.invalid, "\(url.path) is not a usable backup: \(m)")
    }
    print("backup: \(info.snippets) snippet(s), \(info.folders) folder(s), schema v\(info.schema)")
    if publishedAgentState().isRunning { fputs("warning: the agent is running; stop it first (`keyloom agent stop`), then start it again after restoring\n", stderr) }
    if !a.flags.contains("yes") {
        guard isatty(STDIN_FILENO) == 1 else { throw Failure(.usage, "restore replaces the database; pass --yes to confirm") }
        print("Replace the current database with this backup? [y/N] ", terminator: "")
        guard let answer = readLine()?.lowercased(), answer == "y" || answer == "yes" else { throw Failure(.error, "cancelled") }
    }
    try holdExclusiveDatabaseAccess()
    let kept = try SnippetStore.restore(from: url, to: SnippetStore.defaultURL())
    databaseAccess = nil // released before the post, so the agent's reload isn't refused by this process's lock
    changed("restored \(info.snippets) snippet(s); the previous database is kept at \(kept.path)")
}

func exclude(_ raw: ArraySlice<String>) throws {
    let p = try Args(raw.dropFirst(), valued: []).positional
    let store = try openStore(listMode(raw))
    switch (raw.first, p.count) {
    case ("list"?, 0):
        let apps = try store.excludedApps()
        if apps.isEmpty { print("(no excluded apps)") }
        for app in apps { print("\(pad(app.bundleID, 40))  \(app.name)") }
    case ("add"?, 1), ("add"?, 2):
        try store.setExcluded(bundleID: p[0], name: p.count == 2 ? p[1] : p[0], excluded: true)
        changed("excluded \(p[0])")
    case ("remove"?, 1), ("rm"?, 1):
        guard try store.excludedApps().contains(where: { $0.bundleID == p[0] }) else { throw Failure(.notFound, "\(p[0]) is not excluded") }
        try store.setExcluded(bundleID: p[0], name: "", excluded: false)
        changed("removed exclusion for \(p[0])")
    default: throw Failure(.usage, "usage: keyloom exclude list | add BUNDLE_ID [NAME] | remove BUNDLE_ID")
    }
}

/// Exports hold every snippet in clear text (S-07): created 0600 from the first byte, then renamed into place.
func writeOwnerOnly(_ data: Data, to path: String) throws {
    do { try OwnerOnlyFile.write(data, to: URL(fileURLWithPath: path)) } catch { throw Failure(.error, "cannot write \(path): \(error)") }
}

func folderNamed(_ name: String, in store: SnippetStore) throws -> Folder {
    let t = name.trimmingCharacters(in: .whitespacesAndNewlines)
    guard let f = try store.folders().first(where: { $0.name.caseInsensitiveCompare(t) == .orderedSame }) else {
        throw Failure(.notFound, "no folder \(name) (create it with `keyloom folder add`)")
    }
    return f
}

func folder(_ raw: ArraySlice<String>) throws {
    let p = try Args(raw.dropFirst(), valued: []).positional
    let store = try openStore(listMode(raw))
    switch (raw.first, p.count) {
    case ("list"?, 0):
        let counts = Dictionary(grouping: try store.all().compactMap { $0.folder?.lowercased() }, by: { $0 }).mapValues(\.count)
        let folders = try store.folders()
        if folders.isEmpty { print("(no folders)") }
        for f in folders { print("\(pad(f.name, 24))  \(counts[f.name.lowercased()] ?? 0) snippet(s)") }
    case ("add"?, 1):
        let f = try store.createFolder(p[0])
        changed("added folder \(f.name)")
    case ("rename"?, 2):
        try store.renameFolder(id: try folderNamed(p[0], in: store).id, to: p[1])
        changed("renamed folder \(p[0]) to \(p[1].trimmingCharacters(in: .whitespacesAndNewlines))")
    case ("delete"?, 1), ("rm"?, 1):
        let f = try folderNamed(p[0], in: store)
        try store.deleteFolder(id: f.id)
        changed("deleted folder \(f.name) (its snippets are now unfiled)")
    default: throw Failure(.usage, "usage: keyloom folder list | add NAME | rename NAME NEW | delete NAME")
    }
}

func move(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: [], flags: ["unfiled"])
    let unfiled = a.flags.contains("unfiled")
    guard a.positional.count == (unfiled ? 1 : 2) else { throw Failure(.usage, "usage: keyloom move <ref> <folder> | move <ref> --unfiled") }
    let store = try openStore()
    let s = try resolve(a.positional[0], in: store)
    let target = unfiled ? nil : try folderNamed(a.positional[1], in: store)
    try store.moveSnippets([s.id], toFolder: target?.id)
    changed("moved \(s.shortcut) to \(target?.name ?? "unfiled")")
}

func variable(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw.dropFirst(), valued: [], flags: ["synced", "no-synced", "sensitive", "no-sensitive"])
    let p = a.positional
    guard raw.first == "set" || a.flags.isEmpty else { throw Failure(.usage, "flags apply to `var set` only") }
    let store = try openStore(listMode(raw))
    switch (raw.first, p.count) {
    case ("list"?, 0):
        let vars = try store.variableEntries()
        if vars.isEmpty { print("(no variables)") }
        for v in vars {
            let flags = [v.synced ? "synced" : nil, v.sensitive ? "sensitive" : nil].compactMap { $0 }.joined(separator: ",")
            print("\(pad(v.name, 24))  \(pad(flags, 16))  \(v.sensitive ? "••••" : preview(v.value, 60))")
        }
    case ("set"?, 2):
        for f in ["synced", "sensitive"] where a.flags.contains(f) && a.flags.contains("no-" + f) {
            throw Failure(.usage, "--\(f) and --no-\(f) are exclusive")
        }
        // `-` reads the value from stdin, keeping secrets out of shell history and the process list.
        var value = p[1]
        if value == "-" {
            guard let text = String(data: FileHandle.standardInput.readDataToEndOfFile(), encoding: .utf8) else {
                throw Failure(.invalid, "standard input is not UTF-8")
            }
            value = text.hasSuffix("\n") ? String(text.dropLast()) : text // one trailing newline (from echo) is dropped
        }
        // One transaction: a sensitive value is never stored (or journaled for sync) before its flag (K-32).
        let syncedFlag: Bool? = a.flags.contains("synced") ? true : (a.flags.contains("no-synced") ? false : nil)
        let sensitiveFlag: Bool? = a.flags.contains("sensitive") ? true : (a.flags.contains("no-sensitive") ? false : nil)
        try store.setVariable(p[0], to: value, synced: syncedFlag, sensitive: sensitiveFlag)
        let current = try store.variableEntries().first { $0.name == p[0] }
        let synced = current?.synced == true
        let sensitive = current?.sensitive == true
        changed("set \(p[0])\(synced ? " (synced)" : "")\(sensitive ? " (sensitive)" : "")")
    case ("unset"?, 1):
        guard try store.variables()[p[0]] != nil else { throw Failure(.notFound, "no variable \(p[0])") }
        try store.setVariable(p[0], to: nil)
        changed("unset \(p[0])")
    default: throw Failure(.usage, "usage: keyloom var list | set NAME VALUE [--synced|--no-synced] [--sensitive|--no-sensitive] | unset NAME")
    }
}

func counter(_ raw: ArraySlice<String>) throws {
    let p = try Args(raw.dropFirst(), valued: []).positional
    let store = try openStore(listMode(raw))
    switch (raw.first, p.count) {
    case ("list"?, 0):
        let all = try store.counters()
        if all.isEmpty { print("(no counters)") }
        for c in all { print("\(pad(c.name, 24))  \(c.value)") }
    case ("set"?, 2):
        guard let v = Int(p[1]), v >= 0 else { throw Failure(.usage, "counter value must be a whole number ≥ 0") }
        try store.setCounter(p[0], to: v)
        changed("set \(p[0]) to \(v) (next use inserts \(v + 1))")
    case ("reset"?, 1):
        guard try store.counters().contains(where: { $0.name == p[0] }) else { throw Failure(.notFound, "no counter \(p[0])") }
        try store.setCounter(p[0], to: nil)
        changed("reset \(p[0]) (next use inserts 1)")
    default: throw Failure(.usage, "usage: keyloom counter list | set NAME VALUE | reset NAME")
    }
}

func template(_ raw: ArraySlice<String>) throws {
    guard raw.first == "check" else { throw Failure(.usage, "usage: keyloom template check <ref> | template check --file PATH") }
    let a = try Args(raw.dropFirst(), valued: ["file"])
    let source: String
    if let path = a.options["file"] {
        guard a.positional.isEmpty else { throw Failure(.usage, "use either <ref> or --file") }
        do { source = try String(contentsOfFile: path, encoding: .utf8) } catch { throw Failure(.error, "cannot read \(path): \(error.localizedDescription)") }
    } else {
        source = try resolve(try a.one("snippet reference"), in: openStore(.readOnly)).content
    }
    let t: CompiledTemplate
    do { t = try TemplateCompiler.compile(source) } catch let e as TemplateError { throw Failure(.invalid, "template error: \(e.located(in: source))") }
    print("ok: template compiles")
    if !t.snippetReferences.isEmpty { print("snippets:  \(t.snippetReferences.sorted().joined(separator: ", "))") }
    let uses = [t.usesClipboard ? "clipboard" : nil, t.usesCounters ? "counters" : nil, t.hasCursor ? "cursor" : nil].compactMap { $0 }
    if !uses.isEmpty { print("uses:      \(uses.joined(separator: ", "))") }
    for f in t.fields {
        var details = [f.kind.rawValue]
        if f.required { details.append("required") }
        if let c = f.requiredIf { details.append("required if \(c)") }
        if let c = f.visibleIf { details.append("shown if \(c)") }
        if !f.options.isEmpty { details.append("options: \(f.options.joined(separator: " | "))") }
        print("field:     \(f.name) (\(details.joined(separator: "; ")))\(f.label.map { " — \($0)" } ?? "")")
    }
}

func status(_ raw: ArraySlice<String>) throws {
    _ = try Args(raw, valued: [])
    do {
        let store = try SnippetStore(mode: .readOnly)
        let c = try store.counts()
        let v = store.fileSchemaVersion
        print("database:  \(store.url.path) (\(fileSize(store.url)) bytes, schema v\(v)\(v < SnippetStore.schemaVersion ? ", upgraded to v\(SnippetStore.schemaVersion) by the next change" : ""))")
        print("snippets:  \(c.live) (\(c.enabled) enabled, \(c.tombstones) deleted tombstones)")
    } catch StoreError.notFound {
        print("database:  \(SnippetStore.defaultURL().path) (no database yet; it is created by the first change)")
    } catch let e as StoreError { throw storeFailure(e) }
    let agent = publishedAgentState()
    if agent.isRunning {
        let st = ChangeNotification.agentState().map { "index has \($0.count) snippet(s), reload #\($0.generation)" } ?? "no index published yet"
        print("agent:     \(agent.description); \(st)")
    } else {
        print("agent:     \(agent.description)")
    }
}

func doctor(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: [], flags: ["repair"])
    let url = SnippetStore.defaultURL()
    var problems = 0
    func report(_ ok: Bool, _ msg: String) { print("\(ok ? "✓" : "✗") \(msg)"); if !ok { problems += 1 } }

    let exists = FileManager.default.fileExists(atPath: url.path)
    let repairing = a.flags.contains("repair")
    if repairing { try holdExclusiveDatabaseAccess() }
    guard exists || repairing else { report(true, "database \(url.path) (no database yet; it is created by the first change)"); return }
    report(true, "database \(url.path)\(exists ? "" : " (will be created)")")
    do {
        // Only --repair may write (and therefore migrate); a plain check never changes the file.
        let store = try SnippetStore(url: url, mode: repairing ? .readWrite : .readOnly)
        if let kept = store.keptBeforeMigration { report(true, "upgraded to schema v\(SnippetStore.schemaVersion); the original is kept at \(kept.path)") }
        let mode = (try? FileManager.default.attributesOfItem(atPath: store.url.path)[.posixPermissions] as? Int) ?? 0
        report(mode & 0o077 == 0, String(format: "file permissions %o (owner-only expected)", mode))
        let v = store.fileSchemaVersion
        report(true, "integrity check passed, schema v\(v)\(v < SnippetStore.schemaVersion ? " (upgraded to v\(SnippetStore.schemaVersion) by the next change, keeping the original)" : "")")
        let all = try store.all()
        let conflicts = SnippetRules.conflicts(in: all.map { ($0.shortcut, $0.trigger) })
        report(conflicts.isEmpty, conflicts.isEmpty ? "no shortcut conflicts" : "shortcut conflicts: \(conflicts.prefix(5).map(\.description).joined(separator: "; "))")
        let enabled = try store.counts().enabled
        let agent = publishedAgentState()
        if agent.isRunning {
            let st = ChangeNotification.agentState()
            report(st?.count == UInt32(enabled), "agent running; index \(st.map { "\($0.count)" } ?? "unknown") vs \(enabled) enabled in database\(st?.count == UInt32(enabled) ? "" : " (try `keyloom reload`)")")
        } else {
            report(false, "agent \(agent.description)")
        }
    } catch StoreError.corrupt(let m) {
        report(false, "database is corrupt: \(m)")
        guard repairing else { print("Run `keyloom doctor --repair` to move it aside and recover readable snippets."); throw Failure(.storage, "corrupt database") }
        try repair(url)
        return
    } catch let e as StoreError {
        throw storeFailure(e)
    }
    if problems > 0 { throw Failure(.error, "\(problems) problem(s) found") }
}

/// Moves the damaged file aside (never deletes it), creates a fresh database and imports whatever could be read.
func repair(_ url: URL) throws {
    let stamp = ISO8601DateFormatter().string(from: Date()).replacingOccurrences(of: ":", with: "-")
    let aside = url.appendingPathExtension("corrupt-\(stamp)")
    let saved = SnippetStore.salvage(from: url)
    let extras = SnippetStore.salvageExtras(from: url) // empty folders, variables (with flags), counters
    do {
        try FileManager.default.moveItem(at: url, to: aside)
        let journal = URL(fileURLWithPath: url.path + "-journal")
        if FileManager.default.fileExists(atPath: journal.path) { try FileManager.default.moveItem(at: journal, to: URL(fileURLWithPath: aside.path + "-journal")) }
    } catch { throw Failure(.storage, "cannot move the corrupt database aside: \(error.localizedDescription)") }
    let store = try openStore()
    let restored = try store.adoptSalvage(snippets: saved, extras: extras)
    store.close()
    databaseAccess = nil // released before the post, so the agent's reload isn't refused by this process's lock
    ChangeNotification.post()
    print("repaired: kept the damaged file at \(aside.path)")
    print("recovered \(restored.snippets) of \(saved.count) readable snippet(s), \(restored.folders) folder(s), \(restored.variables) variable(s), \(restored.counters) counter(s) into a new database")
}

func reload(_ raw: ArraySlice<String>) throws {
    var parts = Array(raw)
    var wait: Double?
    if let i = parts.firstIndex(of: "--wait") {
        wait = 5
        if i + 1 < parts.count, let v = Double(parts[i + 1]) {
            // S-16: NaN/inf/negative would trap or time out at once in Dispatch.
            guard v.isFinite, v > 0, v <= 600 else { throw Failure(.usage, "--wait takes seconds between 0 and 600") }
            wait = v; parts.remove(at: i + 1)
        }
        parts.remove(at: i)
    }
    _ = try Args(parts[...], valued: [])
    guard let timeout = wait else { ChangeNotification.post(); print("reload requested"); return }
    guard publishedAgentState().isRunning else { throw Failure(.error, "agent not running") }
    let before = ChangeNotification.agentState()?.generation ?? 0
    let done = DispatchSemaphore(value: 0)
    var token: Int32 = 0
    notify_register_dispatch(ChangeNotification.agentReloaded, &token, DispatchQueue.global()) { _ in done.signal() }
    defer { notify_cancel(token) }
    let start = DispatchTime.now()
    ChangeNotification.post()
    // Wait for a reload that started after our request (a generation newer than before).
    while true {
        guard done.wait(timeout: .now() + timeout) == .success else { throw Failure(.error, "agent did not reload within \(timeout) s") }
        if let st = ChangeNotification.agentState(), st.generation != before {
            let ms = Double(DispatchTime.now().uptimeNanoseconds - start.uptimeNanoseconds) / 1e6
            print(String(format: "reloaded: %u snippet(s), reload #%u, %.1f ms", st.count, st.generation, ms))
            return
        }
    }
}

func agent(_ raw: ArraySlice<String>) throws {
    guard let action = raw.first, raw.count == 1 else { throw Failure(.usage, "usage: keyloom agent status|start|stop|restart|enable|disable|uninstall") }
    guard ["status", "start", "stop", "restart", "enable", "disable", "uninstall"].contains(action) else {
        throw Failure(.usage, "unknown agent action \(action)")
    }
    // Before any reconcile or registration: an isolated session never changes the production agent job or login items.
    guard IsolationPolicy.allowsAgentCommand(action, isolated: TestIsolation.isActive) else {
        throw Failure(.error, "refusing `agent \(action)` during a test-isolation session: it would change the production "
                      + "background agent or login items (only `agent status` and `agent stop` are allowed)")
    }
    func needBundle() throws {
        guard AgentService.isInsideAppBundle else {
            throw Failure(.error, "login items need the app bundle: run Keyloom.app/Contents/MacOS/keyloom agent \(action)")
        }
    }
    func run(_ r: (status: Int32, output: String), _ ok: String) throws {
        guard r.status == 0 else { throw Failure(.error, "launchctl failed (\(r.status)): \(r.output.trimmingCharacters(in: .whitespacesAndNewlines))") }
        print(ok)
    }
    // start/restart print what the start produced (AgentState), never just that launchctl accepted it; non-zero unless running.
    func report(_ state: AgentState) throws {
        guard state.isRunning else { throw Failure(.error, "agent \(state.description)") }
        print("agent \(state.description)")
    }
    // Jobs registered by an older build may be refused by launchd: re-register before relying on them.
    // `start` also registers a fresh job here, so it is verified running before its identity is recorded.
    // `enable` reconciles inside its verification instead, after noting whether the agent was running.
    if ["start", "restart"].contains(action), AgentService.isInsideAppBundle {
        do { try reconcileAgentJobs(register: action == "start") } catch let f as Failure {
            throw Failure(.error, "agent \(AgentState.reconciliationRequired(f.message).description)")
        }
    }
    switch action {
    case "status":
        if AgentService.isInsideAppBundle {
            print("background: \(AgentService.isInstalled ? "installed" : AgentService.describe(AgentService.status))")
            print("at login:   \(AgentService.startsAtLogin ? "starts at login" : "doesn't start at login")")
        } else {
            print("login item: unknown (run the keyloom inside Keyloom.app)")
        }
        print("launchd:    \(AgentService.isLoaded ? "job loaded" : "job not loaded")")
        print("process:    \(AgentService.state.description)")
        if AgentService.stoppedAfterCrashLoop { print("note:       stopped itself after repeated crashes; `keyloom agent start` retries") }
    case "enable":
        try needBundle()
        let wasRunning = AgentService.isRunning
        try AgentService.setStartAtLogin(true)
        // Verifies the new login starter actually starts; that start is undone if the agent wasn't running.
        let stopped = try awaitAgentService { try await AgentService.verifyLoginStart(wasRunning: wasRunning) }
        print(AgentService.startsAtLogin ? "agent starts at login" : "agent login start: \(AgentService.describe(AgentService.loginStatus))")
        if stopped { print("the agent was started to verify login start and stopped again (it wasn't running before)") }
        else { print(AgentService.isRunning ? "agent running" : "agent not running") }
        if AgentService.loginStatus == .requiresApproval { AgentService.openLoginItemsSettings() }
    case "disable":
        try needBundle()
        try AgentService.setStartAtLogin(false)
        print("agent no longer starts at login (still startable with `keyloom agent start`)")
    case "uninstall":
        try needBundle()
        try AgentService.uninstall()
        print("background agent removed; open Keyloom.app to set it up again")
    case "start": try report(AgentService.start())
    case "stop": try run(AgentService.stop(), "agent stopped (it starts again at login or with `keyloom agent start`)")
    case "restart": try report(AgentService.restart())
    default: throw Failure(.usage, "unknown agent action \(action)")
    }
}

/// Blocking wrapper for AgentService.reconcile. Bounded here too: SMAppService's own unregister completion isn't.
func reconcileAgentJobs(includeLoginStarter: Bool = true, register: Bool = false) throws {
    try awaitAgentService { try await AgentService.reconcile(includeLoginStarter: includeLoginStarter, register: register) }
}

final class ResultBox<T>: @unchecked Sendable { var result: Result<T, Error>? }

/// Runs an AgentService operation to completion, bounded.
@discardableResult
func awaitAgentService<T>(_ body: @escaping @Sendable () async throws -> T) throws -> T {
    let box = ResultBox<T>()
    let done = DispatchSemaphore(value: 0)
    Task.detached {
        do { box.result = .success(try await body()) } catch { box.result = .failure(error) }
        done.signal()
    }
    // Covers waiting for another process's reconcile (≤ 60 s lock wait) plus one launch-constraint repair cycle
    // (~20 s, AgentService.reconcile) and the unregister waits.
    if done.wait(timeout: .now() + 105) == .timedOut { throw Failure(.error, "background job registration timed out") }
    switch box.result! {
    case .success(let value): return value
    case .failure(let error): throw Failure(.error, error.localizedDescription)
    }
}

// MARK: main

// Launched by com.keyloom.agent.login.plist at login: start the agent job and exit, nothing else.
// The variable is only a marker anyone can set (S-11), so also require being started by launchd (parent pid 1).
if ProcessInfo.processInfo.environment[AgentService.loginStartEnvironment] == "1" && getppid() == 1 {
    guard IsolationPolicy.allowsLoginStart(isolated: TestIsolation.isActive) else {
        fputs("keyloom: test isolation is active; not starting the production background agent at login\n", stderr)
        exit(0) // clean exit: the login starter is a one-shot job and nothing should retry it
    }
    // Not the login starter itself: unregistering the job that launched us would kill this process.
    // Start even if the update failed (an old registration may still work), but exit non-zero so launchd records it.
    var ok = true
    do { try reconcileAgentJobs(includeLoginStarter: false) } catch {
        fputs("keyloom: \((error as? Failure)?.message ?? "\(error)")\n", stderr)
        ok = false
    }
    exit(AgentService.start().isRunning && ok ? 0 : 1)
}

let argv = CommandLine.arguments
let rest = argv.dropFirst(2)
do {
    if rest.contains("--help") || rest.contains("-h") { print(help); exit(ExitCode.ok.rawValue) }
    switch argv.count > 1 ? argv[1] : "help" {
    case "add": try add(rest)
    case "list", "ls": try list(rest)
    case "show": try show(rest)
    case "edit": try edit(rest)
    case "delete", "rm": try delete(rest)
    case "enable": try setEnabled(rest, true)
    case "disable": try setEnabled(rest, false)
    case "search": try search(rest)
    case "import": try importFile(rest)
    case "export": try exportFile(rest)
    case "status": try status(rest)
    case "doctor": try doctor(rest)
    case "reload": try reload(rest)
    case "agent": try agent(rest)
    case "folder", "folders": try folder(rest)
    case "move", "mv": try move(rest)
    case "var", "vars": try variable(rest)
    case "counter", "counters": try counter(rest)
    case "template": try template(rest)
    case "exclude", "exclusions": try exclude(rest)
    case "backup": try backup(rest)
    case "restore": try restore(rest)
    case "sync": try sync(rest)
    case "help", "--help", "-h": print(help)
    case "version", "--version": print("keyloom \(version)")
    case let other: throw Failure(.usage, "unknown command \(other); see `keyloom help`")
    }
    exit(ExitCode.ok.rawValue)
} catch let f as Failure {
    fputs("keyloom: \(f.message)\n", stderr)
    exit(f.code.rawValue)
} catch let e as StoreError {
    let f = storeFailure(e)
    fputs("keyloom: \(f.message)\n", stderr)
    exit(f.code.rawValue)
} catch {
    fputs("keyloom: \(error)\n", stderr)
    exit(ExitCode.error.rawValue)
}
