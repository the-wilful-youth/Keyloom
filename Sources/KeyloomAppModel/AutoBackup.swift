import Foundation
import KeyloomCore
import KeyloomStorage

/// How often automatic backups run (Settings → Data & Backups).
public enum BackupFrequency: String, CaseIterable, Sendable {
    case off, daily, weekly

    public var title: String {
        switch self {
        case .off: return "Off"
        case .daily: return "Daily"
        case .weekly: return "Weekly"
        }
    }

    var interval: TimeInterval? {
        switch self {
        case .off: return nil
        case .daily: return 24 * 3600
        case .weekly: return 7 * 24 * 3600
        }
    }
}

/// Scheduled backups into a user-chosen folder, keeping the newest `keep`. Same consistent copy as Back Up Now
/// (sensitive variables left out). Only files this type named are ever pruned; anything else in the folder is untouched.
public enum AutoBackup {
    static let prefix = "Keyloom auto-backup "
    static let suffix = ".sqlite3"
    public static let keepRange = 1...100

    /// "Keyloom auto-backup 2026-12-22 143012.sqlite3": sorts by name in time order.
    public static func fileName(at date: Date) -> String {
        let f = DateFormatter()
        f.locale = Locale(identifier: "en_US_POSIX")
        f.dateFormat = "yyyy-MM-dd HHmmss"
        return prefix + f.string(from: date) + suffix
    }

    public static func isDue(last: Date?, now: Date, frequency: BackupFrequency) -> Bool {
        guard let interval = frequency.interval else { return false }
        guard let last else { return true }
        return now.timeIntervalSince(last) >= interval || last > now // a clock set back shouldn't stall backups forever
    }

    /// Backs up into `folder`, then prunes. Returns the new file.
    @discardableResult
    public static func run(into folder: URL, keep: Int, now: Date = Date(), storeURL: URL = SnippetStore.defaultURL()) throws -> URL {
        let target = folder.appendingPathComponent(fileName(at: now))
        try ArchiveService.backup(to: target, includeSensitiveVariables: false, storeURL: storeURL)
        try prune(folder, keep: keep, sparing: target.lastPathComponent)
        return target
    }

    /// Deletes the oldest auto-backups beyond `keep` (at least one is always kept). Never follows or deletes symlinks.
    /// `sparing` (the file just written) counts first: after the clock is set back its name sorts oldest.
    @discardableResult
    static func prune(_ folder: URL, keep: Int, sparing: String? = nil) throws -> [URL] {
        let keys: Set<URLResourceKey> = [.isRegularFileKey, .isSymbolicLinkKey]
        var ours = try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: Array(keys))
            .filter { url in
                let name = url.lastPathComponent
                guard name.hasPrefix(prefix), name.hasSuffix(suffix),
                      let v = try? url.resourceValues(forKeys: keys) else { return false }
                return v.isRegularFile == true && v.isSymbolicLink != true
            }
            .sorted { $0.lastPathComponent > $1.lastPathComponent } // newest first
        if let i = ours.firstIndex(where: { $0.lastPathComponent == sparing }) { ours.insert(ours.remove(at: i), at: 0) }
        let excess = Array(ours.dropFirst(max(1, keep)))
        for url in excess { try FileManager.default.removeItem(at: url) }
        return excess
    }
}

/// iCloud Drive, Google Drive, OneDrive and Dropbox folders on this Mac, offered as one-click sync and backup locations.
/// Keyloom never signs in to any of them: the provider's own app moves the (encrypted) files.
public enum CloudFolders {
    public struct Location: Hashable, Sendable {
        public let name: String
        /// The drive's root; callers add their own subfolder.
        public let url: URL
    }

    public static let syncFolderName = "Keyloom Sync"

    public static func available(home: URL = FileManager.default.homeDirectoryForCurrentUser) -> [Location] {
        let fm = FileManager.default
        func isDirectory(_ url: URL) -> Bool {
            var dir: ObjCBool = false
            return fm.fileExists(atPath: url.path, isDirectory: &dir) && dir.boolValue
        }
        var found: [Location] = []
        let iCloud = home.appendingPathComponent("Library/Mobile Documents/com~apple~CloudDocs")
        if isDirectory(iCloud) { found.append(Location(name: "iCloud Drive", url: iCloud)) }
        // Google Drive for desktop: ~/Library/CloudStorage/GoogleDrive-<account>/My Drive. Leftovers of removed or
        // re-added accounts (often still with "My Drive") are filtered out by isLeftover.
        let storage = home.appendingPathComponent("Library/CloudStorage")
        let entries = ((try? fm.contentsOfDirectory(atPath: storage.path)) ?? []).sorted()
            .filter { !isLeftover($0) }
        for entry in entries where entry.hasPrefix("GoogleDrive-") {
            let myDrive = storage.appendingPathComponent(entry).appendingPathComponent("My Drive")
            let account = String(entry.dropFirst("GoogleDrive-".count))
            guard isDirectory(myDrive) else { continue }
            found.append(Location(name: "Google Drive (\(account))", url: myDrive))
        }
        // OneDrive (Microsoft account): CloudStorage/OneDrive-Personal or OneDrive-<organisation>, synced at its root.
        for entry in entries where entry.hasPrefix("OneDrive-") && isDirectory(storage.appendingPathComponent(entry)) {
            let account = String(entry.dropFirst("OneDrive-".count))
            found.append(Location(name: "OneDrive (\(account))", url: storage.appendingPathComponent(entry)))
        }
        // Dropbox: CloudStorage/Dropbox, or Dropbox-<account> with several accounts.
        for entry in entries where (entry == "Dropbox" || entry.hasPrefix("Dropbox-")) && isDirectory(storage.appendingPathComponent(entry)) {
            let account = entry.dropFirst("Dropbox".count).drop(while: { $0 == "-" })
            found.append(Location(name: account.isEmpty ? "Dropbox" : "Dropbox (\(account))", url: storage.appendingPathComponent(entry)))
        }
        return found
    }

    /// A folder macOS kept after an account was removed or re-added: renamed with a trailing " (<date>)".
    static func isLeftover(_ entry: String) -> Bool {
        guard entry.hasSuffix(")"), let open = entry.range(of: " (", options: .backwards) else { return false }
        return entry[open.upperBound...].contains(where: \.isNumber)
    }
}

/// File → Print Shortcut List…: enabled snippets by folder (Unfiled last), each sorted by shortcut. Print to PDF from
/// the print panel for a file.
public enum ShortcutSheet {
    public struct Group: Equatable, Sendable {
        public let folder: String
        public let rows: [Row]
    }
    public struct Row: Equatable, Sendable {
        public let shortcut: String
        public let name: String
    }

    public static func groups(_ snippets: [Snippet]) -> [Group] {
        let byFolder = Dictionary(grouping: snippets.filter(\.enabled)) { $0.folder ?? "" }
        return byFolder.keys
            .sorted { a, b in a.isEmpty != b.isEmpty ? !a.isEmpty : a.localizedStandardCompare(b) == .orderedAscending }
            .map { folder in
                Group(folder: folder.isEmpty ? "Unfiled" : folder,
                      rows: byFolder[folder, default: []]
                        .sorted { $0.shortcut.localizedStandardCompare($1.shortcut) == .orderedAscending }
                        .map { Row(shortcut: $0.shortcut, name: $0.name == $0.shortcut ? "" : $0.name) })
            }
    }
}
