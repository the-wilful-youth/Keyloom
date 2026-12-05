# UI walkthrough (Phase 10, maintainer session)

A manual pass through the app, in order. Fill in **Result** with ✅, ❌ (with a note) or "n/a". Code-level review and unit tests already cover the logic behind each step (`Tests/KeyloomAppModelTests`); this checklist covers what only a person at the Mac can see: layout, focus, VoiceOver, appearance and real panels.

**Setup**
- Build the bundle as in docs/DEVELOPMENT.md. Use a test library so your real one isn't touched: `KEYLOOM_DB=/tmp/keyloom-ui/keyloom.sqlite3 open Keyloom.app` (or `swift run Keyloom` with the same variable). The agent keeps reading its own database unless it was started with the same variable.
- Create two empty folders for sync: `mkdir -p /tmp/keyloom-ui/sync-a /tmp/keyloom-ui/sync-b`, and a second test DB path for the "other Mac": `/tmp/keyloom-ui/b/keyloom.sqlite3`.
- Don't grant permissions until step 1.6.

## 1. Launch and onboarding

| # | Step | Expected | Result |
|---|---|---|---|
| 1.1 | Launch with a fresh test DB | Main window and "Welcome to Keyloom" open; Dock icon shown (if onboarding was completed before, open it with Settings → Permissions → Show Welcome Guide) | |
| 1.2 | Welcome step: press ⏎ | Advances to "Background agent" (Continue is the default button) | |
| 1.3 | Toggle "Start expansion automatically at login" off, press ⏎ | Step 3; agent job set up, but nothing starts at login | |
| 1.4 | Back, then Continue | Back works; no duplicate start | |
| 1.5 | Step 3/4 before granting | Permission rows say "Unknown until the agent runs" or "Not allowed" in text, not colour only | |
| 1.6 | Grant Input Monitoring / event posting now (session step) | Rows change to "Allowed"; "Ask macOS for Access" disabled once allowed | |
| 1.7 | Done | Onboarding closes; doesn't reappear on next launch | |

## 2. Main window and menu bar

| # | Step | Expected | Result |
|---|---|---|---|
| 2.1 | Empty library | "No Snippets Yet" with a New Snippet button | |
| 2.2 | Toolbar | New Snippet (+), Examples, status pill with text; hovering shows help | |
| 2.3 | Menu bar icon menu | Status line, Pause/Resume, New Snippet…, Search Snippets…, Open Keyloom, Settings… ⌘,, Check for Updates…, Quit, Stop Expansion Agent… | |
| 2.4 | Menu bar → New Snippet… with the window closed | Window opens with a new draft | |
| 2.5 | Menu bar → Search Snippets… | Window opens with the search field focused | |
| 2.6 | App menus | File: New Snippet ⌘N, New Folder… ⇧⌘N. Snippet: Save ⌘S, Duplicate ⌘D, Enable / Disable ⇧⌘E, Delete… (no shortcut; ⌫ in the focused list). Edit: Find Snippets ⌘F. Items disabled when they don't apply | |
| 2.7 | Pause from the menu bar, then Resume | Status line and pill text change; icon changes | |

## 3. Settings tabs

| # | Step | Expected | Result |
|---|---|---|---|
| 3.1 | ⌘, then each tab | General, Expansion, Templates, Sync, Startup & Agent, Permissions, Privacy, Import & Export, About; nothing clipped at 560 pt width | |
| 3.2 | General: hide menu bar icon | Caption switches to "Closing the Keyloom window quits the app"; turn it back on | |
| 3.3 | Expansion: Add App… → TextEdit, then remove it | Listed with bundle id; remove button reads "Stop excluding TextEdit" in VoiceOver | |
| 3.4 | Templates: add variable `first_name` = `Anu`; tick Sensitive | Value masked "••••••"; invalid name (`1x`) keeps Add disabled | |
| 3.5 | Startup & Agent: Stop, Start, Restart | Status text follows each action | |

## 4. Folders

