# Beta.3 native UI foundation

**A few keys. Endless possibilities.**

Keyloom uses SwiftUI for native macOS navigation, forms, lists and toolbars. AppKit supplies the literal-text editor, system dialogs and the floating interactive form panel. The design uses a balanced density, the system accent, SF Pro, SF Mono and SF Symbols. macOS 14 remains the deployment target.

## Beta.3 implementation tracker

Statuses: Pending, In progress, Implemented, Compiled, Targeted validation complete, Visually verified, Blocked, Deferred. "Targeted validation complete" means debug and release builds plus the targeted unit suites passed; no phase is visually verified.

| Phase | Status | Owner/agents (roles) | Files | Validation | Open items |
|---|---|---|---|---|---|
| 1 Design foundation | Targeted validation complete | Design-system agent | `DesignSystem/*`, `SettingsView`, `PermissionsView` | `KeyloomAppTests` | Visual review |
| 2 Main workspace | Targeted validation complete | Workspace agent | `MainWindow`, `KeyloomApp`, `SnippetLibrary` | sidebar counts, list heading | Visual review |
| 3 Editor | Targeted validation complete | Editor agent | `SnippetEditor`, `EditorModel` | Insert tokens, save state, compile cache | Visual review |
| 3.5 Refinements | Targeted validation complete | Workspace/editor agents | `MainWindow`, `SnippetEditor`, `KeyloomApp`, `EditorModel` | `WorkspaceEditorTests` | Visual review |
| 4 Settings | Targeted validation complete | Settings agent | `SettingsView` | `SettingsNavigationTests` | Visual review |
| 5 Menu bar & onboarding | Targeted validation complete | Menu/onboarding agent | `MenuBarContent`, `OnboardingView`, `PermissionsView` | `OnboardingMenuTests` | Visual review |
| 6 Supporting interfaces | Targeted validation complete | Supporting-UI agent | `FormWindow`, `ExamplesGallery`, `SyncSettingsView`, `ArchiveTransfer`, `DataServices` | `FormsExamplesTests`, `SupportingDialogsTests`, `DataIsolationTests` | Visual review |
| 7 Visual identity | Deferred (concepts only) | Branding agent | `~/KeyloomDesign/Branding` | none | Concept choice awaiting approval; production icon unchanged |
| 8A/8B Performance (app) | Targeted validation complete | Performance agent | `SnippetLibrary`, `EditorModel`, `SnippetEditor`, Core `SnippetFilter`, `Snippet` | `LibraryPerformanceTests`, `FocusedConflictTests` | Deferred items awaiting approval |
| 8C Performance (expansion engine) | Pending (investigation only) | Performance agent | none changed | none | Proposals awaiting approval |
| Visual review | Pending approval | Maintainer | `~/KeyloomTest/ui-review/REVIEW_PLAN.md` | none | One isolated session |

Validation after integration (orchestrator): `swift build` and `swift build -c release` succeeded; `swift test --filter "KeyloomAppTests|KeyloomAppModelTests|KeyloomCoreTests"` passed 270 tests (93 + 28 + 149), 0 failures. The full suite wasn't rerun (incremental testing policy).

## Foundation and component usage

The design system lives in [KeyloomApp/DesignSystem](../../Sources/KeyloomApp/DesignSystem). Views consume model state and pass actions back to their owners. Existing native selection, focus, controls and window materials take precedence over custom styling. The source inventory identified repeated status labels, mixed warning and error treatments, and scattered spacing and text styles. Phase 1 consolidates examples of each while retaining existing view structure and action routing.

