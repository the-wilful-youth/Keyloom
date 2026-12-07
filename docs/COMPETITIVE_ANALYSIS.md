# Competitive analysis

Status: research snapshot, 2026-12-07, against Keyloom 1.0.0-beta.1 (build 15). Companion: [FEATURE_GAP_MATRIX.md](FEATURE_GAP_MATRIX.md).

## Method and evidence rules

- **Keyloom** facts come from this repository: README, `docs/user-guide/*`, `docs/development/architecture.md`, and code in `Sources/KeyloomTemplates`, `Sources/KeyloomMigration`, `Sources/KeyloomSync` and `Sources/KeyloomCore`.
- **Competitor** facts come from official pages that were actually fetched (listed under [Sources](#sources)). Where a page could not be fetched (textexpander.com returned HTTP 403), the claim rests on search-result snippets and is marked *(unverified)*. Nothing here was tested hands-on.
- Prices change often. Treat every price as "as published on the fetched page", not as current.
- No independent resource benchmarks of competitors were found or run. Keyloom's numbers are its own ([benchmarks](development/benchmarks.md)), from one Mac. So **no comparative performance claim is made** beyond architecture (native vs browser/Electron, which is a hypothesis, not a measurement).

## Keyloom in one paragraph (verified in code)

Native Swift, macOS 14+, Apache-2.0, no third-party dependencies. A separate background agent with a listen-only event tap matches shortcuts (`Trigger.immediate` / `.delimiter` in `KeystrokeEngine`/`Snippet.swift`), keeps ≤ 66 typed characters in memory, and inserts by synthetic CGEvent keystrokes only (no clipboard or AX insertion). The agent has no networking code; the only network use is the app's manual, signed update check (`KeyloomUpdate`, `UpdateChecker`). Templates are a closed set of pure functions (date/time with offsets and time zones, clipboard, cursor, variables, counters, nested snippets, case/trim, uuid, random, conditionals, Decimal calculations, `each` loops) plus nine form field kinds with conditional visibility and validation. Import: Keyloom JSON, CSV/TSV, Espanso YAML (subset), macOS Text Replacements; Text Blaze refused. Optional sync: AES-GCM encrypted files through a user-chosen folder, no server. Global app exclusions, Secure Input respected, pause, CLI. **Not present:** search-and-insert panel, global hotkeys, app-specific snippets (only exclusions), rich text/images, case propagation, regex triggers, favourites/recents, version history, undo-expansion, teams.

## Competitor profiles

### Text Blaze
- **Model / price:** Free (limited), Pro $2.99/mo yearly, Business $6.99/user/mo yearly, Enterprise custom ([plans](https://blaze.today/plans/)). Closed source.
- **Platform:** Chrome extension (primary) plus Mac and Windows desktop apps ([home](https://blaze.today/)).
- **Data:** Cloud. Runs on Google Cloud Platform; accounts use Google authentication; sharing requires a Text Blaze account ([Mac FAQ](https://blaze.today/mac/faq/)).
- **Dynamic content:** forms (`formtext`, `formmenu`, `formparagraph`, `formdate`, `formtoggle`), `if`, `repeat`, `time`, `clipboard`, `cursor`, `import` (nested), plus web automation (`site`, `key`, `click`, `run`, `button`) ([commands](https://blaze.today/commands/)); formulas, Data Blaze tables, AI Blaze, integrations ([home](https://blaze.today/)).
- **Sharing:** shared folders with live updates; the main business pitch.
- **Notable complaints:** offline behaviour of the desktop app unclear (staff: "not working offline for the desktop app", later contradicted), high memory compared by staff to Discord/Slack (Windows report), background power use on macOS, double triggering in Chrome when both app and extension run ([Mac FAQ](https://blaze.today/mac/faq/); forum threads *(unverified, search snippets only)*: community.blaze.today/t/using-tb-without-internet-access/31579, /t/high-memory-usage/38211, /t/power-consumption-on-macos/51821).
- **Export format:** not documented, which is why Keyloom refuses Text Blaze import ([migration](user-guide/migration.md)).

### Espanso
- **Model / price:** free, open source, GPL-3.0, Rust, ~14.9k stars ([GitHub](https://github.com/espanso/espanso)).
- **Platform:** Windows, macOS, Linux. Search bar not on Linux ([docs](https://espanso.org/docs/)).
- **Data:** local YAML files (`config/`, `match/`). Sync is "bring your own" (files).
- **Triggers:** strings, `word`/`left_word`/`right_word`, multiple `triggers`, regex, `propagate_case`, `uppercase_style` ([basics](https://espanso.org/docs/matches/basics/)).
- **Dynamic content:** date (offset, locale, timezone), choice, random, clipboard, echo, **shell**, **script** (any language), form; nested `match` variables; `$|$` cursor ([extensions](https://espanso.org/docs/matches/extensions/)).
- **Other:** per-app configs (`filter_title`, etc.), search bar (Option+Space), Hub package manager, backspace-undo of an expansion, toggle key, images and markdown/html rich text ([docs](https://espanso.org/docs/), [basics](https://espanso.org/docs/matches/basics/)).
- **Notable complaints:** YAML editing is the UI (a barrier for non-technical users; inferred from the config model, not from a cited complaint); intermittent replacement, macOS removing Input Monitoring, images not working on macOS (GitHub issues #1958, #2031, #1942 *(titles from search results; not opened)*); Secure Input getting stuck ([Espanso secure-input doc](https://espanso.org/docs/troubleshooting/secure-input) *(search snippet)*).

### TextExpander *(official site returned 403: all items unverified unless noted)*
- **Model / price:** subscription since 2016 (TidBITS coverage, search snippet). Plans include a free tier and per-user paid plans; aggregator figures conflict ($3.33–$6/user/mo).
- **Platform:** Mac, Windows, Chrome extension, iOS.
- **Data:** cloud account; reported that snippets disappear when logged out or the subscription lapses (TidBITS / forum snippets).
- **Dynamic content:** fill-ins (single line, multi-line, optional section, popup menu, date picker), date math, scripts (AppleScript/shell/JS historically).
- **AI:** Snippet Recommendations in the Chrome extension (FAQ says it runs locally on Gemini Nano), AI Snippet Creation that sends prompts to third-party providers, an MCP server.
- **Notable complaints:** subscription model and lock-in (TidBITS 2017, Macworld review "priced too high"); Secure Input stops expansion (vendor's own troubleshooting article).

### Raycast Snippets
- **Model / price:** snippets free; Pro $10/mo or $96/yr adds Cloud Sync and AI ([pricing](https://www.raycast.com/pricing)). Closed source.
- **Platform:** macOS (a Windows manual exists).
- **Triggers:** keywords; Immediately / After delimiter (keep) / After delimiter (discard); "Expand within words"; injection delay ([manual](https://manual.raycast.com/snippets)).
- **Dynamic content:** `{clipboard offset=N}` (with clipboard history), `{date}`/`{time}`/`{datetime}`/`{day}` with offset, format, locale; `{uuid}`; `{cursor}`; `{snippet}` (one level only); `{argument}` (up to 3, with options/defaults); `{calculator}`; chainable modifiers `uppercase|lowercase|trim|percent-encode|json-stringify` ([placeholders](https://manual.raycast.com/dynamic-placeholders)).
- **Search/insert:** search by name/keyword/content, tags, pin, paste or copy ([manual](https://manual.raycast.com/snippets)).
- **Import:** JSON, TextExpander, aText, Espanso, PhraseExpress, macOS Text Replacements, Alfred. Export command.
- **Exclusions:** disabled apps; 1Password and Keychain Access excluded by default.
- **Notable complaints:** expansion conflicts in specific apps (Cursor/VS Code, Gong) *(forum threads, search snippets)*. Snippets ride inside a large launcher app.

### Alfred (Powerpack snippets)
- **Model / price:** Powerpack £40 single (v6 licence) or £70 Mega Supporter with lifetime upgrades ([Powerpack](https://www.alfredapp.com/powerpack/)). Closed source, macOS only.
- **Features:** collections with collection-wide prefix/suffix, rich or plain text, `{date}`/`{time}`/`{datetime}`/`{clipboard}` and date arithmetic, auto-expansion off by default, app exclusions, key-event timing, Snippets Viewer and `snip` keyword search, collection export, preferences syncing ([snippets](https://www.alfredapp.com/help/features/snippets/)).

### Typinator
- **Model / price:** Basic (one-time, current macOS major version, private use), Advanced (annual subscription, Mac/Windows/iOS), Business (annual, per user) ([product](https://www.ergonis.com/products/typinator/)). Prices not on the fetched page.
- **Data:** "stores snippets locally on your device"; optional sync via folder, iCloud, Dropbox, OneDrive, NAS, WebDAV ([product](https://www.ergonis.com/products/typinator/)).
- **Features:** text, images, dates, AI prompts, formulas, fill-ins (inputs, dropdowns), typo correction, shareable sets, import from aText and TextExpander ([product](https://www.ergonis.com/products/typinator/)); ICU regex abbreviations, built-in functions, external scripts with variables as environment variables, Quick Search (⌃⌘S) *(Typinator help pages; search snippets)*.

### aText
- **Model / price:** Personal One Year $4.99 (expires, no auto-charge), Personal Lifetime $29.99, Business, Floating ([buy](https://www.trankynam.com/atext/buy.html), page © 2024).
- **Platform:** macOS 10.12–15 and Windows ([aText](https://www.trankynam.com/atext/)). Note: listed macOS support stops at 15.
- **Features:** rich text, images, attachments, auto-capitalisation/double-capitals fix, date/time, editable fields, keystrokes, scripting, mouse scripts, sync through OneDrive/Dropbox/Google Drive/iCloud/network folder, built-in misspelling and emoji sets.

### Rocket Typist
- **Model / price:** free tier; Pro one-time $19.99 macOS / $9.99 iOS; also in Setapp ([App Store](https://apps.apple.com/us/app/rocket-typist/id6463636684)).
- **Platform:** macOS 15.6+, iOS 18.6+ (with keyboard).
- **Features:** folders, search, macros (names, dates, clipboard), formatted text, images, JavaScript code snippets, AI "Smart Snippets" via Apple Intelligence or OpenAI-compatible services (user's own key), iCloud sync, shared folders. Privacy label: no data collected (developer-provided).
- **Notable complaints:** Pro login and sync problems, especially via Setapp (App Store reviews, as summarised on the listing).

### Keyboard Maestro (text-expansion parts)
- **Model / price:** one-time US$36, upgrades US$25, macOS 10.13+ ([site](https://www.keyboardmaestro.com/main/)). Closed source.
- **Typed String trigger:** ignore case and diacriticals, case propagation (ALL CAPS / First Cap), optional simulated deletes, regex triggers, `%TriggerValue%` ([wiki](https://wiki.keyboardmaestro.com/trigger/Typed_String)). Macro groups can be app-scoped *(general KM knowledge; not on the fetched page)*.
- **Insert Text** with text tokens (ICU date tokens etc.), "Prompt for Snippet", clipboard history ([site](https://www.keyboardmaestro.com/main/)). Full automation: shell, AppleScript, JavaScript.
- **Trade-off:** a general automation tool; text expansion is one feature among hundreds, with a steep learning curve for non-technical users.

## Positioning map

Two axes that matter to Keyloom's audience: **where data lives** (local ↔ cloud account) and **how hard the tool is for a non-technical user** (simple GUI ↔ config files / automation).

```
                       Simple GUI
                           │
     Rocket Typist ●       │        ● Text Blaze
          aText ●          │        ● TextExpander
   ★ Keyloom               │
       Typinator ●         │   ● Raycast (Pro sync)
 Local ────────────────────┼──────────────────── Cloud account
  Alfred ●                 │
                           │
 Espanso ●                 │
 Keyboard Maestro ●        │
                           │
                    Config / automation
```

Placement is a judgement from the fetched feature descriptions, not a measurement. Keyloom's nearest neighbours are **Typinator, aText and Rocket Typist** (local, GUI, Mac-native) and **Espanso** (free, open source, local). Among those, Keyloom is the only one that is simultaneously free, open source, macOS-native and GUI-first.

## Where Keyloom is already stronger (with evidence)

| Claim | Keyloom evidence | Competitor evidence |
|---|---|---|
| **Free with no feature tiers, no account** | Apache-2.0, no account, no server (README) | Text Blaze limits forms on Free; Raycast sync/AI in Pro; TextExpander subscription; Typinator/aText/Rocket Typist/Alfred/KM paid |
| **Open source and native GUI** | Swift, SwiftUI app, no third-party deps (`Package.swift`) | Only Espanso is open source, and its UI is YAML files plus a search bar |
| **No network in the expansion path** | Agent target has no networking code; only the app's manual update check uses `URLSession` (grep of `Sources`) | Text Blaze runs on GCP with Google auth; TextExpander and Raycast sync are cloud services; Rocket Typist/TextExpander AI can call third-party providers |
| **Sync without a vendor, end-to-end encrypted** | AES-GCM via a folder you choose, recovery code, key rotation, device removal ([sync](user-guide/sync.md), `KeyloomSync`) | Typinator/aText/Espanso: folder sync, no Keyloom-style E2E encryption claimed on fetched pages; Raycast/TextExpander/Text Blaze: vendor cloud |
| **Safe-by-construction templates** | Closed set of pure functions, no shell/script/file/network, 250 ms and 10,000-expression limits ([templates](user-guide/templates.md)) | Espanso `shell`/`script`, Typinator scripts, aText scripting, KM shell/AppleScript, Text Blaze `run`/web automation |
| **Expressive forms without code** | 9 field kinds, `if=`/`requiredif=`, validation, Decimal maths, `each` (`TemplateFields.swift`) | TextExpander: no link between popup and optional section *(community thread)*; Raycast: max 3 arguments |
| **Safe import** | All-or-nothing, never executes imported content, flags clipboard/counter templates (S-14) ([migration](user-guide/migration.md)) | Not documented for others |
| **Measured footprint** | Agent 4.9–7.4 MB, 0 % idle CPU, p95 8.76 ms over 1,000 expansions (one M1) | No comparable published measurements found; Text Blaze staff compare its memory to Discord/Slack *(snippet)* |

Not claimed: speed or memory superiority over any specific competitor (no head-to-head data), broader app compatibility (Keyloom has tested TextEdit only).

## Recurring complaints Keyloom can avoid

| Complaint (source) | Keyloom stance today | Keep doing / risk |
|---|---|---|
| Subscription and lock-in; snippets vanish when logged out (TextExpander, TidBITS) | Free, local SQLite, export to JSON/CSV | Add export to Espanso/macOS formats so leaving is also easy |
| Needs internet / unclear offline behaviour (Text Blaze forum) | Fully offline | Never make any feature require network |
| Memory / power use of always-running helper (Text Blaze forum) | Native agent, measured 0 % idle CPU | Keep the 30-minute idle run in the backlog; protect the budget in CI benchmarks |
| Double triggering when two expanders run (Text Blaze FAQ; Raycast troubleshooting lists competing expanders) | Not addressed | Detect other known expanders running and warn once (cheap, local) |
| Expansion silently stops: Secure Input stuck, permission removed by macOS (Espanso #2031, Espanso/TextExpander docs) | Respects Secure Input silently; menu bar does **not** show Secure Input state (usage.md) | Show "Secure Input on (App X)" in the menu bar status; this is a real gap |
| Config-file UI excludes non-technical users (Espanso model) | GUI editor, Insert menu, preview, examples gallery | Keep GUI parity for every feature |
| Login/sync account problems (Rocket Typist reviews) | No accounts | — |
| Apps that eat or reformat synthetic keys (Raycast/Cursor, Gong threads) | Same keystroke-injection risk; compatibility table mostly untested | Run the compatibility matrix before 1.0; consider per-app insertion delay |

## Sources

Fetched directly:
- https://espanso.org/docs/ · https://espanso.org/docs/matches/basics/ · https://espanso.org/docs/matches/extensions/ · https://github.com/espanso/espanso
- https://blaze.today/ · https://blaze.today/plans/ · https://blaze.today/mac/faq/ · https://blaze.today/commands/
- https://manual.raycast.com/snippets · https://manual.raycast.com/dynamic-placeholders · https://www.raycast.com/pricing
- https://www.alfredapp.com/help/features/snippets/ · https://www.alfredapp.com/powerpack/
- https://www.ergonis.com/products/typinator/
- https://www.trankynam.com/atext/ · https://www.trankynam.com/atext/buy.html
- https://apps.apple.com/us/app/rocket-typist/id6463636684
- https://wiki.keyboardmaestro.com/trigger/Typed_String · https://www.keyboardmaestro.com/main/

Search-result snippets only (pages not opened; treat as unverified):
- TextExpander: textexpander.com/learn/textexpander-ai-feature-overview-and-faqs, textexpander.com/learn/using/snippets/snippet-fill-ins, community.textexpander.com/t/textexpander-in-2025-features-we-shipped-what-your-stats-tell-us/516, community.textexpander.com/t/auto-select-optional-section-based-on-date-fill-in/571
- TextExpander subscription history: tidbits.com/2017/04/05/textexpander-by-subscription-one-year-later/, macworld.com/article/227761/textexpander-6-review-a-snippets-subscription-service-thats-priced-too-high.html
- Text Blaze forum: community.blaze.today/t/using-tb-without-internet-access/31579, /t/high-memory-usage/38211, /t/power-consumption-on-macos/51821
- Espanso: espanso.org/docs/troubleshooting/secure-input, github.com/espanso/espanso/issues (#1958, #2031, #1942)
- Typinator help: help.typinator.ergonis.com (regular expressions, advanced markers, built-in functions, Quick Search articles)
- Raycast: manual.raycast.com/troubleshooting.md, forum.cursor.com/t/cursor-interfering-with-raycast-snippet-expansion/33460
