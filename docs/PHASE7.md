# Phase 7 — Import, export, migration, backup and restore

Status: **implemented, not runtime validated.** Storage, CLI and app UI are implemented; storage, CLI and app models have tests. Deferred tests: docs/VALIDATION_BACKLOG.md P7-*.

Full reference: [MIGRATION.md](MIGRATION.md).

## What was built

| Area | What | Owner |
|---|---|---|
| Archive v2 | Selective export (`--snippets`), variables exported only when named, counters on request; import opts in with `--include-variables` / `--include-counters`; counters only move up | B, G |
| Adapters | CSV/TSV (RFC 4180, strict), Espanso match files (documented YAML subset, forms shorthand, mappable variables), macOS Text Replacements plist (structure assumed), Text Blaze (refuses: format undocumented) | G |
| Import rules | All-or-nothing, warnings per record with the original source, `--skip-invalid`, `--dry-run`, notes for templates using clipboard, counters or other snippets (S-14) | G, B |
| Backup / restore | `sqlite3_backup` copy (0600, refuses to overwrite), validation (`quick_check`, known schema, counts), restore keeps the current database as `.before-restore-<time>`, sensitive variables left out unless asked | B, G, E |
| Owner-only files | `OwnerOnlyFile.write`: 0600 `O_EXCL|O_NOFOLLOW` temp file + rename for exports and backups (S-07) | B |
| App | Settings → Import & Export: format picker, preview, selective export, Back Up Now, Restore from Backup; Settings → Privacy → Delete All Local Data (stops the agent; optional removal of the sync key and the login items) | E |

## Decisions

1. **Nothing imported is ever executed.** Espanso shell/script variables, regex triggers and anything without an exact equivalent become plain text with a warning, or are skipped.
2. **A template is produced only when every construct maps exactly**; literal text is escaped so imported text can't become an active function.
3. **CSV exports are exact.** No formula neutralisation (security review decision D-MG-3); the risk is documented.
4. **Text Blaze is refused**, not guessed. A real sample export is needed.
5. **Sensitive variables stay home** unless explicitly named or included.
6. **Restore keeps the old database** next to the new one.

## Limitations

- Espanso support is built from the public documentation, not real configs (P7-4). Not supported: regex triggers, the long form syntax, `imports`, shell/script.
- macOS Text Replacements structure is assumed from a forum report (P7-5).
- Text Blaze: blocked until a sample export exists (P7-6).
- TextExpander, aText, PhraseExpress: no adapter; use CSV.
- Rich text and images are not imported.
- Restore should be done with the agent stopped (CLI) or paused (app); restore while the agent runs is not validated (P7-2).

## Tests (automated, by target)

| Target | Relevant tests |
|---|---|
| `KeyloomMigrationTests` (20) | CSV quoting, BOM, columns, malformed input, limits, TSV and UTF-16, round trip; Espanso basics, lists, cursor, variables, unsupported keys, forms; YAML subset rejections and chomping; strftime; macOS plist; archive detection; Text Blaze refusal; oversized data |
| `KeyloomStorageTests` | backup/validate/restore, corrupt or foreign backups rejected, selective export without sensitive variables, owner-only files |
| `Scripts/test-cli.sh` (160 checks in total) | import formats, dry run, export options, backup/restore (non-interactive) |

The migration tests were first run in an isolated package. On 2026-12-06 all 20 also passed in the main package (Agent J's `Scripts/test.sh` run on the working tree); Phase 10 repeats this on the release candidate.

## Deferred validation

P7-1 … P7-11.
