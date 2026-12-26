# Importing and exporting

`keyloom import [--format auto|keyloom|csv|tsv|espanso|macos|textblaze] [--dry-run] [--skip-invalid] FILE`

The importer reads files and nothing else. Imported content is never executed or evaluated, and nothing is fetched from the network. Each adapter (`Sources/KeyloomMigration`) turns the file into an **import plan**: a list of snippets, a list of folders and a list of warnings. The store then imports the plan **all or nothing** (`SnippetStore.importSnippets`). `--dry-run` runs the same checks and changes nothing.

## Formats

| `--format` | Source | Status |
|---|---|---|
| `keyloom` | Keyloom JSON archive (`keyloom export`) | Supported |
| `csv`, `tsv` | Spreadsheets, hand-written lists | Supported |
| `espanso` | Espanso match files (`match/*.yml`) | Supported for the documented basics, see below |
| `macos` | macOS Text Replacements dragged out of System Settings | Supported. **Verified** against a real XML export (macOS 27.3); binary plists untested with a real export |
| `textblaze` | Text Blaze JSON export (version 7) | Supported since 1.2.1 for plain text, see below. **Verified** against a real version 7 export |

`auto` (the default) detects the format from the extension (`.json`, `.csv`, `.tsv`/`.tab`, `.yml`/`.yaml`, `.plist`), then from the content (binary or XML plist, `{`, `matches:`). A JSON file with a top-level `folders` array and no `"format": "keyloom"` is read as a Text Blaze export. If neither works, it fails and asks for `--format`.

## Limits (all formats)

- Files over 50 MB (`SnippetArchive.maxBytes`) are refused before they are read.
- At most 100,000 records.
- CSV/TSV: at most 200,000 characters per field and 256 columns.
- YAML: at most 100,000 characters per line, nesting depth 32 and 2,000,000 values.
- Property lists and JSON: nesting is bounded by the system parsers, which reject deep nesting with an error (checked up to 100,000 levels; Phase 10, `hugeAndDegenerateImportsAreBounded`).
- Content limits count UTF-16 units as well as characters, so one character carrying thousands of combining marks is rejected, not imported.
- Every snippet must also pass the normal snippet rules: content ≤ 20,000 characters, name ≤ 200, and so on.

## Warnings and the rejection policy

| Situation | Result |
|---|---|
| Malformed file (bad quoting, unsupported YAML, not a plist, over a limit) | Error. Nothing is imported (exit 4) |
| A record fails `SnippetRules` (empty or whitespace shortcut, content too long, …) or its template doesn't compile | Record **skipped**, with a warning that names the line or record and quotes the original source. The import then **fails as a whole** (exit 4) unless `--skip-invalid` is given |
| A folder name that isn't usable | Snippet imported unfiled, with a warning |
| A feature with no exact Keyloom equivalent (Espanso variables, `propagate_case`, …) | Imported as **plain text, unchanged**, or with the option ignored. A warning says so and keeps the original source |
| Shortcut conflicts inside the file | Warning. The store's all-or-nothing check then rejects the import (exit 4) together with conflicts against existing snippets |

Warnings go to standard error as `warning: line L, record R: message`. For skipped records, the original text follows, indented with `|`.

Templates that read the clipboard, change counters or insert other snippets are listed as `note:` lines in every import and dry run. A shared file can't then quietly add a `{clipboard}` snippet (security finding S-14).

## CSV and TSV

- RFC 4180 rules: fields are separated by `,` (TSV: tab). A quoted field may contain the separator, line breaks and `""` for a quote.
  - The parser is strict: a quote inside an unquoted field, or text after a closing quote, is an error, never a guess.
  - CRLF inside quoted fields becomes LF.
  - TSV uses the same rules with a tab, so a TSV field may also be quoted.
