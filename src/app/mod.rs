use crate::backend::{Backend, RemoteOp};
use crate::model::*;
use crate::theme;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::{Position, Rect};
use ratatui::style::Color;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc::UnboundedSender;

mod changes;
mod create;
mod input;
mod keys;
mod ordering;
mod popups;
mod rows;
mod spelling;
mod sync;
#[cfg(test)]
mod tests;
mod text;
mod view;

pub use changes::*;
pub use spelling::*;
pub use sync::*;
pub use text::*;

pub enum Msg {
    Loaded(Result<Project, String>),
    Comments(String, Result<Vec<Comment>, String>),
    OpDone(Result<(), String>),
    MilestoneCreated(String, Result<Milestone, String>),
    /// A new issue exists on GitHub: (placeholder item id, result)
    Created(String, Result<crate::backend::Created, String>),
    /// Result of an incremental refresh, and when it was started.
    Polled(Result<Option<crate::backend::Delta>, String>, Instant),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Focus {
    Milestones,
    Status,
    State,
    Labels,
    Type,
    List,
    Detail,
}

/// Sidebar panels, top to bottom (their number keys 1–5). Labels last: it takes the room
/// the others leave.
pub const SIDEBAR: [Focus; 5] = [Focus::Milestones, Focus::Status, Focus::State, Focus::Type, Focus::Labels];
const CYCLE: [Focus; 7] = [
    Focus::Milestones,
    Focus::Status,
    Focus::State,
    Focus::Type,
    Focus::Labels,
    Focus::List,
    Focus::Detail,
];

#[derive(Clone, PartialEq, Debug)]
pub enum Filt {
    Any,
    Missing,
    Is(String),
}

#[derive(Clone)]
pub struct Entry {
    pub label: String,
    pub filter: Filt,
    pub color: Color,
    #[allow(dead_code)] // sidebar is icon-free now; kept for a possible compact mode
    pub icon: &'static str,
    pub dim: bool,
    /// The "show N more…" line of a shortened list (no filter of its own).
    pub more: bool,
}

/// Milestones (versions) shown before "show N more…".
pub const MILESTONES_SHOWN: usize = 4;
/// Most frequent labels shown before "show N more…" (plus those of the focused issue).
pub const LABELS_SHOWN: usize = 8;
/// Labels in the label popup before "show all N…" (most used, sorted by name).
pub const POPUP_LABELS: usize = 15;

#[derive(Clone, Debug)]
pub enum Change {
    Status { item: String, to: Option<String> },
    Size { item: String, to: Option<String> },
    Milestone { item: String, to: Option<String> },
    /// The milestone as one of several versions (Jira Fix Versions): the milestone shown
    /// and the complete version list. Built from `Milestone` by `expand_versions`.
    Versions { item: String, milestone: Option<String>, to: Vec<String> },
    IssueType { item: String, to: Option<String> },
    Labels { item: String, to: Vec<String> },
    /// The (single) assignee, by display name; None: nobody.
    Assignee { item: String, to: Option<String> },
    /// Close (with reason) or reopen an issue / PR.
    Closed { item: String, closed: bool, not_planned: bool },
    Move { item: String, after: Option<String> },
    Text { item: String, title: String, body: String },
    MilestoneOpen { title: String, open: bool },
    /// A new issue link (Jira): "`item` <outward> `other`" (or <inward>). Never undone:
    /// links are never deleted, so it is applied without an undo entry.
    Link { item: String, other: String, link_type: String, outward: bool },
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum PopupKind {
    /// Pick a milestone, then mark as done (D)
    MilestoneDone,
    /// Organization issue type (T)
    Type,
    Status,
    Size,
    Milestone,
    Labels,
    CloseMilestone,
    /// Link the targets to an issue (L): first the issue, then `LinkType`
    LinkTarget,
    /// The link type and direction, after `LinkTarget`
    LinkType,
    /// Assign to a person (A)
    Assignee,
    /// Attachments and images of the focused issue (O): open one
    Attachments,
}

pub struct PopOpt {
    pub name: String,
    pub value: Option<String>,
    pub color: Color,
    pub checked: bool,
}

pub struct Popup {
    pub kind: PopupKind,
    pub title: String,
    pub options: Vec<PopOpt>,
    pub filter: String,
    pub cursor: usize,
    pub targets: Vec<String>,
    pub initial: HashSet<String>,
    /// Milestone popup: 0 = milestone column, 1 = group column
    pub col: u8,
    /// Milestone popup: 0 = keep position, 1 + n = group n
    pub gcursor: usize,
    /// Shortened list (option indices), while not filtering; empty: all options.
    pub top: Vec<usize>,
    /// The "show all N…" option (no value), shown below a shortened list.
    pub more: Option<usize>,
    /// Multi-select: options some of the targets have (not all) when the popup opened,
    /// and those still in that state (untouched: applying leaves them as they are).
    pub mixed_initial: HashSet<usize>,
    pub mixed: HashSet<usize>,
    /// `LinkTarget`: per option (number, key, title), to match like the `#` completion.
    pub link_refs: Vec<(u64, Option<String>, String)>,
}

impl Popup {
    pub fn multi(&self) -> bool {
        self.kind == PopupKind::Labels
    }
    /// Space / click on a checkbox: on, off; an option some targets had cycles
    /// partly → all → none → partly.
    pub fn toggle(&mut self, i: usize) {
        if self.mixed.remove(&i) {
            self.options[i].checked = true;
        } else if self.options[i].checked {
            self.options[i].checked = false;
        } else if self.mixed_initial.contains(&i) {
            self.mixed.insert(i);
        } else {
            self.options[i].checked = true;
        }
    }

