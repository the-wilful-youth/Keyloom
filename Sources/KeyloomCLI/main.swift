// keyloom — short-lived snippet management CLI. Opens the database, runs one command, notifies the agent, exits.
import Foundation
import KeyloomCore
import KeyloomService
import KeyloomStorage
import notify

let version = "0.2.0"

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
      [--template | --plain]            (templates: docs/TEMPLATE_LANGUAGE.md; --folder "" unfiles)
  delete <ref>                      Delete (the content is erased; not undoable)
  enable <ref>… | disable <ref>…
  search <text>                     Case-insensitive search in all text fields
  import <file.json> [--dry-run]    All-or-nothing import (see docs/PHASE1.md for the format)
  export [file.json]                Export all snippets (stdout if no file)
  status                            Database and agent status
  doctor [--repair]                 Check database health; --repair recovers a corrupt database
  reload [--wait [seconds]]         Ask the running agent to reload (and wait for it)
  agent status|start|stop|restart|enable|disable|uninstall
                                    Agent control. enable/disable = start at login; uninstall removes
                                    the background job. Login items need the keyloom inside Keyloom.app
                                    (Keyloom.app/Contents/MacOS/keyloom)
  help | version

  --content - reads the content from standard input (use for multiline text).
  Database: ~/Library/Application Support/Keyloom/keyloom.sqlite3 (override with KEYLOOM_DB).

EXIT CODES
  0 ok, 1 error, 2 usage, 3 not found, 4 invalid/conflict, 5 storage/corruption