- Encoding: UTF-8 with or without a BOM, or UTF-16 with a BOM (Excel's "Unicode Text").
- The first row is a header. Column names are case-insensitive. Unknown columns are ignored with one warning.

| Column | Required | Mapping |
|---|---|---|
| `shortcut` | yes | Used exactly as written (not trimmed) |
| `content` | yes | Used exactly as written |
| `name` | no | Empty: the shortcut |
| `folder` | no | Empty: unfiled. Created if missing |
| `description` | no | |
| `trigger` | no | `immediate` (default) or `delimiter` |
| `template` | no | `true/false`, `yes/no`, `1/0`. Default: plain text |
| `enabled` | no | Same values. Default: enabled |

`keyloom export --format csv [FILE]` writes these eight columns with CRLF line ends and quotes fields only where needed, so the export imports back unchanged.

> **Warning: spreadsheet formulas.** A CSV export is **exact**: values are written unchanged, so the file imports back without loss. Spreadsheet apps (Excel, Numbers, LibreOffice, Google Sheets) may treat a cell that starts with `=`, `+`, `-`, `@`, a tab or a carriage return as a **formula** and run it when the file is opened. Don't open a CSV from an untrusted source in a spreadsheet, and be careful with snippets whose content starts with those characters. `keyloom export --help` says the same.
>
> Decision on security review D-MG-3: no formula neutralisation, because it would change the data and break the round trip.

## Espanso

Source: <https://espanso.org/docs/matches/basics/>, <https://espanso.org/docs/matches/extensions/>.

### YAML subset

Supported:
- block mappings and lists, including lists at the same indentation as their key;
- plain, `'single'` and `"double"` quoted scalars, with the usual escapes;
- `|`, `|-`, `|+`, `>`, `>-` and `>+` block scalars;
- one-line flow lists (`[a, "b"]`);
- `#` comments;
- one leading `---`.

Refused with the line number:
- anchors, aliases and tags;
- flow mappings (`{…}`);
- multi-line plain or quoted scalars;
- several documents;
- tabs in indentation;
- indentation indicators (`|2`).

### Match mapping

| Espanso | Keyloom |
|---|---|
| `trigger: X` | One snippet with shortcut X |
| `triggers: [X, Y]` | One snippet per trigger, same content. Named `label (X)` when there is a label |
| `replace` | Content |
| `label` | Name (default: the trigger) |
| `word: true` | Delimiter trigger. Default: immediate |
| `left_word` / `right_word` | Delimiter trigger, with an "approximated" warning |
| `$\|$` (once) | `{cursor}` (the snippet becomes a template). More than once: plain text plus a warning |
| `markdown` / `html` | The source text, imported as plain text, with a warning |
| `form` (shorthand) + `form_fields` | Phase 5 fields where faithful (see **Forms** below). Otherwise the record is skipped with a warning |
| `regex`, `image_path` | Record skipped with a warning |
| `propagate_case`, `uppercase_style`, `force_mode`, `search_terms`, `paragraph`, other keys | Ignored, with a warning per key |
| top-level `imports` | **Not followed** (warning). Import each file yourself |
| `global_vars` | Used to resolve `{{name}}` in the same file |

### Forms

Source: <https://espanso.org/docs/matches/forms/>. Only the shorthand `form:` syntax is converted. Its text is both the layout and the output, and each `[[name]]` is a field.

- The first use of a name becomes the field definition. Later uses become `{value:name}`.
- Literal text is escaped.

| Espanso field | Keyloom |
|---|---|
| no `form_fields` entry / `type: text` | `{field:name}`. `default` → positional default |
| `multiline: true` | `{textarea:name\|default}` |
| `type: choice`, `values` (list, or multiline string trimmed and with empty lines removed) | `{select:name\|A\|B…}`. `default` → `default=A` (must be one of the values) |
| `type: list` (no `separator`, or `", "`) | `{multiselect:name\|A\|B…}`. Keyloom joins selections with `", "`, Espanso's default separator |

The record is **skipped** with a warning when any of these applies:
- an invalid field name;
- a field key other than `type`, `multiline`, `default`, `values`, `trim_string_values` or `separator`;
- another separator;
- `trim_string_values: false`;
- 0 or more than 100 options;
- an option or default that would read as a Keyloom attribute (`required`, `word=…`);
- `{{…}}` or `$|$` inside the form;
- `form_fields` without `form`.

A `form:` without `[[…]]` is plain text.

The longer syntax (`vars:` with `type: form` and `{{form1.field}}`) is still imported as plain text with a warning.

### Variables

A match becomes a template only if **every** `{{name}}` maps exactly. Literal text is escaped (`\{`, `\}`, `\\`, and `\|` in arguments), so imported text can never turn into an active Keyloom function. Otherwise, the original `replace` text is imported as **plain text, unchanged**: `{{…}}` is then typed literally. A warning explains why and quotes the YAML.

| Espanso variable | Keyloom |
|---|---|
| `echo` (`echo:`) | The literal text |
| `random` (`choices:`, 1–100) | `{random:a\|b\|…}` |
| `clipboard` | `{clipboard}`. If the clipboard has no text, Keyloom types nothing (the expansion fails). Espanso's behaviour in that case wasn't checked |
| `date` with `format`, optional `offset` (seconds) and `tz` | `{date:ICU\|OFFSET\|TZ}`. The offset becomes whole hours or minutes (`h`, `m`), never calendar days, so it stays exact across daylight-saving changes. Not a whole number of minutes: plain text |
| `date` with `locale`, or a format directive outside the table below | Plain text plus a warning |
| `shell`, `script`, `choice`, `form`, `match`, anything else, `{{form.field}}`, undefined names, params that refer to other variables | Plain text plus a warning. **Never executed** |

strftime directives with an exact ICU equivalent:

| strftime | ICU |
|---|---|
| `%Y` | `yyyy` |
| `%y` | `yy` |
| `%m` / `%-m` | `MM` / `M` |
| `%d` / `%-d` | `dd` / `d` |
| `%H` / `%-H` | `HH` / `H` |
| `%I` / `%-I` | `hh` / `h` |
| `%M` / `%-M` | `mm` / `m` |
| `%S` / `%-S` | `ss` / `s` |
| `%p` | `a` |
| `%A` / `%a` | `EEEE` / `EEE` |
| `%B` / `%b` / `%h` | `MMMM` / `MMM` / `MMM` |
| `%j` | `DDD` |
| `%F` | `yyyy-MM-dd` |
| `%T` | `HH:mm:ss` |
| `%R` | `HH:mm` |
| `%D` | `MM/dd/yy` |
| `%z` | `xx` |
| `%%` | `%` |

Literal text is quoted for ICU. Anything else (for example `%e` or `%Z`) falls back to plain text.

## macOS Text Replacements

**Status: verified** (Phase 10). Source: the maintainer's export of one dummy entry from macOS 27.3, file name "property list.plist", 314 bytes, an XML property list. Its exact bytes are the regression fixture in `Tests/KeyloomMigrationTests/ImporterTests.swift` (`macOSRealExportImportsExactly`) and in `Scripts/test-cli.sh`.

Export steps: System Settings → Keyboard → Text Replacements… → select the entries → drag them to the Finder. macOS writes "property list.plist" (older versions: "Text Substitutions.plist"). Apple's guide mentions the file but not its structure: <https://support.apple.com/guide/mac-help/mchl2a7bd795/mac>. Then `keyloom import --dry-run "property list.plist"`, and without `--dry-run` once the summary looks right.

Structure (as exported): a property list whose root is an array of dictionaries with string keys `phrase` and `shortcut`. The binary form (`bplist00`) goes through the same parser, since a Finder export might produce either; only the XML form has been checked against a real export.

Mapping:
- `shortcut` → shortcut and name; `phrase` → content, byte for byte.
- The trigger is **delimiter**, because macOS replaces at a word boundary.
- Always plain text: braces in a phrase (`{clipboard}`, `{{x}}`) are typed literally, never interpreted as a template.
- Line breaks are kept as they are, including CRLF (`\r\n`): nothing is normalized.
- Unicode (emoji, combining marks, right-to-left text, direction marks) is preserved exactly.

Limitations:
- Shortcuts containing whitespace (macOS allows them) are rejected by Keyloom's snippet rules: the entry is skipped with a warning that quotes it, and the import fails unless `--skip-invalid` is given.
- Duplicate shortcuts within the file are reported as `conflict:` warnings and neither entry is altered or merged. The store's all-or-nothing check then refuses the whole import, **even with `--skip-invalid`** (that flag only skips invalid records, not conflicts). Remove one entry, or rename it, and import again.
- Entries without both strings, or with non-string values, are skipped with a warning. A root that isn't an array, or a file that isn't a property list, is an error and nothing is imported.

## Text Blaze

Export your snippets as JSON from the Text Blaze dashboard, then import the file (`keyloom import FILE` or **Import Snippets…**; the format is detected automatically). The adapter (`Sources/KeyloomMigration/TextBlaze.swift`) was built against a real version 7 export, `{ "version": 7, "folders": [{ "name", "snippets": [{ "name", "shortcut", "type", "text", "html" }] }] }`. Checked in the running 1.2.1 preview app: a real export imported 17 snippets in 1 folder, with 4 HTML-stripped warnings.

| Text Blaze | Keyloom |
|---|---|
| Folder `name` | Folder of the same name (empty names: no folder) |
| Snippet `shortcut` | Shortcut, with an **immediate** trigger |
| Snippet `name` | Name; an empty name falls back to the shortcut |
| Snippet `text` | Content, as **plain text**, unchanged |
| `type: html` / `html` | The formatting is dropped and the plain `text` is kept; a warning names the shortcut |
| Missing `shortcut` or `text` | Skipped with a warning (the import fails unless `--skip-invalid`) |

Limitations:
- Text Blaze dynamic commands (`{formtext}`, `{if}`, `{time}`, calculations, …) are not converted. They are imported as literal text, so check those snippets and rewrite them with Keyloom's [template language](templates.md) where needed.
- Only the plain `text` of each snippet is read: rich formatting, images and HTML are never rendered or imported.
- Other Text Blaze export versions are untested.

## Not supported

- Rich text or images from any source.
- Espanso regex triggers, the long form syntax (`type: form` variables), shell and script extensions, and `imports`.
- Text Blaze dynamic commands and rich formatting (see above).
- TextExpander, aText and PhraseExpress have no adapter. Use CSV.

## Keyloom archives (v2): variables and counters

- `keyloom export [--format keyloom|csv] [FILE] [--snippets REF…] [--variables NAME…] [--counters]`. Put FILE before the lists, because a list runs until the next `--option`.
  - `--snippets` exports only the listed snippets (shortcut, id or id prefix), with their folders. Without it, every snippet and every empty folder is exported.
  - Variables are exported **only when named**, so sensitive ones never leave by accident.
  - `--counters` adds all counters.
  - CSV holds snippets only.
- `keyloom import … --include-variables --include-counters` opts in to an archive's variables (they replace same-named ones; each is listed before importing) and counters (a counter only ever moves up, so numbers never repeat). Without the flags, the import says how many it left out.

## Backup and restore

- `keyloom backup FILE [--include-sensitive]` is a consistent copy of the database (`sqlite3_backup`), created 0600. It refuses to overwrite FILE, and refuses a FILE directly in Keyloom's data folder (`~/Library/Application Support/Keyloom`) or the database's own folder: choose another folder. Don't keep backups in a subfolder of the data folder either: Delete All Local Data removes everything under it. Sensitive variables are removed from the copy unless `--include-sensitive` is given.
- `keyloom restore FILE [--yes]`:
  - validates the backup first (read-only, `quick_check`, known schema) and prints its counts;
  - asks for confirmation (`--yes` when not interactive);
  - keeps the current database as `keyloom.sqlite3.before-restore-<time>`;
  - then notifies the agent.
- Stop the agent first (`keyloom agent stop`). Restore refuses while a rollback journal is pending.

## Exports

- `keyloom export` writes JSON (default) or CSV. Without a file, it writes to standard output.
- The file is created owner-only (0600) from the first byte. It is written through `OwnerOnlyFile.write` (KeyloomStorage): a 0600 `O_EXCL|O_NOFOLLOW` temporary file in the same directory, then renamed into place (security finding S-07).

## Sync from the CLI

Sync itself is documented in [sync.md](sync.md); it is not part of the supported 1.0 scope. The CLI commands are summarised here.

- `keyloom sync setup FOLDER [--name N]` creates a new sync group with a sync password (asked twice on a terminal, or one line on standard input). In a folder that already has a group, it joins with the password instead.
- `keyloom sync join FOLDER [--name N]` joins with the group's sync password. The password is never a command-line argument, so it stays out of shell history.
- `keyloom sync now` runs `syncOnce` until nothing is left, at most 50 runs. It prints a summary and any issues, and exits 1 if there were issues.
- `keyloom sync conflicts` lists conflicts. `keyloom sync resolve ID keep-local|keep-remote|keep-both` resolves one.
- `keyloom sync devices` lists this Mac and its peers.
- `keyloom sync remove-device ID` ignores a device's changes; follow it with `keyloom sync change-password` so it can't read new ones.
- `keyloom sync change-password` sets a new password and key; `keyloom sync unlock` enters the new password on the other Macs.
- `keyloom sync disable [--forget-key]` turns sync off. Snippets are kept.

Storage:
- The folder path, the on/off state and the last run's outcome are kept in `sync.json` next to the database. It is written 0600 through `OwnerOnlyFile`.
- The device name is kept in the database (`setSyncDeviceName`).
- The keyring is kept in the Keychain (`KeychainKeyStore`).

**Test-only:** in debug builds, `KEYLOOM_SYNC_KEYSTORE=file:/path` keeps the keyring in a 0600 file instead of the Keychain. `Scripts/test-cli.sh` uses it so tests never touch the real Keychain. Release builds ignore the variable (`#if DEBUG`).