    /// Is option `i` the "show all N…" line?
    pub fn is_more(&self, i: usize) -> bool {
        self.more == Some(i)
    }
    /// Show all options (after "show all N…"); the cursor goes to the first one that
    /// was hidden.
    pub fn expand(&mut self) {
        let first_new = (0..self.options.len()).find(|i| !self.top.contains(i) && !self.is_more(*i));
        self.top.clear(); // `more` stays: that option is never shown again
        if let Some(i) = first_new {
            self.cursor = self.visible().iter().position(|&v| v == i).unwrap_or(0);
        }
    }
    /// Substring matches first, then looser fuzzy (subsequence) matches. Without a
    /// filter, a shortened list shows its top options and "show all N…".
    pub fn visible(&self) -> Vec<usize> {
        if self.filter.is_empty() && !self.top.is_empty() {
            return self.top.iter().copied().chain(self.more).collect();
        }
        // issues: matched like the `#` completion (number, key, title words)
        if self.kind == PopupKind::LinkTarget {
            let mut v: Vec<(u8, usize)> = self
                .link_refs
                .iter()
                .enumerate()
                .filter_map(|(i, (n, k, t))| crate::complete::issue_score(&self.filter, *n, k.as_deref(), t).map(|s| (s, i)))
                .collect();
            v.sort();
            return v.into_iter().map(|(_, i)| i).collect();
        }
        let f = self.filter.to_lowercase();
        let (mut exact, mut loose) = (Vec::new(), Vec::new());
        for (i, o) in self.options.iter().enumerate() {
            if self.is_more(i) {
                continue;
            }
            if o.name.to_lowercase().contains(&f) {
                exact.push(i);
            } else if fuzzy(&f, &o.name) {
                loose.push(i);
            }
        }
        exact.extend(loose);
        exact
    }
}

/// Screen regions from the last frame, for mouse hit-testing.
#[derive(Default, Clone)]
pub struct Hits {
    /// (panel, whole section, entry list area, scroll offset)
    pub sidebar: Vec<(Focus, Rect, Rect, usize)>,
    pub list: Rect,
    pub search: Rect,
    pub table: Rect,
    pub detail: Rect,
    /// Links in the detail panel: (where, what a click does)
    pub links: Vec<(Rect, LinkAction)>,
    pub popup: Rect,
    pub popup_list: Rect,
}

/// What a click on a link in the detail panel does.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkAction {
    /// open in the browser
    Open(String),
    /// copy the URL
    Copy(String),
    /// show this issue (item id) in the list
    Reveal(String),
}

/// Issues gliding from their old screen row to their new one after a move.
/// Split text into displayed rows of at most `width` columns, at word boundaries:
/// (start, end, ends_logical_line). A wrapped row's `end` is the next row's start; it
/// ends after a space (a space at the very edge hangs into the cursor column). Only a
/// word longer than a row is split.
pub fn wrap_rows(chars: &[char], width: usize) -> Vec<(usize, usize, bool)> {
    let width = width.max(1);
    let cw = |c: char| unicode_width::UnicodeWidthChar::width(c).unwrap_or(0);
    let mut out = Vec::new();
    let mut start = 0;
    while start <= chars.len() {
        let end = (start..chars.len()).find(|&i| chars[i] == '\n').unwrap_or(chars.len());
        let (mut s, mut w) = (start, 0);
        for i in start..end {
            if w + cw(chars[i]) > width && i > s {
                if chars[i] == ' ' {
                    // the space ends this row
                    out.push((s, i + 1, false));
                    s = i + 1;
                    w = 0;
                    continue;
                }
                match (s..i).rev().find(|&b| chars[b] == ' ') {
                    // break after the last space: the started word moves down
                    Some(b) => {
                        out.push((s, b + 1, false));
                        s = b + 1;
                        w = chars[s..i].iter().map(|&c| cw(c)).sum();
                    }
                    // one word longer than the row: split it
                    None => {
                        out.push((s, i, false));
                        s = i;
                        w = 0;
                    }
                }
            }
            w += cw(chars[i]);
        }
        out.push((s, end, true));
        start = end + 1;
    }
    out
}

pub struct MoveAnim {
    pub start: Instant,
    /// (item id, old row on screen relative to the list's first visible row)
    pub items: Vec<(String, i32)>,
}

pub const ANIM_DURATION: Duration = Duration::from_millis(250);
/// After landing, moved issues stay highlighted and fade out over this time.
pub const LAND_FADE: Duration = Duration::from_millis(1500);
pub const FLASH_DURATION: Duration = Duration::from_millis(1500);
/// One action on more issues than this asks first (read-only backends with writes).
pub const CONFIRM_OVER: usize = 3;

/// The questions an edit can meet before it is sent, in this order (bits of `App::confirmed`).
const ASK_LOSS: u8 = 1; // the description would lose markup
const ASK_MANY: u8 = 2; // more than `CONFIRM_OVER` issues
const ASK_RATE: u8 = 4; // the rate limit is reached

/// What `App::begin_frame` computed for the frame being drawn (`None`: compute it).
#[derive(Default)]
struct FrameView {
    /// Ids of the items that match the search (None: no search).
    search: Option<HashSet<String>>,
    rows: Option<Vec<RowRef>>,
    visible: Option<Vec<usize>>,
    extra: Option<Vec<usize>>,
}

/// Undo steps kept; older ones are dropped.
const MAX_UNDO: usize = 200;

/// One undo step: the inverse changes, and (for backends that don't refuse stale writes
/// themselves) the state of each touched field right after the edit, to refuse an undo
/// that would overwrite a change made by someone else since. `None`: not checked.
pub struct UndoGroup {
    changes: Vec<Change>,
    after: Vec<Option<String>>,
}

/// The value of the field a change sets, as text to compare (`None`: not compared).
/// Lists are sorted: the tracker may return them in another order.
fn field_state(p: &Project, c: &Change) -> Option<String> {
    if matches!(c, Change::Move { .. } | Change::Link { .. }) {
        return None;
    }
    let id = change_item(c)?;
    let it = p.items.iter().find(|i| &i.id == id)?;
    let sorted = |mut v: Vec<String>| {
        v.sort();
        v
    };
    Some(match c {
        Change::Status { .. } => format!("{:?}", it.status),
        Change::Size { .. } => format!("{:?}", it.size),
        Change::Milestone { .. } => format!("{:?}", it.milestone),
        Change::Versions { .. } => format!("{:?} {:?}", it.milestone, sorted(it.versions.clone())),
        Change::IssueType { .. } => format!("{:?}", it.issue_type),
        Change::Labels { .. } => format!("{:?}", sorted(it.labels.iter().map(|l| l.name.clone()).collect())),
        Change::Assignee { .. } => format!("{:?}", it.assignees),
        Change::Closed { .. } => format!("{}", it.closed),
        _ => format!("{}\n{}", it.title, it.body.replace("\r\n", "\n")),
    })
}

/// The issue a change is about (None: a milestone).
fn change_item(c: &Change) -> Option<&String> {
    match c {
        Change::Status { item, .. }
        | Change::Size { item, .. }
        | Change::Milestone { item, .. }
        | Change::Versions { item, .. }
        | Change::IssueType { item, .. }
        | Change::Labels { item, .. }
        | Change::Assignee { item, .. }
        | Change::Closed { item, .. }
        | Change::Move { item, .. }
        | Change::Text { item, .. }
        | Change::Link { item, .. } => Some(item),
        Change::MilestoneOpen { .. } => None,
    }
}

/// An edit waiting for "y".
pub struct Confirm {
    /// First line: the question; more lines: details.
    pub question: String,
    changes: Vec<Change>,
    record_undo: bool,
    /// Which question this is, and which were answered before it.
    ask: u8,
    answered: u8,
    /// Raised by `u`: "no" puts the group back on the undo stack (with these states).
    from_undo: Option<Vec<Option<String>>>,
}
/// Rows changed from outside light up this long.
pub const REMOTE_FLASH: Duration = Duration::from_millis(2000);
/// Incremental refresh: changed issues every POLL_EVERY, all keys every KEYS_EVERY.
/// The refresh spinner shows at least this long.
const SPIN_MIN: Duration = Duration::from_millis(800);
pub const POLL_EVERY: Duration = Duration::from_secs(10);
pub const KEYS_EVERY: Duration = Duration::from_secs(120);

pub struct Drag {
    pub from_row: usize,
    pub over: Option<usize>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum InputKind {
    Rename,
    Comment,
    /// New milestone title
    NewMilestone,
    /// Due date for the new milestone (title kept in `item_id`)
    MilestoneDue,
    /// New separator (item_id empty) or rename (item_id = separator id)
    Separator,
    /// Inline description editor
    Body,
    /// Title of a new issue
    NewIssue,
}

/// The completion list under a text box: entries for the token at `start`.
pub struct Completion {
    pub trigger: crate::complete::Trigger,
    pub start: usize,
    pub items: Vec<crate::complete::Candidate>,
    pub cursor: usize,
}

/// The text of an input popup that offers completion: comments, the description
/// editor and the description of a new issue (not titles, names or dates).
fn completion_box(ip: &InputPopup) -> Option<&TextInput> {
    match ip.kind {
        InputKind::Comment | InputKind::Body => Some(&ip.input),
        InputKind::NewIssue if ip.in_body && !is_issue_list(&ip.input.text()) => Some(&ip.body),
        _ => None,
    }
}

fn completion_box_mut(ip: &mut InputPopup) -> Option<&mut TextInput> {
    match ip.kind {
        InputKind::Comment | InputKind::Body => Some(&mut ip.input),
        InputKind::NewIssue if ip.in_body && !is_issue_list(&ip.input.text()) => Some(&mut ip.body),
        _ => None,
    }
}

pub struct InputPopup {
    pub kind: InputKind,
    pub item_id: String,
    pub title: String,
    pub input: TextInput,
    /// New issue: the description (below the title in `input`) and whether it has focus
    pub body: TextInput,
    pub in_body: bool,
}

/// A row of the issue list: an item (index into project.items) or a separator id.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum RowRef {
    Item(usize),
    Sep(u64),
    /// Line between the filtered list and search matches outside the filters.
    Divider,
    /// A search match that the sidebar filters hide (shown below the divider).
    Extra(usize),
    /// Header of a status section: (column index in `Project::columns`, issue count).
    Section(usize, usize),
}

/// Stable identity of a row across reorders.
#[derive(Clone, PartialEq, Debug)]
enum RowKey {
    Item(String),
    Sep(u64),
    Section(usize),
}

pub enum CommentState {
    Loading,
    Loaded(Vec<Comment>),
    Failed(String),
}

pub struct App {
    /// The tracker, e.g. `example-org/projects/3` (shown while loading).
    pub name: String,
    /// Base name of this project's cache files.
    cache_key: String,
    pub project: Option<Project>,
    pub loading: bool,
    pub load_error: Option<String>,
    pub last_loaded: Option<Instant>,
    need_reload: bool,

