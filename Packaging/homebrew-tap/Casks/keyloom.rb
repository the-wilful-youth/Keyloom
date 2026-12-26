# Personal tap cask (github.com/the-wilful-youth/homebrew-keyloom). version and sha256 are written by
# Scripts/release-homebrew-cask.sh <version> <Keyloom-<version>.zip>; the committed values are placeholders.
cask "keyloom" do
  version "0.0.0"
  sha256 "0000000000000000000000000000000000000000000000000000000000000000"

  url "https://github.com/the-wilful-youth/Keyloom/releases/download/v#{version}/Keyloom-#{version}.zip"
  name "Keyloom"
  desc "Local-first text expander"
  homepage "https://github.com/the-wilful-youth/Keyloom"

  depends_on macos: :sonoma

  app "Keyloom.app"
  binary "#{appdir}/Keyloom.app/Contents/MacOS/keyloom"

  # Unregisters the agent's LaunchAgent and login item (SMAppService) through the bundled CLI before removal.
  # Not exercised yet: whether Homebrew's step sandbox lets SMAppService.unregister through is unverified.
  uninstall_preflight_steps do
    run "Keyloom.app/Contents/MacOS/keyloom", base: :appdir, args: ["agent", "uninstall"], must_succeed: false
  end

  uninstall quit: ["com.keyloom.app", "com.keyloom.agent"]

  # Snippet data is removed only with `brew uninstall --zap`; export a backup first.
  zap trash: [
    "~/Library/Application Support/Keyloom",
    "~/Library/Preferences/com.keyloom.app.plist",
  ]

  caveats <<~EOS
    Keyloom is not notarized by Apple. On first launch macOS blocks it; allow it once per version via
      System Settings -> Privacy & Security -> "Open Anyway".
    Do not disable Gatekeeper globally.

    Grant Input Monitoring and keyboard-event permission to "KeyloomAgent" when asked. After an upgrade
    (including `brew upgrade`), open Keyloom once so it re-registers its background agent (15-25 s).
    If the permissions stop working, remove the stale "KeyloomAgent" entry and grant them again.
  EOS
end