| # | Step | Expected | Result |
|---|---|---|---|
| 4.1 | ⇧⌘N, type "Work", ⏎ | Sheet focuses the name field; ⏎ creates once; folder listed | |
| 4.2 | ⇧⌘N, type "work", ⏎ | Inline red message "A folder named “work” already exists." (sentence, no "conflict:") | |
| 4.3 | ⇧⌘N then Esc | Sheet closes, nothing created | |
| 4.4 | Context menu → Rename Folder… | Field prefilled; ⏎ renames | |
| 4.5 | Edit a snippet in "Work" without saving, then Delete Folder… on "Work" | Snippet moves to Unfiled; the draft keeps your edit, its folder picker shows None; Save succeeds (no "changed elsewhere") | |
| 4.6 | Move a snippet via context menu → Move to | Moves; badge counts update | |

## 5. Editor and templates

| # | Step | Expected | Result |
|---|---|---|---|
| 5.1 | ⌘N | New draft; focus in Shortcut field | |
| 5.2 | Shortcut `;sig`, text "Best,\nAnu", ⌘S | Saved; preview shows "Keyloom erases 4 characters" and ⏎ markers | |
| 5.3 | New snippet `;s` | Orange warning "… ;s expands while typing ;sig …"; Save disabled | |
| 5.4 | Type: Dynamic template; Insert → Date, Clipboard | Inserted at caret; syntax colours visible | |
| 5.5 | Enter `{nope}` | Red error with line/column; Save disabled | |
| 5.6 | Preview: Live values off, then on | Off: "‹clipboard text›"; on: your clipboard | |
| 5.7 | Template Help (?) | Popover readable, scrolls | |

## 6. Workflow editor and Try Form

| # | Step | Expected | Result |
|---|---|---|---|
| 6.1 | Template `Hi {field:name|label=Name|required} {checkbox:more|label=More}` | Form fields panel lists both with kinds | |
| 6.2 | Try Form | Form appears inline; "Name *" field; preview shows "‹Name›" | |
| 6.3 | Type a name; tick More | Preview updates; nothing typed anywhere, counters unchanged | |
| 6.4 | Edit the template text | Trial form closes (rebuilt on demand) | |
| 6.5 | Real form: enable the snippet, type its shortcut in TextEdit | Floating panel; focus in first field; ⏎ inserts, Esc cancels | |
| 6.6 | Let a form expire (2 min) | "This form has expired"; Close (⏎) and Esc both close it | |

## 7. Examples gallery

| # | Step | Expected | Result |
|---|---|---|---|
| 7.1 | Toolbar → Examples | Sheet with categories; first selection prefills a shortcut | |
| 7.2 | Change shortcut to one that clashes (e.g. prefix of `;sig`) | Orange message names the conflict; Add Snippet disabled | |
| 7.3 | Valid shortcut, ⏎ | Added disabled, selected in the list | |
| 7.4 | Open gallery while the editor has unsaved edits, add an example | Save / Discard / Cancel dialog before switching | |
| 7.5 | Esc in the gallery | Closes without adding | |

## 8. Search

| # | Step | Expected | Result |
|---|---|---|---|
| 8.1 | ⌘F, type "best" | Matches content; empty result shows "No Results" | |
| 8.2 | Sidebar Templates while searching | Only matching templates | |
| 8.3 | Search "cafe" for a snippet containing "Café" | Found (diacritic-insensitive) | |

## 9. Unsaved changes

| # | Step | Expected | Result |
|---|---|---|---|
| 9.1 | Edit a snippet, select another | Save / Discard Changes / Cancel; Esc = Cancel | |
| 9.2 | Edit, then ⌘N; edit, then ⌘D | Same dialog each time | |
| 9.3 | Edit, ⌘Q | "Quit with unsaved changes?"; Cancel is default (⏎) | |
| 9.4 | Edit, close the window (⌘W), reopen from the menu bar | "Unsaved changes restored" alert; draft back | |
| 9.5 | Edit, ⌘W, then Quit from the menu bar without reopening | "Quit with unsaved changes?" mentions the closed window's draft | |
| 9.6 | Edit a snippet, change it with `keyloom` CLI, Save | "This snippet was changed elsewhere … Revert …"; nothing overwritten | |

