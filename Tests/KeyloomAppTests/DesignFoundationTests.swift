import AppKit
import KeyloomAppModel
import KeyloomCore
import KeyloomService
import SwiftUI
import KeyloomTemplates
import Testing
@testable import KeyloomApp

@Suite
struct DesignFoundationTests {
    @MainActor @Test func appearancePersistsAndDefaultsToSystem() throws {
        let suite = "keyloom-test-appearance-\(UUID().uuidString)"
        let defaults = try #require(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }

        let settings = AppSettings(defaults: defaults)
        #expect(settings.appearance == .system)
        for appearance in AppAppearance.allCases {
            settings.appearance = appearance
            #expect(AppSettings(defaults: defaults).appearance == appearance)
        }
        defaults.set("unknown-appearance", forKey: "appearance")
        #expect(AppSettings(defaults: defaults).appearance == .system)
    }

    @Test func densityTokensKeepBalancedAsTheCurrentLayout() {
        #expect(InterfaceDensity.allCases.map(\.title) == ["Compact", "Balanced", "Spacious"])
        #expect(InterfaceDensity.allCases.map(\.rowVerticalPadding) == [3, 6, 10])
        #expect(InterfaceDensity.allCases.map(\.contentSpacing) == [8, 12, 16])
        #expect(InterfaceDensity.allCases.map(\.cardPadding) == [10, 12, 16])
        #expect(InterfaceDensity.allCases.map(\.sidebarRowSize) == [.medium, .large, .large])
        #expect(EnvironmentValues().interfaceDensity == .balanced)
    }

    @Test func appearanceUsesNativeOverrideNames() {
        #expect(AppAppearance.system.nativeName == nil)
        #expect(AppAppearance.light.nativeName == .aqua)
        #expect(AppAppearance.dark.nativeName == .darkAqua)
    }

    @Test func appearanceCopyFollowsTheSelection() {
        #expect(AppAppearance.allCases.map(\.title) == ["System", "Light", "Dark"])
        #expect(AppAppearance.system.detail == "Follows your Mac's appearance")
        #expect(AppAppearance.light.detail == "Always use a light appearance")
        #expect(AppAppearance.dark.detail == "Always use a dark appearance")
        #expect(AppAppearance.system.selectionNote == "Keyloom follows your Mac's appearance.")
        #expect(AppAppearance.light.selectionNote == "Keyloom will always use the Light appearance.")
        #expect(AppAppearance.dark.selectionNote == "Keyloom will always use the Dark appearance.")
    }

    @Test(arguments: [
        (AgentStatus(), AgentState.stopped, InterfaceStatus.stopped),
        (AgentStatus(), .starting, .starting),
        (AgentStatus(), .running(pid: 42), .checking),
        (AgentStatus(running: true), .running(pid: nil), .checking),
        (AgentStatus(pid: 42, running: true), .running(pid: 42), .active),
        (AgentStatus(pid: 42, running: true, paused: true), .running(pid: 42), .paused),
        (AgentStatus(pid: 42, running: true, secureInputActive: true), .running(pid: 42), .secureInput),
        (AgentStatus(inputMonitoringDenied: true), .permissionDenied, .permissionRequired),
        (AgentStatus(pid: 42, running: true, postEventDenied: true), .running(pid: 42), .permissionRequired),
        (AgentStatus(crashLoop: true), .terminated("crash loop"), .error),
        (AgentStatus(), .startupFailed("start failed"), .error)
    ])
    func expansionStatusFollowsPublishedReadiness(
        status: AgentStatus, lifecycle: AgentState, expected: InterfaceStatus
    ) {
        #expect(InterfaceStatus(agent: status, lifecycle: lifecycle) == expected)
    }

    @Test func permissionPresentationDistinguishesAllowedFromActive() {
        #expect(InterfaceStatus(permission: .active) == .active)
        #expect(InterfaceStatus(permission: .allowedNotActive) == .allowedNotActive)
        #expect(InterfaceStatus(permission: .checking) == .checking)
        #expect(InterfaceStatus(permission: .notAllowed) == .permissionRequired)
    }

    @MainActor @Test func shortcutUsesMacModifierOrderAndSpokenNames() {
        let shortcut = KeyboardShortcutIndicator(shortcut: KeyboardShortcut(.return, modifiers: [.command, .shift, .option, .control]))
        #expect(shortcut.notation == "⌃⌥⇧⌘↩")
        #expect(shortcut.spoken == "Control Option Shift Command Return")
        #expect(KeyboardShortcutIndicator(shortcut: .newSnippet).notation == "⌘N")
    }

    @Test func listHeadingCountsSnippetsOrSearchResults() {
        #expect(MainWindow.listSummary(count: 1, searching: false) == "1 snippet")
        #expect(MainWindow.listSummary(count: 12, searching: false) == "12 snippets")
        #expect(MainWindow.listSummary(count: 1, searching: true) == "1 result")
        #expect(MainWindow.listSummary(count: 0, searching: true) == "0 results")
    }

    @Test func templateBracesStayDistinctWithTheGraphiteAccent() {
        let graphite = NSColor(srgbRed: 0.55, green: 0.55, blue: 0.56, alpha: 1)
        let pink = NSColor(srgbRed: 0.97, green: 0.31, blue: 0.62, alpha: 1)
        #expect(TemplateTokenStyle.braceColor(accent: graphite) == .systemBlue)
        #expect(TemplateTokenStyle.braceColor(accent: pink) == pink)
        #expect(TemplateTokenStyle.color(for: .name, accent: graphite) == .systemPurple)
    }

    /// The redesigned Insert menu offers the same 36 expressions as before, and each one is valid template syntax
    /// (field references next to the fields they name, as in any template that uses them).
    @Test func everyInsertableExpressionCompiles() {
        let tokens = (TemplateInsertions.groups + TemplateInsertions.submenus).flatMap(\.items).map(\.token).filter { !$0.isEmpty }
        #expect(tokens.count == 36)
        #expect(Set(tokens).count == tokens.count)
        // {value:x} must refer to a declared field, so field references are compiled next to the fields they name.
        let fields = "{field:name}{field:a}{field:b}{number:qty}{number:price}{multiselect:items|A|B}"
        for token in tokens {
            let source = token.contains("{value:") ? fields + token : token
            #expect((try? TemplateCompiler.compile(source)) != nil, "\(token) doesn't compile")
        }
    }

    @Test func actionBarStatusNamesTheSaveState() {
        #expect(SnippetEditor.saveStatus(isNew: true, isDirty: true).text == "New snippet, not saved yet")
        #expect(SnippetEditor.saveStatus(isNew: false, isDirty: true).text == "Unsaved changes")
        #expect(SnippetEditor.saveStatus(isNew: false, isDirty: false).text == "Saved")
    }
}
