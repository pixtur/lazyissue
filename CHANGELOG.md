# Changelog

All notable changes to lazyissue. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.3.0] - 2026-12-18

### Added

- **Spell checking:** misspelled words in comments, descriptions, new issues and renames
  get a red curly underline and are shaded orange (seen also where a terminal draws
  underlines without color). Offline: the spell checker built into Windows, elsewhere
  the Hunspell dictionaries already installed. Code, URLs, mentions, issue references
  and names with capitals inside are skipped. A box is checked in one language: lazyissue
  detects it (from the issue's text when a comment box opens, from your text once there
  are enough words) among your system's preferred languages that have a dictionary, and
  shows it in the box's border (`de (detected) · ctrl-t`). `Ctrl+T` or `F7` cycles
  detected → each language → off; the choice is kept per issue, locally. `Alt+A` adds
  the word at the cursor to a personal word list (`words.txt` in the config folder, right
  in every language). Languages,
  extra dictionary folders, a straight underline or off under `[spell]` in
  `.lazyissue.local.toml`; a configured language without a dictionary is reported at the
  start.
- **Undo and redo in text boxes:** `Ctrl+Z` undoes a typed word, a run of Backspace /
  Delete, a paste, a completion or the text back from your editor at a time;
  `Ctrl+Y` (or `Ctrl+Shift+Z`) redoes.
- **Issue references are links:** `#123` (GitHub) and `PROJ-123` (Jira, only with the
  project's own keys) in descriptions and comments are underlined like other links. A
  reference to a loaded issue is followed by its title, shaded and shortened, and a
  click selects it in the list; other references open in the browser. Links to issues
  of the project show the same way (`PROJ-123 title` instead of `#123: title`). A line
  starting with `#123` is no longer shown as a heading.
- **Copy link (`Ctrl+L`):** like `y`, copies the URL of the focused or selected issues
  (GitHub issue, Jira `/browse/PROJ-123`), one per line. Both keys now also put an HTML
  form on the clipboard, so apps that paste rich text show `PROJ-123 Title` as a link.
  Over OSC 52 (no system clipboard) only the plain URLs arrive.
- **Attachments (`O`):** lists the focused issue's attachments (Jira) and the images and
  file links in its description, and opens the chosen one in the system browser or viewer.
- **Jira: edit descriptions.** With `description` in the write allowlist, `e` (and `E` in
  your editor) changes an issue's description: you edit markdown, lazyissue sends only the
  `description` field as wiki markup, after the usual checks (allowlists, scope, unchanged
  in Jira, limits, journal with old and new text, dry run), and reads it back. Markup
  lazyissue can't show (colors, panels, …) would be lost: lazyissue warns, lists the lines
  that would change and asks first. `u` restores the old text exactly.
- **Completion in comments and descriptions:** `@` lists the people lazyissue knows and
  inserts a real mention (GitHub `@login`; Jira the login, sent as `[~login]`); a name two
  people share is refused instead of guessed. `#` lists the project's issues by number,
  key or title words and inserts the full key (`#123`, `PROJ-123`). `Tab` / `Enter`
  insert, `Esc` closes the list.
- **Jira: issue links.** With `links` in the write allowlist, `L` links the selected (or
  focused) issues to another loaded issue: search it like the `#` completion, then pick
  one of Jira's own link types and its direction (*blocks* / *is blocked by*, loaded from
  Jira, never built in). Both issues must be allowlisted, inside the scope and unchanged;
  journal, dry run, write limits and the question for many issues apply as for every
  write, and the link is read back. A link can't be undone in lazyissue (links are never
  deleted). On GitHub, `L` points to mentioning the issue in a comment (`c`, then `#`).

### Changed

- **`Ctrl+E` is the end of the line** in text boxes, the partner of `Ctrl+A` as in a
  shell. The external editor moved to **`Ctrl+X Ctrl+E`** (as in bash).
- **Jira: `x` closes existing issues.** With `status` in the write allowlist, `x` moves the
  selected issues into the board's first *closed* column (by role, not by name) with one of
  Jira's own transitions, loaded right before sending; `u` moves them back. Before, `x`
  only explained that a resolution was needed. A transition whose screen requires a field
  is still refused with its name, nothing sent.

