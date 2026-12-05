import Foundation
import KeyloomCore
import KeyloomStorage

/// Turns store/validation errors into sentences for the UI. The raw `String(describing:)` text stays available through
/// `withDetails` (alerts show it under the message), so nothing needed for troubleshooting is lost.
public enum UserMessage {
    public static func text(for error: Error) -> String {
        switch error {
        case StoreError.conflict(let m) where m.contains("changed elsewhere"):
            return "This snippet was changed elsewhere (CLI or another window). Revert to load the current version."
        case StoreError.conflict(let m) where m.contains("pending journal"):
            return "The database is in use. Quit any running keyloom command, pause expansion, then try again."
        case StoreError.conflict(let m) where m.contains("already exists in the database"):
            return "This file contains snippets that are already in your library (same identifiers); it may have been imported before."
        case StoreError.conflict(let m) where m.contains("folder no longer exists"):
            return "The snippet's folder was deleted. Choose another folder (or None), then save again."
        case StoreError.conflict(let m), StoreError.invalid(let m):
            return sentence(m)
        case StoreError.notFound:
            return "It no longer exists. It may have been deleted in another window, by sync or by the keyloom command."
        case StoreError.corrupt:
            return "The database file is damaged or isn't a Keyloom database. If it's your library, restore a backup in Settings → Import & Export."
        case StoreError.newerSchema:
            return "This database was written by a newer version of Keyloom. Update Keyloom to open it."
        case StoreError.sqlite(let code, _) where code & 0xFF == 5 || code & 0xFF == 6: // SQLITE_BUSY, SQLITE_LOCKED
            return "The database is busy. Try again in a moment."
        case StoreError.sqlite:
            return "The database couldn't be read or written. Check that the disk has free space, then try again."
        default:
            return sentence(String(describing: error))
        }
    }

    /// The message, plus the raw error when it adds something (for alerts with a details area).
    public static func withDetails(_ error: Error) -> String {
        let message = text(for: error), raw = String(describing: error)
        return message == sentence(raw) ? message : "\(message)\n\nDetails: \(raw)"
    }

    /// "a folder named … already exists" → "A folder named … already exists."
    static func sentence(_ s: String) -> String {
        let t = s.trimmingCharacters(in: .whitespacesAndNewlines)
        guard let first = t.first else { return "Something went wrong." }
        let body = first.uppercased() + t.dropFirst()
        return ".!?)".contains(body.last!) ? body : body + "."
    }
}
