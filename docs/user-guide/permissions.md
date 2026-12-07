# Permissions

Keyloom's background helper, **Keyloom Agent** (`KeyloomAgent.app`, inside `Keyloom.app`), needs two macOS permissions. Keyloom.app itself, the `keyloom` command-line tool and Terminal need none.

| Permission (shown in Keyloom as) | System Settings → Privacy & Security | Why | Without it |
|---|---|---|---|
| **Input Monitoring** | Input Monitoring | to recognise your shortcuts as you type | the agent can't work and stops |
| **Text Expansion** (posting keyboard events) | macOS 27.3 and later: **System & App Protection Override**; macOS 27.0–27.2: **Device Control and Data Access**; before macOS 27: **Accessibility** | to type the expansion | shortcuts are recognised, but nothing is inserted ("Limited Mode") |

The macOS 27 pane names come from third-party reports, not Apple documentation. If you can't find the setting there, look under **Accessibility**; Keyloom's help text says the same.

What the agent does with what it sees: typed characters are matched in memory against your snippets (at most the last 66 characters), and are never stored, logged or sent anywhere. Details: [privacy.md](privacy.md).

## Granting the permissions

Keyloom shows one permission screen, on first launch and later in **Settings → Permissions**. It has a row for each permission:

1. Click **Allow Access** in a row. Keyloom starts the agent and asks macOS on the agent's behalf. If access isn't granted right away, Keyloom opens the matching System Settings pane.
2. In System Settings, drag the **Keyloom Agent** tile from Keyloom's permission row into the list, then switch it on.
   If dragging doesn't work: click **+** below the list, press Command-Shift-G, enter `/Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app` and click **Open**.
3. Switch back to Keyloom. It detects the change by itself and restarts the agent once if macOS needs that to apply the grant. If a row still doesn't show a checkmark, open **Need help?** and click **Check Again**.

When both rows show a checkmark, setup is complete. You can also continue in **Limited Mode** and finish later in Settings → Permissions.

**macOS 27.3 shows no permission dialog** to apps like Keyloom (apps without an unreleased Apple entitlement; verified experimentally), and doesn't list the agent under "Recently Requested". That is why the screen opens System Settings and offers the drag tile instead of waiting for a dialog.

On macOS 27.3, typing may additionally require the broad **Override System Protections** choice in that pane. This comes from third-party reports and has not been verified.

Grant both permissions to **Keyloom Agent** only. Granting them to Terminal or another app gives keyboard access to everything that app runs.

## Background item

macOS may list Keyloom under System Settings → General → **Login Items & Extensions** → *Allow in the Background*. Leave it on, or the background agent can't run. If you turn it off, Keyloom reports "waiting for approval"; turn it back on and start the agent from the menu bar or with `keyloom agent start`.

## Permissions across upgrades

macOS ties the grants to the app's code signature. Releases are signed with one persistent certificate, so upgrading in place keeps the grants: verified on macOS 27.3 for the upgrade from build 14 to build 15 (permissions, data and settings kept, no re-grant). The first launch after an upgrade re-registers the background agent, which takes about 15–25 seconds once ([installation.md](installation.md#upgrade)).

Ad-hoc-signed builds are unsupported: macOS treats every one as a new app, so permissions must be granted again after each update.

## When something doesn't work

- **System Settings shows Keyloom Agent on, but nothing expands:** usually macOS recorded the grant for another copy of the agent (an old build, a second download). See [troubleshooting.md](troubleshooting.md#permissions-are-on-but-not-working).
- **Shortcuts are recognised but nothing is typed:** the Text Expansion permission is missing. Grant it, then click **Check Again**.
- Check without prompting anything:

  ```sh
  open -n -W --stderr /tmp/k.err /Applications/Keyloom.app/Contents/Library/LoginItems/KeyloomAgent.app --args --diagnose; cat /tmp/k.err
  ```

  It prints `[listen]` and `[post]` separately. Trust the `preflight` values; "tap created=true" alone doesn't mean keystrokes arrive.

Never use `tccutil reset`, edit `TCC.db`, or disable SIP or Gatekeeper. None of these are needed.

## Removing the permissions

System Settings → Privacy & Security → Input Monitoring and the typing pane above: select **Keyloom Agent** and click **−**. Full uninstall: [installation.md](installation.md#uninstall).

## What Keyloom doesn't ask for

- **Accessibility API access:** the agent calls no Accessibility (AX) API. Insertion uses synthetic keyboard events only.
- **Screen Recording:** before typing a template result the agent reads only the owner process and layer of the front window (`CGWindowListCopyWindowInfo`), never titles or contents. No Screen Recording permission is expected for this.
- **Forms:** the form window belongs to Keyloom.app, which needs no permission; the agent types after the form closes. Copy to Clipboard is an explicit button; the agent never writes the clipboard.
- **Full Disk Access, network or location:** none.

How the agent is registered and why the grants depend on the signature: [background-agent.md](../development/background-agent.md).
