# Installing Keyloom

Keyloom runs on macOS 14 or later. Release builds are made for Apple Silicon. Intel support is only claimed if a release says so explicitly. Keyloom is open source and **not notarised by Apple** (no paid Developer ID), so macOS asks you to confirm the first launch.

## Install

1. Download `Keyloom-<version>.zip` or `Keyloom-<version>.dmg` from the GitHub Releases page, together with `SHA256SUMS.txt`.
2. Optional but recommended: in Terminal, `cd ~/Downloads && shasum -a 256 -c SHA256SUMS.txt --ignore-missing` should print `OK`.
3. **ZIP:** double-click to extract, then drag `Keyloom.app` to `/Applications` (or `~/Applications`). **DMG:** open it and drag `Keyloom.app` onto the `Applications` shortcut.
4. Open Keyloom. macOS says it can't verify the developer. Click **Done** (not "Move to Trash").
5. Open **System Settings → Privacy & Security**, scroll to the Security section, and click **Open Anyway** next to the Keyloom message. Confirm with your password. You only need to do this once per downloaded version.

**Never disable Gatekeeper** (`spctl --master-disable` or similar) to run Keyloom. "Open Anyway" applies only to this app, while disabling Gatekeeper removes protection for everything.

Homebrew (personal tap, if the maintainer publishes one): `brew install --cask the-wilful-youth/keyloom/keyloom`. The same "Open Anyway" step applies.

## Permissions

Keyloom's background agent (`KeyloomAgent`, inside `Keyloom.app`) needs two permissions:

| Permission | Why | Without it |
|---|---|---|
| Input Monitoring | to recognise your abbreviations as you type | the agent can't work |
| Post keyboard events (on macOS 27 shown under *System & App Protection Override* or Accessibility) | to type the expansion | shortcuts are recognised, but nothing is inserted |

Grant them to **KeyloomAgent** in System Settings → Privacy & Security when Keyloom asks. Don't grant them to Terminal or other apps. Background and troubleshooting: docs/PERMISSIONS.md.

Releases are ad-hoc signed, so macOS sees every new version as a new app. **After an upgrade you'll probably have to grant both permissions again.** If an old "KeyloomAgent" entry is still listed, remove it with "−" and add the new one.

## Upgrade

Keyloom never updates itself. Download the new release manually as in *Install*, or use **Check for Updates**: it fetches a manifest signed with Keyloom's update key, downloads the new version only if you confirm, verifies its checksum and shows it to you in Finder (details and limits: docs/UPDATES.md; this isn't Apple notarisation, so "Open Anyway" still applies). You do the replacement:

1. Back up your snippets: Settings → Import & Export → Export All Snippets… (recommended, especially before a major version).
2. Quit Keyloom from the menu bar icon.
3. Move the current `Keyloom.app` to a backup folder, for example `~/Applications/Keyloom-previous/`. Don't delete it yet.
4. Put the new `Keyloom.app` where the old one was. Open it, choose "Open Anyway" if macOS asks, and re-grant the permissions.

## Roll back

1. Quit Keyloom.
2. Move the new `Keyloom.app` away and put the copy from `Keyloom-previous/` back.
3. Open it and re-grant the permissions if asked.

A newer version may have upgraded the database format. If the older version reports a database it can't open, import the export you made before upgrading (Settings → Import & Export → Import Snippets…). Maintainers building from source keep rollback copies of granted builds in `artifacts/` (local, never committed).

## Uninstall

1. Remove the background agent and its login item (Terminal):
   `/Applications/Keyloom.app/Contents/MacOS/keyloom agent uninstall`
2. Quit Keyloom and move `Keyloom.app` to the Trash.
3. Optional, removes all snippets: back up first, then delete `~/Library/Application Support/Keyloom`.
4. Optional: if you used sync, open Keychain Access and delete the item named `com.keyloom.sync`.
5. Optional: in System Settings → Privacy & Security → Input Monitoring (and the post-events list), remove the KeyloomAgent entry.

Homebrew: `brew uninstall --cask keyloom` runs step 1 for you, and `--zap` also deletes the support folder and preferences (steps 4 and 5 stay manual).

## Build from source

Requires Xcode (or the Command Line Tools) with Swift 5.10+ on macOS 14+.

```sh
git clone https://github.com/the-wilful-youth/Keyloom.git && cd Keyloom
Scripts/package-app.sh --out ~/Desktop/keyloom-build      # release build, ad-hoc signed, verified
open ~/Desktop/keyloom-build                              # then drag Keyloom.app to Applications
```

A local build isn't quarantined, so there's no "Open Anyway" step. It's ad-hoc signed, so permissions are tied to that exact build. If you have a free Apple Development certificate in Xcode, `Scripts/sign-id.sh` uses it automatically, and grants are then expected to survive rebuilds (docs/PERMISSIONS.md). Release artifacts (ZIP, DMG, checksums): `Scripts/package-dist.sh --out ~/Desktop/keyloom-build`.