    pub focus: Focus,
    last_sidebar: Focus,
    pub cursors: HashMap<Focus, usize>,
    pub list_cursor: usize,
    pub list_height: usize,
    pub selected: HashSet<String>,
    pub search: String,
    pub search_active: bool,
    pub detail_scroll: u16,
    pub popup: Option<Popup>,
    pub help: bool,
    pub message: Option<(String, bool, Instant)>,
    pub pending: usize,
    undo: Vec<UndoGroup>,
    /// Set only while a frame is drawn (`begin_frame` / `end_frame`).
    frame: Option<FrameView>,
    pub comments: HashMap<String, CommentState>,
    last_focus_id: Option<String>,
    focus_since: Instant,
    pub quit: bool,
    quit_armed: bool,
    pub editor_for: Option<String>,
    pub input: Option<InputPopup>,
    /// Main loop should open $EDITOR on the input popup's text.
    pub compose_external: bool,
    /// Ctrl+X was pressed in a text box: Ctrl+E next opens the external editor.
    pub ctrl_x: bool,
    clipboard: Option<arboard::Clipboard>,
    /// Tests: what would have gone to the clipboard (text, html). Never the real one.
    #[cfg(test)]
    last_copy: Option<(String, Option<String>)>,
    pub hits: Hits,
    pub list_offset: usize,
    /// Scrolled with the mouse wheel while the cursor was on this row: the view stays
    /// where it was scrolled to. Any cursor move ends it (the view follows the cursor).
    pub list_free: Option<usize>,
    pub sidebar_offsets: HashMap<Focus, usize>,
    /// Panels scrolled with the mouse wheel: the view stays where it was scrolled to,
    /// even if that hides the active entry. Moving the cursor ends it.
    pub sidebar_free: HashSet<Focus>,
    pub popup_offset: usize,
    pub drag: Option<Drag>,
    pub anim: Option<MoveAnim>,
    /// Counter for placeholder ids of issues being created.
    temp_counter: u64,
    /// Sidebar entries (panel, label) an edit just moved issues into, and when.
    pub flash: Vec<(Focus, String)>,
    pub flash_start: Option<Instant>,
    /// Inline editor scroll position / visible height (set by the renderer).
    pub editor_scroll: usize,
    /// Wrap width of the multi-line input currently shown (set by the renderer).
    pub input_wrap: usize,
    pub editor_height: usize,
    /// Spell checking for the text boxes (None: off, also in tests).
    pub spell: Option<crate::spell::Speller>,
    /// The language state of the open text box.
    pub spell_box: Option<SpellBox>,
    /// Spelling language picked per issue (id → tag or `off`), from the cache folder.
    pub spell_saved: std::collections::BTreeMap<String, String>,
    /// The completion list of the text box (`@` people, `#` issues), if open.
    pub completion: Option<Completion>,
    /// Esc closed the completion of the token starting here: not shown again for it.
    completion_off: Option<usize>,
    /// `L`: the issue (item id) picked in the link popup, while its type is picked.
    link_to: Option<String>,
    /// Esc pressed once on a modified editor.
    editor_esc_armed: bool,
    /// Original text of the body being edited (to detect changes).
    editor_original: String,
    /// `,` was pressed; the next digit (or j/k + Enter) picks a group.
    pub group_prefix: bool,
    pub group_cursor: usize,
    pub seps: SeparatorFile,
    /// mtime of the separators file as last read/written by us
    seps_mtime: Option<std::time::SystemTime>,
    seps_checked: Instant,
    /// separator ids we have seen (to tell "deleted here" from "added elsewhere")
    known_sep_ids: HashSet<u64>,
    /// Saved filters/focus waiting for project data to be applied.
    restore: Option<UiState>,

