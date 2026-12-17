//! Key handling per panel and the guards in front of remote writes.
use super::*;

impl App {
    pub fn on_key(&mut self, k: KeyEvent) {
        self.on_key_inner(k);
        self.update_more();
    }

    pub(super) fn on_key_inner(&mut self, k: KeyEvent) {
        // A pending question: "y" answers it (the edit may still meet the next question),
        // any other key drops the edit.
        if let Some(Confirm { changes, record_undo, ask, answered, from_undo, .. }) = self.confirm.take() {
            if k.code == KeyCode::Char('y') {
                if ask == ASK_RATE {
                    // a new minute starts: the next `writes_per_minute` writes go without asking
                    self.write_times.clear();
                }
                self.confirmed = answered | ask;
                let was_undo = from_undo.is_some();
                self.undoing = from_undo;
                let n = self.apply_group(changes, record_undo);
                self.confirmed = 0;
                self.undoing = None;
                if self.confirm.is_none() {
                    self.info(if was_undo { format!("Undone ({n} change{})", if n == 1 { "" } else { "s" }) } else { "Sent".into() });
                }
            } else if let Some(after) = from_undo {
                // nothing happened: the undo stays available
                self.push_undo(UndoGroup { changes, after });
                self.info("Not undone");
            } else {
                self.info("Not sent");
                // an edited description goes back into the editor: nothing typed is lost
                if let [Change::Text { item, body, .. }] = changes.as_slice() {
                    let edited = self.project.as_ref().and_then(|p| p.items.iter().find(|i| &i.id == item)).is_some_and(|it| &it.body != body);
                    if edited && self.focused_id().as_deref() == Some(item.as_str()) {
                        self.open_body_editor();
                        if let Some(ip) = self.input.as_mut() {
                            ip.input = TextInput::new(body);
                        }
                        self.info("Not sent; the edited description is still here");
                    }
                }
            }
            return;
        }
        if self.input.is_some() {
            return self.input_key(k);
        }
        if self.popup.is_some() {
            return self.popup_key(k);
        }
        if self.help {
            self.help = false;
            return;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        if ctrl && k.code == KeyCode::Char('c') {
            self.quit = true;
            return;
        }
        if self.group_prefix {
            let n = self.groups().len();
            match k.code {
                KeyCode::Char(c @ '0'..='9') => {
                    self.group_prefix = false;
                    self.move_to_group(c as usize - '0' as usize);
                }
                KeyCode::Char('j') | KeyCode::Down => self.group_cursor = (self.group_cursor + 1).min(n.saturating_sub(1)),
                KeyCode::Char('k') | KeyCode::Up => self.group_cursor = self.group_cursor.saturating_sub(1),
                KeyCode::Enter => {
                    self.group_prefix = false;
                    self.move_to_group(self.group_cursor);
                }
                _ => self.group_prefix = false,
            }
            return;
        }
        if self.search_active {
            match k.code {
                KeyCode::Esc => {
                    self.search_active = false;
                    self.clear_search();
                    return;
                }
                KeyCode::Enter | KeyCode::Down | KeyCode::Up => self.search_active = false,
                KeyCode::Backspace => {
                    self.search.pop();
                }
                KeyCode::Char(c) => self.search.push(c),
                _ => {}
            }
            self.list_cursor = 0;
            return;
        }
        if k.code != KeyCode::Char('q') {
            self.quit_armed = false;
        }

        // Global keys
        match k.code {
            KeyCode::Char('q') => {
                if self.pending > 0 && !self.quit_armed {
                    self.quit_armed = true;
                    self.error(format!("{} change(s) still syncing — press q again to quit anyway", self.pending));
                } else {
                    self.quit = true;
                }
                return;
            }
            KeyCode::Char('?') => {
                self.help = true;
                return;
            }
            KeyCode::Char('R') => {
                self.reload();
                self.info("Refreshing…");
                return;
            }
            KeyCode::Char('/') => {
                self.focus = Focus::List;
                self.search_active = true;
                return;
            }
            // Pressing a panel's number again jumps back to the issue list.
            KeyCode::Char(c @ '1'..='5') => {
                let panel = SIDEBAR[c as usize - '1' as usize];
                if self.focus == panel {
                    self.focus = Focus::List;
                } else {
                    self.focus = panel;
                    self.last_sidebar = panel;
                }
                return;
            }
            KeyCode::Char('0') => {
                self.focus = Focus::List;
                return;
            }
            KeyCode::Char('6') => {
                self.focus = if self.focus == Focus::Detail { Focus::List } else { Focus::Detail };
                return;
            }
            KeyCode::Tab | KeyCode::BackTab => {
                let i = CYCLE.iter().position(|&f| f == self.focus).unwrap_or(0);
                let n = CYCLE.len();
                let j = if k.code == KeyCode::Tab { (i + 1) % n } else { (i + n - 1) % n };
                self.focus = CYCLE[j];
                if SIDEBAR.contains(&self.focus) {
                    self.last_sidebar = self.focus;
                }
                return;
            }
            _ => {}
        }

        match self.focus {
            f if SIDEBAR.contains(&f) => self.sidebar_key(f, k),
            Focus::Detail => self.detail_key(k),
            _ => self.list_key(k),
        }
    }

    /// `d` on a milestone: close it (with confirmation), or reopen a closed one.
    pub(super) fn milestone_done(&mut self) {
        let Some(Filt::Is(title)) = self
            .entries(Focus::Milestones)
            .get(self.cursor(Focus::Milestones))
            .map(|e| e.filter.clone())
        else {
            return self.info("Pick a milestone to mark as done");
        };
        let Some(p) = &self.project else { return };
        let ms = p.milestones();
        let Some(pos) = ms.iter().position(|(t, _)| *t == title) else { return };
        if !ms[pos].1 {
            if self.apply_group(vec![Change::MilestoneOpen { title: title.clone(), open: true }], true) > 0 {
                self.info(format!("Reopened milestone {title}"));
            }
            return;
        }
        let open_issues = p
            .items
            .iter()
            .filter(|i| !i.closed && i.milestone.as_deref() == Some(title.as_str()))
            .count();
        let next = (pos + 1..ms.len()).find(|&i| ms[i].1).map(|i| ms[i].0.clone());
        let opt = |name: String, value: String, color| PopOpt { name, value: Some(value), color, checked: false };
        let mut options = Vec::new();
        if open_issues == 0 {
            options.push(opt("Mark as done".into(), "close".into(), theme::GREEN));
        } else {
            let s = if open_issues == 1 { "" } else { "s" };
            if let Some(next) = &next {
                options.push(opt(
                    format!("Move {open_issues} open issue{s} to {next}, then mark as done"),
                    format!("move:{next}"),
                    theme::GREEN,
                ));
            }
            options.push(opt(
                format!("Mark as done anyway ({open_issues} open issue{s} stay)"),
                "close".into(),
                theme::PEACH,
            ));
        }
        self.popup_offset = 0;
        self.popup = Some(Popup {
            kind: PopupKind::CloseMilestone,
            title: format!("Mark milestone {title} as done?"),
            options,
            filter: String::new(),
            cursor: 0,
            targets: vec![title],
            initial: HashSet::new(),
            col: 0,
            gcursor: 0,
            top: vec![],
            more: None,
            mixed_initial: HashSet::new(),
            mixed: HashSet::new(),
            link_refs: Vec::new(),
        });
    }

    pub(super) fn sidebar_key(&mut self, f: Focus, k: KeyEvent) {
        if let Some(why) = self.read_only {
            if f == Focus::Milestones && matches!(k.code, KeyCode::Char('d' | 'n')) {
                return self.info(why);
            }
        }
        if k.code == KeyCode::Char('-') && k.modifiers.is_empty() {
            // fold the panel (back to the list) or unfold it for good
            if self.collapsed.remove(&f) {
                return self.info("Panel unfolded");
            }
            self.collapsed.insert(f);
            self.focus = Focus::List;
            return self.info("Panel folded (it opens while focused; - there unfolds it)");
        }
        if f == Focus::Milestones && k.code == KeyCode::Char('d') {
            return self.milestone_done();
        }
        if f == Focus::Milestones && k.code == KeyCode::Char('n') {
            return self.new_milestone();
        }
        let n = self.entries(f).len();
        let c = self.cursor(f);
        let new = match k.code {
            KeyCode::Char('j') | KeyCode::Down => (c + 1).min(n.saturating_sub(1)),
            KeyCode::Char('k') | KeyCode::Up => c.saturating_sub(1),
            KeyCode::Char('g') | KeyCode::Home => 0,
            KeyCode::Char('G') | KeyCode::End => n.saturating_sub(1),
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
                self.focus = Focus::List;
                return;
            }
            _ => return,
        };
        if new != c {
            self.set_cursor(f, new);
            self.list_cursor = 0;
        }
    }

