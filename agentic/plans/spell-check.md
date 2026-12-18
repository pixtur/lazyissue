# Spell checking in text boxes

Misspelled words in the text boxes (comment, description editor, new issue title and
description, rename) get a red curly underline. Offline only: the OS spell checker or
Hunspell dictionaries already on the machine. Nothing is sent anywhere, no dictionary
ships with lazyissue.

## Decisions

- **Checkers.** Windows: the built-in Spell Checking API (`ISpellCheckerFactory` /
  `ISpellChecker`, offline, the languages installed in Windows), through the `windows`
  crate (MIT OR Apache-2.0; same 0.101 family as the `windows-sys` already in the lock
  file). Elsewhere, and on Windows for a language the OS lacks: Hunspell `.aff`/`.dic`
  files read by `spellbook` (pure Rust, MPL-2.0: file-level copyleft, fine as a
  dependency of an MIT program; used unmodified). macOS `NSSpellChecker`: later.
- **Dictionaries are found, not bundled.** Search folders: `/usr/share/hunspell`,
  `/usr/share/myspell`, `/usr/share/myspell/dicts`, `/usr/local/share/hunspell`,
  `/Library/Spelling`, `~/Library/Spelling`, the user data dir's `hunspell` folder
  (`~/.local/share/hunspell`, `%APPDATA%\hunspell`), plus folders from the config.
- **COM in its own thread.** The Windows checker lives in a thread of its own (COM
  initialized there, multithreaded); a check is a request and a reply over channels.
  The main thread never touches COM apartments (no clash with anything else in the
  process). A word costs one round trip, and only uncached words are asked.
- **Pure core.** `src/spell.rs` holds the word splitting (which words are prose), the
  `Checker` trait, the cache, detection and the `Choice` cycle; tested with fake checkers
  and two made-up language sets. The OS checkers are thin. `src/app/spelling.rs` holds
  the per-box state (`SpellBox`, `spell_active`, `spell_cycle`).
- **What is skipped.** Code (`` `inline` `` and fenced blocks), URLs and `www.`, issue
  references (`#123`, `PROJ-123`), `@mentions`, words with digits, `_`, inner capitals
  (`GitHub`, `iPhone`), all-caps words (acronyms), single letters, file names and paths
  (a `.`/`/`/`\` inside the token), the target of a markdown link `[text](url)`, HTML
  comments and tags. Hyphenated words are checked part by part. The word the cursor is
  at the end of is not flagged while it is being typed.
- **Only what is on screen is checked.** Splitting the text is linear and cheap (the
  renderer wraps the whole text every frame anyway); only the words in the visible rows
  are looked up. Results are cached per word (lower-level than per text version: a word
  stays right or wrong between edits), the cache is bounded.
- **Language list.** The system's preferred languages in order, at most 4, each only if
  a dictionary checks it. Windows: `GlobalizationPreferences.Languages` (the list in
  Settings → Language; works unpackaged — `GetUserPreferredUILanguages` only returns
  display languages and missed German on a test machine), else the user locale. Linux
  and macOS: `LANGUAGE` (colon-separated), then `LC_ALL` / `LC_MESSAGES` / `LANG`
  (macOS's own list would need a process or Objective-C: later). Nothing usable:
  `en-US`. `[spell] languages` overrides the list (not capped; a language there without
  a dictionary is a startup warning). None found: spell checking off, with a warning.
  `enabled = false` switches it off without warnings. The former default "system
  language plus `en-US`" is gone: the list replaces it.
- **Variants.** A language without its own dictionary is checked by a variant, tried in
  this order: another variant on the user's list (`en-DE` → `en-GB` when that is listed
  too), the bare language, its main variant (`de-DE`), the US one, any. Picking the first
  one Windows lists gave `en-029` for `en-DE`. Two list entries that end up with the same
  dictionary count once (`en-DE`, `en-GB` → `en-GB`).
- **One language per text box.** Only the chosen language checks the text. A union ("right
  if any language knows it") misses typos that are real words in the other language
  (`die`, `also`, `Bad`).
- **Detection.** Count the errors per language over the checkable words (at most 400;
  results cached per language and word) and pick the fewest — only with at least
  `DETECT_MIN_WORDS` = 8 words and a clear lead (`DETECT_LEAD` = 2: at most half the
  errors of the runner-up; a tie is no lead). Otherwise undecided. Pure function
  `pick_language`, tested. Order for Auto: the typed text (once it decides), else the
  issue's title, description and loaded comments (detected when the box opens; again
  once comments arrive or dictionaries finish loading), else the first language of the
  list. A new issue has only the typed text (title and description).
- **Choice per issue.** `Ctrl+T` (and `F7`, Word's spelling key; neither is taken in text
  boxes nor bound by Windows Terminal) cycles Auto → each language in list order → Off →
  Auto. A manual choice is saved per issue in `<cache>/<project>-spell.json` (issue id →
  tag or `off`), written atomically, merged with the file on disk before writing, never
  sent to the tracker; Auto removes the entry. A new issue's choice lives only as long as
  its box. No "language may vary between issues" setting: someone who writes one language
  gets it detected anyway.
- **Display.** In the box's bottom border, in front of the key hints:
  `de (detected) · ctrl-t`, `en (auto) · ctrl-t` (undecided: the list's first),
  `en · ctrl-t` (picked), `spelling off · ctrl-t`. Short names (`de`), the full tag where
  two languages of the list share one (`en-GB`, `en-US`). The comment box drops
  "enter newline" from its hints to make room.
- **Config is personal.** `[spell]` is read from both files like any other section, but
  it describes a person's languages, so the README puts it in `.lazyissue.local.toml`.
- **Undercurl.** ratatui has no curly underline modifier. A misspelled word is drawn
  `UNDERLINED` with a marker underline color (red). The terminal's writer is wrapped:
  after an SGR sequence that sets exactly that underline color it adds `ESC[4:3m`
  (undercurl), which modern terminals (Windows Terminal, kitty, WezTerm, foot, iTerm2,
  VTE, Alacritty) draw curly. `underline = "straight"` turns this off for terminals that
  misread `4:3`: then it is a plain red underline (`underline_color`, SGR 58).
  The marker color differs from the link ids carried in underline colors (those are
  small numbers, never underlined).
- **No suggestions yet.** Only marking. Replacing a word with a suggestion is a later step.

## Stages

- [x] Plan
- [x] `src/spell.rs`: word splitting, skip rules, `Checker` trait, cache, tests with a fake checker
- [x] Hunspell checker (`spellbook`), dictionary search, test with a made-up dictionary
- [x] Windows checker (`ISpellChecker` in its own thread); `#[ignore]`d live test
  `win_live` (local only, no network)
- [x] Config `[spell]`: `enabled`, `languages`, `dictionaries`, `underline`; startup warnings
- [x] Rendering: comment box, rename, new issue, description editor; undercurl writer
- [x] README, CHANGELOG
- [x] Language list from the system, detection per text box, `Ctrl+T` / `F7` per issue
  (saved in the cache folder), label in the box border
- [ ] macOS `NSSpellChecker`
- [x] Personal word list: `Alt+A` adds the word at the cursor to `<config folder>/lazyissue/words.txt`
  (a plain file, one word per line, right in every language)
- [ ] Suggestions for the word under the cursor

## Open questions

- Decided: the personal word list is a file in the config folder (next to `jira-hosts`),
  not the cache folder (words are kept, not recomputed) and not the config file
  (appended to by the app, edited by hand). A shared project list was left out.
- The curly underline has only been checked by unit tests of the writer, not yet by eye
  in each terminal listed in the README.
