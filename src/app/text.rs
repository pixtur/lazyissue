//! A small text editor for the input boxes, and helpers for issue lists in a title.
use super::*;

/// How many undo steps a text box keeps.
const TEXT_UNDO: usize = 200;

/// The kind of an edit, for grouping undo steps: typing a word and a run of
/// Backspace / Delete are one step each; everything else is a step of its own.
#[derive(Clone, Copy, PartialEq, Debug)]
enum EditKind {
    Typing,
    Deleting,
    Other,
}

/// Minimal single-buffer text editor (cursor in chars), with undo and redo.
#[derive(Default)]
pub struct TextInput {
    pub chars: Vec<char>,
    pub cursor: usize,
    /// Column kept by up/down: (the cursor and text length it belongs to, column).
    /// Any other move or edit changes one of them and so forgets it.
    goal: Option<(usize, usize, usize)>,
    /// Earlier states (text, cursor) for undo, newest last; undone states for redo.
    undo: Vec<(Vec<char>, usize)>,
    redo: Vec<(Vec<char>, usize)>,
    /// The kind of the open undo step: the next edit of this kind joins it.
    open: Option<EditKind>,
}

impl TextInput {
    pub fn new(s: &str) -> Self {
        let chars: Vec<char> = s.chars().collect();
        Self { cursor: chars.len(), chars, ..Default::default() }
    }
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }
    /// Before an edit: remember the state for undo, unless the edit continues the open
    /// step (more typing, more deleting). Forgets what was undone.
    fn record(&mut self, kind: EditKind) {
        if kind == EditKind::Other || self.open != Some(kind) {
            self.undo.push((self.chars.clone(), self.cursor));
            if self.undo.len() > TEXT_UNDO {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.open = (kind != EditKind::Other).then_some(kind);
    }
    /// A move ends the open undo step.
    fn moved(&mut self) {
        self.open = None;
    }
    /// Back to the state before the last step; false if there is none.
    pub fn undo(&mut self) -> bool {
        let Some(state) = self.undo.pop() else { return false };
        self.redo.push((std::mem::take(&mut self.chars), self.cursor));
        (self.chars, self.cursor) = state;
        self.open = None;
        true
    }
    /// Again the step last undone; false if there is none.
    pub fn redo(&mut self) -> bool {
        let Some(state) = self.redo.pop() else { return false };
        self.undo.push((std::mem::take(&mut self.chars), self.cursor));
        (self.chars, self.cursor) = state;
        self.open = None;
        true
    }
    /// Replace the whole text (from the external editor, a completion), as one undo step.
    pub fn replace(&mut self, chars: Vec<char>, cursor: usize) {
        if chars == self.chars {
            self.cursor = cursor.min(chars.len());
            return;
        }
        self.record(EditKind::Other);
        self.cursor = cursor.min(chars.len());
        self.chars = chars;
    }
    /// Returns true if the key was consumed.
    pub(super) fn key(&mut self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        match k.code {
            KeyCode::Char('z') | KeyCode::Char('Z') if ctrl && shift => {
                self.redo();
            }
            KeyCode::Char('z') if ctrl => {
                self.undo();
            }
            KeyCode::Char('y') if ctrl => {
                self.redo();
            }
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.chars.len()),
            KeyCode::Home => self.cursor = self.line_start(self.cursor),
            KeyCode::Char('a') if ctrl => self.cursor = self.line_start(self.cursor),
            KeyCode::End => self.cursor = self.line_end(self.cursor),
            KeyCode::Char('e') if ctrl => self.cursor = self.line_end(self.cursor),
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    self.record(EditKind::Deleting);
                    self.cursor -= 1;
                    self.chars.remove(self.cursor);
                }
            }
            KeyCode::Delete => {
                if self.cursor < self.chars.len() {
                    self.record(EditKind::Deleting);
                    self.chars.remove(self.cursor);
                }
            }
            KeyCode::Char('w') if ctrl => {
                let mut i = self.cursor;
                while i > 0 && self.chars[i - 1].is_whitespace() {
                    i -= 1;
                }
                while i > 0 && !self.chars[i - 1].is_whitespace() {
                    i -= 1;
                }
                if i < self.cursor {
                    self.record(EditKind::Other);
                    self.chars.drain(i..self.cursor);
                    self.cursor = i;
                }
            }
            KeyCode::Char('u') if ctrl => {
                let ls = self.line_start(self.cursor);
                if ls < self.cursor {
                    self.record(EditKind::Other);
                    self.chars.drain(ls..self.cursor);
                    self.cursor = ls;
                }
            }
            KeyCode::Char(c) if !ctrl => {
                self.record(EditKind::Typing);
                self.chars.insert(self.cursor, c);
                self.cursor += 1;
                // a word and the space after it are one step
                if c.is_whitespace() {
                    self.open = None;
                }
            }
            _ => return false,
        }
        if matches!(k.code, KeyCode::Left | KeyCode::Right | KeyCode::Home | KeyCode::End)
            || (ctrl && matches!(k.code, KeyCode::Char('a') | KeyCode::Char('e')))
        {
            self.moved();
        }
        true
    }
    pub fn line_start(&self, pos: usize) -> usize {
        (0..pos).rev().find(|&i| self.chars[i] == '\n').map_or(0, |i| i + 1)
    }
    pub fn line_end(&self, pos: usize) -> usize {
        (pos..self.chars.len()).find(|&i| self.chars[i] == '\n').unwrap_or(self.chars.len())
    }
    /// Row (index into `wrap_rows`) that holds the cursor.
    pub(super) fn visual_row(&self, rows: &[(usize, usize, bool)]) -> usize {
        let c = self.cursor;
        rows.iter().position(|&(s, e, last)| s <= c && (c < e || (c == e && last))).unwrap_or(0)
    }
    pub(super) fn col_to_pos(&self, (s, e, last): (usize, usize, bool), col: usize) -> usize {
        let max = if last { e } else { e - 1 };
        let mut w = 0;
        for i in s..max {
            let cw = unicode_width::UnicodeWidthChar::width(self.chars[i]).unwrap_or(0);
            if w + cw > col {
                return i;
            }
            w += cw;
        }
        max
    }
    pub(super) fn col_of(&self, s: usize) -> usize {
        self.chars[s..self.cursor].iter().map(|&c| unicode_width::UnicodeWidthChar::width(c).unwrap_or(0)).sum()
    }
    /// Up/down by displayed (wrapped) line, keeping the screen column: also across
    /// shorter lines in between. Past the first / last line: start / end of the text.
    pub fn up_visual(&mut self, width: usize) {
        self.move_visual(width, false)
    }
    pub fn down_visual(&mut self, width: usize) {
        self.move_visual(width, true)
    }
    pub(super) fn move_visual(&mut self, width: usize, down: bool) {
        let rows = wrap_rows(&self.chars, width);
        let r = self.visual_row(&rows);
        let col = match self.goal {
            Some((c, n, col)) if c == self.cursor && n == self.chars.len() => col,
            _ => self.col_of(rows[r].0),
        };
        self.cursor = match (down, r) {
            (false, 0) => 0,
            (false, r) => self.col_to_pos(rows[r - 1], col),
            (true, r) if r + 1 >= rows.len() => self.chars.len(),
            (true, r) => self.col_to_pos(rows[r + 1], col),
        };
        self.goal = Some((self.cursor, self.chars.len(), col));
        self.moved();
    }
    /// A new line: like typing a space, it closes the word before it.
    pub(super) fn newline(&mut self) {
        self.record(EditKind::Typing);
        self.chars.insert(self.cursor, '\n');
        self.cursor += 1;
        self.open = None;
    }
    /// Replace the line `ls..le` (cursor at its end).
    pub(super) fn set_line(&mut self, ls: usize, le: usize, text: &str) {
        self.record(EditKind::Other);
        self.chars.splice(ls..le, text.chars());
        self.cursor = ls + text.chars().count();
    }
    /// Insert text at the cursor (a paste, an indent, a new list item): one undo step.
    pub fn insert(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.record(EditKind::Other);
        self.chars.splice(self.cursor..self.cursor, text.chars());
        self.cursor += text.chars().count();
    }
    /// Is the cursor on the first / last displayed row?
    pub(super) fn on_edge_row(&self, width: usize, last: bool) -> bool {
        let rows = wrap_rows(&self.chars, width);
        let r = self.visual_row(&rows);
        if last { r + 1 >= rows.len() } else { r == 0 }
    }
}