    rt: tokio::runtime::Handle,
    pub backend: Arc<dyn Backend>,
    /// Set when the backend can't change anything (Jira for now): every edit is refused.
    pub read_only: Option<&'static str>,
    /// When the allowed writes of a read-only backend were sent (for its rate limit).
    write_times: Vec<Instant>,
    /// An edit waiting for "y" (description loss, many issues, rate limit).
    pub confirm: Option<Confirm>,
    /// The questions answered with "y" for the edit being applied (`ASK_*` bits): each
    /// is asked on its own, one after the other, and a "y" answers only that one.
    confirmed: u8,
    /// `undo` is applying a group (its field states): a question it raises remembers
    /// that, so "no" keeps it.
    undoing: Option<Vec<Option<String>>>,
    /// The sync worker stopped after an error: later changes are not sent until the
    /// next reload (shared with the worker).
    pub sync_stopped: Arc<std::sync::atomic::AtomicBool>,
    /// Changes the stopped worker didn't send.
    not_sent: usize,
    /// Incremental refresh: still supported by the backend, running, last try, last
    /// success (start time of that request), last key check.
    poll_supported: bool,
    poll_running: bool,
    last_poll_try: Option<Instant>,
    last_poll_ok: Option<Instant>,
    last_keys: Option<Instant>,
    poll_failed: bool,
    /// Issues changed from outside, and when they arrived (rows flash).
    pub remote_flash: HashMap<String, Instant>,
    /// No connection to the tracker since then (cleared by the next success).
    pub offline_since: Option<Instant>,
    /// The tracker answered the last request with an error (e.g. an expired token).
    pub sync_error: bool,
    /// The milestone panel shows all milestones (the user moved onto "show N more…").
    ms_more: bool,
    /// The label panel shows all labels (the user moved onto "show N more…").
    pub labels_more: bool,
    /// The label filter, kept by value: the label list reorders itself (by count, the
    /// focused issue's labels), so a position would silently switch the filter.
    label_filter: Filt,
    /// Folded status sections (column names); None until the user folds one: then the
    /// default applies (muted and closed sections folded).
    folded: Option<HashSet<String>>,
    /// Collapsed sidebar panels: one title line, open only while focused.
    pub collapsed: HashSet<Focus>,
    /// List columns, people aliases, type icons (from the config file).
    pub display: crate::config::Display,
    msg_tx: UnboundedSender<Msg>,
    op_tx: UnboundedSender<RemoteOp>,
}

pub fn fuzzy(pattern: &str, text: &str) -> bool {
    let text = text.to_lowercase();
    let mut it = text.chars();
    pattern
        .to_lowercase()
        .chars()
        .filter(|c| !c.is_whitespace())
        .all(|pc| it.any(|tc| tc == pc))
}

impl App {
    pub fn new(
        backend: Arc<dyn Backend>,
        display: crate::config::Display,
        rt: tokio::runtime::Handle,
        msg_tx: UnboundedSender<Msg>,
        op_tx: UnboundedSender<RemoteOp>,
    ) -> Self {
        let cache_key = backend.cache_key();
        let project = crate::cache::load(&cache_key);
        let spell_saved = crate::cache::load_spell(&cache_key);
        let (seps, seps_error) = match crate::cache::load_separators(&cache_key) {
            Ok(s) => (s, None),
            Err(e) => (SeparatorFile::default(), Some(e)),
        };
        let mut app = Self {
            name: backend.name(),
            project,
            loading: false,
            load_error: None,
            last_loaded: None,
            need_reload: false,
            focus: Focus::List,
            last_sidebar: Focus::Milestones,
            cursors: HashMap::new(),
            list_cursor: 0,
            list_height: 20,
            selected: HashSet::new(),
            search: String::new(),
            search_active: false,
            detail_scroll: 0,
            popup: None,
            help: false,
            message: None,
            pending: 0,
            undo: Vec::new(),
            frame: None,
            comments: HashMap::new(),
            last_focus_id: None,
            focus_since: Instant::now(),
            quit: false,
            quit_armed: false,
            editor_for: None,
            input: None,
            compose_external: false,
            ctrl_x: false,
            clipboard: None,
            #[cfg(test)]
            last_copy: None,
            hits: Hits::default(),
            list_offset: 0,
            list_free: None,
            sidebar_offsets: HashMap::new(),
            sidebar_free: HashSet::new(),
            popup_offset: 0,
            drag: None,
            anim: None,
            temp_counter: 0,
            flash: Vec::new(),
            flash_start: None,
            editor_scroll: 0,
            input_wrap: 60,
            editor_height: 20,
            spell: None,
            spell_box: None,
            spell_saved,
            editor_esc_armed: false,
            completion: None,
            completion_off: None,
            link_to: None,
            editor_original: String::new(),
            group_prefix: false,
            group_cursor: 0,
            seps,
            restore: crate::cache::load_state(&cache_key),
            seps_mtime: crate::cache::separators_mtime(&cache_key),
            cache_key,
            seps_checked: Instant::now(),
            known_sep_ids: HashSet::new(),
            rt,
            read_only: backend.read_only(),
            write_times: Vec::new(),
            confirm: None,
            confirmed: 0,
            undoing: None,
            sync_stopped: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            not_sent: 0,
            poll_supported: true,
            poll_running: false,
            last_poll_try: None,
            last_poll_ok: None,
            last_keys: None,
            poll_failed: false,
            remote_flash: HashMap::new(),
            offline_since: None,
            sync_error: false,
            ms_more: false,
            labels_more: false,
            label_filter: Filt::Any,
            folded: None,
            collapsed: HashSet::new(),
            display,
            backend,
            msg_tx,
            op_tx,
        };
        app.known_sep_ids = app.seps.list.iter().map(|s| s.id).collect();
        if app.project.is_some() {
            if let Some(st) = app.restore.take() {
                app.apply_state(st);
            }
        }
        if let Some(e) = seps_error {
            app.error(e);
        }
        app
    }