- **Missing token scope:** when GitHub refuses a request because the token lacks a scope
  (e.g. `read:project`), the load screen shows one short message with the fix
  (`gh auth refresh -h github.com -s read:project,project`) instead of GitHub's long error,
  repeated once per field.
- **Cut-off titles fade out:** an issue title too long for the list no longer stops
  abruptly. Its last few letters fade into the row's background (also on the cursor and
  selected rows) and it ends in `…`.
- **GitHub: status roles instead of fixed names.** `d`, `x`, reopening, new issues and the
  *Mismatch* filter used the names *Todo*, *Done* and *Closed*. They now go by the role of
  each Status option, as Jira's columns do: by default the last option is *done* and the
  others *active*; `[github.status]` sets your own (`muted`, `active`, `done`, `closed`).
  `x` sets the first *closed* option, or the *done* one if there is none (before: a
  *Closed* option the default template doesn't have). The fields can be named with
  `status_field` and `size_field`. Statuses and sizes show GitHub's own option colors.
- **Less CPU, faster with many issues.** While nothing happens the screen is redrawn once
  a second instead of ten times. A frame computes the list rows and search matches once
  (they were computed 15–25 times per frame) and builds only the rows on screen, so long
  lists and an active search no longer lag. Saving the project cache after a refresh no
  longer pauses the UI.

### Security

- **Only web links are opened.** A link in an issue, a comment or the attachments list
  is handed to the system opener only if it is `http`, `https` or `mailto`. Before, a
  `file:` link, a network path (`\\host\share\…`) or a custom handler could open or run a
  file chosen by whoever wrote the issue. Other links show an error instead. The opener
  also no longer reads from the terminal.
- **Jira: the token goes only to hosts you allowed.** The `url` may come from a committed
  `.lazyissue.toml`; a cloned repository could name any host and receive your token on the
  first request. lazyissue now asks once per host (`Send your Jira token to …? [y/N]`)
  and remembers the yes in `~/.config/lazyissue/jira-hosts`. Without a terminal it
  refuses and names the line to add. You are asked once after updating.
- **Editor temp files** (`E`) get a unique name, are created only if no file of that
  name exists (never through a planted link) and, on Linux and macOS, are readable only
  by you. They are removed even when reading them back fails.
- **Cache file names** made from the GitHub owner keep only letters, digits, `-` and
  `_`, so an owner like `../x` can't write outside the cache folder.

### Fixed

- **No more faint text after links.** In terminals that don't know underline colors
  (e.g. Windows Terminal through ConPTY), text after a link's copy icon could turn faint
  until the next redraw: such a terminal read the color code `58;2;…` as "faint". The
  code now goes out in the standard colon form (`58:2::…`), which those terminals skip.
- **Hints in box borders are readable:** brighter, and the description editor and the
  comment box no longer repeat the keys of the footer there.
- **Syncing can't stop silently any more.** An internal error (panic) while sending a
  change ended the sync task: later changes stayed "syncing" forever and lazyissue stopped
  reloading, without a message. It is now an error of that change, the queue stops as for
  any error and resumes after the reload. If changes can't be queued at all, lazyissue
  says so instead of waiting.
- **Groups can't be lost to a half-written file.** Groups (separators) live only on your
  machine. Their file, the project cache and the UI state are now written to a temp file
  and renamed, so a crash or a second instance never leaves a truncated file. A groups
  file that can't be read is kept as `…-separators.json.broken-<time>` with an error,
  instead of being treated as empty and overwritten by the next save.
- **Tests no longer write into your cache folder** on Windows and macOS.
- **Jira: each question before a write is asked on its own.** An edit that would lose
  description markup, touch more than three issues and exceed `per_minute` asks all three
  questions, one after the other. Before, one `y` answered all of them, and answering
  the first one also reset the rate limit.
- **Undo survives "no".** When `u` asks first (many issues, rate limit) and you answer
  no, the undo stays available; before, it was gone. The toast says "Undone" only once
  the undo was actually applied.
- **Undo doesn't overwrite other people's changes (GitHub).** An undo whose issues were
  changed by someone else since (seen in a refresh) is refused with a message. Jira
  already refused such writes. Undo keeps the last 200 actions.
- **GitHub: labels that can't be sent are refused.** A label missing from the loaded
  labels of the repository was shown on the issue but left out of the change sent to
  GitHub. Such an edit is now refused with an error. Repositories with 100 or more
  labels or milestones (only the first 100 are loaded) get a warning.
- **New issues and later changes:** the placeholder id of an issue created in this
  session is replaced in later changes only where an issue is named, no longer in a
  title, description or comment that happens to contain the same text.
- **Jira bold inside words:** Jira's brace markers (`{*}`, `{_}`, `{-}`, …), as in
  `*Expected{*}:*`, now render as plain bold / italic / strikethrough instead of showing
  `{**}`. Comments put bold and strikethrough inside a word in the brace form Jira needs.

## [0.2.0] - 2026-12-14

### Changed

- **Renamed from lazysift to lazyissue** (binary, config files, folders). Config files under
  the old names (`.lazysift.toml`, `.lazysift.local.toml`) are still read, with a note to
  rename them. The cache, data and config folders (journal, crash log, Jira token) move
  to `lazyissue` on first start (not with `--help`, `--version` or `--show-config`).
- The app icon is a grumpy cat (😾) instead of GitHub's logo, which looked odd in front of a
  Jira project. Without Nerd Font icons (`GP_NO_ICONS=1`) it stays `#`.

### Added

- **Jira: status for existing issues.** With `status` in the write allowlist, `s` moves an
  issue into another board column and `d` into the done column, each with one of Jira's
  own transitions. Transitions that require a field (e.g. a resolution) are refused with
  its name; nothing is sent. `x` explains that not planned needs a resolution.
  The cursor follows the issue into its new section (unless that one is folded).
- The detail panel shows a cat washing itself when the cursor is on a group header.
- Config file: `.lazyissue.toml` (shared) and `.lazyissue.local.toml` (personal), found in the
  current folder or above. Selects the project, so no arguments are needed.
  `--show-config` prints what was found.
- **Jira (read-only):** a `[jira]` config shows a Jira Data Center project: issues of a JQL
  scope in the board's rank order, the board's columns as the status panel (with roles
  for colors and closed), Fix Versions as milestones (optionally filtered by a pattern),
  priority, assignee initials. Wiki markup in descriptions and comments is rendered.
  Every key that would change something is refused.
- Configurable list columns (`[list] columns`), icons per issue type, short names for
  people (`[people]`).
- Search also covers descriptions, highlights matches in the titles and shows the
  number of matches.
- The footer shows `⚠ offline` (with how long) when the tracker can't be reached, and
  `⚠ sync error` when it answers with an error.
- Changes from outside light up briefly in the list (after a refresh, and at startup for
  changes since the last session).
- Jira: incremental refresh every 10 seconds (only issues changed in the last minutes,
  merged in place; a key check every 2 minutes notices issues that came or went). Cards
  others moved go to their new place, by the board's rank value.
- Jira: setting the **milestone** (Fix Version) and **labels** of allowlisted issues
  (`fields = ["milestone", "labels"]`). The milestone replaces only versions matching
  `milestone_pattern`, together with their paired version (`companion`), and adds the new
  one's; other versions stay. Only added and removed values are sent; versions are never
  created. Undo restores the exact list.
- Rename: the box grows with long titles; a rename that only trims spaces sends nothing.
- Jira: after a move, the refresh sorts by fresh rank values of all issues. Jira can
  change a neighbour's rank silently, and an issue sometimes landed one place off (e.g. in
  the group above).