"""

// MARK: argument parsing

struct Args {
    var options: [String: String] = [:]
    var flags: Set<String> = []
    var positional: [String] = []

    init(_ raw: ArraySlice<String>, valued: Set<String>, flags allowedFlags: Set<String> = []) throws {
        var it = raw.makeIterator()
        while let a = it.next() {
            guard a.hasPrefix("--"), a != "--" else { positional.append(a); continue }
            var name = String(a.dropFirst(2)), value: String?
            if let eq = name.firstIndex(of: "=") { value = String(name[name.index(after: eq)...]); name = String(name[..<eq]) }
            if valued.contains(name) {
                guard let v = value ?? it.next() else { throw Failure(.usage, "--\(name) needs a value") }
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
    // Shells can't easily pass real newlines; accept the escapes \n and \t in --content.
    return c.replacingOccurrences(of: "\\n", with: "\n").replacingOccurrences(of: "\\t", with: "\t")
}

func trigger(_ a: Args) throws -> Trigger? {
    guard let t = a.options["trigger"] else { return nil }
    guard let v = Trigger(rawValue: t) else { throw Failure(.usage, "--trigger must be immediate or delimiter") }
    return v
}

func emptyToNil(_ s: String?) -> String?? { s.map { $0.isEmpty ? nil : $0 } }

// MARK: helpers

func openStore() throws -> SnippetStore {
    do { return try SnippetStore() } catch let e as StoreError { throw storeFailure(e) }
}

func storeFailure(_ e: StoreError) -> Failure {
    switch e {
    case .notFound: return Failure(.notFound, e.description)
    case .conflict, .invalid: return Failure(.invalid, e.description)
    case .corrupt: return Failure(.storage, "\(e.description)\nRun `keyloom doctor --repair` to recover readable snippets.")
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

func agentPID() -> String? {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: "/usr/bin/pgrep")
    p.arguments = ["-x", "KeyloomAgent"]
    let out = Pipe(); p.standardOutput = out; p.standardError = FileHandle.nullDevice
    guard (try? p.run()) != nil else { return nil }
    p.waitUntilExit()
    let s = String(data: out.fileHandleForReading.readDataToEndOfFile(), encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    return s.isEmpty ? nil : s.replacingOccurrences(of: "\n", with: ",")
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
    printTable(try openStore().all(folder: a.options["folder"]))
}

func show(_ raw: ArraySlice<String>) throws {
    let s = try resolve(try Args(raw, valued: []).one("snippet reference"), in: openStore())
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
    printTable(try openStore().search(a.positional.joined(separator: " ")))
}

func importFile(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: [], flags: ["dry-run"])
    let path = try a.one("file")
    let size = fileSize(URL(fileURLWithPath: path))
    guard size <= SnippetArchive.maxBytes else { throw Failure(.invalid, "\(path) is larger than 50 MB") }
    let data: Data
    do { data = try Data(contentsOf: URL(fileURLWithPath: path)) } catch { throw Failure(.error, "cannot read \(path): \(error.localizedDescription)") }
    let archive: SnippetArchive
    do { archive = try SnippetArchive.decode(data) } catch let e as ValidationError { throw Failure(.invalid, e.description) }
    let store = try openStore()
    if a.flags.contains("dry-run") {
        try store.importSnippets(archive.snippets, folders: archive.folders ?? [], dryRun: true)
        print("ok: \(archive.snippets.count) snippet(s) would be imported")
        return
    }
    try store.importSnippets(archive.snippets, folders: archive.folders ?? [])
    changed("imported \(archive.snippets.count) snippet(s)")
}

func exportFile(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: [])
    guard a.positional.count <= 1 else { throw Failure(.usage, "expected at most one file") }
    let store = try openStore()
    let data = try SnippetArchive(snippets: store.all(), folders: store.folders().map(\.name)).encode()
    guard let path = a.positional.first else { FileHandle.standardOutput.write(data); print(); return }
    // Owner-only, like the database: exports contain every snippet in clear text.
    guard FileManager.default.createFile(atPath: path, contents: data, attributes: [.posixPermissions: 0o600]) else {
        throw Failure(.error, "cannot write \(path)")
    }
    print("exported to \(path)")
}

func status(_ raw: ArraySlice<String>) throws {
    _ = try Args(raw, valued: [])
    let store = try openStore()
    let c = try store.counts()
    print("database:  \(store.url.path) (\(fileSize(store.url)) bytes, schema v\(try store.currentSchemaVersion()))")
    print("snippets:  \(c.live) (\(c.enabled) enabled, \(c.tombstones) deleted tombstones)")
    if let pid = agentPID() {
        let st = ChangeNotification.agentState().map { "index has \($0.count) snippet(s), reload #\($0.generation)" } ?? "no index published yet"
        print("agent:     running (pid \(pid)); \(st)")
    } else {
        print("agent:     not running")
    }
}

func doctor(_ raw: ArraySlice<String>) throws {
    let a = try Args(raw, valued: [], flags: ["repair"])
    let url = SnippetStore.defaultURL()
    var problems = 0
    func report(_ ok: Bool, _ msg: String) { print("\(ok ? "✓" : "✗") \(msg)"); if !ok { problems += 1 } }

    let exists = FileManager.default.fileExists(atPath: url.path)
    report(true, "database \(url.path)\(exists ? "" : " (will be created)")")
    do {
        let store = try SnippetStore(url: url)
        let mode = (try? FileManager.default.attributesOfItem(atPath: store.url.path)[.posixPermissions] as? Int) ?? 0
        report(mode & 0o077 == 0, String(format: "file permissions %o (owner-only expected)", mode))
        report(true, "integrity check passed, schema v\(try store.currentSchemaVersion())")
        let all = try store.all()
        let conflicts = SnippetRules.conflicts(in: all.map { ($0.shortcut, $0.trigger) })
        report(conflicts.isEmpty, conflicts.isEmpty ? "no shortcut conflicts" : "shortcut conflicts: \(conflicts.prefix(5).map(\.description).joined(separator: "; "))")
        let enabled = try store.counts().enabled
        if agentPID() != nil {
            let st = ChangeNotification.agentState()
            report(st?.count == UInt32(enabled), "agent running; index \(st.map { "\($0.count)" } ?? "unknown") vs \(enabled) enabled in database\(st?.count == UInt32(enabled) ? "" : " (try `keyloom reload`)")")
        } else {
            report(false, "agent not running")
        }
    } catch StoreError.corrupt(let m) {
        report(false, "database is corrupt: \(m)")
        guard a.flags.contains("repair") else { print("Run `keyloom doctor --repair` to move it aside and recover readable snippets."); throw Failure(.storage, "corrupt database") }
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
    do {
        try FileManager.default.moveItem(at: url, to: aside)
        let journal = URL(fileURLWithPath: url.path + "-journal")
        if FileManager.default.fileExists(atPath: journal.path) { try FileManager.default.moveItem(at: journal, to: URL(fileURLWithPath: aside.path + "-journal")) }
    } catch { throw Failure(.storage, "cannot move the corrupt database aside: \(error.localizedDescription)") }
    let store = try openStore()
    var restored = 0
    for s in saved { if (try? store.insert(s)) != nil { restored += 1 } }
    ChangeNotification.post()
    print("repaired: kept the damaged file at \(aside.path)")
    print("recovered \(restored) of \(saved.count) readable snippet(s) into a new database")
}

func reload(_ raw: ArraySlice<String>) throws {
    var parts = Array(raw)
    var wait: Double?
    if let i = parts.firstIndex(of: "--wait") {
        wait = 5
        if i + 1 < parts.count, let v = Double(parts[i + 1]) { wait = v; parts.remove(at: i + 1) }
        parts.remove(at: i)
    }
    _ = try Args(parts[...], valued: [])
    guard let timeout = wait else { ChangeNotification.post(); print("reload requested"); return }
    guard agentPID() != nil else { throw Failure(.error, "agent not running") }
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
    func needBundle() throws {
        guard AgentService.isInsideAppBundle else {
            throw Failure(.error, "login items need the app bundle: run Keyloom.app/Contents/MacOS/keyloom agent \(action)")
        }
    }
    func run(_ r: (status: Int32, output: String), _ ok: String) throws {
        guard r.status == 0 else { throw Failure(.error, "launchctl failed (\(r.status)): \(r.output.trimmingCharacters(in: .whitespacesAndNewlines))") }
        print(ok)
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
        print("process:    \(agentPID().map { "running (pid \($0))" } ?? "not running")")
        if AgentService.stoppedAfterCrashLoop { print("note:       stopped itself after repeated crashes; `keyloom agent start` retries") }
    case "enable":
        try needBundle()
        try AgentService.setStartAtLogin(true)
        print(AgentService.startsAtLogin ? "agent starts at login" : "agent login start: \(AgentService.describe(AgentService.loginStatus))")
        if AgentService.loginStatus == .requiresApproval { AgentService.openLoginItemsSettings() }
    case "disable":
        try needBundle()
        try AgentService.setStartAtLogin(false)
        print("agent no longer starts at login (still startable with `keyloom agent start`)")
    case "uninstall":
        try needBundle()
        try AgentService.uninstall()
        print("background agent removed; open Keyloom.app to set it up again")
    case "start": try run(AgentService.start(), "agent started")
    case "stop": try run(AgentService.stop(), "agent stopped (it starts again at login or with `keyloom agent start`)")
    case "restart": try run(AgentService.restart(), "agent restarted")
    default: throw Failure(.usage, "unknown agent action \(action)")
    }
}

// MARK: main

// Launched by com.keyloom.agent.login.plist at login: start the agent job and exit, nothing else.
if ProcessInfo.processInfo.environment[AgentService.loginStartEnvironment] == "1" {
    exit(AgentService.start().status == 0 ? 0 : 1)
}

let argv = CommandLine.arguments
let rest = argv.dropFirst(2)
do {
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
