# homebrew-keyloom (personal tap, prepared locally)

This folder is the content of a future `github.com/the-wilful-youth/homebrew-keyloom` repository. It hasn't been published. Copy `Casks/` into that repository when the maintainer decides to publish a tap.

## Users

```sh
brew install --cask the-wilful-youth/keyloom/keyloom   # taps automatically on first use
brew upgrade --cask keyloom
brew uninstall --cask keyloom          # runs `keyloom agent uninstall` (LaunchAgent + login item), quits, removes the app
brew uninstall --zap --cask keyloom    # also deletes ~/Library/Application Support/Keyloom (all snippets): export first
```

- Keyloom is **not notarized**. After installing or upgrading, open it once and allow it in System Settings → Privacy & Security → **Open Anyway**. Don't disable Gatekeeper.
- After every upgrade, open Keyloom once so it re-registers its background agent. If permissions stop working, remove the old **KeyloomAgent** entry and grant them again (see docs/user-guide/troubleshooting.md).
- Homebrew checks the ZIP against the cask's `sha256`. That check is independent of Keyloom's in-app signed update manifest (docs/development/updates.md), and neither one is Apple notarization.

## Maintainer, per release

1. Upload `Keyloom-<version>.zip` to the GitHub Release tagged `v<version>`. The cask `url` points there.
2. Run `Scripts/release-homebrew-cask.sh <version> /path/to/Keyloom-<version>.zip [--tap /path/to/homebrew-keyloom]`. It writes `version` and `sha256` into `Casks/keyloom.rb` and runs `ruby -c`. Use the exact file you uploaded.
3. In the tap checkout, run `brew style Casks/keyloom.rb`. Once the tap exists locally, also run `brew audit --cask the-wilful-youth/keyloom/keyloom`. Then commit and push yourself.

The committed cask has the placeholders `version "0.0.0"` and an all-zero `sha256`. Never publish it in that state.