    fn panel_name(f: Focus) -> &'static str {
        match f {
            Focus::Milestones => "milestones",
            Focus::Status => "status",
            Focus::State => "state",
            Focus::Type => "types",
            _ => "labels",
        }
    }

    fn apply_state(&mut self, st: UiState) {
        if let Some(f) = st.folded {
            self.folded = Some(f.into_iter().collect());
        }
        self.collapsed = SIDEBAR.iter().copied().filter(|&f| st.collapsed.iter().any(|n| n == Self::panel_name(f))).collect();
        for &f in &SIDEBAR {
            if let Some(label) = st.filters.get(Self::panel_name(f)) {
                if let Some(e) = self.entries_with(f, false).into_iter().find(|e| &e.label == label) {
                    if f == Focus::Labels {
                        self.label_filter = e.filter;
                    }
                }
                if let Some(i) = self.entries_with(f, false).iter().position(|e| &e.label == label) {
                    if f != Focus::Labels {
                        self.cursors.insert(f, i);
                    }
                }
            }
        }
        self.list_cursor = st
            .focused
            .and_then(|id| self.row_index(&RowKey::Item(id)))
            .unwrap_or(0);
        self.clamp_cursor();
    }

    /// Persist sidebar filters and the focused issue (called on quit).
    pub fn save_state(&self) {
        if self.project.is_none() {
            return;
        }
        let filters = SIDEBAR
            .iter()
            .filter_map(|&f| {
                let label = self.entries(f).get(self.cursor(f))?.label.clone();
                Some((Self::panel_name(f).to_string(), label))
            })
            .collect();
        let folded = self.folded.as_ref().map(|f| {
            let mut v: Vec<String> = f.iter().cloned().collect();
            v.sort();
            v
        });
        let collapsed = SIDEBAR.iter().filter(|f| self.collapsed.contains(f)).map(|&f| Self::panel_name(f).to_string()).collect();
        crate::cache::save_state(&self.cache_key, &UiState { filters, focused: self.focused_id(), folded, collapsed });
    }

    // ───────────────────────── messages / background ─────────────────────────

    pub fn info(&mut self, m: impl Into<String>) {
        self.message = Some((m.into(), false, Instant::now()));
    }
    pub fn error(&mut self, m: impl Into<String>) {
        self.message = Some((m.into(), true, Instant::now()));
    }

