# lazyissue: notes for Claude

lazyissue is a keyboard-driven terminal UI (Rust, ratatui) for sorting and triaging
issues, in the spirit of lazygit. It started with GitHub Projects (v2) and is being made
backend-agnostic so it can also work with Jira. The README is the user manual. Read it
before changing behavior.

**This repository is public.** Everything committed here is readable by anyone.

## Rules

1. **Never commit, push, tag or create a release** unless the user explicitly asks for it
   in the current conversation. Approval for one commit does not cover the next.
   Pushing a `v*` tag triggers `.github/workflows/release.yml`.
2. **No names from private installations.** Never put a real project key, project name,
   component, host name, JQL query, issue, person or company from a user's own Jira or
   GitHub setup into code, docs, tests, fixtures, commit messages or the CHANGELOG.
   Use placeholders: `PROJ`, `PROJ-123`, `Frontend`, `Backend`, `jira.example.com`,
   `example-org`. Real API responses never go into the repo unless they have been anonymized.
3. **Writes to a remote service are dangerous.** lazyissue edits shared trackers that
   other people work in. See [Remote writes](#remote-writes).
4. **Tests never touch the network.** They use fake data built in the test. The two live
   checks against a real tracker are `#[ignore]`d and need an env var; they only read.
5. User-visible changes get an entry under `## [Unreleased]` in `CHANGELOG.md` and,
   where relevant, an update to `README.md`. The version number lives only in `Cargo.toml`.
6. **General code, specific config.** If code would compare against the name of a status,
   board column, version, label, priority, issue type or person, that name belongs in the
   config file. Code compares only against config values and the tracker's general
   metadata (status categories, board column order, priority order). Every setting has a
   default derived from that metadata, so a project without config still works.
   - Special cases become general mechanisms (a role per column, a regex filter, a regex
     rewrite, an alias table), or they are left out. No scripting in the config.
   - Tests use at least two made-up projects with different names (columns, versions,
     priorities). Anything hard-coded for one of them fails with the other.
   - Config values that name something missing in the tracker (a column not on the
     board, an unknown status) produce a warning at startup, not a silent default.

## Build and test

```sh
cargo build --release
cargo test --release
```

Before calling a change finished, it must build without warnings and all tests must pass.

## Concepts

- **Manual order is the remote order.** The list shows the tracker's own ranking
  (GitHub project order, Jira Rank). Moving an issue sends "place after issue X".
  Moves inside a filtered list are placed relative to the visible neighbours. Hidden
  issues keep their place.
- **Groups are local.** Named separators live in the cache folder and are never sent
  to the tracker.
- **Optimistic edits.** An action changes the local model at once, is recorded for undo
  and is queued as a remote operation. The UI never waits for the network.
- **Selection first.** Most actions apply to the selected issues, otherwise to the
  focused one.

## Architecture

| File | Role |
|---|---|
| `src/main.rs` | Argument parsing, terminal setup, event loop (redraws on input, messages and animation, else once a second), external editor, the Jira host check before the token is used |
| `src/app/mod.rs` | `App` state and its types, `App::new`, messages from the backend (`on_msg`), polling, `tick`, `begin_frame` / `end_frame` (rows computed once per drawn frame) |
| `src/app/view.rs` | Sidebar entries, filters (`panel_match`), list rows, sections, search |
| `src/app/create.rs`, `rows.rs` | New issues, paste, rename; rows under the cursor, the separators file, sequences, targets |
| `src/app/changes.rs` | Change groups, undo (`UndoGroup`, refused when the touched fields changed since), write questions (`Confirm`), done / not planned; `apply_change` applies a `Change` to the local model |
| `src/app/ordering.rs`, `popups.rs`, `input.rs`, `keys.rs` | Mouse and moves, groups; popups, links, copy; text boxes and completion; keys per panel and the write guards |
| `src/app/spelling.rs` | The open text box's spell-check language: detected (fewest errors, with a threshold), picked with Ctrl+T / F7 and saved per issue, or off; the label in its border |
| `src/app/text.rs`, `sync.rs`, `tests.rs` | `TextInput`; `sync_worker`; the app tests (fake projects, no network) |
| `src/ui.rs` | Rendering: sidebar, list (only the rows on screen), detail, popups, editor, animations, markdown |
| `src/backend.rs` | `Backend` trait (`load`, `comments`, `create_issue`, `create_milestone`, `execute`, `name`, `cache_key`, `read_only`, `check_write`, `refuses_stale_writes`, `body_loss`, `writes_per_minute`, `write_mode`, `mention_people`, `poll`, `merged`, `versions_after`), `RemoteOp` (`translate` replaces placeholder ids in issue fields only), `Created`. The app only knows `Arc<dyn Backend>` |
| `src/github.rs` | GitHub GraphQL/REST `Client` and the `GitHub` backend (owner + project number; users and organizations) |
| `src/setup.rs` | First start without a config: terminal dialog to pick or create a GitHub project and save it in a config file |
| `src/jira.rs` | Jira Data Center backend: `Client` (GETs plus the writes `put_issue` for one field, `put_rank`, `post_comment`, `post_link`, …), `build_project` (pure mapping, tested with made-up projects), `versions_after` (milestone + paired version), the guarded writes (`write_title`, `write_rank`, `write_list` for Fix Versions and labels, `write_comment`, `write_description`, `write_link`) and their journal. Every other write returns an error |
| `src/wiki.rs` | Jira wiki markup → markdown for the detail panel (`to_markdown`), markdown → wiki for comments and descriptions (`to_wiki`), what a description would lose on the way back (`round_trip_loss`) |
| `src/attach.rs` | Attachments and images of an issue (`O`): Jira's attachment field, image and file links in a markdown body (pure, tested) |
| `src/people.rs` | Initials for the assignee column (`Last, First (…)`, clashes, aliases) |
| `src/complete.rs` | Completion in the text boxes: `@` people, `#` issues (pure matching, `token_at`, `apply`) |
| `src/spell.rs` | Spell checking: which words are prose (`words`, pure), `Checker` (Windows `ISpellChecker` in its own thread, Hunspell via `spellbook`), `Speller` (cache, only visible words), `start` from `[spell]`, the personal word list (`words_path`, `add_word`), `UndercurlWriter` (the terminal writer that makes the `MARK` underline curly) |
| `src/model.rs` | Data types: `Project`, `Item`, `SelectField`, `Milestone`, separators, UI state |
| `src/cache.rs` | Files in `~/.cache/lazyissue/` (project cache, separators, UI state), written atomically (`write_atomic`); a damaged groups file is kept aside. Tests use a temp folder |
| `src/config.rs` | `.lazyissue.toml` / `.lazyissue.local.toml`: upward lookup, merge, strict validation, `Target` |
| `src/theme.rs` | Colors (Catppuccin Mocha) and icons |

Data flow for an edit:

1. A key handler in `src/app/` builds `Change`s, applies them locally and pushes an undo entry.
2. Matching `RemoteOp`s go into an unbounded channel.
3. `app::sync_worker` runs them through the backend, **strictly in order**, each op in its
   own task (a panic is that op's error). Placeholder ids of issues created in this
   session are translated once the real ids exist.
4. The result comes back as `Msg::OpDone`. A failure shows an error, **stops the queue**
   (later ops are answered `NOT_SENT`, they would build on the failed one) and triggers a
   reload, which clears the stop.

## Plans

Larger features have a plan in `agentic/plans/`: decisions with reasons, stages with
checkboxes, open questions. Read the plan before working on its feature. Update it as
stages are finished or decisions change. Small changes need no plan.

Ideas and the backlog live in the GitHub issues of this repository (sorted with lazyissue
itself, project `pixtur/1`). Plans link to them instead of keeping their own lists.

- `agentic/plans/backend-agnostic-jira.md`: config file, `Backend` trait, Jira support.
- `agentic/plans/spell-check.md`: offline spell checking in the text boxes.
- `agentic/plans/github-setup.md`: starting without a config, picking or creating a GitHub project.
- `agentic/plans/review-2026-12.md`: fixes from the security, architecture and performance review.

## Remote writes

A new backend starts **read-only, with no write code at all**. Writes are enabled one
operation type at a time, and only when the user asks. Every write path must have these
guards, and a write that fails any of them is refused:

- writes are switched off unless the config enables them;
- the issue and the field are on config allowlists;
- the issue is still inside the scope query;
- the issue has not changed remotely since it was loaded (compare `updated`);
- a per-session write limit, and a rate limit that pauses the queue and asks;
- a confirmation listing the issues when one action touches more than a few of them;
- the queue **stops at the first error** and waits for the user;
- every change is written to a local journal (old and new value) **before** it is sent;
- only the changed fields are sent, never a whole issue;
- a dry-run mode that shows the requests without sending them.

Never implement delete, bulk-edit endpoints, or moving issues between projects or types.
