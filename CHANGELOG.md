# Changelog

All notable changes to Keyloom are documented here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow [Semantic Versioning](https://semver.org/). Runtime verification is noted where it was done; everything else is covered by unit tests only.

## [Unreleased]

### Changed
- **Test isolation is decided at startup:** a Keyloom process that started without a test-isolation marker keeps the real database for its whole life, so an isolation session started while the agent runs can no longer switch it to a test database and leave it refusing reloads (TE-04). Unit-tested.
- **Swift 6.4 and the Swift 6 language mode:** `Package.swift` now uses `swift-tools-version:6.4`, so every target is built with complete data-race checking (0 warnings). Building needs Xcode 27 or its Command Line Tools; the app still runs on macOS 14+. CI moved to GitHub's `xcode-27` runner. No intended behaviour change; the agent's runtime check is pending ([V-35](docs/VALIDATION_BACKLOG.md)). Unit tests and CLI tests pass.

## [1.2.1] — Unreleased (build 29)

Changes since 1.2.0 (build 28). Release notes: [docs/releases/1.2.1.md](docs/releases/1.2.1.md).

### Added
- **Text Blaze JSON import (v7):** Keyloom now auto-detects and imports Text Blaze JSON exports (`folders[].snippets[]`), keeping plain `text` and folder names, falling back to the shortcut when `name` is empty, and warning when HTML formatting is stripped. Verified against a real v7 export in the running preview app (17 snippets, 1 folder, 4 HTML-stripped warnings) and synthetic unit tests.

### Changed
- **Updates are checked automatically** once a day while Keyloom is open (Settings → About → **Check for updates automatically**, on by default; turn it off to check only when you ask). A found update is downloaded and verified in the background, then Keyloom asks once, when it's in front: **Install and Relaunch** or **Later** (the menu item reads **Install Update…** meanwhile). Check for Updates… now needs one click (**Install and Relaunch**) instead of two (Download, then Install and Relaunch). Nothing is installed without your click. The update *to* this version still goes through the installed version's flow: 1.2.0 offers Install and Relaunch, 1.1.1 and earlier need the app replaced by hand once. Unit-tested; not yet seen in the running app.

## [1.2.0] — 2026-12-26 (build 28)

Changes since 1.1.1 (build 27). Published from `13e31ad` (tag `v1.2.0`). Release notes: [docs/releases/1.2.0.md](docs/releases/1.2.0.md).

> **Upgrade warning for sync users:** update every synced Mac to **1.2.0** before setting or changing a sync password. Replacing the key stops Macs still on **1.1.1** or earlier from decrypting new changes until they update.

### Changed
- **A sync password replaces the recovery code**, for folder and sign-in sync alike. You choose it when you set up sync; another device needs only the same folder or account and the password, once. It locks the group's key in a `sync-key` file next to the synced files (PBKDF2-SHA256, 600 000 rounds), so neither Keyloom nor the storage provider can read your snippets. **Change Sync Password…** replaces both the password and the key (also the way back from a forgotten password), and removing a Mac asks for a new password so it can't read new changes. Groups set up earlier keep working and can set a password in Settings → Sync. CLI: `setup` and `join` read the password from a prompt or standard input; `rotate-key` and the recovery-code options are replaced by `change-password` and `unlock`.

### Added
- **Sign-in sync with Google Drive or Microsoft OneDrive** (Set Up Sync / Join → Continue with Google / Continue with Microsoft): Keyloom stores its end-to-end encrypted sync files in its own app folder in your account (Google's hidden app data, OneDrive's Apps/Keyloom), checks for changes every 30 seconds while open, and signs out when sync is turned off. Sign in with the same account on another Mac and enter your sync password. Only the app has this network code; the agent and the `keyloom` CLI don't (the CLI refuses to run a sign-in sync). Shown only in builds with registered client IDs ([cloud-sync.md](docs/development/cloud-sync.md)). Not offered for Apple (CloudKit needs the paid Apple Developer Program). Unit-tested against fakes; not yet run against the live services.
- Sync folder buttons also offer OneDrive and Dropbox folders, and skip the dated leftovers macOS keeps after an account is removed or re-added (which showed up as several identical "Google…" buttons).
- **What's New after an update**: the first time a newer version opens, a window shows what changed (the release notes from the verified update), with a link to the full release notes; also under Help → What's New in Keyloom. A manual update that skipped Install and Relaunch shows the link only. Not shown on a fresh install, a downgrade, or a launch at login (it waits for the next time Keyloom is opened). Starts with the update after this one: earlier versions don't record what was last opened. Unit-tested; not yet seen in the running app.
- **Install and Relaunch** after Check for Updates: once the download is verified, Keyloom can replace itself and open again. The new app must be signed by the same certificate as the installed one (app and agent), the old app goes to the Trash (Put Back rolls back), and the agent restarts with the new version. Refused, with the manual steps, when Keyloom runs from a disk image or a translocated path, can't write to its folder, isn't release-signed, or a snippet has unsaved changes. Only installs started from a version that has this button benefit; earlier versions still update by hand. Unit-tested; not yet checked with a real release-signed update.

## [1.1.1] — 2026-12-25 (build 27)

Changes since 1.1.0 (build 26); everything below is covered by unit tests only unless stated. Upgrade path: from 1.1.0 or 1.0.0. Release notes: [docs/releases/1.1.1.md](docs/releases/1.1.1.md).

### Changed
- **Refreshed main window:** native sidebar with all-caps group labels, coloured folder icons and counts, a **+** in the Folders header (⇧⌘N), Examples at the bottom of the sidebar, and Sync, Disabled and Unfiled shown only when they have something to show. The toolbar holds the Expansion status, New Snippet, Settings and the Inspector; search is the list's search field (⌘F). Not yet checked visually.
- **Editor:** sectioned layout (title, Shortcut card, Content), soft tinted tags for statuses, rounder corners, and a floating glass Save bar on macOS 26 (material on 14–15, opaque with Reduce Transparency). Not yet checked visually.
- Settings sidebar uses native rows with monochrome icons; both sidebars follow the interface density again.
- Snippets never expand inside Keyloom itself, whatever the exclusion list says.

### Fixed
- Key events from other tools that type many characters at once no longer let the agent erase the wrong text; Globe (fn) + letter chords no longer count as typing.
- Deleting the open snippet's folder no longer marks an untouched editor as edited or makes Save fail with "changed elsewhere".
- Unsaved edits to a snippet deleted elsewhere (CLI, sync, restore) can be saved as a new snippet, and Duplicate keeps them.
- Automatic backups are no longer deleted right after being written when the clock was set back. Backups without sensitive variables are now built in Keyloom's private folder, so the full copy never appears in the backup folder.
- Stop Expansion Agent now wins over a restart that was still waiting.
- Sync: a removed Mac can no longer inject records under the retired key for a Mac that has moved to the new key; folders are applied before their snippets, so a folder renamed before the first sync keeps its snippets; local-only variables no longer stall sending; an edit saved right after a sync is no longer left unsynced.
- Templates: `}`, `{`, `|` or `\` followed by a combining mark or emoji modifier (e.g. Hindi vowel signs) is recognised; `{cursor}` lands correctly when pieces join into one character; a malformed field condition can no longer crash the app.
- `keyloom add/edit --content` decodes escapes left to right: `\\` is a literal backslash (so `C:\\new` stores `C:\new`); `\n` and `\t` still mean newline and tab.
- Espanso imports convert whole-day `offset` values to hours, so dates match Espanso across daylight-saving changes.
- The editor's empty-text hint starts at the caret, and template colouring no longer breaks dead-key or input-method composition.

## [1.1.0] — 2026-12-23 (build 26)

Changes since 1.0.0 (build 25). Published on 2026-12-23. Everything below is covered by unit tests only unless stated. Upgrade path: from 1.0.0. Sync stays experimental and outside the supported scope. Release notes: [docs/releases/1.1.0.md](docs/releases/1.1.0.md).

### Added
- **Automatic backups** (Settings → Data & Backups): Daily or Weekly into a folder you choose, keeping the last 1–100 (10 by default). Only files named `Keyloom auto-backup <date> <time>.sqlite3` are ever deleted from that folder, and sensitive variables are left out. Backups run while Keyloom is open; one missed while it was quit runs at the next launch.
- **File menu:** Import Snippets…, Export All Snippets… (Keyloom JSON), Back Up Now…, Restore from Backup…, Add from Examples… and Print Shortcut List… (⌘P; enabled snippets grouped by folder, can be saved as PDF). **View → Sort Snippets By** follows the list's sort menu.
- **Sync folder buttons:** Set Up Sync and Join offer iCloud Drive and each signed-in Google Drive for desktop account, using a `Keyloom Sync` folder there. Not tested with real providers.
- **Template functions:** `{format:NUMBER|PLACES|CURRENCY}` (locale-aware number and currency formatting), `{error:MESSAGE}` (stops the expansion and shows the message; keeps the form open), `{note:TEXT}` (shown above the form fields, never typed) and `{repeat:COUNT|BODY|SEP}` (0–100, `{item}` is 1, 2, 3…).
- **Date shifts** in the `{date}`/`{time}` OFFSET: `<UNIT` / `>UNIT` start and end of the year, month, week, day or hour, and `>mon`…`>sun` / `<mon`…`<sun` for the next or previous weekday. Example: `{date:d MMM|+1M<M}` is the first of next month.

### Changed
- **Liquid Glass interface on macOS 26:** vibrant window and Settings backgrounds, system glass buttons (including the toolbar's New Snippet), a restyled Expansion status pill and Settings sidebar badges, and flat inset wells. macOS 14–15 use material fallbacks; Reduce Transparency makes surfaces opaque and Increase Contrast adds outlines. Not yet checked visually.
- Snippet menu reads **Enable Snippet / Disable Snippet** for the selection; Add from Examples… moved from its own toolbar button into the **+** menu.
- The background agent links the template engine, so the new functions expand only with the 1.1.0 agent; an older agent rejects such snippets as an unknown function while the editor already accepts them.

### Fixed
- A shortcut with an accented character after its first character (`;café`) now expands when the accent is typed with a dead key (⌥E then E, or ´ then E on many layouts). The dead key used to clear what had been typed before it. Delete right after a dead key still starts over. Unit-tested with simulated key events; not yet checked with a real dead-key layout (V-17).

### Documentation
- The sync key's description no longer says "this Mac only": the login keychain item isn't synced to iCloud Keychain, but it moves with the login keychain on migration or restore. Storage is unchanged.

## [1.0.0] — 2026-12-19 (build 25)

First stable release, published on GitHub on 2026-12-19. The runtime checks this section marks as outstanding were still open at publication. The 1.0.0-rc.1 candidate (build 24) was never built or published; its changes are part of this section. It contains every change in the unpublished 1.0.0-beta.3 draft below (build 23) plus the changes in this section. The intended upgrade path is from 1.0.0-beta.2, the latest published build; that upgrade is not yet tested. Sync is not part of the supported 1.0 scope. Release notes: [docs/releases/1.0.0.md](docs/releases/1.0.0.md).

### Added
- The DMG opens as a styled install window: a background matching the app icon, Keyloom.app and an arrow to the `Applications` shortcut, no toolbar. Background: `Scripts/make-dmg-background.swift` → `Packaging/dmg-background.tiff`; layout set by `Scripts/package-dist.sh` through Finder. Not yet run on a release build.

### Fixed
- Text fields (shortcut, name, description, variables, form inputs) no longer follow the system's smart quotes, smart dashes, text replacement and autocorrect settings, which could save `--sig` as `—sig` so the snippet never fired. Unit-tested; not yet checked in the running app (V-08).
- The snippet editor clears its undo history when its text is replaced by Revert or by switching snippets, so ⌘Z can't replay old edits onto other text.
- Backups can't be saved into the database's own folder or the data folder, where a confirmed replacement could overwrite the live database or a lock file.
- Two processes opening an older-schema database in the same second no longer fail on the pre-migration copy's name.
- Test isolation: the CLI no longer uses the real Keychain sync keyring or changes the production background agent and login items during an isolated session (only `agent status` and `agent stop` are allowed), and the login starter doesn't start the production agent.
- Sync ignores symbolic links, pipes and oversized files in the sync folder instead of following or blocking on them, and never writes through a symlinked folder.
- A Start clicked, or start at login changed, during the first launch after an update is no longer undone by the background agent's re-registration.
- Released database schemas are pinned by tests, so an edit to an old migration can't silently break restoring real backups.
- Start-at-login changes made while the background agent is re-registered after an update end in the user's last choice, and a Stop clicked during that re-registration is no longer undone.
- Test isolation refuses a marker that is a symbolic link or special file instead of falling back to the real database.
- A backup without sensitive variables no longer keeps their synced hashes or conflict records, and an update from another Mac no longer clears a variable's sensitive flag.
- The compatibility harness (`Scripts/compat-run.sh`) runs the isolated agent as its own temporary launchd job, waits for agents to exit instead of killing anything, and keeps the isolation marker while any agent remains. Not yet run.

### Changed
- Sync is labelled experimental in Settings and the CLI help; it is not part of the supported 1.0 scope.
- Check for Updates on 1.0.0 offers stable releases only, unless `updateIncludePrereleases` is set.

### Known issues
- Keyloom turns the six text substitutions off at every launch. Edit-menu substitution changes may be reset when the text view is rebuilt and last at most until the application quits. The disable function is unit-tested; the launch-time invocation is known from source inspection only; neither is runtime-verified, including whether macOS shows those Edit-menu items in Keyloom (V-08).
- Build 24 has no runtime evidence. The build-23 acceptance session, the beta.3 limitations accepted without runtime checks (V-31, V-27, V-33, V-09) and the unverified interface (V-28) carry over. Outstanding sessions are tracked in docs/VALIDATION_BACKLOG.md.

## 1.0.0-beta.3 — never published (draft, build 23; superseded by 1.0.0)

Draft, never released; its changes are part of 1.0.0. The text below is the build-23 record as drafted. One runtime acceptance session ran on build 23 (V-26 benchmark p95 11.55 ms); the terminal control-character refusal (V-31), editor terminal opt-in (V-27), two-form race fix (V-33) and launchd restore (V-09) are accepted known limitations, not verified at runtime. Release notes draft: [docs/releases/1.0.0-beta.3.md](docs/releases/1.0.0-beta.3.md).

### Added
- Settings → General → Appearance: System, Light or Dark, applied to every Keyloom window and panel without a restart.
- A design system for the management app (`Sources/KeyloomApp/DesignSystem`): spacing, radius, type and semantic-colour tokens, availability-aware surfaces, and reusable status, feedback, heading, empty-state, shortcut, settings-row and keyboard-shortcut components ([design system](docs/development/design-system.md)).
- View → Show/Hide Inspector (⌥⌘I).
- Settings → About shows the full version and build, the licence and the tagline.

### Changed
- **Snippet editor:**
  - the name is now a large heading, with the shortcut, trigger and Enabled switch in a compact row below it;
  - the text fills the editor, with template tools above it (a grouped Insert menu, Help and form fields);
  - the preview can be collapsed;
  - Save, Revert and Delete sit in a fixed bar at the bottom;
  - folder, description, form fields and Try Form are in a collapsible inspector;
  - switching between Plain text and Dynamic template keeps the caret and undo history.
- **Main window:**
  - opens at 1120 × 740 pt (minimum 760 × 480);
  - the sidebar has separate Library and Folders sections, each item with a count badge;
  - snippet rows lead with the name, then the shortcut, then one line of text;
  - the list shows how many snippets or search results it contains;
  - the toolbar's **+** is a split button (New Snippet; New Folder… and Add from Examples… in its menu);
  - empty states are clearer, and an empty library offers New Snippet and Browse Examples.
- The toolbar status, the permission rows, General settings and the snippet editor's messages use the new components: one symbol and one colour per severity, and status icons always paired with text. The snippet editor uses a 14 pt monospaced font.
- **Settings:** a sidebar (General, Appearance, Expansion, Templates, Permissions, Background Agent, Sync, Privacy, Data & Backups, About) replaces the tabs and remembers the last category. Startup & Agent is now Background Agent. There is one Pause control (Expansion), and Delete All Local Data is last in Data & Backups. Behaviour is unchanged.
- **Snippet editor refinements:** a new snippet focuses its name; the window title is the name, then the shortcut, then "New Snippet"; the trigger has a visible "Expands" label; the folder label opens the inspector; Live values sits inside the preview, which is at most 120 pt tall. Save ⌘S is bound once, in the Snippet menu. Template Help is grouped by topic.
- **Menu bar:** reordered (status, Pause/Resume or Start, Stop Expansion Agent…, then snippets, Settings and updates, then Quit Keyloom with a note that expansion keeps running).
- **Onboarding:** step progress, clearer copy (including a corrected description of when the app goes online), "Start Agent and Continue", and the limited-mode note next to the buttons. The permission panel uses dividers instead of cards and opens its help while a request is pending.
- **Forms, Examples, Sync, data and update dialogs:** the form panel has a header, inline errors, a collapsible preview and focus on the first field; Examples show a field summary and a side-effect-free sample; the sync recovery code stays hidden until Show Code; dialogs use singular and plural counts and consistent alert styles. Flows are unchanged.
- **Performance:** typing in the editor no longer re-renders the window and snippet list; the visible list is memoised per library revision, sidebar selection and query; the query is split once per search; row previews read only the first 256 characters; shortcut conflicts are checked against a cached per-revision table; the preview reuses the editor's compiled template.
- **Accessibility:** VoiceOver labels for snippet rows, the expansion status ("Expansion: …"), permission rows and the hidden recovery code. Row previews and "Off" use secondary instead of tertiary colour.

### Fixed
- **Terminals refuse control characters, not only line breaks.** Template or form output containing a C0 control character other than Tab (for example ⌃O, ⌃D or Esc, which shells bind to commands) is no longer typed into a terminal; it is refused like a multi-line snippet.
- **Insertion is all or nothing.** Every keyboard event is built before the first is posted; if one can't be created, nothing is typed or erased (before, that chunk or backspace was skipped silently, typing a corrupted body).
- **A second form can no longer weaken the first one's safety check.** While a submitted form waited for focus to return, opening another form stopped typing in the first app from invalidating the first result, which could then erase the newly typed characters instead of the shortcut.
- The menu bar notice for a refused terminal expansion now says "line breaks or control characters", not only "multi-line".
- **The agent re-checks snippet bodies when it loads them.** A stored body that is empty or longer than the content limit (possible only in a database edited outside Keyloom) is left out of the index instead of erasing the shortcut for nothing or typing an unbounded body.
- Beta.3 keeps editing and template controls available in small windows, improves selected-row legibility, and allows long Settings category labels to wrap.
- Revert asks before discarding edits. Interactive forms keep validation visible and a stale panel cannot clear a replacement request.
- Import, export, backup and restore inspection run in the background. Replacing a backup keeps the old copy until the new copy is ready.
- **Restore, Delete All and `keyloom restore` / `doctor --repair` coordinate across processes.** They take an exclusive lock on the data folder, and every app and CLI write takes it shared, so neither side overwrites the other.
- **The app proves the agent has exited before changing anything.** It holds the agent's single-instance lock, so launchd can't restart the agent meanwhile.
- **Delete All changes nothing unless the agent stops.** It now removes login items and the sync key only after that proof, so a failed stop changes nothing.
- **Sync after maintenance.** Sync reloads its configuration and resumes only if that configuration is unchanged.
- **Isolation.** Delete All is blocked entirely under test isolation.
- **Read-write connections hold the maintenance lock for their lifetime**, so a restore or repair can't replace the database under an open writer. Examples are the agent's counter transaction and an import.
- **Delete All renames the data folder away before removing it**, so no process can lock or create files at the old path mid-deletion.
- **Sync stays paused after maintenance if the sync key was replaced**, not only when it's missing. The key is compared after in-flight sync work drains, so this Mac's own key merge or rotation no longer pauses sync.
- **The agent recovers after `keyloom restore` or `doctor --repair`.** A reload refused by the maintenance lock no longer counts as done, so `keyloom reload` re-reads the file. The CLI releases the lock before announcing the change.
- **Lock acquisition checks the locked file is still the one at the path**, so a lock taken on a file Delete All already removed is refused. The agent's single-instance lock uses the same check. Releasing a lock now unlocks explicitly, so a child process the app is starting at that moment can no longer keep it held briefly.
- **`KeyloomAgent --diagnose` opens the database read-only**, so it can't create or migrate it (for example during Delete All).
- **Expansion engine:**
  - A key typed right after a shortcut now drops that expansion instead of risking a wrong erase (pending-key guard, V-03).
  - Keys typed while an expansion is being inserted no longer count toward the next shortcut, so a later match can't erase the wrong text. A shortcut partly typed during an insertion must be retyped.
  - Fewer string allocations per keystroke with many shortcut lengths.
  - No integrity check on every reload.
  - The Secure Input check is warmed at launch.
  - Date formatters are reused.
- **Terminals inside editors:** editors can be opted in as terminals (`defaults write com.keyloom.agent AdditionalTerminalBundleIDs -array-add <bundle id>`), which blocks multi-line snippets there. Bundle IDs match ignoring case and surrounding spaces. See [compatibility.md](docs/user-guide/compatibility.md).
- Delete All Local Data ignored development test isolation and targeted the real support folder. It now resolves the folder through the isolation marker and refuses to erase a test database's folder.
- Messages and user guides still named removed Settings tabs (Startup & Agent, Import & Export, Delete All under Privacy).
- Accessibility: required form fields no longer read "star"; Templates variable checkboxes name their variable; onboarding's Return key continues in Limited Mode when Get Started is disabled.

### Known issues
- *Historical note (added 2026-12-19):* this section was drafted before the build-23 acceptance session of 2026-12-15. That session measured plain-expansion p95 11.55 ms (V-26 PASS) and ran the partial checks listed in the [beta.3 draft notes](docs/releases/1.0.0-beta.3.md#what-was-verified); it was not a full runtime acceptance (V-28, V-31, V-27, V-33 and V-09 stayed unverified). The statements below that build 23 had no runtime acceptance or wasn't measured predate it.
- Beta.3 native rendering, focus, assistive-technology checks and live agent shutdown verification are pending. Tools that don't use the lock, such as a `sqlite3` shell, are not coordinated. [Validation status](docs/development/testing.md#validation-status)
- Not yet measured or checked live on build 23: performance (V-26), the terminal control-character refusal (V-31), the agent skipping invalid stored bodies at expansion time (V-32), and Restore and Delete All with the real launchd agent (V-09).
- No runtime acceptance on build 23 at all; the release is not declared ready. Evidence so far is unit tests and fixtures, plus a CLI cross-process lock run (52/52, throwaway database) and the V-32 load path with a real agent binary built without the event tap (7/7). The form race fix and all-or-nothing insertion are compiled only (V-33). The interface overhaul is not visually verified (V-28).
- Performance: release ceiling p95 < 20 ms, preferred target p95 < 10 ms; build 23 not measured. Last valid plain-latency p95: 8.76 ms (beta.1 candidate), 11.38 ms (build 21); the build 22 run stopped before plain latency was recorded.
- Compatibility results (TextEdit, Xcode, Safari, Chrome, VS Code, Word, Terminal) are for build 22 (V-01) and were not re-run on build 23.
- Terminal and iTerm behaviour with control characters is unverified; the refusal is fail-closed. Terminals inside editors are blocked only when opted in.

## [1.0.0-beta.2] — 2026-12-09

Reliability, safety and correctness release, published as a GitHub pre-release (build 22). No new snippet features. Release notes, verification and known limitations: [docs/releases/1.0.0-beta.2.md](docs/releases/1.0.0-beta.2.md).

### Added
- Terminal safety: multi-line text is never typed into terminal apps (Terminal, iTerm2, kitty, Alacritty, WezTerm, Warp, Ghostty, Hyper, Tabby, Rio). It is refused before the shortcut is erased, with a beep and a menu-bar explanation; forms offer the text for copying. Single-line expansion is unchanged.
- Default exclusions for Apple Passwords, Keychain Access, 1Password, Bitwarden and KeePassXC, seeded once; Settings → Restore Default Exclusions.
- Secure Input notice in the menu bar.
- Permission rows show Active, Allowed (not active yet), Checking… or not allowed, from the running agent plus a fresh check with macOS.
- Fail-closed test-database isolation for development (a marker file; invalid markers make every process refuse to start with exit 78).
- Development tools, not shipped: an application-compatibility harness (`Tools/KeyloomCompat`, `Scripts/compat-run.sh`) and an isolated benchmark wrapper (`Scripts/bench-isolated.sh`).

### Changed
- Restore treats backups as untrusted: read-only defensive SQLite, exact schema checks, row validation, import into a fresh database; the previous database is kept.
- Delete All Local Data and Restore run in the background; the agent is stopped first, and nothing is deleted if it can't be stopped.
- `keyloom agent start` and the app report the agent's real state (running, permission needed, stopped by macOS, failed, needs re-registration).
- Permission handling: separate one-time start and restart per request (an Input Monitoring start no longer delays the Text Expansion restart by ~40 s). A permission revoked while running is detected on the permission screen and the agent is restarted to match.
- The snippet editor keeps text literal (no smart quotes, dashes or autocorrection). Resetting a counter and removing a variable ask for confirmation.
- `keyloom var set --sensitive` stores the value and flag in one transaction.
- Documentation reorganised into `docs/user-guide`, `docs/development`, `docs/security` and `docs/releases`. Internal development records removed from the tree (they remain in git history). Added a code of conduct and issue and pull request templates.

### Fixed
- K-01: ⌥⌫, ⌘⌫ and other edits Keyloom can't follow left a stale typing buffer, so a later expansion could erase text that wasn't part of the shortcut.
- The permission drag tile copied Keyloom Agent into `~/Library/Caches/com.apple.SwiftUI.Drag-*`, which produced duplicate System Settings rows. It now drags a file reference through AppKit.
- After a permission was revoked, the running agent kept reporting itself as ready.
- Exit 77 (no Input Monitoring) is reported as a permission problem, not a launchctl timeout.
- The typing buffer is overwritten when it is discarded.

### Verified (macOS 27.3 (26C5056a), Apple M1)
- Unit and CLI suites: 463/463 and 210/210.
- In-place upgrade from beta.1 with permissions, data and settings kept. Permission onboarding from zero, plus revoke and restore while running.
- Automated compatibility, build 22: TextEdit, Xcode, Safari, Chrome, VS Code, Word, Terminal. Multi-line refused in Terminal with 0 lines submitted to the shell.
- Benchmark on build 21 (same conditions as beta.1): 999/1,000, p50 6.70 / p95 11.38 / p99 15.57 / max 17.91 ms, 6.9 MB after 1,000 expansions, 0 leaks, 0 idle wakeups. Build 22 not re-measured.

### Known issues
- Expansion latency of build 22 unmeasured (build 21: p95 11.38 ms vs beta.1 8.76 ms).
- Terminals inside editors aren't detected. A key typed within ~10–15 ms after a shortcut can rarely corrupt an expansion (Electron apps). 20,000-character snippets take ~90 s in Chrome and VS Code.
- P3: agent start can hold the app's service queue for ~3 s; `agent start` can exit non-zero on a slow spawn; Delete All unregisters login items before the agent stop is confirmed.

## [1.0.0-beta.1] — 2026-12-07

First public beta, published as a GitHub pre-release (build 15). It contains everything in the 1.0.0 release-candidate history below, plus the changes in this section. Release notes, verification and known limitations: [docs/releases/1.0.0-beta.1.md](docs/releases/1.0.0-beta.1.md).

### Added
- One permission screen, shared by onboarding and Settings → Permissions: **Allow Access** per permission, a **Keyloom Agent** drag tile for the System Settings list, automatic detection of the grant and a one-time agent restart when macOS needs it. The typing permission's pane name is shown per macOS version (Accessibility; Device Control and Data Access on 27.0–27.2; System & App Protection Override on 27.3+).
- Release signing with the self-signed "Keyloom Release" identity in its own locked keychain (`Scripts/release-signing-setup.sh`, `Scripts/release-sign.sh`); `package-dist.sh` accepts only that certificate. Certificate SHA-1 `BE887DBF11D6AF665CC040DA89B184375A27048A`; update public key `ISyX3cFZ7SkGMeh4fJbLNwNRNOMb5LMGOlRcuWH3KaI=` ([release process](docs/development/release-process.md)).

### Changed
- Check for Updates discovers releases through the GitHub Releases API (user-initiated only, at most 5 pages of 30): beta builds see later betas and the final release, stable builds only stable releases; drafts are ignored; nothing equal or older is offered; the signed manifest's version must equal the release tag; asset URLs must be https on GitHub's hosts ([updates](docs/development/updates.md#channels-and-release-discovery)). The 1.0.0-beta.1 manifest expires on 2027-03-07.
- Update downloads are streamed with hard caps (release list pages, manifest 1 MiB, signature 4 KiB, artifact stops past the signed size) (RC-S5).

### Fixed
- PostEvent access on a fresh Mac: the app requests access through the agent and the permission screen no longer depends on a macOS dialog that 27.3 doesn't show.
- `launchctl` output could race with its reader: output is now collected by a readability handler into a locked buffer, with a 5 s timeout per call (RC-S4).
- `launchctl` calls from the app ran on the main thread (up to 5 s UI stall): they now run on one serial background queue, in the order issued.
- Delete All Local Data could erase the folder while the agent was still being stopped asynchronously: it now sends the stop synchronously before erasing.
- Start at login could break silently after an update: the login starter is now spawn-verified like the agent and recorded only after a verified start; `keyloom agent enable` verifies it (D1).
- Opening an updated app stopped a running agent: the app now treats a published, live agent as running when deciding whether to keep it (D2).
- A spawn whose outcome couldn't be verified, or a launchd in-between state, was recorded as a verified start; such spawns are now never recorded, so the next launch retries (RC-S2, R1).
- A failure to delete the login-start record is no longer swallowed; signing material is git-ignored.

### Verified (macOS 27.3 (26C5056a), Apple M1)
- Fresh-install permission onboarding with build 14 after targeted permission resets: launchd agent, both permissions, expansion.
- Release-signed build 14 → 15: app restart, agent restart, in-place upgrade with permissions, data and settings kept. Release-signed lifecycle 9 → 10.
- Background lifecycle with the development certificate: 7/7 upgrades recovered, crash recovery, duplicate prevention, interrupted and corrupted upgrades.
- Plain expansion on a 1k-snippet dataset: 1,000/1,000, p95 8.76 ms, 7.4 MB; launchd agent idle 0.000 % CPU, 0 wakeups, 4.9 MB over 60 s ([benchmarks](docs/development/benchmarks.md)).
- Unit and CLI suites: 391/391 and 210/210.
- Reported, not independently verified: macOS 27.2.1 (26B131) on an external Mac (install, permissions, upgrade).

### Known issues
- Not notarised; the self-signed release certificate isn't trusted automatically, so installation needs Open Anyway. Ad-hoc-signed builds are unsupported.
- Background upgrade repair depends on undocumented macOS behaviour, verified on macOS 27.3 only. Other macOS versions and Intel are untested.
- P2: the drag tile leaves a cached copy of Keyloom Agent in `~/Library/Caches/com.apple.SwiftUI.Drag-*` (same identity).
- P3: `keyloom agent start` may report success for an agent killed immediately when the installed build didn't change.
- P3: one-time 368-byte allocation inside Apple's libxpc reported by `leaks`.
- The 30-minute idle stability run is outstanding. Not run yet: form cancellation with Escape, typed form values, the UI walkthrough, apps other than TextEdit, real logout/login, the Login Items switch-off, the quarantined-download install on a clean account and the uninstall flow ([testing](docs/development/testing.md#outstanding)).

## 1.0.0 release-candidate history (never released; included in 1.0.0-beta.1)

### Phase 0–1: matcher, agent, storage
- Listen-only event tap agent with a hash-map matcher (one lookup per distinct shortcut length); immediate and delimiter triggers. Phase 0 validated in TextEdit (tag `phase0-validated`).
- SQLite storage through the system library, migrations, owner-only files, hot reload by Darwin notification, corruption detection and `doctor --repair`.
- `keyloom` CLI: add, edit, list, show, search, enable/disable, delete, JSON import/export, status, reload.
- Fixed: a reload landing mid-shortcut dropped the typed prefix (found on hardware, fix unit-tested, not re-run with permissions).

### Phase 2: lifecycle
- `Keyloom.app` bundle with the agent embedded as an `SMAppService` LaunchAgent; single instance; clean SIGTERM shutdown; crash-only restart with a crash-loop guard; exit 77 without Input Monitoring; degraded mode without PostEvent.

### Phase 3: app
- SwiftUI app with menu bar, snippet library and editor, folders, search, settings, onboarding; authenticated XPC between app and agent.

### Phase 4: dynamic templates
- Template language: dates and times with offsets and zones, variables, counters, clipboard, cursor, nested snippets, transformations, random, UUID; save-time validation; template editor with highlighting and side-effect-free preview.
- Persistent folders (schema v2), two launchd jobs (agent on demand, optional login start), persisted pause.

### Phase 5: forms and workflows
- Form fields (text, multiline, number, select, radio, checkbox, multi-select, date, time) with labels, defaults, `required`, `if=`, `requiredif=`; conditionals; Decimal calculations; bounded `each`; six example workflows.
- App-hosted form window over IPC v2: one pending request, focus check before inserting, explicit Copy when the context can't be verified.
- Counters are committed before typing: never duplicated, gaps possible.
- CLI: folders, variables, counters, `template check`, exclusions, backup/restore.

### Phase 6: sync
- Optional end-to-end encrypted sync through a user-chosen folder (iCloud Drive, Syncthing, Dropbox, …): AES-GCM, HKDF key epochs, recovery code pairing, key rotation on device removal, replay/gap/rollback detection, `baseRevision` conflict rules. No server, no account.
- Settings → Sync (set up, join, recovery code, conflicts, devices, key replacement, turn off) and `keyloom sync` commands; sync runs while the app is open.
- Fixed before release: a revision-only conflict check that could silently drop a concurrent edit.

### Phase 7: import, export, backup
- Importers: CSV/TSV, Espanso match files (documented subset), macOS Text Replacements (verified with a real XML export). Text Blaze is not supported: the importer refuses it.
- Archive v2 with opt-in variables and counters; selective export; backup and restore that keeps the previous database.

### Phase 8: security and context safety
- Threat model and source security review (23 findings).
- IME guard, buffer reset on sleep/wake and screen lock, per-app exclusions, UTF-16 size caps, owner-only file creation, sensitive variables kept out of sync, exports and backups by default.

### Licensing
- Licensed under Apache-2.0 (`LICENSE`, `NOTICE`; copyright "The Keyloom Authors").

### Phase 9: packaging
- App icon and menu bar icon; ZIP, DMG and checksums; hardened runtime for every build; manual update check with Ed25519-signed manifests; Homebrew cask template.

### Release-candidate fixes (Phase 10)
- Forms: counter values are committed before they can be exposed, including the copy fallback and before the focus wait (I-1, I-2); a replacing form request is shown after the open one closes (I-3); a submit timeout no longer claims "nothing was typed" (I-5).
- Sync: the app re-reads sync settings changed by the CLI and re-watches the folder (I-4); a resolved tombstone no longer causes a spurious conflict (I-6); colliding revisions can no longer overwrite unpushed edits (`baseHash`, D-1) and related convergence and restore fixes (D-2 … D-5).
- Storage: read-only commands open the database read-only, so they never create, migrate or chmod it (a `keyloom backup` had migrated a database).
- Templates and imports: nesting and condition limits after fuzzing (100,000 templates, ~30,000 import cases); agent stderr no longer prints template error text.
- Updates: manifests carry an expiry and a per-channel publish-date floor against replay and freezing (UP-1 … UP-8).
- Background agent after an app update (LC-1): macOS kept the previous build's launch constraint and killed the new agent at spawn. The app and `keyloom agent start` now re-register, verify the start and, if needed, trigger launchd's repair and re-register once (about 15–25 s, once per update); the identity is recorded only after a verified start. Relies on undocumented launchd behaviour, tested on macOS 27.3 with self-signed builds ([code signing](docs/development/code-signing.md)). Ad-hoc builds can't be repaired.
- Signing: a free local self-signed identity for development (`Scripts/dev-signing-cert.sh`); `package-dist.sh` refuses it for releases. Build scripts unregister their scratch copies from LaunchServices so TCC can't bind a grant to a stale copy.

### Measured on the RC (one Mac, direct execution)
- 1,000/1,000 expansions in TextEdit; p95 7.64 ms; 7.0 MB after 1,000 expansions at 1k snippets; 0.000 % CPU and 0 wakeups over 60 s idle; 0 leaks ([benchmarks](docs/development/benchmarks.md)).

[Unreleased]: https://github.com/the-wilful-youth/Keyloom/compare/v1.0.0...HEAD
[1.1.0]: https://github.com/the-wilful-youth/Keyloom/compare/v1.0.0...HEAD
[1.0.0]: https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0
[1.0.0-beta.2]: https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0-beta.2
[1.0.0-beta.1]: https://github.com/the-wilful-youth/Keyloom/releases/tag/v1.0.0-beta.1
