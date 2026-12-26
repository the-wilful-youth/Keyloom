# Installing Keyloom

Keyloom 1.1.0 is the current release ([release notes](../releases/1.1.0.md)); 1.1.1 is in preparation and not yet published ([draft notes](../releases/1.1.1.md)). It is open source and **not notarised by Apple** (no paid Developer ID), so macOS asks you to approve the first launch yourself.

## Supported macOS versions

| System | Status |
|---|---|
| macOS 27.3 (26C5056a), Apple M1 (MacBookAir10,1) | **verified** |
| macOS 27.2.1 (26B131), Apple Silicon | **reported working** by an external tester (install, permissions, upgrade); not independently verified |
| macOS 14.0 or later on other versions and Apple Silicon Macs | expected, **untested** (macOS 14.0 is the minimum in `Info.plist`; Keyloom won't open on older versions) |
| Intel Macs | **untested**; don't rely on it |

## Install

1. Download `Keyloom-<version>.zip` or `Keyloom-<version>.dmg` from the [GitHub Releases page](https://github.com/the-wilful-youth/Keyloom/releases), together with `SHA256SUMS.txt`.
2. Recommended: in Terminal, `cd ~/Downloads && shasum -a 256 -c SHA256SUMS.txt --ignore-missing` should print `OK`.
3. **ZIP:** double-click to extract, then drag `Keyloom.app` to `/Applications` (or `~/Applications`). **DMG:** open it and drag `Keyloom.app` onto the `Applications` shortcut. Run Keyloom only from there: a copy opened from the DMG or Downloads can't set up its background agent.
4. Open Keyloom. macOS says it can't verify the developer. Click **Done** (not "Move to Trash").
5. Open **System Settings → Privacy & Security**, scroll to the Security section, and click **Open Anyway** next to the Keyloom message. Confirm with your password. This approval is needed once per downloaded version.
6. Follow the permission screen ([permissions.md](permissions.md)).

**Never disable Gatekeeper** (`spctl --master-disable` or similar) to run Keyloom. "Open Anyway" applies only to this app, while disabling Gatekeeper removes protection for everything.

**Why the warning appears.** Releases are signed with one persistent, self-signed certificate, "Keyloom Release" (SHA-1 `BE887DBF11D6AF665CC040DA89B184375A27048A`; `codesign -dvvv /Applications/Keyloom.app` shows `Authority=Keyloom Release`). Your Mac doesn't trust that certificate automatically, and the build isn't notarised, so Gatekeeper treats it like any unidentified developer's app. The certificate gives every release the same code identity, so permissions and the background agent carry over upgrades. It identifies builds made with the same key; it doesn't verify a developer. Check the download against `SHA256SUMS.txt`.

**Ad-hoc-signed builds are unsupported.** macOS treats each one as a new app: permissions must be granted again after every update, and the background agent can't be re-registered over the previous build ([code-signing.md](../development/code-signing.md)). If `codesign -dvv /Applications/Keyloom.app 2>&1 | grep Signature=adhoc` prints a line, you have one.

Homebrew (personal tap, only if the maintainer publishes one): `brew install --cask the-wilful-youth/keyloom/keyloom`. The same "Open Anyway" step applies.

## Permissions

The background agent, **Keyloom Agent**, needs **Input Monitoring** (to recognise shortcuts) and permission to post keyboard events (to type expansions). The permission screen walks you through both: [permissions.md](permissions.md).

## Upgrade

Use **Check for Updates** and choose **Install and Relaunch** after the download is verified: Keyloom replaces itself, moves the old version to the Trash (Put Back rolls back) and opens again. This needs a version that has the button and a release-signed copy in a folder you can write to; otherwise download the new release manually as in *Install*, or let **Check for Updates** show the download: it finds the release on GitHub, verifies a manifest signed with Keyloom's update key, downloads the new version only if you confirm, verifies its size and checksum and shows it in Finder ([updates.md](../development/updates.md); this isn't Apple notarisation, so "Open Anyway" still applies). A beta build is offered later betas and the final release; a stable build only stable releases. Nothing older than what you run is offered. You do the replacement:

1. Back up your snippets: Settings → Data & Backups → **Back Up Now…** (or Export Snippets…). Recommended before every upgrade during the beta.
2. Quit Keyloom from the menu bar icon.
3. Move the current `Keyloom.app` to a backup folder, for example `~/Applications/Keyloom-previous/`. Don't delete it yet.
4. Put the new `Keyloom.app` where the old one was (`/Applications` or `~/Applications`; only an installed copy re-registers the background agent). Open it and choose "Open Anyway" if macOS asks.
5. Wait for the background agent to start: the first launch after an update re-registers it with macOS and checks that it starts (about 15–25 s, once). Command-line alternative: `/Applications/Keyloom.app/Contents/MacOS/keyloom agent start` runs the same re-registration and reports an error if macOS refuses the new agent.

What to expect:
- Permissions, snippets and settings were kept on the upgrade from build 14 to 15 on macOS 27.3, without a re-grant. If they are lost, remove the old Keyloom Agent row with "−" and add the new one ([troubleshooting.md](troubleshooting.md#permissions-are-on-but-not-working)).
- The re-registration repair relies on **undocumented macOS behaviour**, verified on macOS 27.3 only. If the agent doesn't start, see [troubleshooting.md](troubleshooting.md#background-agent-wont-start-after-an-update).

## Roll back

1. Quit Keyloom.
2. Move the new `Keyloom.app` away and put the copy from `Keyloom-previous/` back.
3. Open it. Rolling back is an update like any other: the first launch re-registers the background agent.

A newer version may have upgraded the database format. If the older version reports a database it can't open, restore the backup you made before upgrading (Settings → Data & Backups → Restore from Backup…) or import your export (Import Snippets…).

## Uninstall

1. Open Keyloom, go to Settings → General and turn off **Open Keyloom in the menu bar at login**. Then quit Keyloom from the menu bar icon.
2. Remove the background agent and its start-at-login job. In Terminal:
   `/Applications/Keyloom.app/Contents/MacOS/keyloom agent uninstall`
   (In the app, Settings → Data & Backups → **Delete All Local Data…** with "Also remove Keyloom's login items" also does this, stopping the agent before it erases anything, but it **deletes all your snippets too**: see step 4.)
3. Move `Keyloom.app` to the Trash and empty it. Also delete any other copies (old builds, `Keyloom-previous/`, a DMG you kept mounted).
4. **Only if you want your data gone:** delete `~/Library/Application Support/Keyloom`. **This permanently deletes every snippet, folder, variable, counter and restore backup.** Export or back up first if you might want them again. Keep the folder if you plan to reinstall.
5. Remove the permission rows: System Settings → Privacy & Security → **Input Monitoring**, and the typing pane ([permissions.md](permissions.md)): select **Keyloom Agent** and click "−".
6. Check System Settings → General → **Login Items & Extensions**: no Keyloom entry should remain under *Open at Login* or *Allow in the Background*. A leftover background entry can take a while to disappear after the app is deleted; closing and reopening that settings pane can help ([background-agent.md](../development/background-agent.md#recovery)).
7. Optional: if you used sync, open Keychain Access and delete the item named `com.keyloom.sync`.

Homebrew: `brew uninstall --cask keyloom` runs step 2 for you, and `--zap` also deletes the support folder (step 4) and preferences. Steps 1, 5, 6 and 7 stay manual.

The uninstall flow hasn't been run end to end on a release build yet ([testing.md](../development/testing.md#validation-status)). Please report anything left behind.

## Build from source

Requires Xcode 27 (or its Command Line Tools) with Swift 6.4+ to build; the app runs on macOS 14+.

```sh
git clone https://github.com/the-wilful-youth/Keyloom.git && cd Keyloom
Scripts/dev-signing-cert.sh                               # recommended, once: free local signing identity
Scripts/package-app.sh --out ~/Desktop/keyloom-build      # release build, signed per Scripts/sign-id.sh, verified
open ~/Desktop/keyloom-build                              # then drag Keyloom.app to Applications
```

No paid service is needed. A local build isn't quarantined, so there's no "Open Anyway" step. `Scripts/sign-id.sh` signs with a free Apple Development certificate if Xcode has one, else with the self-signed `Keyloom Local Development` identity if you created it, else ad-hoc. The local identity's key stays in your login keychain and is trusted only on your Mac.

Use a certificate: then rebuilding and replacing the app works like a release upgrade. With ad-hoc, every rebuild needs new grants and the background agent can't be repaired after replacing the app. Keep a single installed copy and delete the build-folder copy after dragging it to Applications. More: [building.md](../development/building.md), [code-signing.md](../development/code-signing.md).
