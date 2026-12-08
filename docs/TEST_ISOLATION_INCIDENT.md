# Incident: beta.2 runtime testing wrote to the maintainer's real database

**Date:** 2026-12-07, about 20:32 (discovered 2026-12-08). **Severity:** test-isolation defect in the validation procedure; no data loss.

## What happened

1. During the beta.1 → beta.2 upgrade test, start-at-login was turned on, because the test required it. The disposable database was selected with `launchctl setenv KEYLOOM_DB …`.
2. The Mac restarted. `launchctl setenv` doesn't survive a restart, so the login starter launched the beta.2 test agent **without the override**, and it opened the real database (`~/Library/Application Support/Keyloom/keyloom.sqlite3`).
3. On first open, beta.2 seeds its default password-manager exclusions.

## Impact

Verified read-only, without modifying the database:
- **Added:** 5 rows in `excluded_apps` (Passwords, Keychain Access, 1Password, Bitwarden, KeePassXC) and `meta.default_exclusions_seeded = 1`.
- **Unchanged:** snippets, folders, variables, counters and the sync log (all empty before and after), the schema (v3) and the app settings (preferences).
- **Not lost:** nothing.
- **Decision:** the maintainer chose to keep the additions.

## Root cause

- The test procedure relied on an environment variable for isolation, which isn't restart-proof.
- It enabled start-at-login during testing.
- Keyloom fell back to the real database whenever the override was absent (fail-open).

## Corrective measures

1. **Fail-closed isolation in code** (`Sources/KeyloomStorage/TestIsolation.swift`). A marker file, `~/Library/Application Support/Keyloom/test-isolation`, names the disposable database.
   - **While the marker exists,** every process uses that database, even after a restart and with no environment: the launchd agent, the app, the CLI and diagnose children. The path is resolved centrally in `SnippetStore.defaultURL()`.
   - **If the marker is invalid,** each process refuses to start with exit 78 (EX_CONFIG), and `defaultURL()` returns an unopenable path. Invalid means the file is missing, the path is relative, it points inside the real data folder, or `KEYLOOM_DB` disagrees with it.
   - **Without a marker,** behaviour is unchanged.
   - **Tests:** `TestIsolationTests` (5).
2. **Each entry point calls `TestIsolation.enforce` first:** `KeyloomAgent/main.swift`, `KeyloomCLI/main.swift` and `KeyloomApp` `init`.
3. **Start-at-login stays off for the whole test session.**
4. **Test builds, fixtures and results live in `~/KeyloomTest/beta2/`,** not `/private/tmp`.
5. **The real database's SHA-256 is recorded before and after the session** (`~/KeyloomTest/beta2/results/real-db-checksum.txt`) and must match.
6. **Isolation is verified per process before any test:** launchd agent, app, CLI and diagnose child. Each must report the test database path.
7. **The marker is removed at the end of the session,** and its absence is verified.
