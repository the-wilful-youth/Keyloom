# Keyloom 1.0.0-beta.2 release notes (draft, unreleased)

**Status: frozen at build 22, awaiting the maintainer's approval to package and publish** ([BETA2_RELEASE_READINESS.md](BETA2_RELEASE_READINESS.md)).

Beta.2 is a reliability, security and correctness release. It adds no new features.

## Fixed

- **Typing correctness:** ⌥⌫ and ⌘⌫ (and other edits Keyloom can't follow, such as cut, paste, undo, Forward Delete, arrows, Home/End and dead keys) no longer leave a stale typing buffer. Previously a later expansion could erase text you hadn't typed for that shortcut. Keyloom now forgets what it was tracking whenever it can't be sure.
- **Safer restore:** backups are treated as untrusted. They are opened read-only with SQLite's defensive settings, checked against Keyloom's exact schema and validated row by row, then imported into a fresh database. A failed restore leaves your current data untouched, and your previous database is kept.
- **No more frozen window:** Delete All Local Data runs in the background. It stops the expansion agent first and deletes no data if the agent can't be stopped.
- **No stale data after restore or repair:** open windows reload their library after Restore, `keyloom doctor --repair` or Delete All.
- **Truthful agent status:** `keyloom agent start` and the app report what actually happened: running, permission needed, stopped by macOS, failed, or needs re-registration.
- **Terminals:** multi-line snippets are no longer typed into terminal apps (Terminal, iTerm2, kitty, Alacritty, WezTerm, Warp, Ghostty, Hyper, Tabby, Rio), where each line would run as a command. Keyloom beeps, leaves the shortcut as typed and explains this in the menu bar; forms offer the text for copying. Single-line snippets expand as before.
- **Permission screen honesty:** a permission switched off while Keyloom runs is detected; the agent restarts to match, and the screen shows "Checking…" until it has confirmed the state.
- **Drag tile fixed:** dragging Keyloom Agent into System Settings no longer leaves a hidden copy of the agent in `~/Library/Caches` (such copies appeared as duplicate rows whose switches did nothing).
- **Permission setup:** each permission shows **Active** once Keyloom is actually using it, or **Allowed, not active yet** while macOS has granted it but Keyloom hasn't picked it up. Allowing Text Expansion right after Input Monitoring no longer waits for a manual Check Again.
- **Permission screen:** button names in messages match the screen, and "Check Again" is always visible.
- **Editor:** snippet text stays exactly as typed (no smart quotes or dashes, no auto-replacement or autocorrection), which keeps code, JSON, Markdown, URLs and templates literal.
- **Confirmations:** resetting a counter or removing a variable now asks first.
- **Permission revoked while running:** Keyloom stops and shows that Input Monitoring is needed, instead of appearing to run.

## Privacy and security

- **Default exclusions:** Keyloom never expands in Apple Passwords, Keychain Access, 1Password, Bitwarden or KeePassXC. You can remove or restore these defaults in Settings. Exclusions reduce risk but can't guarantee protection in every password field.
- **Secure Input:** the menu bar shows "Not expanding while Secure Input is on". Keyloom clears what it was tracking when Secure Input starts or ends.
- **Sensitive variables:** `keyloom var set … --sensitive` stores the value and its sensitive flag together, so a sensitive value is never briefly unflagged.
- **Memory:** typed characters are overwritten in memory when Keyloom forgets them.

## Known limitations

These are unchanged from beta.1 unless noted:
- not notarised; self-signed;
- macOS 27.3 permission setup needs a few manual clicks;
- validated on one Mac (macOS 27.3, Apple silicon, US layout); 7 apps checked automatically (TextEdit, Xcode, Safari, Chrome, VS Code, Word, Terminal);
- terminals inside editors (VS Code, JetBrains) can't be told apart from the editor, so multi-line snippets are still typed there: avoid them at a shell prompt;
- typing the next key within about 10–15 ms of a shortcut's last key can, rarely, make an expansion erase the wrong characters (seen in VS Code at 12 ms per key, never at 40 ms);
- very long snippets (about 20,000 characters) take up to about 90 s to appear in Chrome and VS Code;
- expansion latency was last measured on a pre-release build (p95 11.4 ms, against 8.8 ms in beta.1); the final build removes two per-expansion costs, but hasn't been re-measured;
- zsh can't draw emoji joined with zero-width joiners;
- large libraries (10k+ snippets) are slow in the main window (beta.3);
- the 30-minute idle run is outstanding.

Remote desktop clients and some terminal or chat apps may treat inserted text differently; see [PLATFORM_COMPATIBILITY_MATRIX.md](PLATFORM_COMPATIBILITY_MATRIX.md).