| Component | Use |
| --- | --- |
| `StatusIndicator` | SF Symbol and text for Active, Paused, Stopped, Starting, Checking, Permission required, Allowed, not active yet, Secure Input active and Error. The toolbar adapter consumes published agent status and lifecycle state. |
| `PermissionStatus` | Presents the monitor's permission row state, including a waiting label for an in-flight request. The monitor and permission view own all checks and actions. |
| `InlineFeedback` | Information, warning, error or success with a severity symbol, readable message and optional native recovery control. |
| `SectionHeading` | Accessible heading with optional supporting text and trailing action. |
| `EmptyState` | Native `ContentUnavailableView` with an icon, title, optional description and native action buttons, primary first. System search empty states retain their dedicated native API. |
| `ShortcutLabel` | Monospaced snippet shortcut with normal, selected and disabled treatments. Use native row selection as the selection background. |
| `TemplateTokenStyle` | Native foreground colours for the existing lexer's spans. The AppKit editor applies attributes to literal text and preserves selection, typing, and grammar. |
| `SettingsRow` | Native `LabeledContent` with an optional description and a native control such as a toggle, picker, button or navigation link. |
| `KeyboardShortcutIndicator` | Symbolic keyboard equivalents in Control, Option, Shift, Command order with a spoken accessibility label. Bind commands using SwiftUI's `KeyboardShortcut`. |
| `FloatingControlSurface` | Availability-aware surface for a standalone control that floats above content. Phase 1 exercises it in the preview configuration. |
| `WindowMaterial`, `glassBackground`, `GlassCard`, `glassButtonStyle` | `Glass.swift`: behind-window vibrancy, content-layer cards on standard materials (never Liquid Glass in content), and buttons that use the system glass styles on macOS 26 with a material fallback on 14–15. Opaque under Reduce Transparency, outlined under Increase Contrast. Adopted in `SettingsPage` and About, `AppearanceTile`, `OnboardingView`, `AgentStatusPill` and the toolbar's New Snippet button (replacing `ToolbarProminentButtonStyle`). `containerSurface()` (raised card) and `GlassBackground` share `GlassRim`; `containerSurface(fill)` wells keep a flat hairline without the bevel; `SettingsCategoryLabel` uses continuous rounded-square System Settings–style SF Symbol badges. |

The initial integrations:
- **Settings → General:** every row uses `SettingsRow`, including the appearance picker; errors use `InlineFeedback`.
- **Main window:** the toolbar status, the empty-library state and the snippet shortcut labels.
- **Permissions:** the permission status presentation.
- **Snippet editor:** feedback (conflicts, compile and save errors, missing snippets, validation, preview failures) and the folder-name error now use `InlineFeedback`. The template editor and Template Help use the tokens. Light and Dark Xcode previews use static sample content and require no app model, database or agent. [Preview source](../../Sources/KeyloomApp/DesignSystem/DesignSystemPreviews.swift)

## Token reference

| Role | Value |
| --- | --- |
| Spacing | Extra small 4, small 8, medium 12, standard 16, large 24, extra large 32 pt |
| Custom corner radius | Compact 6, standard 8, panel 12 pt. Standard controls use their system shape. |
| Window heading | 23 pt semibold |
| Section heading | 13 pt semibold |
| Body and interface | 13 pt system |
| Editor | 14 pt system monospaced in the AppKit editor |
| Secondary | 12 pt system |
| Shortcuts and equivalents | 13 pt monospaced |
| Template syntax examples | 14 pt monospaced |
| Window, sidebar, content, editor | `windowBackgroundColor`, `underPageBackgroundColor` for opaque custom sidebar surfaces, `controlBackgroundColor`, `textBackgroundColor` |
| Primary, secondary, tertiary text | `labelColor`, `secondaryLabelColor`, `tertiaryLabelColor` |
| Separator, selection, accent | `separatorColor`, `selectedContentBackgroundColor`, SwiftUI `accentColor` |
| Success, warning, error | `systemGreen`, `systemOrange`, `systemRed`. Status and feedback tint the symbol and keep readable semantic text. |
| Disabled, hover | `disabledControlTextColor`, `quaternaryLabelColor` for a custom hover fill where warranted |
| Template spans | Purple for names. The system accent for braces and separators, or system blue when the accent is nearly colourless (Graphite), so braces stay distinct. Secondary label for escapes, editor text colour for everything else. |
| Materials | System sidebar and toolbar materials with platform vibrancy. Opaque editor. Floating surface uses regular Liquid Glass on macOS 26+ with a supporting SDK and regular material on older systems. Reduce Transparency or Increase Contrast uses an opaque window surface and separator outline for the floating control. |