- Popups: the filter cursor sits before the "type to filter" placeholder.
- Label popup: a label only some of the selected issues have is partly checked (`◪`);
  left alone it stays as it is, Space cycles all → none → partly.
- Label popup: with many labels, the 15 most used in the current list (sorted by name)
  and those of the issue, then "show all N…"; typing searches all of them.
- Sidebar markers: `•` = the issue under the cursor (the one in the detail panel),
  selected or not; `◦` = only other selected issues. Its labels stay in the shortened
  label list.
- Fixed: a crash when one label change both removed and added labels.
- Sidebar: panels fold with `-` or a click on their title to one title line that shows the focused issue's values
  (`▸State: Closed`); a folded panel opens while focused and is remembered per project.
  Labels moved to the bottom (now `5`, Type `4`) and gets the remaining height. Panel
  numbers look like keycaps.
- New issue box: a `- ` list may grow to the screen's height; its wrapped rows hang under
  the text (a description's 2 columns deeper), so they don't look like line breaks.
- New issue box: in a `- ` list, indented lines under an item are its description, so a
  pasted list creates several issues with descriptions at once. Typing: `Tab` turns a new
  item into a description line, `Enter` on an empty description line goes back to an item,
  `Shift+Tab` turns a description line into an item.
- Sidebar: labels no issue uses (e.g. a new repository's defaults) are named apart in the
  "show …" line ("show 10 unused…") instead of being counted as more.
- First start: without a config file and without arguments, lazyissue asks in the terminal:
  it reads the repository's GitHub remote, checks the token's `project` scope, lists the
  repository's and the owner's projects, offers to create one (title, private or public,
  confirmed; linked to the repository), and saves the choice in `.lazyissue.toml` or
  `.lazyissue.local.toml` (never overwriting a file). `lazyissue --init` asks again,
  `lazyissue OWNER` lists that owner's projects. The built-in default project is gone.
  On a terminal, keys are bold and questions colored (`NO_COLOR` turns it off).
- GitHub: projects owned by a user work, not only organization projects.
- GitHub: the repositories linked to a project count as known repositories, so `n` works
  in a new, empty project (it crashed there before).
- New issue box: the title and the description are separate areas with a line between
  them and placeholder texts. `Tab`/`Shift+Tab` (or `↑`/`↓`) move between them; in the
  description `Enter` is a new line and `Ctrl+Enter` (`Alt+Enter`, `Ctrl+S`) creates.
  A title starting with `- ` is a list, one issue per line (the description disappears).
  `Tab` no longer switches between "one per line" and "one issue".
- Text boxes: `↑`/`↓` keep the screen column, also across shorter lines, and move by
  wrapped line in the title box too.
- Detail panel: links show as their domain (`figma.com/…`, no `https://`), underlined,
  with a copy icon after them. A click opens the link in the browser, a click on the icon
  copies it. Links to issues of the project read `#123: title`; a click selects that
  issue in the list and opens its folded section.
- Detail panel: 10 columns wider; wrapped list items (bullets, checkboxes, numbered)
  continue under their text, wrapped quotes keep their bar.
- Search: the words are marked in the detail panel too (title, fields, description,
  comments), and no longer vanish on the list's cursor row.
- Sidebar: the full label list ("show N more…") is alphabetical (numbers by value), and
  opening it keeps the current label filter.
- Detail panel: field names are right-aligned against their values; long label (and
  version) lists wrap in the value column, whole labels only, instead of running back
  under the field names.
- List: a title prefix that names the issue's labels (`Summary: …`, `Admintool/Codes: …`,
  case, spaces and dashes ignored) is drawn in an accent color, and so are those labels,
  which move to the front of the labels column.
- Footer: the key hints no longer run under the write status, which now only says
  `writes LIVE` or `writes · dry run` (the hints show which writes are on).
- Jira: new issues land in the section they were created in: with `status` on the write
  allowlist, lazyissue moves them there with one workflow transition (Jira starts them in
  the workflow's first status); otherwise the message says where they landed. The
  placeholder is replaced by the issue as Jira has it.
- Jira: **creating issues** (`n`, `fields = ["create"]`). Type, component, milestone and
  label come from the filters, the config or the scope's most common values; Jira's
  create screen is checked first; the new issue is read back, checked against the scope
  and ranked below the cursor. At most 3 at once; never deleted.
- Jira: **assigning** allowlisted issues (`fields = ["assignee"]`): `a` picks a person
  (you first, then everyone assigned in the project; with their colored initials, the
  current assignee marked ●), `A` assigns to you or unassigns.
- `Ctrl+J`/`Ctrl+K` keep the cursor on the moved issue (and scroll to it) instead of
  moving on to the next one: a second press no longer moves another issue by accident.
- Text boxes (comments, rename, new issue) wrap at word boundaries instead of splitting
  words.
- Detail panel: the latest comments stay visible. Of more than three only the last three
  show ("↑ N earlier comments"); a long description is shortened to the room they leave
  ("… N more lines"). `6` or scrolling shows everything.
- Keys: `a` no longer creates an issue (only `n` does); it assigns now.
  Undo works; the login name comes from the people seen in the scope.
- Jira: **comments** on allowlisted issues (`c`, `fields = ["comments"]`). Typed as
  markdown, sent as Jira wiki markup, read back to verify; same guards as other writes
  (scope, journal, dry run, limits).
- Jira, fixed: a second write to the same issue (e.g. adding, then removing labels) was
  refused as "changed in Jira since it was loaded": Jira's search gives `updated` to the
  second, reading the issue gives milliseconds. The check compares to the second now
  and reads the issue itself (the search stays for the scope check).
- Jira: writes that were refused or failed are in the journal, with the reason.
- A selected row under the cursor is brighter than other selected rows (it used to lose
  its tint).
- A crash restores the terminal, prints the message and logs it with a backtrace to
  `~/.local/share/lazyissue/crash.log`.
- Jira footer: a small spinner while the live refresh runs, instead of "loaded 4m ago"
  (the list is current anyway).
- Jira: `issues = ["*"]` in `[jira.writes]` allows every issue inside the scope (each
  write still checks the scope before sending).
- Jira: **ranking** allowlisted issues with the move keys (`[jira.writes] fields = ["rank"]`),
  with the same guards as titles; an action on more than three issues asks first; undo
  works for moves and renames. In status sections, issues move only inside their section.
- Jira: changing the **title** of allowlisted issues (`r`), off by default and only
  possible from `.lazyissue.local.toml` (`[jira.writes]`). Dry run by default; checks scope
  and remote changes before sending, keeps a journal, sends only the title and verifies it;
  session limit and a per-minute limit that asks. Every other edit stays refused.
- Jira: with Status *All*, the list is split into foldable sections, one per board column
  (`Space` / `Enter` / click on a header). The status panel and the sections are ordered by
  role, closest to done first; `section_order` overrides it.

### Changed

- Special modes stand out: the list frame and search bar turn peach while typing a
  search, yellow while a search filter is active or issues are selected.
- The milestone panel shows one count (matching issues), like the other panels, instead
  of closed/total.
- "Inbox" is now called "No milestone" (Jira: "No version").
- Milestones (Jira: versions) are listed latest first, in the panel and in the `m` popup.
- The milestone panel shows the latest four; "show N more…" opens the rest, and leaving the
  panel closes it again (unless a hidden milestone is selected).
- Labels are sorted by how often they occur in the current list. The panel shows the top
  eight plus the labels of the focused or selected issues; "show N more…" opens all of
  them, and the other panels shrink to make room.
- Your own initials are bold in the assignee column.
- After a failed change, nothing more is sent until the next reload (later changes build
  on the failed one). Before, the rest of the queue kept running.
- The mouse wheel scrolls the issue list and the sidebar panels instead of moving the
  focused issue or changing the filter.
- The focused issue stands out more: a bar at the left edge, a bold title and a brighter
  number.

- Search (`/`) also lists matches that the sidebar filters hide (e.g. done or in another
  milestone), below a dashed line. They can be viewed and edited, but not reordered.

## [0.1.0] - 2026-12-09

First public release.

### Added

- Keyboard-driven terminal UI for GitHub Projects (v2): filter panels (milestones,
  status, state, labels, issue type), the issue list in the project's manual order,
  and a detail panel with rendered markdown and comments.
- **Ordering:** `J`/`K` and `Shift+↑/↓` move issues. With a selection, the first press
  gathers the selected issues at the cursor, and later presses move them as a block.
  `Ctrl+J/K` moves to the bottom or top of the group. Drag and drop with the mouse.
  Moves are animated.
- **Groups:** local named separators (`-`) with numbers. Move issues into a group with
  `Shift+digit` or `,` + digit (with a group picker), or pick a milestone's group from
  the `m` popup. `space` on a separator selects the whole group.
- **Editing:** done (`d`), done in milestone (`D`), not planned (`x`), milestone
  (`m`/`M`), labels (`t`), issue type (`T`), status (`s`), size (`z`), rename (`r`),
  inline description editor (`e`), comments (`c`), undo (`u`).
- **Creating issues** (`n`): fields are taken from the active filters. Paste a `- ` list
  to create several issues at once.
- **Milestones:** done/total progress, mark as done, create new ones.
- Sidebar markers show the focused issue's values, or the selection's / group's.
  Entries flash when an edit moves issues into them.
- Optimistic edits with a sequential sync queue, request timeouts, background refresh
  and a local cache for instant startup.
- Windows, Linux and macOS binaries built by GitHub Actions.