    pub(super) fn detail_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let half = (self.list_height / 2).max(1) as u16;
        match k.code {
            KeyCode::Char('j') | KeyCode::Down => self.detail_scroll += 1,
            KeyCode::Char('k') | KeyCode::Up => self.detail_scroll = self.detail_scroll.saturating_sub(1),
            KeyCode::Char('d') if ctrl => self.detail_scroll += half,
            KeyCode::Char('u') if ctrl => self.detail_scroll = self.detail_scroll.saturating_sub(half),
            KeyCode::Char('g') => self.detail_scroll = 0,
            KeyCode::Char('O') => self.open_popup(PopupKind::Attachments),
            KeyCode::Esc | KeyCode::Char('h') | KeyCode::Left => self.focus = Focus::List,
            _ => self.list_key(k),
        }
    }

    pub(super) fn list_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        if let Some(why) = self.read_only {
            let rename = k.code == KeyCode::Char('r') && k.modifiers.is_empty() && self.focused_sep().is_none();
            let plain = !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT);
            let field = match k.code {
                KeyCode::Char('m' | 'M' | '<' | '>') if plain => Some("milestone"),
                KeyCode::Char('t') if plain => Some("labels"),
                KeyCode::Char('a' | 'A') if plain => Some("assignee"),
                KeyCode::Char('L') if plain => Some("links"),
                KeyCode::Char('s' | 'd') if plain && self.focus == Focus::List => Some("status"),
                // on a board, x moves into the closed column (on a separator it deletes it)
                KeyCode::Char('x') if plain && self.focus == Focus::List && self.board_columns() && self.focused_sep().is_none() => Some("status"),
                _ => None,
            };
            if let Some(field) = field {
                if let Err(e) = self.may_write(field) {
                    return self.info(e);
                }
            } else if k.code == KeyCode::Char('n') && plain {
                if let Err(e) = self.backend.check_write("", "create") {
                    return self.info(e);
                }
            } else if k.code == KeyCode::Char('c') && plain && self.focused_sep().is_none() {
                // a comment goes to the issue under the cursor
                let cid = self.focused().and_then(|it| it.content_id.clone());
                let ok = cid.ok_or_else(|| "No issue under the cursor".to_string()).and_then(|c| self.backend.check_write(&c, "comments"));
                if let Err(e) = ok {
                    return self.info(e);
                }
            } else if matches!(k.code, KeyCode::Char('e' | 'E')) && plain && self.focused_sep().is_none() {
                // e: the description; E ($EDITOR): the title and the description
                let cid = self.focused().and_then(|it| it.content_id.clone());
                let ok = cid.ok_or_else(|| "No issue under the cursor".to_string()).and_then(|c| {
                    let title = k.code == KeyCode::Char('E') && self.backend.check_write(&c, "title").is_ok();
                    if title { Ok(()) } else { self.backend.check_write(&c, "description") }
                });
                if let Err(e) = ok {
                    return self.info(e);
                }
            } else if rename {
                if let Err(e) = self.may_write_title() {
                    return self.info(e);
                }
            } else if is_rank_key(k) && !self.allowed_read_only(k) {
                // moving issues = ranking them: only if the backend allows it for each
                if self.focused_sep().is_some() && self.selected.is_empty() {
                    // a whole group moves with its separator: its issues decide
                    let ids = self.group_ids_at_cursor();
                    let p = self.project.as_ref();
                    let refused = ids.iter().find_map(|id| {
                        let cid = p?.items.iter().find(|i| &i.id == id)?.content_id.clone().unwrap_or_default();
                        self.backend.check_write(&cid, "rank").err()
                    });
                    if let Some(e) = refused {
                        return self.info(e);
                    }
                } else if let Err(e) = self.may_rank() {
                    return self.info(e);
                }
            } else if k.code == KeyCode::Char('u') && k.modifiers.is_empty() {
                // undo: allowed; the changes it makes pass the same checks
            } else if !self.allowed_read_only(k) {
                return self.info(why);
            }
        }
        // Below the divider: issues outside the filters can be edited, not ordered.
        if self.cursor_in_extras() {
            let structural = match k.code {
                KeyCode::Char('J' | 'K' | '-' | ',' | 'n') => true,
                KeyCode::Char(c) if ")!@#$%^&*(".contains(c) => true,
                KeyCode::Char('j' | 'k') => ctrl,
                KeyCode::Up | KeyCode::Down => ctrl || shift,
                _ => false,
            };
            if structural {
                return self.info("Outside the filters — change the filters to reorder or group this issue");
            }
        }
        let before = self.list_cursor;
        self.list_key_inner(k);
        // never rest on the divider line
        if matches!(self.view_rows().get(self.list_cursor), Some(RowRef::Divider)) {
            let n = self.view_rows().len();
            self.list_cursor = if self.list_cursor < before || self.list_cursor + 1 >= n {
                self.list_cursor.saturating_sub(1)
            } else {
                self.list_cursor + 1
            };
        }
    }

    /// Keys that work in read-only mode: moving around, selecting, copying, opening,
    /// and local-only groups. A list of what is allowed, so a key added later is
    /// refused until someone decides it is safe.
    /// Read-only backend with allowed writes: may the focused issue's title change?
    pub(super) fn may_write_title(&self) -> Result<(), String> {
        if !self.selected.is_empty() {
            return Err("Rename works on one issue: clear the selection first".into());
        }
        let it = self.focused().ok_or("No issue under the cursor")?;
        let cid = it.content_id.as_deref().ok_or("This issue can't be renamed")?;
        self.backend.check_write(cid, "title")
    }

    /// Read-only backend: only title changes that the backend allows, nothing else.
    pub(super) fn limited_writes_ok(&self, changes: &[Change]) -> Result<(), String> {
        let p = self.project.as_ref().ok_or("not loaded")?;
        for c in changes {
            match c {
                Change::Text { item, title, body } => {
                    let it = p.items.iter().find(|i| &i.id == item).ok_or("issue vanished")?;
                    let cid = it.content_id.as_deref().unwrap_or("");
                    if &it.title != title {
                        self.backend.check_write(cid, "title")?;
                    }
                    if &it.body != body {
                        self.backend.check_write(cid, "description")?;
                    }
                }
                Change::Move { item, .. }
                | Change::Versions { item, .. }
                | Change::Labels { item, .. }
                | Change::Assignee { item, .. }
                | Change::Status { item, .. } => {
                    let it = p.items.iter().find(|i| &i.id == item).ok_or("issue vanished")?;
                    let field = match c {
                        Change::Move { .. } => "rank",
                        Change::Status { .. } => "status",
                        Change::Versions { .. } => "milestone",
                        Change::Assignee { .. } => "assignee",
                        _ => "labels",
                    };
                    self.backend.check_write(it.content_id.as_deref().unwrap_or(""), field)?;
                }
                Change::Link { item, other, .. } => {
                    for id in [item, other] {
                        let it = p.items.iter().find(|i| &i.id == id).ok_or("issue vanished")?;
                        self.backend.check_write(it.content_id.as_deref().unwrap_or(""), "links")?;
                    }
                }
                _ => return Err(self.read_only.unwrap_or(crate::jira::READ_ONLY).into()),
            }
        }
        Ok(())
    }

    /// Read-only backend with allowed writes: may the issues a move would take (the
    /// selection, else the focused issue) be ranked?
    pub(super) fn may_rank(&self) -> Result<(), String> {
        self.may_write("rank")
    }

    /// May `field` of the target issues (the selection, else the focused issue) change?
    pub(super) fn may_write(&self, field: &str) -> Result<(), String> {
        let p = self.project.as_ref().ok_or("not loaded")?;
        let ids: Vec<String> = if self.selected.is_empty() { self.focused_id().into_iter().collect() } else { self.selected.iter().cloned().collect() };
        if ids.is_empty() {
            return Err("No issue under the cursor".into());
        }
        for id in ids {
            let it = p.items.iter().find(|i| i.id == id).ok_or("issue vanished")?;
            self.backend.check_write(it.content_id.as_deref().unwrap_or(""), field)?;
        }
        Ok(())
    }

    /// A question when saving a description would also change parts lazyissue can't
    /// show (Jira markup without a markdown form): the first line asks, the others are
    /// those lines (`- ` now, `+ ` after).
    pub(super) fn description_loss(&self, changes: &[Change]) -> Option<String> {
        let p = self.project.as_ref()?;
        changes.iter().find_map(|c| {
            let Change::Text { item, body, .. } = c else { return None };
            let it = p.items.iter().find(|i| &i.id == item).filter(|it| &it.body != body)?;
            let lines = self.backend.body_loss(it.content_id.as_deref()?)?;
            let n = lines.len();
            Some(format!(
                "{}: saving also changes markup lazyissue can't show ({n} line{}). Send?\n{}",
                it.display_id(),
                if n == 1 { "" } else { "s" },
                lines.join("\n")
            ))
        })
    }

    /// Display ids of the issues a group of changes touches (in order, once each).
    pub(super) fn changed_keys(&self, changes: &[Change]) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for c in changes {
            let ids: Vec<&String> = match c {
                Change::Text { item, .. } | Change::Move { item, .. } => vec![item],
                Change::Status { item, .. }
                | Change::Milestone { item, .. }
                | Change::Versions { item, .. }
                | Change::IssueType { item, .. }
                | Change::Labels { item, .. }
                | Change::Assignee { item, .. }
                | Change::Closed { item, .. } => vec![item],
                // a link changes both issues
                Change::Link { item, other, .. } => vec![item, other],
                _ => continue,
            };
            for id in ids {
                let shown = self.project.as_ref().and_then(|p| p.items.iter().find(|i| &i.id == id)).map(|i| i.display_id()).unwrap_or_else(|| id.clone());
                if !out.contains(&shown) {
                    out.push(shown);
                }
            }
        }
        out
    }

    pub(super) fn allowed_read_only(&self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let on_sep = self.focused_sep().is_some();
        // Moving only a separator line changes nothing but its local position.
        let sep_only = on_sep && self.selected.is_empty();
        match k.code {
            KeyCode::Up | KeyCode::Down if shift && !ctrl => sep_only,
            KeyCode::Up | KeyCode::Down => !ctrl && !shift,
            KeyCode::Char('J' | 'K') => sep_only && !ctrl,
            KeyCode::Char('j' | 'k') => !ctrl,
            KeyCode::Char('d' | 'u') => ctrl,
            KeyCode::Char('g' | 'G' | 'h' | 'l' | ' ' | 'V' | 'C' | 'y' | 'o' | 'O') => true,
            KeyCode::Home | KeyCode::End | KeyCode::Left | KeyCode::Right | KeyCode::Enter | KeyCode::Esc => true,
            // separators are local: create, rename, delete
            KeyCode::Char('-') => true,
            KeyCode::Char('x' | 'r') | KeyCode::Delete => on_sep,
            _ => false,
        }
    }

    pub(super) fn list_key_inner(&mut self, k: KeyEvent) {
        if let Some(RowRef::Section(c, _)) = self.view_rows().get(self.list_cursor).copied() {
            match k.code {
                KeyCode::Char(' ') | KeyCode::Enter => return self.toggle_section(c),
                // a header is not an issue: it can't be moved
                KeyCode::Char('J' | 'K') => return,
                KeyCode::Up | KeyCode::Down if k.modifiers.intersects(KeyModifiers::SHIFT | KeyModifiers::CONTROL) => return,
                KeyCode::Char('j' | 'k') if k.modifiers.contains(KeyModifiers::CONTROL) => return,
                _ => {}
            }
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let n = self.view_rows().len();
        let half = (self.list_height / 2).max(1);
        let on_sep = self.focused_sep();
        match k.code {
            KeyCode::Char('k') if ctrl => self.move_to_group_edge(false),
            KeyCode::Char('j') if ctrl => self.move_to_group_edge(true),
            // Shift+↑/↓ = K/J (reorder), Ctrl+↑/↓ = Ctrl+K/J (top/bottom of group)
            KeyCode::Up if ctrl => self.move_to_group_edge(false),
            KeyCode::Down if ctrl => self.move_to_group_edge(true),
            KeyCode::Up if k.modifiers.contains(KeyModifiers::SHIFT) => self.move_focused(false),
            KeyCode::Down if k.modifiers.contains(KeyModifiers::SHIFT) => self.move_focused(true),
            KeyCode::Char('-') => self.separator_key(),
            KeyCode::Char('n') => self.open_new_issue(),
            KeyCode::Char('T') => self.open_popup(PopupKind::Type),
            KeyCode::Char('a' | 'A') if self.read_only.is_none() => self.info("Assigning works with Jira only (so far)"),
            KeyCode::Char('a') => self.open_popup(PopupKind::Assignee),
            KeyCode::Char('A') => self.assign_to_me(),
            // GitHub has no typed links: a reference in a comment is its way
            KeyCode::Char('L') if !self.is_jira() => self.info("Links are a Jira feature. On GitHub, mention the issue in a comment: c, then # to pick it"),
            KeyCode::Char('L') => self.open_link_popup(),
            KeyCode::Char(',') => {
                if self.focused_id().is_some() || !self.selected.is_empty() {
                    self.group_prefix = true;
                    // preselect the group the cursor is in
                    let rows = self.rows();
                    self.group_cursor = rows[..(self.list_cursor + 1).min(rows.len())]
                        .iter()
                        .filter(|r| matches!(r, RowRef::Sep(_)))
                        .count();
                }
            }
            // Shift+digit on a US layout
            KeyCode::Char(c) if ")!@#$%^&*(".contains(c) => {
                self.move_to_group(")!@#$%^&*(".find(c).unwrap());
            }
            KeyCode::Char('x') | KeyCode::Delete if on_sep.is_some() => self.delete_separator(on_sep.unwrap()),
            KeyCode::Char('r') if on_sep.is_some() => self.rename_separator(on_sep.unwrap()),
            KeyCode::Char('j') | KeyCode::Down => self.list_cursor = (self.list_cursor + 1).min(n.saturating_sub(1)),
            KeyCode::Char('k') | KeyCode::Up => self.list_cursor = self.list_cursor.saturating_sub(1),
            KeyCode::Char('d') if ctrl => self.list_cursor = (self.list_cursor + half).min(n.saturating_sub(1)),
            KeyCode::Char('u') if ctrl => self.list_cursor = self.list_cursor.saturating_sub(half),
            KeyCode::Char('g') | KeyCode::Home => self.list_cursor = 0,
            KeyCode::Char('G') | KeyCode::End => self.list_cursor = n.saturating_sub(1),
            KeyCode::Char('h') | KeyCode::Left => self.focus = self.last_sidebar,
            KeyCode::Char('l') if ctrl => self.copy_url(),
            KeyCode::Char('l') | KeyCode::Right | KeyCode::Enter => self.focus = Focus::Detail,
            KeyCode::Char(' ') if on_sep.is_some() => {
                // on a separator: select all issues of its group (or unselect if all are)
                let ids = self.group_ids_at_cursor();
                if !ids.is_empty() && ids.iter().all(|id| self.selected.contains(id)) {
                    for id in &ids {
                        self.selected.remove(id);
                    }
                } else {
                    self.selected.extend(ids);
                }
            }
            KeyCode::Char(' ') => {
                if let Some(id) = self.focused_id() {
                    if !self.selected.remove(&id) {
                        self.selected.insert(id);
                    }
                }
                self.list_cursor = (self.list_cursor + 1).min(n.saturating_sub(1));
            }
            KeyCode::Char('V') => {
                let vis = self.visible();
                let ids: Vec<String> = vis.iter().map(|&i| self.item(i).id.clone()).collect();
                if ids.iter().all(|id| self.selected.contains(id)) {
                    for id in ids {
                        self.selected.remove(&id);
                    }
                } else {
                    self.selected.extend(ids);
                }
            }
            KeyCode::Esc => {
                if !self.selected.is_empty() {
                    self.selected.clear();
                } else if !self.search.is_empty() {
                    self.clear_search();
                }
            }
            KeyCode::Char('J') => self.move_focused(true),
            KeyCode::Char('K') => self.move_focused(false),
            KeyCode::Char('d') => self.resolve(false),
            KeyCode::Char('D') => self.open_popup(PopupKind::MilestoneDone),
            KeyCode::Char('x') => self.resolve(true),
            KeyCode::Char('C') => self.copy_markdown(),
            KeyCode::Char('y') => self.copy_url(),
            KeyCode::Char('o') => self.open_browser(),
            KeyCode::Char('O') => self.open_popup(PopupKind::Attachments),
            KeyCode::Char('m') => self.open_popup(PopupKind::Milestone),
            KeyCode::Char('M') | KeyCode::Char('>') => self.step_milestone(1),
            KeyCode::Char('<') => self.step_milestone(-1),
            KeyCode::Char('t') => self.open_popup(PopupKind::Labels),
            KeyCode::Char('s') => self.open_popup(PopupKind::Status),
            KeyCode::Char('z') => self.open_popup(PopupKind::Size),
            KeyCode::Char('u') => self.undo(),
            KeyCode::Char('r') => self.open_input(InputKind::Rename),
            KeyCode::Char('c') => self.open_input(InputKind::Comment),
            KeyCode::Char('e') => self.open_body_editor(),
            KeyCode::Char('E') => {
                if let Some(it) = self.focused() {
                    if matches!(it.kind, Kind::Issue | Kind::PullRequest) {
                        self.editor_for = Some(it.id.clone());
                    } else {
                        self.error("Only issues and PRs can be edited");
                    }
                }
            }
            _ => {}
        }
    }
}