## 10. Keyboard-only navigation

Turn on System Settings → Keyboard → Keyboard navigation.

| # | Step | Expected | Result |
|---|---|---|---|
| 10.1 | Tab / ⇧Tab through main window | Sidebar → list → editor fields → toolbar reachable; no trap in the template text view (⌃Tab leaves it) | |
| 10.2 | Arrow keys in sidebar and list | Selection moves; editor follows | |
| 10.3 | Each sheet: folder, export, sync set up/join, recovery code, conflicts, examples | ⏎ = default button, Esc = cancel/close | |
| 10.4 | Delete-all alerts (Settings → Privacy) | Esc/Cancel stop at either step; nothing deleted | |
| 10.5 | ⌘⌫ while the cursor is in a text field; then select a snippet in the list and press ⌫ (and ⌘⌫) | Text field: deletes to line start, no dialog. List focused: "Delete this snippet?" confirmation (note whether ⌘⌫ triggers it as well as ⌫); Snippet → Delete… has no shortcut | |

## 11. VoiceOver spot check (⌘F5)

| # | Step | Expected | Result |
|---|---|---|---|
| 11.1 | Snippet list row | Reads shortcut, "Template"/"Disabled" where applicable, name, content | |
| 11.2 | Editor | Every field has its label; "Template text" / "Expansion text" for the text areas | |
| 11.3 | Form panel | Field labels read; required fields add "Required" (not "star"); errors read | |
| 11.4 | Status pill and permission rows | Status read as text | |
| 11.5 | Sync: Remove… on a peer; Sync Now while running | "Remove ‹name›…"; spinner read as "Syncing" | |

## 12. Light and dark

| # | Step | Expected | Result |
|---|---|---|---|
| 12.1 | Switch appearance with the window open | All text readable; no fixed-colour backgrounds | |
| 12.2 | Template highlighting in both | Purple names, blue braces readable on the editor background | |
| 12.3 | Warnings/errors (orange/red) in both | Readable; always paired with an icon and text | |
| 12.4 | Increase Contrast on | Still readable | |

## 13. Import and export (temp files only)

| # | Step | Expected | Result |
|---|---|---|---|
| 13.1 | Export… → All, JSON to `/tmp/keyloom-ui/all.json` | "Exported N snippet(s)"; file mode 600 (`ls -l`) | |
| 13.2 | Export → Choose… two snippets, CSV | Only those two in the file | |
| 13.3 | Import the same `all.json` again | "Nothing was imported." with a sentence ("already in your library…") and a Details line | |
| 13.4 | Import a CSV with a `{clipboard}` template | Preview lists the clipboard warning before importing | |
| 13.5 | Back Up Now… to `/tmp/keyloom-ui/`, then Restore | Confirmation counts; restored; previous DB kept | |
| 13.6 | Restore from a non-database file | "Nothing was restored." with an understandable message | |

## 14. Sync UI (two temp folders, two test DBs)

| # | Step | Expected | Result |
|---|---|---|---|
| 14.1 | Settings → Sync → Set Up Sync…, choose `sync-a` | Recovery code sheet; Copy; ⏎ = Done, Esc closes | |
| 14.2 | Status section | Folder link, This Mac, Last sync, Conflicts 0 | |
| 14.3 | Second instance (`KEYLOOM_DB=/tmp/keyloom-ui/b/keyloom.sqlite3`): Join… with `sync-a` and the code | Joins; snippets appear | |
| 14.4 | Join with a wrong code | Red message, sheet stays open | |
| 14.5 | Edit the same snippet on both, Sync Now on each | Conflicts 1 → Resolve… shows both sides | |
| 14.6 | Create a local snippet whose shortcut clashes with "theirs", then Keep Theirs | Message "Can't keep the other Mac's version: … Rename or delete … or choose Keep Both" | |
| 14.7 | Turn Off Sync… | Choices Keep Key / Forget Key; status returns to "Sync is off" | |
| 14.8 | Set Up with `sync-b` after removing it | Error message, no crash | |