/// Which lines of a new-issue list are descriptions: indented deeper than the first
/// line (a line of only spaces counts by its spaces: a fresh description line).
pub fn issue_list_desc_lines(title: &str) -> Vec<bool> {
    let indent = |l: &str| l.chars().take_while(|c| c.is_whitespace()).count();
    let base = title.lines().next().map_or(0, indent);
    title.lines().enumerate().map(|(i, l)| i > 0 && indent(l) > base).collect()
}

/// Lines without their common indentation, blank lines at both ends dropped.
pub(super) fn dedent(lines: &[&str]) -> String {
    let indent = |l: &str| l.chars().take_while(|c| c.is_whitespace()).count();
    let min = lines.iter().filter(|l| !l.trim().is_empty()).map(|l| indent(l)).min().unwrap_or(0);
    let body: Vec<String> = lines.iter().map(|l| l.chars().skip(min.min(indent(l))).collect::<String>().trim_end().to_string()).collect();
    body.join("\n").trim_matches('\n').to_string()
}

/// A new-issue title starting with `- ` (or `* `): a list, one issue per line.
pub fn is_issue_list(title: &str) -> bool {
    let t = title.trim_start();
    t.starts_with("- ") || t.starts_with("* ") || t == "-" || t == "*"
}

/// Paste into the new-issue box: into the description when it has focus; into the
/// title, several lines either stay a list (a title starting with `- `) or are split
/// into the title (first line) and the description (the rest).
pub(super) fn paste_new_issue(ip: &mut InputPopup, text: &str) {
    if ip.in_body {
        return ip.body.insert(text);
    }
    let mut joined = ip.input.chars.clone();
    joined.splice(ip.input.cursor..ip.input.cursor, text.chars());
    let joined: String = joined.into_iter().collect();
    if is_issue_list(&joined) || !text.contains('\n') {
        return ip.input.insert(text);
    }
    let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
    ip.input.insert(first.trim_end());
    let rest = rest.trim_start_matches('\n');
    if !ip.body.chars.is_empty() && !rest.is_empty() {
        ip.body.cursor = ip.body.chars.len();
        ip.body.insert("\n");
    }
    ip.body.insert(rest);
    ip.in_body = !rest.is_empty();
}

