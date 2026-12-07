# Keyloom UX & UI audit (v1.0.0-beta.1)

Audit date: 2026-12-07. Scope: `Sources/KeyloomApp/*.swift`, user-facing strings in `Sources/KeyloomAppModel`, and `docs/user-guide/*.md`.

**Method and limits.** This audit was done from source only. The app, the agent and SwiftUI previews were not run, because running them would touch real data and TCC grants. Anything that depends on how the app renders (toolbar overflow, focus, contrast as drawn, VoiceOver order) is marked **verify** and listed in [Needs on-device verification](#needs-on-device-verification). HIG citations are to pages fetched on the audit date from `developer.apple.com/design/human-interface-guidelines/<page>`: settings, alerts, the-menu-bar, menus, keyboards, onboarding, toolbars, searching, windows, dark-mode, panels, writing, accessibility, sidebars.

**Priority scale**

| Priority | Meaning |
|---|---|
| P0 | Blocks a core task, or causes crash or data loss |
| P1 | Misleads users or silently corrupts or loses data in a common flow |
| P2 | Clear HIG violation or accessibility gap that a typical user will hit |
| P3 | Polish and consistency issues that make the app feel less native |
| P4 | Nice to have |

## Summary

The foundations are already native. The app uses `NavigationSplitView`, grouped `Form`s, `ContentUnavailableView` empty states, a `Settings` scene, a template-image `MenuBarExtra` with a menu (not a popover), `.cancelAction` and `.defaultAction` in sheets, and system semantic colours throughout. There are no hard-coded RGB colours, no custom animations, and no gradients or cards to remove. Dark mode and Reduce Motion should work without changes.

No P0 issues were found. The weak spots are:

1. **Permission recovery copy points at buttons that don't exist or are hidden** (P1). This is the most important flow in the app.
2. **Two silent data-integrity issues in the UI:**
   - The plain-text editor probably applies smart quotes and dashes to what users type (P1, verify).
   - Resetting a counter takes one click with no confirmation, which can repeat invoice numbers (P1).
3. **Information architecture:**
   - Settings has 9 panes, and some of them hold actions (import, backup, delete) rather than settings.
   - Search is silently limited to the current sidebar filter.
   - Several names are used for the same thing (agent, template, unfiled).
4. **Accessibility:**
   - Orange caption text is used for warnings, which is likely below contrast minimums.
   - The `NSTextView` template editor probably doesn't get its VoiceOver label.
   - The form panel probably doesn't put the first field in focus.

---

## Findings by area

### 1. Onboarding (`OnboardingView.swift`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| O1 | P2 | `OnboardingView.swift:30` | **Continue in Limited Mode** uses `.buttonStyle(.plain)` with `.foregroundStyle(.secondary)`, so it looks like grey text, not a button. Meanwhile the primary **Get Started** is disabled. Users who can't grant access yet see one disabled button and nothing else that looks clickable. HIG (onboarding): "Postpone nonessential setup flows". | Use a standard bordered button for **Continue in Limited Mode**, placed to the left of **Get Started**. |
| O2 | P3 | `OnboardingView.swift:27,77-81` | On step 2, **Continue** quietly registers a login item and starts the agent. The label doesn't say this. HIG (writing): "Be action oriented". | Rename the button on that step to **Start Agent** (or **Continue and Start Agent**). |
| O3 | P3 | `OnboardingView.swift:11` | The **Start expansion automatically at login** toggle is on by default. This is the user's choice, but an opt-out default is the less conservative option for a keyboard-monitoring helper. | Optional: default to off, or keep it on and keep the current wording. This is a product decision; it is flagged, not prescribed. |
| O4 | P3 | `OnboardingView.swift:13-37` | There is no progress indicator across the 3 steps. | Add a small secondary `Text("Step \(step+1) of 3")` in the button row. No dots and no animation. |
| O5 | P4 | `KeyloomApp.swift:20`, `OnboardingView.swift:44` | The window title "Welcome to Keyloom" repeats the large title inside the window. | Title the window "Keyloom Setup", or hide the title bar text. |
| O6 | P4 | `OnboardingView.swift:39` | The window is fixed at 520×460, and the welcome step isn't in a `ScrollView`. Longer localized text or larger text sizes would be clipped. | Wrap every step in `ScrollView`, as `permissionsStep` already is. |

### 2. Permission setup (`PermissionsView.swift`, `AgentMonitor.swift`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| PM1 | **P1** | Button is **Allow Access** (`PermissionsView.swift:65`); messages say "Click Ask macOS for Access" (`AgentMonitor.swift:437,441,443`) | Error messages name a button that doesn't exist. HIG (alerts and writing): "refer to a button using its exact title". | Change the three strings to "click Allow Access". |
| PM2 | **P1** | **Check Again** sits inside the collapsed **Need help?** disclosure (`PermissionsView.swift:23,79`), yet `AgentMonitor.swift:98,435,445` tell users to click it | The recovery action the app asks for is hidden. | Show **Check Again** in each row that isn't verified, next to **Allow Access**, while that row is in the `pending` state. Keep the help text in the disclosure. |
| PM3 | P2 | `PermissionsView.swift:112-113` | The row title **Text Expansion** doesn't exist anywhere in System Settings. The real pane is Accessibility or "System & App Protection Override", depending on the macOS version (`AgentMonitor.swift:84-87`), so users search for the wrong name. | Add the pane name to the row detail. For example: "Insert your saved snippets. In System Settings: \(typingPermissionPane())". |
| PM4 | P2 | `PermissionsView.swift:126-127,134` say "Keyloom Agent"; `SettingsView.swift:228`, `OnboardingView.swift:55,66` and `AgentMonitor` say "KeyloomAgent"; `docs/user-guide/permissions.md:3` says **Keyloom Agent** | System Settings lists the agent by `CFBundleName`, which is `KeyloomAgent` (`Configuration/KeyloomAgent-Info.plist`), so "Keyloom Agent" won't match. | Use **KeyloomAgent** wherever the copy refers to the System Settings entry. Don't add `CFBundleDisplayName`: that changes the signed Info.plist, which forces users to grant the permissions again. |
| PM5 | P4 | `PermissionsView.swift:62-64` | The waiting state is only the text "Waiting…". | Add `ProgressView().controlSize(.small)` next to it, labelled for VoiceOver. |

### 3. Main window: sidebar, list and detail (`MainWindow.swift`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| M1 | P2 | `SnippetLibrary.swift:48` (`sidebar.includes && matches`), prompt `MainWindow.swift:37` | Search only covers the current sidebar filter (for example **Disabled** or a folder), but the prompt says "Search snippets". A hit in another folder shows "No Results". HIG (searching): "Clearly display the current scope of a search". | Pick one: (a) search **All Snippets** whenever the query isn't empty (smallest change: `query.isEmpty ? sidebar.includes($0) : true`), or (b) make the prompt follow the scope, such as "Search \(folder name)". (a) matches Notes and Mail. |
| M2 | P2 | `MainWindow.swift:365-375` | `AgentStatusPill` shows "Expansion off: Input Monitoring needed" in orange but can't be clicked, so there is no route from the problem to the fix. | Make it a `Button` that opens Settings at the right pane (see S3). Use `.buttonStyle(.borderless)` with the same label. |
| M3 | P3 | `KeyloomApp.swift:12`, `MainWindow.swift:30` | The window is titled "Keyloom" whenever no snippet is selected. HIG (toolbars): "Don't title windows with your app name". | Set `.navigationTitle` to the sidebar selection ("All Snippets" or the folder name) on the content column. Keep the shortcut as the editor title. |
| M4 | P3 | `KeyloomApp.swift:15`, `MainWindow.swift:150,178` | The minimum width is 760, and the sidebar (180) plus list (220) take most of it. That leaves about 360 pt for a grouped `Form` with `LabeledContent` previews, which wraps badly (verify). | Add `.navigationSplitViewColumnWidth(min: 380, ideal: 460)` to the detail column and raise `minWidth` to about 820. |
| M5 | P3 | `MainWindow.swift:156-169` | Snippets can't be dragged onto a folder, and there is no multi-select. **Move to** is only in the context menu. | Add `.draggable(s.id.uuidString)` on rows and `.dropDestination(for: String.self)` on folder rows. Both are native SwiftUI and need no new model. |
| M6 | P3 | `KeyloomApp.swift:18` | There are no `SidebarCommands()`, so View ▸ Show/Hide Sidebar (⌃⌘S) is missing. | `.commands { SidebarCommands(); KeyloomCommands(model:) }`. |
| M7 | P4 | `MainWindow.swift:199` | The empty state for an empty filter ("Nothing Here") offers no next step. HIG (writing): "Provide clear next steps on any blank screens". | Add an action: **Show All Snippets**, or **Browse Examples** for the Templates filter. |
| M8 | P4 | `MainWindow.swift:10-11` | The sidebar and selected snippet aren't restored when the window reopens. | Store the sidebar selection in `@SceneStorage`. |

### 4. Snippet editor (`SnippetEditor.swift`, `EditorModel.swift`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| E1 | **P1** (verify) | Plain-text `TextEditor` at `SnippetEditor.swift:60-63`. Only `TemplateTextView` turns off substitutions (`:284-287`). | SwiftUI's `TextEditor` follows the system "Use smart quotes and dashes" setting, which is on by default. Plain snippets would then store `"` as a curly quote and `--` as `—`, so code, shell and email-address snippets expand incorrectly. Template mode is protected; plain mode isn't. | Use `TemplateTextView` for plain text too, with highlighting off (add a `highlights: Bool`). It already disables quote, dash, replacement and spelling substitution. |
| E2 | P2 | `SnippetEditor.swift:49-51` | `.accessibilityLabel("Template text")` on an `NSViewRepresentable` usually doesn't reach the `NSTextView` inside it, so VoiceOver reads "text" (verify). | Call `view.setAccessibilityLabel("Template text")` in `makeNSView`. |
| E3 | P3 | `Snippet.swift:141` used by `SnippetEditor.swift:27` | The conflict text is raw and mostly lowercase, with no full stop: ";a conflicts with ;a: duplicate shortcut". HIG (writing): "be clear about what someone can do to fix it". | Map conflicts in `UserMessage` or `EditorModel`: duplicate → "Another snippet already uses ;a. Choose a different shortcut."; prefix → "“;a” expands while you type “;ab”, so “;ab” could never be typed." |
| E4 | P3 | `SnippetEditor.swift:80-82` | The general validation message is shown at the bottom of the form, far from the field it's about. HIG (writing): "display it as close to the problem as possible". | Put shortcut and name problems in the first section's footer, which already shows conflicts. |
| E5 | P3 | `MainWindow.swift:68-72` with `SnippetEditor.swift:94-95` | Deleting a **new, unsaved** snippet still asks "Delete this snippet? Its content is erased from the database". There's nothing in the database yet. | Skip the dialog when `editor.isNew` (just discard), or title it "Discard this new snippet?". Name the item in the title: "Delete “;sig”?". |
| E6 | P3 | `KeyloomApp.swift:67` | The menu item is a static **Enable / Disable**. HIG (menus): menu items reflect their current effect. | Make it a dynamic title: **Disable Snippet** or **Enable Snippet**, from the focused draft's `enabled`. |
| E7 | P3 | `SnippetEditor.swift:35` vs `MainWindow.swift:127,162` | The folder picker says "None", but the sidebar and **Move to** say "Unfiled". | Use "Unfiled" in the picker. |
| E8 | P3 | `SnippetEditor.swift:49` and `:60` | Tab inserts a tab character in both editors, which traps Full Keyboard Access users. They have to know to press ⌃Tab. HIG (keyboards): "Support Full Keyboard Access". | Keep the behaviour, since tabs can be legitimate content. Mention ⌃Tab in Template Help and in usage.md. |
| E9 | P4 | `SnippetEditor.swift:92` and `KeyloomApp.swift:62` | ⌘S is registered twice, once on the toolbar button and once in the menu. | Remove `.keyboardShortcut` from the toolbar button. |
| E10 | P4 | `SnippetEditor.swift:90` | **Revert** appears and disappears, which moves the toolbar items. | Always show it and disable it when the draft isn't dirty. |
| E11 | P4 | `SnippetEditor.swift:344,366` | Template Help uses `{snippet:/sig}`; the rest of the UI uses `;sig`. | Use `;sig`. |
| E12 | P4 | `SnippetEditor.swift:165-167` vs `FormWindow.swift:39` | The editor toggle is "Live values" but the form toggle is "Live clipboard". | Use one term, "Live values". |

### 5. Folders (`MainWindow.swift:120-151, 305-336`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| F1 | P3 | `MainWindow.swift:313-329` | The folder sheet has no title or heading. It is just a text field labelled "Folder name" with Create or Rename buttons. | Add `Text(isRename ? "Rename Folder" : "New Folder").font(.headline)` as the first row, or a `Section` header. |
| F2 | P4 | `MainWindow.swift:130-138` | Folders can't be renamed in place. | Optional: double-click to rename via a `TextField` in the row. The sheet is acceptable. |

### 6. Settings (`SettingsView.swift`, `SyncSettingsView.swift`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| S1 | P2 | `SettingsView.swift:16-27` (9 panes at `width: 560`) | HIG (settings): "Minimize the number of settings" and "Put general, infrequently changed settings in your custom settings area". At 560 pt, nine toolbar items including "Startup & Agent" and "Import & Export" are likely to overflow or crowd (verify). | Merge to 5–6 panes: **General** (menu bar and login), **Expansion** (keep), **Variables** (renamed from Templates, see T1), **Sync**, **Agent** (Startup & Agent plus Permissions), **Privacy**. Move Import & Export to the File menu (S2). Remove About (S7). |
| S2 | P2 | `SettingsView.swift:270-308` | Import, Export, Back Up and Restore are one-off actions on the library, not settings. HIG (the-menu-bar): "Even when commands are available elsewhere in your app, it's important to list them in the menu bar". | Add `CommandGroup(after: .saveItem)` with **Import Snippets…**, **Export Snippets…**, **Back Up Library…** and **Restore from Backup…**, calling the existing `ArchiveTransfer` functions. Keep the pane only as a pointer, or drop it. |
| S3 | P3 | `SettingsView.swift:13` | The selected pane is `@State`, so Settings always opens on General. HIG (settings): "Restore the most recently viewed pane". This also blocks deep links such as "Allow access later in Settings → Permissions". | Use `@AppStorage("settingsTab")`, with `SettingsTab` made `String`-backed. Code elsewhere can set it before calling `openSettings()`, which also fixes M2. |
| S4 | P3 | `SettingsView.swift:69-73` and `:257-259` | The **Pause expansion** toggle appears in both Expansion and Privacy. | Keep it only in Expansion (and the menu bar). |
| S5 | P3 | `SettingsView.swift:265`, `SyncSettingsView.swift:76` | The whole Privacy pane and the "What syncs" section are set in `.callout`, which is smaller than standard settings body text. | Remove `.font(.callout)` and keep `.caption` for real footnotes. |
| S6 | P3 | `SettingsView.swift:210-212` vs `MenuBarContent.swift:35,44-52` | **Stop** in Settings has no confirmation, but **Stop Expansion Agent…** in the menu bar does. | Use the same confirmation for both: move `confirmStop` into a shared helper. |
| S7 | P4 | `SettingsView.swift:379-397` | The About pane duplicates the standard About panel and uses an SF Symbol instead of the app icon. | Remove it. Keep **Check for Updates…** in the app menu. If it stays, use `Image(nsImage: NSApp.applicationIconImage)`. |
| S8 | P4 | `SettingsView.swift:50` | Shows `error.localizedDescription` instead of `UserMessage.text(for:)`. | Use `UserMessage`, for consistency. |
| S9 | P4 | `SettingsView.swift:202` | **Process ID** is shown in the user-facing Status section. | Move it behind a ⌥ (Option) reveal, or remove it. |

### 7. Templates settings: variables and counters (`SettingsView.swift:120-177`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| T1 | P3 | Settings tab "Templates" (`:19`) vs sidebar filter "Templates" (`MainWindow.swift:126`) | One name for two different things: the variables and counters pane, and the list of template snippets. | Rename the pane **Variables** (subtitle "Variables & Counters"). |
| T2 | **P1** | `SettingsView.swift:163` | **Reset** on a counter is a borderless button with no confirmation and no undo. After a reset, the next `{counter:invoice}` inserts 1 again, which breaks the "numbers are never reused" promise (`usage.md:88`) and can duplicate invoice numbers. HIG (alerts): show an alert for an "uncommon destructive action that they can't undo". | Use a `confirmationDialog`: "Reset counter “invoice”?" / "The next expansion inserts 1. Numbers already used may be repeated." with **Reset** (`role: .destructive`) and **Cancel**. |
| T3 | P2 | `SettingsView.swift:139-140` | **Remove variable** happens immediately, with no confirmation. Sensitive values may exist nowhere else. | Add the same `confirmationDialog` pattern. |
| T4 | P3 | `SettingsView.swift:144-149` | The add row uses lowercase placeholders "name" and "value", has no visible labels, and Return doesn't submit. You also can't edit an existing value except by re-adding it under the same name. | Add `.onSubmit` on the value field to trigger Add, and make the value text in each row editable on click. |

### 8. Menu bar extra (`MenuBarContent.swift`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| MB1 | P3 | `MenuBarContent.swift:31-36` | The disabled text item "Expansion keeps running after quitting" sits between **Quit** and **Stop Expansion Agent…**, so Quit isn't the last item. HIG (menus): group related items. Quit is conventionally last. | Move **Stop Expansion Agent…** up next to **Pause** and **Start**. Drop the static text (the Stop confirmation already explains this) and end the menu with **Quit Keyloom**. |
| MB2 | P3 | `MenuBarContent.swift:23-24` vs `KeyloomApp.swift:50,80` | "New Snippet…" and "Search Snippets…" vs "New Snippet" and "Find Snippets". HIG (menus): use an ellipsis only when the action needs more input. Neither does. | Use **New Snippet** and **Find Snippets** in both places. |
| MB3 | P4 | `MenuBarContent.swift:13` | The status line is a disabled item, which is fine. When expansion is off it could offer the fix directly. | When not active, add **Fix Permissions…**, which opens Settings at the Agent pane (S3). |

### 9. Dynamic forms panel (`FormWindow.swift`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| FP1 | P2 (verify) | `FormWindow.swift:172-190`; no `@FocusState` or `defaultFocus` | The panel opens while the user is typing, but nothing puts the first field in focus, so they have to click. A keyboard-first flow should let them type straight away. | `.defaultFocus($focused, firstField.name)` (macOS 13+), or a `@FocusState` that is set in `onAppear`. |
| FP2 | P3 | `FormWindow.swift:178` | The title "Keyloom: ;shortcut" leads with the app name. HIG (panels): "Write a brief title that describes the panel's purpose". | Use `session.title.isEmpty ? session.shortcut : session.title`, which is already the form header. Then remove the duplicate header. |
| FP3 | P3 (verify) | `FormWindow.swift:88` | It's unclear whether Return in a multi-line field (`axis: .vertical`) inserts a newline or triggers **Insert**. Either way, users need a way to submit from the keyboard. | Make sure ⌘Return submits: `.keyboardShortcut(.return, modifiers: .command)` on Insert, alongside the default action. |
| FP4 | P4 | `FormWindow.swift:80` | The " *" required marker is read as "star" (already mitigated with a hint, `:72`). | Fine. Optionally put the "* Required" legend in the footer. |

### 10. Import, export, backup and restore (`ArchiveTransfer.swift`, `SettingsView.swift:270-377`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| X1 | P2 | `ArchiveTransfer.swift:118-136` | **Delete All Local Data**: both alerts have the destructive path as the Return default (**Continue…** then **Delete All Data**), so ↩ ↩ erases everything. HIG (alerts): "If you want to encourage people to read an alert … avoid making any button the default". | On the second alert, set `second.buttons.first?.keyEquivalent = ""`, keep `hasDestructiveAction`, and give Cancel the `"\u{1b}"` key equivalent. |
| X2 | P3 | `ArchiveTransfer.swift:16,18,39,54,301-302`, `:89` | "snippet(s)", "record(s)", "variable(s)". | Use automatic grammar agreement: `String(localized: "Imported ^[\(n) snippet](inflect: true).")`. |
| X3 | P3 | `ArchiveTransfer.swift:17-24` | The import confirmation packs format, rejects, notes and up to 10 warnings into `informativeText`, which becomes a wall of text in an alert. HIG (alerts): "Include informative text only if it adds value". | Keep the counts in the alert. Put warnings in a scrollable `NSTextView` accessory (about 120 pt high), or a **Show Warnings** disclosure. |
| X4 | P3 | `ArchiveTransfer.swift:93-95` | **Restore** replaces the whole library, but the button isn't marked destructive. | Set `confirm.buttons.first?.hasDestructiveAction = true`. |
| X5 | P3 | `SettingsView.swift:298-300` | The **Include sensitive variables** toggle comes *after* **Back Up Now…**. | Put the toggle first, then the button. |
| X6 | P3 | `SettingsView.swift:322-376` | The export sheet has no title. **Choose…** is a segmented label with an ellipsis, and choosing snippets relies on ⌘-click multi-select in a `List`, which is hard to discover. | Add a header "Export Snippets". Rename the segment to **Selected**. Use a checkbox `Toggle` per row. |
| X7 | P4 | `ArchiveTransfer.swift:39,54,73,98` | Success is reported with blocking informational alerts. HIG (alerts): "Avoid using an alert merely to provide information". | Acceptable after an explicit file action. Better: reveal the exported file in Finder (`activateFileViewerSelecting`) and skip the alert. |

### 11. Sync (`SyncSettingsView.swift`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| SY1 | P2 | `SyncSettingsView.swift:59` | **Replace Sync Key…** runs immediately. Every other Mac then needs the new code. The ellipsis suggests a confirmation step that doesn't exist. | Add a `confirmationDialog`: "Replace the sync key?" / "Your other Macs stop syncing until you enter the new recovery code on each one." with **Replace Key** and **Cancel**. |
| SY2 | P3 | `SyncSettingsView.swift:131-153`, also F1 and X6 | Sheets have no title, so the user can't tell Set Up from Join at a glance. | Add a header row: "Set Up Sync" or "Join Sync". |
| SY3 | P3 | `SyncSettingsView.swift:78` | The sync error is shown at the bottom of a long form, far from the action that caused it. | Show it in the Status section next to `lastError` (`:27`). |
| SY4 | P3 | `SyncSettingsView.swift:218` | `c.kind.rawValue.capitalized` puts a raw enum name in the UI. | Map each kind to a display string. |
| SY5 | P4 | `SyncSettingsView.swift:228-229,237` | The Keep Both explanation appears twice: in a tooltip and in a footer. | Keep only the footer. |

### 12. Updates (`ArchiveTransfer.swift:151-194`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| U1 | P2 | `UpdateFlow.run` (`:154-157,171`) | While checking and downloading there is no visible progress. The menu item just turns disabled for several seconds, and the download is silent. | During the check and download, show a small non-modal window or `NSPanel` with an indeterminate `ProgressView` and **Cancel**. At minimum, show an `NSAlert` with a progress accessory. |
| U2 | P3 | `:167` | Release notes are cut off at 2000 characters inside `informativeText`, which doesn't scroll. | Use a scrollable accessory view, or show a short summary with **Release Notes…** opening the releases page. |
| U3 | P4 | `:161` | The "up to date" message could follow macOS wording. | "You're up to date." / "Keyloom \(v) is the latest version." |

### 13. App-level dialogs (`KeyloomApp.swift`, `MainWindow.swift`)

| # | P | Evidence | Issue | Smallest native fix |
|---|---|---|---|---|
| D1 | P3 | `KeyloomApp.swift:121-127` | The quit-with-unsaved-changes alert makes **Cancel** the default. HIG (alerts): "you don't want to make a Cancel button the default button". It also offers no way to get to the draft. | Buttons: **Review Changes** (default, opens the main window), **Cancel**, **Quit Anyway**. |
| D2 | P4 | `MainWindow.swift:58-67` | "Save changes to this snippet?" is fine. Naming the snippet would match macOS: "Do you want to save the changes to “;sig”?". | Interpolate the shortcut. |
| D3 | P4 | `MainWindow.swift:96` | The generic alert is titled "Keyloom". HIG (alerts): avoid titles that convey no information. | Title it with the failed action, for example "Couldn't Move Snippet". Alternatively, title it with the message and put details in `message`. |

---

## Keyboard shortcut inventory

### Existing

| Shortcut | Command | Where | Note |
|---|---|---|---|
| ⌘N | New Snippet | File (`KeyloomApp.swift:53`) | Opens the main window if needed. |
| ⇧⌘N | New Folder… | File (`:57`) | Disabled with no main window. |
| ⌘S | Save | Snippet menu (`:62`) and toolbar (`SnippetEditor.swift:92`) | Registered twice (E9). Standard placement is the File menu. |
| ⌘D | Duplicate | Snippet (`:65`) | |
| ⇧⌘E | Enable / Disable | Snippet (`:68`) | Static title (E6). |
| ⌘F | Find Snippets | Edit, after text editing (`:83`) | `usage.md:40` says it is also in the Snippet menu. It isn't. |
| ⌫ (list in focus) | Delete… (confirmed) | `MainWindow.swift:177` | ⌘⌫ deliberately left free (`KeyloomApp.swift:71`). Reasonable. |
| ⌘, | Settings… | System, plus menu bar extra (`MenuBarContent.swift:27`) | |
| ⌘Q | Quit | System, plus menu bar extra | |
| ↩ / Esc | Default / Cancel | Folder sheet, Examples, Export, Sync sheets, form panel, onboarding | Good. |
| Esc | Close | Recovery code, Conflicts, form outcome (`onExitCommand`) | Good. |

### Recommended additions (only frequent or standard commands)

| Shortcut | Command | Rationale |
|---|---|---|
| ⌃⌘S | View ▸ Show/Hide Sidebar | Standard; add `SidebarCommands()` (M6). |
| ⌘↩ | Insert (form panel) | Submit from multi-line fields (FP3). |
| ⌥⌘P | Pause / Resume Expansion (app menu or a new **Expansion** group) | The most frequent agent control; today it's only in the menu bar extra and Settings. Check it doesn't collide with existing shortcuts. |
| (none) | File ▸ Import Snippets… / Export Snippets… / Back Up Library… / Restore from Backup… | Menu items need no shortcuts (S2). |
| (none) | Help ▸ Keyloom Help / Template Syntax | Replace the empty Help menu with links to `docs/user-guide` and the `TemplateHelp` popover. |

Move **Save** and **Duplicate** into the File menu (`CommandGroup(replacing: .saveItem)`) so they sit where Mac users look. Keep the **Snippet** menu for Enable/Disable, Move To and Delete.

---

## Accessibility checklist

| Item | Status | Evidence / action |
|---|---|---|
| System semantic colours, no hard-coded RGB | ✅ | No `Color(red:)` or `NSColor(red:)` anywhere. Syntax colours use `.systemPurple`, `.systemBlue` and `.secondaryLabelColor`. |
| Dark mode | ✅ (verify) | Backgrounds are `.background.secondary` and `.quaternary`; the menu bar icon is a template image. HIG (dark-mode): "Embrace colors that adapt". |
| Reduce Motion | ✅ | No custom animations. |
| Contrast of warning text | ⚠️ P2 | `.foregroundStyle(.orange)` on `.caption` or `.callout` **text**: `SnippetEditor.swift:28,73`; `FormWindow.swift:23,33`; `ExamplesGallery.swift:38`; `SettingsView.swift:104,192,205,215,351`; `SyncSettingsView.swift:27,28`; `MainWindow.swift:373`. System orange on a light background is well below 4.5:1 (verify with Accessibility Inspector). HIG (accessibility): "Strive to meet color contrast minimum standards". **Fix:** colour only the symbol: `Label { Text(msg) } icon: { Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange) }`. `.red` caption text needs the same check. |
| Information not by colour alone | ✅ | Warnings carry symbols. The **Off** text in `SnippetRow` doesn't rely on colour. |
| VoiceOver labels on icon-only controls | ✅ | Remove-buttons (`SettingsView.swift:88,140`), clear-date (`FormWindow.swift:154`), sync peer remove, status icons. |
| VoiceOver on `NSViewRepresentable` editor | ⚠️ P2 | E2. |
| Snippet row reading | ⚠️ P3 | `.combine` (`MainWindow.swift:360`) makes VoiceOver read the **entire** content (up to the maximum length). Give it a custom `accessibilityLabel`: shortcut, name, first 80 characters. |
| Required fields in forms | ✅ | `accessibilityHint("Required")` (`FormWindow.swift:72`). |
| Permission rows | ✅ | Combined label "Input Monitoring: allowed" (`PermissionsView.swift:72`). |
| Progress indicators labelled | ✅ / ⚠️ | Sync and form spinners are labelled. Updates have none (U1). |
| Full Keyboard Access | ⚠️ P3 | Tab trap in the editors (E8). The plain-style **Continue in Limited Mode** button (O1) should be checked for focusability. |
| Larger text | ⚠️ P4 | macOS has no Dynamic Type for SwiftUI. The fixed-size onboarding window and sheets (`frame(width:)`) could clip with longer localizations (O6). |
| Focus on open | ⚠️ P2 | Form panel (FP1). The folder sheet should also put the text field in focus (`@FocusState`). |

---

## Copy and wording issues

**Terminology to standardize** (HIG, writing: "Build language patterns")

| Concept | Variants found | Use |
|---|---|---|
| Background process | "expansion agent", "background agent", "KeyloomAgent", "Keyloom Agent", "background helper" (`AgentMonitor.swift:580`), "background item" (`:439`), "Background job" (`SettingsView.swift:197`) | **expansion agent** in prose; **KeyloomAgent** only when naming the System Settings entry. |
| Template | "Dynamic template", "Template", "workflow template" (`MainWindow.swift:45`), "Examples" | **Template**. The toolbar button is **Examples**, with the tooltip "Add an example template". |
| No folder | "Unfiled", "None" | **Unfiled** |
| Search | "Search snippets", "Find Snippets", "Search Snippets…" | **Find Snippets** (menus), "Search" (field prompt with scope). |
| Preview toggle | "Live values", "Live clipboard" | **Live values** |
| Permission button | **Allow Access**, "Ask macOS for Access" | **Allow Access** (PM1) |

**Specific strings**

| Where | Current | Suggested |
|---|---|---|
| `AgentMonitor.swift:437,441,443` | "…click Ask macOS for Access again." | "…click Allow Access again." |
| `Snippet.swift:141` (shown in the editor) | ";a conflicts with ;b: duplicate shortcut" | "Another snippet already uses ;a." |
| `MainWindow.swift:71` (new snippet) | "Its content is erased from the database." | Skip the dialog, or "This new snippet hasn't been saved." |
| `UserMessage.swift:21` | "It no longer exists. …" | "This item no longer exists. …" |
| `UserMessage.swift:31` fallback | `sentence(String(describing: error))` can show Swift enum dumps | Fall back to "Something went wrong." with details (as `withDetails` already does). |
| `ArchiveTransfer.swift` | "snippet(s)" etc. | Inflected plurals (X2). |
| `MenuBarContent.swift:33` | Disabled item "Expansion keeps running after quitting" | Remove (MB1). |
| `AgentSettings` `SettingsView.swift:188` | "Independent of starting or stopping it now: …" | "Starting at login is separate from starting the agent now. Quitting Keyloom doesn't stop expansion." |
| `docs/user-guide/usage.md:40` | ⌘F is "also in the Snippet menu" | It is in the Edit menu. |

---

## Needs on-device verification

These need a test build in a throwaway user account. Per AGENTS.md they belong in `docs/VALIDATION_BACKLOG.md`, which the maintainer owns.

1. E1: Does the plain `TextEditor` turn `"` and `--` into smart characters with the system defaults?
2. S1: Does the 9-pane Settings toolbar overflow at 560 pt?
3. E2: What does VoiceOver announce for the template editor?
4. FP1 and FP3: Which control has focus when the form panel opens? What does Return do in a multi-line field?
5. Contrast: measure orange and red caption text in light and dark mode with Accessibility Inspector.
6. M4: How does the editor lay out at the 760 pt minimum width?

---

## Prioritized list for beta.3

Each item is small and stays inside the current SwiftUI structure.

1. **PM1 + PM2** (P1): fix the "Ask macOS for Access" strings and bring **Check Again** out of the disclosure.
2. **E1** (P1, after verifying): use `TemplateTextView` without highlighting for plain snippets.
3. **T2 + T3** (P1/P2): confirm counter reset and variable removal.
4. **X1** (P2): no Return default on the final **Delete All Data** alert.
5. **SY1** (P2): confirm **Replace Sync Key…**.
6. **M1** (P2): search **All Snippets** whenever the query isn't empty.
7. **Contrast** (P2): orange and red only on symbols, not on text.
8. **FP1** (P2): focus the first field when the form panel opens.
9. **S3 + M2** (P2/P3): `@AppStorage` settings pane, and make the status pill open Settings at the Agent pane.
10. **PM3 + PM4** (P2): show the System Settings pane name in the permission row, and use "KeyloomAgent" consistently.
11. **O1** (P2): make **Continue in Limited Mode** a real button.
12. **S1 + S2** (P2): fewer Settings panes, and File-menu commands for Import, Export, Back Up and Restore. This is the largest item; it can move to beta.4 if time is short.