## Appearance and accessibility

Selected snippet and sidebar content use AppKit's active and inactive selection palettes. A foreground fallback aims for 4.5:1 against the corresponding semantic background. Actual list rendering depends on macOS appearance and accessibility settings. Settings category labels wrap and the sidebar can widen as text scales.

**Settings → General → Appearance** offers System, Light and Dark. `AppSettings` stores the raw choice in the management app's UserDefaults. Missing or unfamiliar values resolve to System. AppKit inherits the system appearance with a nil override, or applies Aqua or Dark Aqua across app windows, sheets, popovers and AppKit panels. The app applies the stored value during launch and updates the appearance on selection changes. The agent requests interactive forms, and the management app owns and hosts their panel, so the same appearance applies there. [Apple NSApplication appearance documentation](https://developer.apple.com/documentation/AppKit/NSApplication/appearance)

Use system focus indicators and labelled native actions. Pair state colours with symbols and text, allow text to wrap, and provide an explicit VoiceOver label for glyph-only equivalents. The foundation uses no custom motion or animations. Live appearance and assistive-technology checks are tracked in [testing](testing.md#validation-status).

## Approved screen direction for later phases

| Surface | Direction |
| --- | --- |
| Main window | 1120 × 740 pt default, 760 × 480 pt minimum. Three-column `NavigationSplitView` with a 210 pt ideal sidebar, 280 pt ideal snippet list and flexible editor. Use a native toolbar, clear expansion status and resizable, collapsible navigation. |
| Snippet list | Title first, monospaced shortcut second, single-line content preview, and subtle template and disabled indicators. Target roughly 60 pt per row with room for text and accessibility. Use native selection. |
| Editor | Prominent editable title, visible shortcut, trigger and enabled state, and a large content editor with plain-text and template modes. Add contextual insertion tools, a collapsible metadata inspector, expansion preview, explicit Save and Revert, and a clear unsaved-change state. |
| Settings | Sidebar in a proposed 780 × 540 pt window. General, Appearance, Expansion, Templates, Permissions, Background Agent, Sync, Privacy, Data & Backups, About. |
| Onboarding | Welcome, Background agent, Permissions. Improve hierarchy, progress and explanations. Keep Limited Mode and verified readiness. |
| Menu bar | Native menu. Prioritise status, pause/resume/start, new snippet, search, open Keyloom, settings, updates, quit Keyloom and stop the agent. Keep quit and stop distinct. |
| Supporting screens | Migrate interactive forms, Examples gallery, Template Help, folder creation and renaming, sync setup and recovery, conflicts, import/export, backup/restore, destructive confirmations and update notifications as their owning workflows are revised. |

## Main workspace (Phase 2)

**Window** (`KeyloomApp.swift`, `MainWindow.swift`):
- Default 1120 × 740 pt, minimum 760 × 480 pt. On a 13-inch MacBook Air the default leaves room around the window.
- A three-column `NavigationSplitView`:
  - **Sidebar:** min 180, ideal 210 pt.
  - **List:** min 220, ideal 280 pt.
  - **Editor:** takes the rest.
- Native window controls, sidebar toggle, column resizing and collapsing, sidebar material and toolbar appearance. On macOS 26 the system applies Liquid Glass to the toolbar and sidebar; nothing is drawn custom.
- Window lifecycle, restoration and the unsaved-change protection are unchanged.

```
┌──────────────────────────────────────────────────────────────────────────────────────────────┐
│ ● ● ●  ⊞   ;sig            [⌨ Expansion · Active]   [+ ▾]   🔍 Search names, shortcuts and text │
├───────────────────┬──────────────────────────────┬───────────────────────────────────────────┤
│ LIBRARY           │ 12 SNIPPETS                  │  (existing editor, Phase 3)               │
│ ▣ All Snippets 12 │ Email signature              │                                           │
│ ✓ Enabled      11 │ ;sig                         │                                           │
│ ⊘ Disabled      1 │ Best regards, ⏎ Jane         │                                           │
│ {} Templates    3 │▌Invoice line                 │                                           │
│ ▢ Unfiled       4 │▌;line  {}                    │                                           │
│ FOLDERS           │▌{number:qty|1} × {field:…    │                                           │
│ 📁 Personal     3 │ Thank you…              Off  │                                           │
│ 📁 Work         5 │ ty  ␣                        │                                           │
│                   │ Thank you for your help!     │                                           │
│ [📁+ New Folder]  │                              │                                           │
└───────────────────┴──────────────────────────────┴───────────────────────────────────────────┘
  [+ ▾] = split button: click → New Snippet; arrow → New Snippet, New Folder…, Add from Examples…
```

**Sidebar:**
- **Library** and **Folders** are separate headed sections. Each entry is a native `Label` with an SF Symbol and a **count badge**; `.badge(0)` shows nothing, so empty items stay quiet.
- **Counts** come from `SnippetLibrary.counts`: `SidebarItem.counts` runs one pass over the in-memory snippets on every library reload. Before, every folder badge rescanned all snippets on every render. There are no database queries for counts.
- Folder context menus, selection, keyboard navigation and the **New Folder** button (now with a ⇧⌘N tooltip) are unchanged.

**Snippet rows** (`SnippetRow`), about 60 pt:
1. **The name** in body medium weight, truncated, with a subtle "Off" (secondary since Phase 3.5) on disabled snippets.
2. **The shortcut** in `ShortcutLabel` (monospaced, secondary; tertiary when disabled), with `curlybraces` for templates and `space` for delimiter triggers.
3. **One line of content** in secondary type and colour (tertiary before Phase 3.5), newlines shown as " ⏎ ", built from the first 256 characters.

There's no row border or card. Selection, focus, context menus, Delete and the unsaved-change confirmation are native and unchanged. `ShortcutLabel` now defaults to the secondary role and uses hierarchical styles, so it stays readable on a selected row.

**Search:**
- Same native toolbar field, ⌘F, matching and scope.
- The placeholder is now "Search names, shortcuts and text", and the native field provides the clear button.
- The list heading shows "N snippets", or "N results" while searching.
- `MainWindow` now filters **once per render** (it filtered twice before), and shares that result with the rows, the heading and the empty state. The search algorithm itself is unchanged; large-library search is a separate performance item.

**Toolbar and commands:**

| Action | Where | Shortcut |
|---|---|---|
| Show/hide sidebar | native split-view toolbar button | system |
| New Snippet | the **+** split button's main action; File menu | ⌘N |
| New Folder… | the **+** arrow menu; sidebar button; File menu | ⇧⌘N |
| Add from Examples… | the **+** arrow menu (was a separate toolbar button); empty library; File menu | — |
| Sort Snippets By | the list's sort menu; View menu | — |
| Agent status | `StatusIndicator` in the status placement ("Expansion · Active" and so on), unchanged logic | — |
| Search | toolbar field; Edit → Find Snippets | ⌘F |
| Save / Revert / Delete | the editor's action bar (Phase 3); Snippet → Save | ⌘S (menu only) |
| Show/Hide Inspector | editor toolbar; View menu | ⌥⌘I |
| Duplicate, Enable Snippet / Disable Snippet, Delete… | Snippet menu (unchanged) | ⌘D, ⇧⌘E |

**Empty states** (all `EmptyState`, except the native search one):

| State | Title | Description | Actions |
|---|---|---|---|
| Empty library | "A few keys. Endless possibilities." | "Create a snippet for something you type often." | New Snippet, Browse Examples |
| Empty folder | "Empty Folder" | "Create a snippet here, or move one in with Move to in its context menu." | New Snippet in Folder |
| No search results | native `ContentUnavailableView.search` | — | — |
| Filter with no matches | "Nothing Here" | "No snippets match this filter." | — |
| Library can't be read | "Can't Open Your Snippets" | the error | Retry |
| No snippet selected | "Select a Snippet" | "Choose a snippet to edit, or press ⌘N to create one." | — |

**Previews:** sample snippet rows (light and dark) and the empty library, in `DesignSystemPreviews.swift`.

## Snippet editor (Phase 3)

`SnippetEditor.swift`; rules unchanged in `EditorModel`.

```
┌ detail column ─────────────────────────────────────────────── [⊟ Show Inspector] ┐
│ 📁 Work                                   (context, secondary; opens the inspector)│
│ Email signature                                     (name, 23 pt, plain text field)│
│ Shortcut |;sig   |  Expands [Immediately when typed ▾]  Enabled (●)                │
│ ⚠ <shortcut conflict or problem, next to the shortcut>                             │
├─────────────────────────────────────────────────────────────────────────────────────┤
│ [ Plain text | Dynamic template ]              [⧉ Insert ▾] [?] [▤ 2 form fields]  │  ← tools: templates only
├─────────────────────────────────────────────────────────────────────────────────────┤
│  Best regards,                                                                      │
│  Jane Appleseed                (NSTextView, 14 pt mono, 12 pt inset, fills height)  │
│                                                                                     │
├─────────────────────────────────────────────────────────────────────────────────────┤
│ ⛔ <template error> / ⚠ Not found yet: …                              29 / 20000    │
├─────────────────────────────────────────────────────────────────────────────────────┤
│ ▾ Preview                                                                           │
│   You type ;sig   Keyloom erases 4 characters   Then types Best regards,⏎ …   (≤120)│
│   (templates: Live values (○) inside the preview content)                           │
├─────────────────────────────────────────────────────────────────────────────────────┤
│ ✓ Saved  |  ● Unsaved changes  |  ⓘ <why Save is unavailable>  |  ⛔ <save error>  │
│                                                       [🗑]  [Revert]  [   Save   ]  │
└─────────────────────────────────────────────────────────────────────────────────────┘
 Inspector (native .inspector, 220–360 pt, collapsible): Details (Folder, Description),
 Form fields (list, Try Form / Close Form, trial form)
```

**Layout:**
- A fixed header, then the text, which takes all remaining height (min 100 pt), then a status line, a collapsible preview (at most 120 pt since Phase 3.5, scrolls) and a fixed action bar.
- Nothing scrolls except the text and the preview, so the text is never nested in a scrolling form.
- **Narrow windows:** width budgeting gives the editor priority. Shortcut controls and template tools wrap or use compact labels. The inspector opens in a sheet where its column would crowd the editor. Widening the window restores the preferred inline layout.
- **Short windows:** the action bar stays pinned and the preview can open in a bounded sheet if the inline card would crowd the editor.

**Header:** a new or duplicated snippet focuses the Shortcut field. The window title is the name, else the shortcut, else "New Snippet".
- the folder (or Unfiled) as context; clicking it opens the inspector;
- the name in the window-heading style, a plain text field with placeholder "Snippet name". A blank name still saves as the shortcut, as before.
- the shortcut (prompt "Shortcut"), the trigger with a visible "Expands" label, and the Enabled switch;
- shortcut conflicts and problems directly below them.

**Type and template tools:**
- the segmented Plain/Template switch;
- in template mode only: **Insert**, **Template Help** (popover) and an "N form fields" button that opens the inspector.

**Insert menu:**
- **Grouped sections:** Date and time; Clipboard and cursor; Variables and counters; Text; Other.
- **Submenus:** Form field, Conditions, Calculations, and Other snippet.
- **The tokens are the same 36 as before.** They're defined once in `TemplateInsertions`, and a test compiles every one, with the fields it refers to. They still insert at the caret or replace the selection.

**Text view:**
- The same `TemplateTextView`, keeping its literal text (every substitution off), undo, Unicode, the 20,000-character limit and Graphite-safe highlighting.
- **One instance for both modes.** Switching Plain/Template no longer recreates the view, so the caret and undo history survive. The text is replaced only when it changed outside the view (Revert, Insert), as before.
- 12 pt content inset.

**Status line:** the template error or missing-snippet warning, and the counter, which turns red past the limit.

**Preview:**
- Collapsible (expanded by default; remembered); the same previews as before.
- Plain text shows "You type", "Keyloom erases" and "Then types". Templates show the output with ‸ at the cursor position, plus the Live values switch, which sits inside the preview content.
- **Collapsed, nothing is evaluated.** Expanded, nothing changes: counters are only peeked, and the clipboard is read only with Live values on.

**Action bar:**
- The quiet state ("Saved", "Unsaved changes", "New snippet, not saved yet"), why Save is unavailable, or a save error.
- Then **Delete** (borderless trash icon, so it doesn't compete with Save), **Revert** and **Save** (prominent). The button binds no shortcut: Snippet → Save ⌘S is the single binding.
- No auto-save and no pop-up after saving. Revert asks for confirmation before resetting the draft. Navigation and delete keep their separate confirmations.
- **Moved:** Save/Revert/Delete moved from the window toolbar to this bar. The toolbar now holds **Show/Hide Inspector**, also in the View menu (⌥⌘I).

**Inspector:**
- A native `.inspector` (macOS 14), toggled from the toolbar; hidden by default and remembered.
- It edits the same `EditorModel` draft, with no copied state.
- **Details:** Folder, Description (2–6 lines).
- **Form fields:** detected fields, **Try Form** / **Close Form** and the trial form. Templates without fields show how to add one.
- It's an extra trailing column only while shown, never a permanent fourth column.

**Responsiveness:**
- `EditorModel` keeps **one compile per template text**, used by the error, fields, references and trial form. Before, it was up to 4 compiles per update.
- The body computes conflicts and save-ability once per update.
- Previews aren't evaluated while collapsed.
- Phase 8A/8B removed the two items left here: the preview reuses the editor's compiled template, and the conflict check is focused (below).

**Previews:** the editor (plain sample) in light and dark, in `DesignSystemPreviews.swift`.

## Refinements and app performance (Phases 3.5, 8A, 8B)

`MainWindow`, `SnippetEditor`, `KeyloomApp`, `SnippetLibrary`, `EditorModel`; additive changes in Core `SnippetFilter` and `Snippet`.

**Typing cost:**
- The detail editor is identified by `EditorModel` identity. An invisible `EditorStatePublisher` in the detail column is the only reader of the draft; it publishes the menu commands and the unsaved flag, so typing no longer re-renders the whole window and list.
- Plain mode no longer re-attributes the text on every keystroke.
- `TemplatePreview.evaluate` has an overload that reuses the editor's cached `CompiledTemplate`.
- The "Other snippet" submenu is its own view.

**List and search:**
- `SnippetFilter.matches(_:terms:)` splits the query once.
- `SnippetLibrary` keeps an unobserved revision and memoises `visible` per (revision, sidebar selection, query).
- Row previews use `content.prefix(256)`.

**Conflicts:** `SnippetRules.ShortcutTable` and `conflicts(for:trigger:in:excluding:)` check one shortcut against a per-revision table cached in the library. A 4,000-case randomised property test finds the same conflict set as `SnippetRules.conflicts`; only which conflict is reported first may differ. Strings that regroup when sliced are a theoretical gap; none were found.

**Presentation:** Template Help is grouped (Date and time, Clipboard and cursor, Variables and counters, Form fields, Conditions and calculations, Text, Snippets, Other, Escapes) with unchanged row texts. Rows have an accessibility label and value. The row preview and "Off" use secondary rather than tertiary colour. The status pill reads "Expansion: …" in VoiceOver.

## Settings (Phase 4)

`SettingsView.swift`.
- A `NavigationSplitView` sidebar inside the `Settings` scene, 780 × 540 pt, sidebar 190 pt. Categories: General, Appearance, Expansion, Templates, Permissions, Background Agent, Sync, Privacy, Data & Backups, About.
- The selection is remembered (`@AppStorage("settings.category")`); an unknown value opens General.
- One Pause control, in Expansion; Privacy links to it. Agent errors appear only in Background Agent.
- Data & Backups holds the database location and, last in its own section, Delete All Local Data with the same two-step flow.
- About shows the full version (for example "Version 1.0.0-beta.2 (22)", from `UpdateChecker.bundleVersion()`), the Apache-2.0 licence line and the tagline.
- Unchanged: permission logic, sync flows, import/export/backup/restore and update checks.

## Menu bar and onboarding (Phase 5)

**Menu order:** status and notices; Pause/Resume or Start; Stop Expansion Agent… (moved up, same confirmation); New Snippet, Search Snippets…, Open Keyloom; Settings…, Check for Updates…; Quit Keyloom, with "Expansion keeps running after quitting".

**Onboarding:** "Step N of 3", window-heading titles and the tagline. Corrected network copy: "The expansion agent has no networking code. The app goes online only when you check for updates." The buffer is described as "at most the last 66 characters, in memory only". The agent step's button is "Start Agent and Continue"; "Continue in Limited Mode" is bordered, and the limited-mode note is an `InlineFeedback` next to the buttons.

**Permissions panel:** dividers instead of row cards; "Need help?" opens while a request is pending; each row reads "<permission>, <state>" in VoiceOver. Permission logic is unchanged.

## Supporting interfaces (Phase 6)

- **Form panel:** header with the title or shortcut and `ShortcutLabel`; errors in `InlineFeedback`; a collapsible preview with Live clipboard inside; initial focus on the first text or number field (the panel only; the editor's trial form takes no focus).
- **Examples:** a field summary from the compiled template, a side-effect-free sample preview, and "Add Snippet" (still explicit; the new snippet is added disabled).
- **Sync:** `SectionHeading`, `SettingsRow` and `InlineFeedback`; "Connected Macs"; the recovery code is masked until "Show Code" (VoiceOver "Recovery code, hidden"), with `CopyFeedbackButton`.
- **Data dialogs:** singular and plural counts, tooltips and consistent alert styles; flows unchanged.
- **Update alerts:** full-sentence titles; failures use the warning style.

**Security fix (pre-existing defect found in review):** Delete All Local Data ignored test isolation and targeted the real support folder. `LocalData.supportDirectory` now resolves through `TestIsolation`: no marker, unchanged; a valid marker, the test database's folder, which `erase()` refuses; an invalid marker, an impossible path. Test: `DataIsolationTests`.

## Visual identity (Phase 7)

Three concepts in `~/KeyloomDesign/Branding`: Woven K; Interlocking loom threads (recommended; risk: it can read as "#"); Keyboard key-cap. The production icon is unchanged. Concepts only, awaiting approval.

## Expansion engine (Phase 8C, investigation only)

No engine code changed. Findings and options, each awaiting approval:

| Finding | Options |
|---|---|
| Latency: two `CGWindowList` front-window reads per plain expansion, and a PostEvent preflight per expansion | a cheaper window-ID query; a cached preflight |
| Long snippets in Chromium: 20-unit chunks, unpaced | per-app chunk size after measurement; opt-in paste for large bodies |
| Deletion race with the listen-only tap | (a) drain pending tap events before posting (narrows the race only); (b) opt-in active tap, which needs Accessibility |
| Integrated terminals: bundle-ID detection only | a per-app "treat as terminal" list (needs a schema or agent-path change); paste for those apps |

Deferred app performance work, also awaiting approval: off-main search with cancellation; in-place library updates instead of full reloads; capping the "Other snippet" menu.

## Decisions requiring approval

1. The visual review session (local plan `~/KeyloomTest/ui-review/REVIEW_PLAN.md`, outside the repository).
2. Phase 7 concept choice and whether to replace the production icon.
3. Each Phase 8C option above.
4. The deferred app performance items above.
