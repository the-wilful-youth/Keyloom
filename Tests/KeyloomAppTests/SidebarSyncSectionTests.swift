import Testing
@testable import KeyloomApp

@Suite
struct SidebarSyncSectionTests {
    private func summary(enabled: Bool = true, folder: String? = "/Users/me/Library/Mobile Documents/Keyloom Sync", otherMacs: Int = 0,
                         hasKey: Bool = true, isRunning: Bool = false, conflicts: Int = 0,
                         lastError: String? = nil, actionError: String? = nil) -> SidebarSyncSummary {
        SidebarSyncSummary(enabled: enabled, folder: folder, otherMacs: otherMacs, hasKey: hasKey, isRunning: isRunning,
                           conflicts: conflicts, lastError: lastError, actionError: actionError)
    }

    @Test func offIsLocalLibrary() {
        let s = summary(enabled: false, folder: nil, hasKey: false, lastError: "stale")
        #expect(s.title == "Local library" && s.subtitle == "This Mac only")
        #expect(s.status == .off && s.detail == nil)
        #expect(s.accessibilityLabel == "Sync, Off, This Mac only")
    }

    @Test func onShowsFolderNameAndOtherMacs() {
        #expect(summary().subtitle == "Keyloom Sync")
        let s = summary(otherMacs: 2)
        #expect(s.title == "Sync" && s.subtitle == "Keyloom Sync · 2 other Macs" && s.status == .on)
        #expect(s.accessibilityLabel == "Sync, On, Keyloom Sync · 2 other Macs")
        #expect(summary(otherMacs: 1).subtitle == "Keyloom Sync · 1 other Mac")
        #expect(summary(isRunning: true).status == .syncing)
    }

    @Test func errorsAndConflictsNeedAttention() {
        let s = summary(lastError: "Folder is missing")
        #expect(s.status == .attention && s.detail == "Folder is missing")
        #expect(s.accessibilityLabel == "Sync, Needs attention, Folder is missing")
        #expect(summary(conflicts: 3).detail == "3 conflicts to resolve")
        #expect(summary(lastError: "run", actionError: "setup").detail == "setup")
        #expect(summary(enabled: false, actionError: "Couldn't set up").status == .attention)
    }

    /// A test-isolated process keeps the key in memory, so a fresh process sees sync on without a key.
    @Test func missingKeyNeedsAttention() {
        let s = summary(hasKey: false)
        #expect(s.status == .attention && s.detail == "The sync key isn't on this Mac.")
    }
}