    pub fn reload(&mut self) {
        if self.loading {
            return;
        }
        self.loading = true;
        let (backend, tx) = (self.backend.clone(), self.msg_tx.clone());
        self.rt.spawn(async move {
            let r = backend.load().await.map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Loaded(r));
        });
    }

    fn send_op(&mut self, op: RemoteOp) {
        if let Some(why) = self.read_only {
            // Only the allowed writes pass (checked before the local change; a safety net).
            let allowed = match &op {
                RemoteOp::UpdateText { content_id, .. } => {
                    // the backend checks which part changed, each against its own field
                    ["title", "description"].iter().any(|f| self.backend.check_write(content_id, f).is_ok())
                }
                RemoteOp::SetVersions { content_id, .. } => self.backend.check_write(content_id, "milestone").is_ok(),
                RemoteOp::AddLabels { content_id, .. } | RemoteOp::RemoveLabels { content_id, .. } => {
                    self.backend.check_write(content_id, "labels").is_ok()
                }
                RemoteOp::AddComment { content_id, .. } => self.backend.check_write(content_id, "comments").is_ok(),
                RemoteOp::AddLink { content_id, other, .. } => {
                    self.backend.check_write(content_id, "links").is_ok() && self.backend.check_write(other, "links").is_ok()
                }
                RemoteOp::SetAssignee { content_id, .. } => self.backend.check_write(content_id, "assignee").is_ok(),
                RemoteOp::Transition { content_id, .. } => self.backend.check_write(content_id, "status").is_ok(),
                RemoteOp::CreateIssue { .. } => self.backend.check_write("", "create").is_ok(),
                RemoteOp::Move { item_id, .. } => {
                    // the allowlist holds content ids (Jira: the issue key)
                    let cid = self.project.as_ref().and_then(|p| p.items.iter().find(|i| &i.id == item_id)).and_then(|i| i.content_id.clone());
                    cid.is_some_and(|c| self.backend.check_write(&c, "rank").is_ok())
                }
                _ => false,
            };
            if !allowed {
                self.error(format!("{why}: change not sent, reloading"));
                self.need_reload = true;
                return;
            }
            self.write_times.push(Instant::now());
        }
        if self.op_tx.send(op).is_err() {
            // the worker is gone: nothing will answer, so don't wait for it
            self.error("Sync stopped: change not sent. Restart lazyissue to sync again");
            return;
        }
        self.pending += 1;
    }

    pub fn on_msg(&mut self, msg: Msg) {
        match msg {
            Msg::Loaded(Ok(mut p)) => {
                self.loading = false;
                self.load_error = None;
                self.note_success();
                if self.pending == 0 {
                    // fresh state from the tracker: the stopped queue may run again
                    self.sync_stopped.store(false, std::sync::atomic::Ordering::SeqCst);
                    self.not_sent = 0;
                }
                if self.pending > 0 {
                    // Local edits still in flight; fetch again once they're done.
                    self.need_reload = true;
                    return;
                }
                let focused = self.focused_id();
                let labels: Vec<(Focus, Option<String>)> = SIDEBAR
                    .iter()
                    .map(|&f| (f, self.entries(f).get(self.cursor(f)).map(|e| e.label.clone())))
                    .collect();
                let warnings = std::mem::take(&mut p.warnings);
                if !warnings.is_empty() {
                    self.error(warnings.join(" · "));
                }
                // serializing and writing megabytes: not on the UI thread
                let (key, copy) = (self.cache_key.clone(), p.clone());
                self.rt.spawn_blocking(move || crate::cache::save(&key, &copy));
                // rows that differ from what was shown (changed from outside, or new)
                if let Some(old) = &self.project {
                    let before: HashMap<&str, &Item> = old.items.iter().map(|i| (i.id.as_str(), i)).collect();
                    let now = Instant::now();
                    for it in &p.items {
                        if before.get(it.id.as_str()).is_none_or(|b| visibly_different(b, it)) && !old.items.is_empty() {
                            self.remote_flash.insert(it.id.clone(), now);
                        }
                    }
                }
                self.last_poll_ok = None; // a full load is the newest state
                self.last_keys = None;
                self.project = Some(p);
                if let Some(st) = self.restore.take() {
                    self.apply_state(st);
                    self.comments.clear();
                    self.last_loaded = Some(Instant::now());
                    return;
                }
                // a label filter that no longer exists falls back to "All"
                if let Filt::Is(t) = &self.label_filter {
                    if !self.project.as_ref().unwrap().labels().iter().any(|l| &l.name == t) {
                        self.label_filter = Filt::Any;
                    }
                }
                for (f, label) in labels {
                    if f == Focus::Labels {
                        continue;
                    }
                    let entries = self.entries(f);
                    let idx = label
                        .and_then(|l| entries.iter().position(|e| e.label == l))
                        .unwrap_or(0);
                    self.cursors.insert(f, idx);
                }
                if let Some(id) = focused {
                    if let Some(pos) = self.row_index(&RowKey::Item(id)) {
                        self.list_cursor = pos;
                    }
                }
                self.comments.clear();
                self.last_loaded = Some(Instant::now());
                self.clamp_cursor();
            }
            Msg::Loaded(Err(e)) => {
                self.loading = false;
                self.last_loaded = Some(Instant::now());
                self.load_error = Some(e.clone());
                self.note_failure(&e);
                self.error(format!("Load failed: {e}"));
            }
            Msg::Comments(id, r) => {
                let st = match r {
                    Ok(c) => CommentState::Loaded(c),
                    Err(e) => CommentState::Failed(e),
                };
                self.comments.insert(id, st);
            }
            Msg::MilestoneCreated(repo, r) => match r {
                Ok(m) => {
                    let title = m.title.clone();
                    if let Some(r) = self.project.as_mut().and_then(|p| p.repos.iter_mut().find(|r| r.name == repo)) {
                        r.milestones.push(m);
                    }
                    if let Some(i) = self.entries(Focus::Milestones).iter().position(|e| e.label == title) {
                        self.cursors.insert(Focus::Milestones, i);
                        self.list_cursor = 0;
                    }
                    self.info(format!("Created milestone {title}"));
                }
                Err(e) => self.error(format!("Creating milestone failed: {e}")),
            },
            Msg::Created(temp, Ok(c)) => {
                self.rename_item(&temp, &c.item_id, Some(&c.content_id));
                let mut intended = None;
                if let Some(it) = self.project.as_mut().and_then(|p| p.items.iter_mut().find(|i| i.id == c.item_id)) {
                    intended = it.status.clone();
                    it.number = Some(c.number);
                    it.url = Some(c.url.clone());
                    it.key = c.key.clone();
                    // the tracker's version of it (status, rank, …), in the same place
                    if let Some(real) = &c.item {
                        *it = real.clone();
                    }
                }
                let name = c.key.clone().unwrap_or_else(|| format!("#{}", c.number));
                let landed = c.item.as_ref().and_then(|i| i.status.clone());
                self.info(match (&landed, &intended) {
                    (Some(l), Some(i)) if l != i => {
                        if self.backend.check_write(&c.content_id, "status").is_err() {
                            format!("Created {name} in {l}, the tracker's starting status (\"status\" on the write allowlist moves new issues into their section)")
                        } else {
                            format!("Created {name} in {l}")
                        }
                    }
                    _ => format!("Created {name}"),
                });
                self.clamp_cursor();
            }
            Msg::Created(_, Err(_)) => {} // reported by OpDone (→ reload removes the placeholder)
            Msg::Polled(r, started) => {
                self.poll_running = false;
                match r {
                    Ok(None) => self.poll_supported = false,
                    Ok(Some(d)) => {
                        let keys = d.keys.is_some();
                        if self.merge_delta(d) {
                            self.last_poll_ok = Some(started);
                            if keys {
                                self.last_keys = Some(started);
                            }
                        }
                        self.poll_failed = false;
                        self.note_success();
                    }
                    Err(e) => {
                        if !self.poll_failed {
                            self.error(format!("Refresh failed: {e}"));
                        }
                        self.poll_failed = true;
                        self.note_failure(&e);
                    }
                }
            }
            Msg::OpDone(r) => {
                self.pending = self.pending.saturating_sub(1);
                match r {
                    Err(e) if e == crate::backend::NOT_SENT => {
                        self.not_sent += 1;
                        self.error(format!("Sync stopped after an error: {} later change(s) not sent — reloading", self.not_sent));
                    }
                    Err(e) => {
                        self.error(format!("Sync failed: {e} — reloading"));
                        self.need_reload = true;
                        self.note_failure(&e);
                    }
                    Ok(()) => {}
                }
            }
        }
    }

    /// Does the tracker have the live refresh (Jira)?
    pub fn poll_supported(&self) -> bool {
        self.poll_supported
    }

    /// Frame of the refresh spinner while a refresh runs (shown at least `SPIN_MIN`, so
    /// a quick one is visible), else None.
    pub fn refresh_spin(&self) -> Option<usize> {
        let t = self.last_poll_try?.elapsed();
        (self.poll_running || t < SPIN_MIN).then(|| (t.as_millis() / 80) as usize)
    }

    pub fn animating(&self) -> bool {
        self.refresh_spin().is_some() || self.anim.as_ref().is_some_and(|a| a.start.elapsed() < ANIM_DURATION + LAND_FADE)
            || self.flash_t().is_some()
            || self.remote_flash.values().any(|t| t.elapsed() < REMOTE_FLASH)
    }

    /// Progress 0..1 of a row's "changed from outside" flash, if it is running.
    pub fn remote_flash_t(&self, id: &str) -> Option<f32> {
        let t = self.remote_flash.get(id)?.elapsed().as_secs_f32() / REMOTE_FLASH.as_secs_f32();
        (t < 1.0).then_some(t)
    }

    /// A request to the tracker failed: offline (no connection) or an error answer.
    fn note_failure(&mut self, e: &str) {
        if is_offline_error(e) {
            self.offline_since.get_or_insert_with(Instant::now);
            self.sync_error = false;
        } else {
            self.sync_error = true;
        }
    }

    /// A request to the tracker worked: online, no error.
    fn note_success(&mut self) {
        if self.offline_since.take().is_some() {
            self.info("Back online");
        }
        self.sync_error = false;
    }

    /// Start the incremental refresh when it is due (not while loading or sending).
    fn maybe_poll(&mut self) {
        if !self.poll_supported || self.poll_running || self.loading || self.pending > 0 || self.project.is_none() {
            return;
        }
        if self.last_poll_try.is_some_and(|t| t.elapsed() < POLL_EVERY) {
            return;
        }
        let Some(since) = self.last_poll_ok.or(self.last_loaded) else { return };
        if since.elapsed() < POLL_EVERY {
            return;
        }
        // Paused for long (sleep, no network): a full reload is simpler and safe.
        if since.elapsed() > Duration::from_secs(600) {
            self.need_reload = true;
            return;
        }
        // the window: since the last success, rounded up, plus a minute of margin
        let minutes = (since.elapsed().as_secs() / 60) as u32 + 2;
        let keys = self.last_keys.or(self.last_loaded).is_none_or(|t| t.elapsed() >= KEYS_EVERY);
        self.poll_running = true;
        let started = Instant::now();
        self.last_poll_try = Some(started);
        let (backend, tx) = (self.backend.clone(), self.msg_tx.clone());
        self.rt.spawn(async move {
            let r = backend.poll(minutes, keys).await.map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Polled(r, started));
        });
    }

    /// Merge an incremental refresh: changed issues are replaced in place (their position
    /// stays), the cursor stays on its issue, changed rows flash. New or vanished issues,
    /// or too many changes, lead to a full reload (the rank position is unknown).
    fn merge_delta(&mut self, d: crate::backend::Delta) -> bool {
        if self.pending > 0 || self.loading {
            return false; // own changes in flight: try again with the next refresh
        }
        let focused = self.focused_id();
        let Some(p) = self.project.as_mut() else { return false };
        if d.too_many {
            self.need_reload = true;
        }
        let mut merged = Vec::new();
        for it in d.changed {
            match p.items.iter().position(|x| x.id == it.id) {
                None => self.need_reload = true, // new in scope
                Some(i) if p.items[i].updated_at == it.updated_at => {}
                Some(i) => {
                    if visibly_different(&p.items[i], &it) {
                        self.remote_flash.insert(it.id.clone(), Instant::now());
                    }
                    self.comments.remove(&it.id); // reloaded when looked at
                    p.items[i] = it.clone();
                    merged.push(it);
                }
            }
        }
        // Moves: all rank values are fresh, so the list is sorted by them (the list is in
        // rank order). Changed issues that got another neighbour above flash; own moves
        // are already in place.
        if let Some(ranks) = d.ranks {
            let rank: HashMap<String, String> = ranks.into_iter().collect();
            let above = |p: &Project| -> HashMap<String, Option<String>> {
                p.items.iter().enumerate().map(|(k, it)| (it.id.clone(), k.checked_sub(1).map(|j| p.items[j].id.clone()))).collect()
            };
            let was = above(p);
            for it in p.items.iter_mut() {
                if let Some(r) = rank.get(&it.id) {
                    it.rank = Some(r.clone());
                }
            }
            p.items.sort_by(|a, b| (a.rank.is_none(), &a.rank).cmp(&(b.rank.is_none(), &b.rank)));
            let now = above(p);
            for it in &merged {
                if was.get(&it.id) != now.get(&it.id) {
                    self.remote_flash.insert(it.id.clone(), Instant::now());
                }
            }
        }
        if let Some(keys) = d.keys {
            let remote: HashSet<&str> = keys.iter().map(String::as_str).collect();
            let local: HashSet<&str> = p.items.iter().map(|i| i.id.as_str()).collect();
            if remote != local {
                self.need_reload = true;
            }
        }
        self.backend.merged(&merged);
        if !merged.is_empty() {
            if let Some(i) = focused.and_then(|id| self.row_index(&RowKey::Item(id))) {
                self.list_cursor = i;
            }
            self.clamp_cursor();
        }
        true
    }

    /// Progress 0..1 of the sidebar flash, if one is running.
    pub fn flash_t(&self) -> Option<f32> {
        let t = self.flash_start?.elapsed().as_secs_f32() / FLASH_DURATION.as_secs_f32();
        (t < 1.0).then_some(t)
    }

    /// Sidebar entries (excluding "All"-style ones) that match the given items.
    fn matched_entries(&self, ids: &[String]) -> HashSet<(Focus, String)> {
        let mut out = HashSet::new();
        let Some(p) = &self.project else { return out };
        for id in ids {
            let Some(it) = p.items.iter().find(|i| &i.id == id) else { continue };
            for f in SIDEBAR {
                for e in self.entries(f) {
                    if e.filter != Filt::Any && self.panel_match(f, &e.filter, it) {
                        out.insert((f, e.label.clone()));
                    }
                }
            }
        }
        out
    }

    /// Reaching "show N more…" opens the full milestone list; leaving the panel closes it.
    fn update_more(&mut self) {
        if self.focus != Focus::Labels {
            self.labels_more = false;
        }
        if self.focus != Focus::Milestones {
            self.ms_more = false;
        } else if self.entries(Focus::Milestones).get(self.cursor(Focus::Milestones)).is_some_and(|e| e.more) {
            self.ms_more = true;
        }
    }

    pub fn tick(&mut self) {
        self.update_more();
        self.maybe_poll();
        self.remote_flash.retain(|_, t| t.elapsed() < REMOTE_FLASH);
        if self.anim.is_some() && !self.animating() {
            self.anim = None;
        }
        self.sync_seps_from_disk();
        // Lazily load comments for the focused item once the cursor rests on it.
        let fid = self.focused_id();
        if fid != self.last_focus_id {
            self.last_focus_id = fid;
            self.focus_since = Instant::now();
            self.detail_scroll = 0;
        } else if let Some(id) = fid {
            if self.focus_since.elapsed() > Duration::from_millis(250) && !self.comments.contains_key(&id) {
                let cid = self
                    .project
                    .as_ref()
                    .and_then(|p| p.items.iter().find(|i| i.id == id))
                    .filter(|i| i.comment_count > 0)
                    .and_then(|i| i.content_id.clone());
                if let Some(cid) = cid {
                    self.comments.insert(id.clone(), CommentState::Loading);
                    let (backend, tx) = (self.backend.clone(), self.msg_tx.clone());
                    self.rt.spawn(async move {
                        let r = backend.comments(&cid).await.map_err(|e| format!("{e:#}"));
                        let _ = tx.send(Msg::Comments(id, r));
                    });
                }
            }
        }
        if self.pending == 0 && !self.loading {
            let stale = self
                .last_loaded
                .map_or(true, |t| t.elapsed() > Duration::from_secs(300));
            if self.need_reload || stale {
                self.need_reload = false;
                self.reload();
            }
        }
        if let Some((_, err, t)) = &self.message {
            if t.elapsed() > Duration::from_secs(if *err { 6 } else { 3 }) {
                self.message = None;
            }
        }
    }

    // ───────────────────────── filtering ─────────────────────────

    pub fn cursor(&self, f: Focus) -> usize {
        if f == Focus::Labels {
            return self.entries(f).iter().position(|e| !e.more && e.filter == self.label_filter).unwrap_or(0);
        }
        *self.cursors.get(&f).unwrap_or(&0)
    }

    /// Move a panel's cursor. Labels: the entry's filter is remembered; "show N more…"
    /// opens the full list (alphabetical) and keeps the filter.
    pub fn set_cursor(&mut self, f: Focus, i: usize) {
        self.sidebar_free.remove(&f);
        if f != Focus::Labels {
            self.cursors.insert(f, i);
            return;
        }
        let entries = self.entries(f);
        if entries.get(i).is_some_and(|e| e.more) {
            // the whole list opens (alphabetical); the filter stays as it is
            self.labels_more = true;
            return;
        }
        if let Some(e) = entries.get(i.min(entries.len().saturating_sub(1))) {
            self.label_filter = e.filter.clone();
        }
    }

}
