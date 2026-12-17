//! A small text editor for the input boxes, and helpers for issue lists in a title.
use super::*;

/// Minimal single-buffer text editor (cursor in chars).
#[derive(Default)]
pub struct TextInput {
    pub chars: Vec<char>,
    pub cursor: usize,
    /// Column kept by up/down: (the cursor and text length it belongs to, column).
    /// Any other move or edit changes one of them and so forgets it.
    goal: Option<(usize, usize, usize)>,
}

impl TextInput {
    pub fn new(s: &str) -> Self {
        let chars: Vec<char> = s.chars().collect();
        Self { cursor: chars.len(), chars, goal: None }
    }
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }
    /// Returns true if the key was consumed.
    pub(super) fn key(&mut self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        match k.code {
            KeyCode::Left => self.cursor = self.cursor.saturating_sub(1),
            KeyCode::Right => self.cursor = (self.cursor + 1).min(self.chars.len()),
            KeyCode::Home => self.cursor = self.line_start(self.cursor),
            KeyCode::Char('a') if ctrl => self.cursor = self.line_start(self.cursor),
            KeyCode::End => self.cursor = self.line_end(self.cursor),
            KeyCode::Backspace => {
                if self.cursor > 0 {
                    self.cursor -= 1;
                    self.chars.remove(self.cursor);
                }
            }
            KeyCode::Delete => {
                if self.cursor < self.chars.len() {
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
                self.chars.drain(i..self.cursor);
                self.cursor = i;
            }
            KeyCode::Char('u') if ctrl => {
                let ls = self.line_start(self.cursor);
                self.chars.drain(ls..self.cursor);
                self.cursor = ls;
            }
            KeyCode::Char(c) if !ctrl => {
                self.chars.insert(self.cursor, c);
                self.cursor += 1;
            }
            _ => return false,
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
    }
    pub(super) fn newline(&mut self) {
        self.chars.insert(self.cursor, '\n');
        self.cursor += 1;
    }
    /// Replace the line `ls..le` (cursor at its end).
    pub(super) fn set_line(&mut self, ls: usize, le: usize, text: &str) {
        self.chars.splice(ls..le, text.chars());
        self.cursor = ls + text.chars().count();
    }
    pub fn insert(&mut self, text: &str) {
        for c in text.chars() {
            self.chars.insert(self.cursor, c);
            self.cursor += 1;
        }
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

