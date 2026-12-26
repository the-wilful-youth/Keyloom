# Using Keyloom

Keyloom replaces short abbreviations with longer text as you type, in any app. Type `;sig` and it becomes your signature. Everything stays on your Mac unless you turn on sync.

> **Current download: 1.3.0 (build 30).** This page describes that release. Most features below are covered by automated tests; runtime checks on real hardware are listed in [testing.md](../development/testing.md#validation-status).

Contents: [Install](#install) · [First run](#first-run) · [Menu bar](#menu-bar) · [Snippets](#snippets) · [Folders](#folders) · [Triggers](#triggers) · [Templates](#templates) · [Forms](#forms-and-workflows) · [Pause and exclusions](#pause-and-exclusions) · [Import, export, backup](#import-export-and-backup) · [Sync](#sync) · [Updates](#updates) · [Command line](#command-line) · [Uninstall](#uninstall)

## Install

See [installation.md](installation.md): download, checksum, the one-time "Open Anyway" step (Keyloom isn't notarised by Apple), and building from source. Requires macOS 14 or later. Intel Macs aren't validated.

## First run

Opening Keyloom for the first time shows a short welcome guide (**Welcome to Keyloom**, **Background agent**, **Allow access**). The last step is **one permission screen** with two rows, **Input Monitoring** (recognise your shortcuts) and **Text Expansion** (insert your saved snippets). Click **Allow Access** in each row; Keyloom starts the background agent and, where macOS doesn't grant access right away, opens the right System Settings pane. Drag the **Keyloom Agent** tile into the list and switch it on. Keyloom notices the change by itself. **Get Started** appears once both are allowed; **Continue in Limited Mode** lets you finish later. Step by step, with the pane names for each macOS version: [permissions.md](permissions.md).

Expansion is handled by **Keyloom Agent**, a separate lightweight process that keeps working when the Keyloom window or app is closed. Both permissions belong to it, not to Keyloom or Terminal. **Start expansion automatically at login** is your choice in Settings → Background Agent. The permission screen is also in **Settings → Permissions**. What Keyloom does with what it sees: [privacy.md](privacy.md).

## Menu bar

The keycap icon in the menu bar (Settings → General → **Show Keyloom in the menu bar**) shows a status line and these items:

| Status line | Meaning |
|---|---|
| Expansion active | working |
| Expansion paused | paused by you |
| Detecting shortcuts; typing not allowed yet | the post-events permission is missing |
| Expansion off: Input Monitoring needed | grant Input Monitoring |
| Expansion agent not running | start it |
| Expansion stopped after repeated crashes | start it again (and please report it) |

Items: **Pause Expansion** / **Resume Expansion** (or **Start Expansion Agent**), **New Snippet…**, **Search Snippets…**, **Open Keyloom**, **Settings…** (⌘,), **Check for Updates…**, **Quit Keyloom**, **Stop Expansion Agent…**. Quitting the app leaves expansion running ("Expansion keeps running after quitting"); stopping the agent is a separate, confirmed action.

The menu bar doesn't show Secure Input or input-method states; expansion is simply silent there (see [Pause and exclusions](#pause-and-exclusions)).

## Snippets

A snippet has a **shortcut** (what you type), **content** (what appears), a name, an optional description and folder, a trigger and an **Enabled** switch.

- **New Snippet** ⌘N, **New Folder…** ⇧⌘N, **Save** ⌘S, **Duplicate** ⌘D, **Enable Snippet / Disable Snippet** ⇧⌘E, **Delete…** (Snippet menu, or press Delete with a snippet selected in the list), **Find Snippets** ⌘F (also in the Snippet menu and the toolbar).
- The sidebar filters: All Snippets, Enabled, Disabled, Templates, Unfiled, and your folders. **Search Snippets…** in the menu bar opens the main window with the search field focused.
- Shortcuts are case-sensitive and up to 64 characters. A prefix such as `;` or `/` avoids accidental expansions (`;addr`, not `addr`). Keyloom refuses shortcuts that would conflict.
- Content can be multiline and contain any Unicode, including emoji.
- Text is stored exactly as typed. So that `--sig` can't become `—sig`, Keyloom turns off smart quotes, smart dashes, text replacement, spelling correction, auto-capitalisation and period substitution in its own windows every time it starts. Edit-menu substitution changes may be reset when the text view is rebuilt and last at most until the application quits. Spelling correction and capitalisation therefore also stay off in Keyloom's search and name fields. (The disable function is unit-tested; the launch-time invocation is known from source inspection only; neither is runtime-verified, including whether macOS shows those menu items in Keyloom.)
- **Duplicate** asks for a new shortcut. A disabled snippet doesn't expand but can still be inserted by templates (handy for reusable parts).
- **Delete** erases the content from the database; it can't be undone.
- Unsaved changes are protected: switching away asks to **Save**, **Discard Changes** or **Cancel**, and a draft left in a closed window is restored.
- Changes apply immediately: the agent reloads within milliseconds, no restart.

## Folders

Folders group snippets. They can be empty, renamed (**Rename Folder…**) or deleted (**Delete Folder…**). Deleting a folder keeps its snippets; they move to **Unfiled**. Move a snippet with the context menu (**Move to**) or the folder picker in the editor.

## Triggers

| Trigger | Expands | Example |
|---|---|---|
| **Immediate** (default) | as soon as the last character of the shortcut is typed; if two shortcuts end the same way, the longer one wins | `;sig` → signature |
| **Delimiter** | after the shortcut followed by a space or punctuation, at the start of a word; the space or punctuation is kept. Return and Tab never trigger it | `brb␣` → "be right back " |

The default for new snippets is set in Settings → Expansion → **Default trigger**. Typing resets when you click, switch apps, press Return or move the caret, so a shortcut must be typed in one go.

## Templates

Switch a snippet from plain to **template** to use dynamic content. Plain snippets never interpret braces, so code and JSON stay as written.

```
Hi {var:first_name|there},
Thanks for your order on {date:EEEE, d MMMM}. It ships by {date:d MMM|+3d}.
Reference: INV-{date:yyyy}-{counter:invoice|4}
{cursor}
{snippet:;sig}
```

| Function | Inserts |
|---|---|
| `{date}`, `{time}` | today / now, with optional format, offset (`+3d`, `-1M`) and time zone |
| `{var:NAME\|DEFAULT}` | a variable from Settings → Templates |
| `{counter:NAME\|WIDTH}` | the next number of a persistent counter (`0042`) |
| `{clipboard}` | the clipboard's text, read only when used |
| `{cursor}` | where the caret ends up |
| `{snippet:SHORTCUT}` | another snippet |
| `{upper:…}`, `{lower:…}`, `{title:…}`, `{trim:…}`, `{uuid}`, `{random:A\|B}` | transformations and random values |

The editor colours the syntax, shows errors with line and column, has an Insert menu for every function, and a **Preview** (sample values by default; **Live values** reads the real clipboard only when you turn it on; previews never change counters).

Settings → Templates manages **Variables** (each can be marked **Sensitive**: masked, left out of exports and backups unless included; and **Sync**: shared with your other Macs if you use sync, which is outside the supported 1.0 scope) and **Counters** (**Reset** makes the next expansion insert 1).

If a template can't be evaluated (a missing variable without a default, an empty clipboard without a fallback), **nothing is typed** and your shortcut stays as you typed it. Counter numbers are never reused, but one can be skipped if an expansion is abandoned at the last moment. Counters stay on this Mac.

Full reference: [templates.md](templates.md).

## Forms and workflows

A template with fields asks for input before it expands:

```
Hi {field:name|there|label=First name},

Thanks for your message about {field:topic|label=Topic|required}.{if:{checkbox:attached|label=Attachment included}|
I've attached the file you asked for.|}

{cursor}
{select:closing|Best regards|Kind regards|Thanks|label=Closing|default=Best regards}
```

1. Type the shortcut. It stays in your document while Keyloom opens a form window (launching the Keyloom app if it isn't running).
2. Fill the fields. Required fields are marked `*`; fields with a condition appear when it's met; problems show under the field. A **Preview** shows the result; **Live clipboard** off shows a sample clipboard, on reads your clipboard now.
3. **Insert** (Return). The form closes, focus returns to your app and the shortcut is replaced with the result. **Cancel** (Esc) leaves your document untouched.
4. **Not typed:** if Keyloom can't confirm it's back in the app you were typing in (you switched apps or typed there meanwhile), it types nothing and offers **Copy to Clipboard** so you can paste the result yourself. Keyloom never puts text on your clipboard without that click.
5. **This form has expired:** forms expire after two minutes, or when the expansion agent restarts. Type the shortcut again. Only one form is open at a time.

Field kinds: text, multiline text, number, select, radio, checkbox, multi-select, date, time. Workflows can also use conditions (`if`, `eq`, `and`, …), Decimal calculations (`{round:{mul:{value:qty}|{value:price}}|2}`) and lists (`each`).

**Try it in the editor:** a template with fields shows its detected fields and a **Try Form** button. The trial uses sample input: nothing is typed, and counters and variables don't change.

**Examples:** the **Examples** toolbar button opens a gallery of ready-made workflows (email reply, extension request, support reply, meeting notes, bug report, invoice line). **Add Snippet** asks for a shortcut and adds the example **disabled**; enable it in the editor when you're ready. Reference with all examples: [workflows.md](workflows.md).

## Pause and exclusions

- **Pause expansion** (menu bar or Settings → Expansion): Keyloom ignores typing completely. It stays paused across restarts until you resume.
- **Excluded apps** (Settings → Expansion → **Add App…**, or `keyloom exclude add BUNDLE_ID`): shortcuts never expand while one of these apps is in front.
- **Sound after expansion** (Settings → Expansion → **Play sound after expansion**, off by default): a short acknowledgment sound each time a snippet finishes expanding. Keyloom plays macOS's own acknowledgment sound; if a future macOS moves it, Keyloom's own chime plays instead.
- Keyloom never expands in **password fields** (Secure Input), pauses while a **Japanese, Chinese, Korean or other input method** is selected, and forgets what you were typing when the Mac sleeps or the screen locks.

## Import, export and backup

Settings → Data & Backups, the **File** menu (Import Snippets…, Export All Snippets…, Back Up Now…, Restore from Backup…), or the CLI. The File menu's export saves every snippet as Keyloom JSON; for a folder, chosen snippets, CSV, variables or counters use Settings.

- **Import Snippets…** from Keyloom JSON, CSV, TSV, Espanso YAML, macOS text replacements (plist) or a Text Blaze JSON export; **Format** can detect automatically. Everything is checked and previewed first, including templates that read the clipboard. If anything is invalid or conflicts, **nothing** is imported. Details and limits: [migration.md](migration.md).
- **Export Snippets…**: all, one folder or chosen snippets, as Keyloom JSON or CSV (snippets only); optionally named variables and counters. Exports are clear text, saved readable only by you. Don't open CSV files from untrusted sources in a spreadsheet (formula risk).
- **Back Up Now…** (with **Include sensitive variables** if you want them) makes a complete copy of the database. Save it outside Keyloom's data folder (`~/Library/Application Support/Keyloom`): Keyloom refuses a backup directly in that folder, and Delete All Local Data removes everything under it, subfolders included. **Restore from Backup…** checks the file, stops the background agent, replaces your library and keeps the current one next to it (`keyloom.sqlite3.before-restore-<time>`). From the CLI, stop the agent first.
- **Automatic backups** (Settings → Data & Backups): Daily or Weekly into a folder you choose, keeping the last 1–100 (10 by default). Only files named `Keyloom auto-backup <date> <time>.sqlite3` are ever deleted from that folder. Sensitive variables are left out. Backups run while Keyloom is open, including from the menu bar; one missed while Keyloom was quit runs at the next launch, and a failure is shown on the page and retried hourly. A folder in iCloud Drive or Google Drive keeps the copies off this Mac.
- **Delete All Local Data…** (Settings → Data & Backups) removes every snippet, folder, variable, counter and kept restore backup after stopping the agent. You can **Export First…**. The second confirmation offers to **also remove the sync key** from this Mac's keychain and **also remove Keyloom's login items**.

## Sync

Optional, off by default, end-to-end encrypted. Your Macs exchange encrypted files through a folder you choose; any file-sync tool moves it (iCloud Drive, Dropbox, Syncthing, a network share). Keyloom has no server and no account. **Not part of the supported 1.0 scope** ([sync.md](sync.md)). Sync runs **only while the Keyloom app is open**: at launch, when files in the folder change, after you edit, and on **Sync Now**. The background agent never syncs. Not yet tested with real sync providers ([testing.md](../development/testing.md#validation-status)).

### Set up (first Mac)

Settings → **Sync** → **Set Up Sync…**: choose a folder your Macs share (for example in iCloud Drive), check **This Mac's name**, choose a **sync password** (at least 10 characters, typed twice), then **Set Up**. Store the password safely, for example in a password manager: Keyloom can't recover it.

CLI: `keyloom sync setup FOLDER [--name N]` (asks for the password, or reads one line from standard input).

### Join (each other Mac)

Settings → Sync → **Join from Another Mac…**: choose the same shared folder, name this Mac, and enter the **sync password** you chose on the first Mac. **Join**.

CLI: `keyloom sync join FOLDER` (the password is never an argument, so it doesn't land in your shell history).

### Day to day

Settings → Sync shows the folder, **This Mac**, **Last sync**, **Conflicts** and **Other Macs** (with last seen). **Sync Now** runs immediately. CLI: `keyloom sync status`, `keyloom sync now`, `keyloom sync devices`.

**What syncs:** snippets, folders and templates, and variables you mark **Sync** in Settings → Templates. **Never:** typed text, the clipboard, counters, sensitive variables, permissions or logs. Encryption protects the sync folder; the database on each Mac is protected by your macOS account and FileVault, as before.

### Conflicts

If the same snippet was changed on two Macs before they synced, nothing is overwritten. **Resolve…** shows each conflict with **This Mac** and **Other Mac** versions:
- **Keep Mine**: your version stays and is sent to the other Macs.
- **Keep Theirs**: the other version replaces yours.
- **Keep Both**: keeps yours and adds theirs as a disabled copy with a `conflict-…` shortcut, to compare and merge by hand.

CLI: `keyloom sync conflicts`, `keyloom sync resolve ID keep-local|keep-remote|keep-both`.

### Remove a Mac, replace the key, turn off

- **Remove…** next to a Mac (**Remove and Change Password…**): its changes are ignored from now on, then you choose a new sync password. Your other Macs ask for it once. The removed Mac can't read anything new, but keeps what it already had. CLI: `keyloom sync remove-device ID`, then `keyloom sync change-password`.
- **Change Sync Password…** sets a new password (also if you forgot the old one) and replaces the key. CLI: `keyloom sync change-password`; on the other Macs, `keyloom sync unlock`.
- **Turn Off Sync…**: **Turn Off, Keep Key** (turn it back on later without the code) or **Turn Off and Forget Key**. Your snippets stay on this Mac. CLI: `keyloom sync disable [--forget-key]`.
- If Settings → Sync asks for the sync password, it was changed on another Mac: enter the new one.

Settings are stored next to the database as `sync.json` (owner-only), shared by the app and the CLI. Details: [sync.md](sync.md).

## Updates

Keyloom checks for updates once a day while it's open, unless you turn off **Check for updates automatically** in Settings → About; it never installs without your click. A daily check that finds an update downloads and verifies it, then asks once the next time Keyloom is in front (the menu item then reads **Install Update…**). **Check for Updates…** (Keyloom menu, menu bar, or Settings → About) looks up releases on GitHub and verifies the newest eligible release's signed manifest. A beta build is offered later betas and the final release; a stable build only stable releases. If a newer version is available, one click on **Install and Relaunch** downloads it, checks its size and checksum and installs it: Keyloom replaces itself (the old version goes to the Trash) and opens again. If it can't (a disk image, a folder you can't write to, a build that isn't release-signed), the button reads **Download** or the install is refused, and Keyloom shows the download in Finder and you replace the app yourself ([installation.md](installation.md#upgrade)). Permissions and data are kept across an in-place upgrade of a release-signed build.

## Command line

`/Applications/Keyloom.app/Contents/MacOS/keyloom` manages the same library. It isn't on your PATH, so the examples below assume `alias keyloom=/Applications/Keyloom.app/Contents/MacOS/keyloom`. `keyloom help` prints everything.

| Command | Does |
|---|---|
| `add`, `edit`, `show`, `list`, `search`, `delete`, `enable`, `disable`, `move` | snippets (`--template` for templates; `--content -` reads stdin) |
| `folder list\|add\|rename\|delete` | folders |
| `var list\|set NAME VALUE [--synced\|--no-synced] [--sensitive\|--no-sensitive]\|unset` | template variables |
| `counter list\|set\|reset` | counters |
| `template check REF\|--file PATH` | compile a template, list its form fields |
| `exclude list\|add BUNDLE_ID [NAME]\|remove BUNDLE_ID` | excluded apps |
| `import [--format …] [--dry-run] [--skip-invalid] [--include-variables] [--include-counters] FILE` | import (all or nothing) |
| `export [--format keyloom\|csv] [FILE] [--snippets …] [--variables …] [--counters]` | export |
| `backup FILE [--include-sensitive]`, `restore FILE [--yes]` | backup and restore (stop the agent first) |
| `sync status\|setup\|join\|now\|conflicts\|resolve\|devices\|remove-device\|change-password\|unlock\|disable` | encrypted folder sync; the sync password is read from a prompt or standard input |
| `status`, `doctor [--repair]`, `reload [--wait]` | health and reload |
| `agent status\|start\|stop\|restart\|enable\|disable\|uninstall` | background agent and start at login |

Exit codes: 0 ok, 1 error, 2 usage, 3 not found, 4 invalid/conflict, 5 storage/corruption.

## Uninstall

See [installation.md](installation.md#uninstall): turn off **Open Keyloom in the menu bar at login**, quit, run `keyloom agent uninstall`, move the app to the Trash, remove **Keyloom Agent** from the privacy lists, check Login Items, and optionally delete `~/Library/Application Support/Keyloom` and the `com.keyloom.sync` Keychain item (or use Delete All Local Data with both options first).

More help: [troubleshooting.md](troubleshooting.md).
