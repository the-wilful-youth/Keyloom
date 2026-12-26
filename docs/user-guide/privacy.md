# Privacy

Keyloom is local-first. It has **no telemetry, no analytics and no server**, and needs no account; signing in to Google or Microsoft is optional and only for sync. This page describes what the code does as built; it hasn't been independently audited, and some runtime checks (for example "the agent opens no sockets" with sync on) are still outstanding ([testing.md](../development/testing.md#outstanding)). Threat model: [threat-model.md](../security/threat-model.md).

## What Keyloom observes

The background agent (KeyloomAgent) holds **Input Monitoring**, so it sees keystrokes system-wide. That is how a text expander recognises shortcuts.

- It keeps at most the **last 66 characters** typed, in memory only, to match shortcuts.
- That buffer is cleared when you click, switch apps, press Return or move the caret, when the Mac sleeps or the screen locks, and when an input method (IME) is selected.
- It ignores keystrokes while **Secure Input** is on (password fields); macOS normally withholds them anyway.
- Typed text is **never written to disk, logged or sent over IPC**. No IPC method exposes the buffer.
- The agent contains **no networking code**. It doesn't link the sync, update or import modules.
- To check that a template result goes to the right window, the agent asks macOS which process owns the front window (owner and layer only, not titles or contents).

The agent also holds permission to **post keyboard events**, which it uses only to type expansions.

## What Keyloom stores

All in `~/Library/Application Support/Keyloom/`, readable only by your macOS account (0600 files in a 0700 folder):

| Data | Where | Notes |
|---|---|---|
| Snippets, folders, variables, counters, excluded apps | `keyloom.sqlite3` | **Not encrypted at rest.** FileVault and file permissions protect it; other apps running as you can read it |
| Sync journal and conflicts (only if sync is used) | same database | deleted records also erase their conflict copies |
| Agent state | small marker files (pause, crash-loop guard, lock) | no content |
| Recovery copies | `keyloom.sqlite3.before-restore-*`, `.corrupt-*` from `doctor --repair` | full copies of your library; delete them when no longer needed |
| Sync settings (only if sync is used) | `sync.json` (0600) | folder path, on/off, last attempt, last success, last error; no key (the device name lives in the database) |
| Sync keyring (only if sync is used) | login Keychain item `com.keyloom.sync` | not synced to iCloud Keychain; it moves with your login keychain if you migrate or restore this Mac |

Deleting a snippet erases its name and content from the database row (SQLite `secure_delete`). Copies in backups, exports, recovery copies and the rollback journal are not scrubbed.

## What is never stored

Your keystrokes, the typing buffer, form values after insertion, clipboard contents, window titles, screen contents, or which app you typed in.

## Clipboard rules

- Keyloom reads the clipboard **only** when a template that contains `{clipboard}` is expanded (at most once per expansion), or in the editor's preview when you turn on **Live values**.
- The **agent never writes the clipboard.**
- The app writes it only when you click **Copy to Clipboard**, which a form offers if Keyloom couldn't safely type the result.
- Imports, archive previews and dry runs list templates that read the clipboard, so a shared file can't quietly add one.
- Be aware: a `{clipboard}` template types whatever is on the clipboard, including a password you just copied.

## What is synced (only if you turn sync on)

Snippets, folders and variables marked as synced, **never sensitive variables**. Not synced: counters, settings, exclusions. Files in the sync folder are encrypted with AES-GCM using a key only your paired Macs have; the folder provider can still see file names, sizes, timestamps and device ids. Sync runs in the Keyloom app, never in the agent. Details: [sync.md](sync.md).

## Network access

| Component | Network |
|---|---|
| KeyloomAgent | none (no networking code) |
| Keyloom app | update checks (`api.github.com` and GitHub release files): when you click Check for Updates, and once a day while Keyloom is open unless **Check for updates automatically** is off (Settings → About). No identifier is sent beyond what any web request carries. Folder sync writes to a local folder; any transfer is done by your file-sync tool. **Sign-in sync** (only if you choose it): Google (`accounts.google.com`, `oauth2.googleapis.com`, `www.googleapis.com`) or Microsoft (`login.microsoftonline.com`, `graph.microsoft.com`), polling every 30 s while Keyloom is open, carrying encrypted sync files, the key file locked with your sync password (your provider can't open it) and sign-in tokens |
| `keyloom` CLI | none |

## Logs

- The agent logs events and counts to the macOS unified log, never typed text or snippet content.
- Template error messages may name a shortcut, variable or counter (never values) and are logged as private. When the agent is started with `open --stderr FILE` for troubleshooting, the same messages go to that file in clear text (security finding S-15).
- Nothing is uploaded.

## Exporting and deleting your data

- **Export:** Settings → Data & Backups, or `keyloom export FILE` (JSON or CSV, clear text, 0600). `keyloom backup FILE` copies the whole database.
- **Delete everything on this Mac:** Settings → Data & Backups → **Delete All Local Data…** (stops the agent first; optional checkboxes also remove the sync key from the keychain and Keyloom's login items), or quit Keyloom, run `keyloom agent uninstall` and delete `~/Library/Application Support/Keyloom`. Also delete exports or backups you made, the `com.keyloom.sync` Keychain item, and the sync folder if you used one.
- **Revoke permissions:** System Settings → Privacy & Security → Input Monitoring and the typing pane ([permissions.md](permissions.md)): turn Keyloom Agent off or remove it.
