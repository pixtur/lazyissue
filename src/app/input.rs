//! Text boxes: titles, comments, descriptions, milestones; completion.
use super::*;

impl App {
    /// Called by the main loop after the external editor returns.
    pub(super) fn open_input(&mut self, kind: InputKind) {
        self.editor_scroll = 0;
        let Some(it) = self.focused() else { return };
        if !matches!(it.kind, Kind::Issue | Kind::PullRequest) {
            return self.error("Only issues and PRs support this");
        }
        let num = it.number.map(|n| format!("#{n}")).unwrap_or_default();
        let (title, text) = match kind {
            InputKind::Rename => (format!("Rename {num}"), it.title.clone()),
            InputKind::Comment => (format!("Comment on {num}"), String::new()),
            InputKind::NewMilestone | InputKind::MilestoneDue | InputKind::Separator | InputKind::Body | InputKind::NewIssue => return,
        };
        self.input = Some(InputPopup { body: TextInput::new(""), in_body: false, kind, item_id: it.id.clone(), title, input: TextInput::new(&text) });
    }

    pub(super) fn input_key(&mut self, k: KeyEvent) {
        // Ctrl+X Ctrl+E (as in bash): continue in $VISUAL / $EDITOR. Ctrl+E alone is
        // the end of the line. After Ctrl+X any other key works as usual.
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let external = self.input.as_ref().is_some_and(|ip| matches!(ip.kind, InputKind::Comment | InputKind::Body));
        if std::mem::take(&mut self.ctrl_x) && ctrl && k.code == KeyCode::Char('e') && external {
            self.compose_external = true;
            return;
        }
        if ctrl && k.code == KeyCode::Char('x') && external {
            self.ctrl_x = true;
            return self.info("Ctrl+X: Ctrl+E continues in your editor");
        }
        // Alt+A: the word at the cursor goes on the personal word list
        if k.modifiers.contains(KeyModifiers::ALT) && matches!(k.code, KeyCode::Char('a') | KeyCode::Char('A')) {
            return self.add_spell_word();
        }
        // Ctrl+T (F7, Word's spelling key): the spelling language of a prose box
        let prose = self.input.as_ref().is_some_and(|ip| {
            matches!(ip.kind, InputKind::Comment | InputKind::Rename | InputKind::Body | InputKind::NewIssue)
        });
        if prose && ((ctrl && k.code == KeyCode::Char('t')) || k.code == KeyCode::F(7)) {
            return self.spell_cycle();
        }
        if !self.completion_key(k) {
            self.input_key_inner(k);
        }
        self.update_completion();
    }

    /// Keys of an open completion list: ↑/↓ (Ctrl+P/N) move, Tab / Enter insert, Esc
    /// closes it (the text box stays). Returns false for every other key.
    pub(super) fn completion_key(&mut self, k: KeyEvent) -> bool {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let Some(c) = self.completion.as_mut() else { return false };
        let n = c.items.len();
        match k.code {
            KeyCode::Down => c.cursor = (c.cursor + 1).min(n.saturating_sub(1)),
            KeyCode::Char('n') if ctrl => c.cursor = (c.cursor + 1).min(n.saturating_sub(1)),
            KeyCode::Up => c.cursor = c.cursor.saturating_sub(1),
            KeyCode::Char('p') if ctrl => c.cursor = c.cursor.saturating_sub(1),
            KeyCode::Esc => {
                self.completion_off = Some(c.start);
                self.completion = None;
            }
            KeyCode::Tab | KeyCode::Enter if !k.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) => self.accept_completion(),
            _ => return false,
        }
        true
    }

    /// Insert the chosen entry in place of the token; an entry that can't be inserted
    /// (two people with one name) says why and stays open.
    pub(super) fn accept_completion(&mut self) {
        let Some(c) = self.completion.as_ref() else { return };
        let Some(cand) = c.items.get(c.cursor).cloned() else { return };
        let start = c.start;
        match cand.insert {
            Err(why) => self.info(why),
            Ok(text) => {
                let Some(t) = self.input.as_mut().and_then(completion_box_mut) else { return };
                if start > t.cursor {
                    return;
                }
                let (chars, cursor) = crate::complete::apply(&t.chars, start, t.cursor, &text);
                t.replace(chars, cursor);
                self.completion = None;
            }
        }
    }

    /// People a mention can name: the tracker's list (Jira: people seen in the scope),
    /// else the logins of the loaded issues and comments (GitHub).
    pub(super) fn mention_people(&self) -> Vec<crate::complete::Person> {
        use crate::complete::Person;
        let mut out: Vec<Person> = match self.backend.mention_people() {
            Some(list) => list.into_iter().map(|(name, login)| Person { name, login }).collect(),
            None => {
                let mut logins: Vec<String> = Vec::new();
                if let Some(p) = &self.project {
                    logins.extend(p.items.iter().flat_map(|i| i.assignees.iter().cloned().chain(i.author.clone())));
                    logins.push(p.viewer.clone());
                }
                for c in self.comments.values() {
                    if let CommentState::Loaded(cs) = c {
                        logins.extend(cs.iter().map(|c| c.author.clone()));
                    }
                }
                logins.retain(|l| !l.is_empty() && l != "ghost" && !l.contains(char::is_whitespace));
                logins.sort_by_key(|l| l.to_lowercase());
                logins.dedup();
                logins.into_iter().map(|l| Person { name: l.clone(), login: Some(l) }).collect()
            }
        };
        out.sort_by_key(|p| p.name.to_lowercase());
        out
    }

    /// Open, update or close the completion list for the token before the cursor.
    pub(super) fn update_completion(&mut self) {
        use crate::complete::{self, Trigger};
        let tok = self.input.as_ref().and_then(completion_box).and_then(|t| complete::token_at(&t.chars, t.cursor));
        let Some(tok) = tok else {
            self.completion = None;
            self.completion_off = None;
            return;
        };
        if self.completion_off == Some(tok.start) {
            self.completion = None;
            return;
        }
        self.completion_off = None;
        let items = match tok.trigger {
            Trigger::Person => complete::people(&self.mention_people(), &tok.query, self.is_jira()),
            Trigger::Issue => {
                let Some(p) = &self.project else { return self.completion = None };
                // the issue the text belongs to (a new issue: the one at the cursor)
                let id = self.input.as_ref().map(|ip| ip.item_id.clone()).filter(|i| !i.is_empty()).or_else(|| self.focused_id());
                let repo = id.and_then(|id| p.items.iter().find(|i| i.id == id)).and_then(|i| i.repo.clone());
                complete::issues(&p.items, &tok.query, repo.as_deref(), complete::LIMIT)
            }
        };
        if items.is_empty() {
            self.completion = None;
            return;
        }
        let cursor = match &self.completion {
            Some(c) if c.start == tok.start => c.cursor.min(items.len() - 1),
            _ => 0,
        };
        self.completion = Some(Completion { trigger: tok.trigger, start: tok.start, items, cursor });
    }

    pub(super) fn input_key_inner(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let Some(ip) = self.input.as_mut() else { return };
        if ip.kind == InputKind::Body {
            return self.body_key(k);
        }
        if ip.kind == InputKind::NewIssue {
            return self.new_issue_key(k);
        }
        match k.code {
            KeyCode::Esc => self.input = None,
            // Comment: Enter = newline; Ctrl+Enter (kitty protocol), Alt+Enter or Ctrl+S = send
            KeyCode::Enter if ip.kind == InputKind::Comment && (ctrl || alt) => self.submit_input(),
            KeyCode::Char('s') if ctrl && ip.kind == InputKind::Comment => self.submit_input(),
            KeyCode::Enter if ip.kind == InputKind::Comment => ip.input.newline(),
            // by displayed line in every box (a long title wraps too)
            KeyCode::Up => ip.input.up_visual(self.input_wrap),
            KeyCode::Down => ip.input.down_visual(self.input_wrap),
            KeyCode::Enter => self.submit_input(),
            _ => {
                ip.input.key(k);
            }
        }
    }

    /// The new-issue box: a title, below it the description (hidden while the title is
    /// a `- ` list). Enter in the title creates (in a list: the next item); in the
    /// description it is a new line. Ctrl+Enter, Alt+Enter and Ctrl+S always create.
    pub(super) fn new_issue_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let w = self.input_wrap;
        let Some(ip) = self.input.as_mut() else { return };
        let list = is_issue_list(&ip.input.text());
        if list {
            ip.in_body = false;
        }
        match k.code {
            KeyCode::Esc => self.input = None,
            KeyCode::Enter if ctrl || alt => self.submit_input(),
            KeyCode::Char('s') if ctrl => self.submit_input(),
            KeyCode::Enter if ip.in_body => ip.body.newline(),
            // a list: Enter = next item / next description line; an empty description
            // line becomes an item; Tab / Shift+Tab turn an item into a description
            // line of the item above and back
            KeyCode::Enter if list => {
                let inp = &mut ip.input;
                let (ls, le) = (inp.line_start(inp.cursor), inp.line_end(inp.cursor));
                let line: String = inp.chars[ls..le].iter().collect();
                let row = inp.chars[..ls].iter().filter(|&&c| c == '\n').count();
                let is_desc = issue_list_desc_lines(&inp.text()).get(row).copied().unwrap_or(false);
                let shift = k.modifiers.contains(KeyModifiers::SHIFT);
                if is_desc && line.trim().is_empty() {
                    inp.set_line(ls, le, "- ");
                } else if is_desc || shift {
                    let lead: String = if is_desc { line.chars().take_while(|c| c.is_whitespace()).collect() } else { "  ".into() };
                    inp.cursor = le;
                    inp.insert(&format!("\n{lead}"));
                } else if !matches!(line.trim(), "-" | "*" | "") {
                    inp.cursor = le;
                    inp.insert("\n- ");
                }
            }
            KeyCode::Tab | KeyCode::BackTab if list => {
                let inp = &mut ip.input;
                let (ls, le) = (inp.line_start(inp.cursor), inp.line_end(inp.cursor));
                let line: String = inp.chars[ls..le].iter().collect();
                let row = inp.chars[..ls].iter().filter(|&&c| c == '\n').count();
                let is_desc = issue_list_desc_lines(&inp.text()).get(row).copied().unwrap_or(false);
                let t = line.trim_start();
                if k.code == KeyCode::Tab && !is_desc && row > 0 {
                    let rest = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).unwrap_or(if matches!(t, "-" | "*") { "" } else { t });
                    inp.set_line(ls, le, &format!("  {rest}"));
                } else if k.code == KeyCode::BackTab && is_desc {
                    let rest = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")).unwrap_or(t);
                    inp.set_line(ls, le, &format!("- {rest}"));
                }
            }
            KeyCode::Enter => self.submit_input(),
            KeyCode::Tab | KeyCode::BackTab if !list => ip.in_body = k.code == KeyCode::Tab,
            KeyCode::Up if ip.in_body && ip.body.on_edge_row(w, false) => ip.in_body = false,
            KeyCode::Down if !ip.in_body && !list && ip.input.on_edge_row(w, true) => ip.in_body = true,
            KeyCode::Up if ip.in_body => ip.body.up_visual(w),
            KeyCode::Down if ip.in_body => ip.body.down_visual(w),
            KeyCode::Up => ip.input.up_visual(w),
            KeyCode::Down => ip.input.down_visual(w),
            _ if ip.in_body => {
                ip.body.key(k);
            }
            _ => {
                ip.input.key(k);
            }
        }
    }

    pub(super) fn open_body_editor(&mut self) {
        let Some(it) = self.focused() else { return };
        if !matches!(it.kind, Kind::Issue | Kind::PullRequest) {
            return self.error("Only issues and PRs can be edited");
        }
        let body = it.body.replace("\r\n", "\n");
        let num = it.number.map(|n| format!("#{n}")).unwrap_or_default();
        let (item_id, title) = (it.id.clone(), format!("Edit description · {num} {}", it.title));
        if it.content_id.as_deref().and_then(|c| self.backend.body_loss(c)).is_some() {
            self.info("This description has markup lazyissue can't show: saving asks first, showing what would change");
        }
        let mut input = TextInput::new(&body);
        input.cursor = 0;
        self.editor_original = body;
        self.editor_scroll = 0;
        self.editor_esc_armed = false;
        self.input = Some(InputPopup { body: TextInput::new(""), in_body: false, kind: InputKind::Body, item_id, title, input });
    }

    pub(super) fn body_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let alt = k.modifiers.contains(KeyModifiers::ALT);
        let page = self.editor_height.saturating_sub(2).max(1);
        let modified = self.input_text().is_some_and(|t| t != self.editor_original);
        if k.code != KeyCode::Esc {
            self.editor_esc_armed = false;
        }
        let Some(ip) = self.input.as_mut() else { return };
        match k.code {
            KeyCode::Esc => {
                if modified && !self.editor_esc_armed {
                    self.editor_esc_armed = true;
                    self.error("Unsaved changes — Esc again to discard, Ctrl+S to save");
                } else {
                    self.input = None;
                }
            }
            KeyCode::Enter if ctrl || alt => self.save_body(),
            KeyCode::Char('s') if ctrl => self.save_body(),
            KeyCode::Enter => ip.input.newline(),
            KeyCode::Up => ip.input.up_visual(self.input_wrap),
            KeyCode::Down => ip.input.down_visual(self.input_wrap),
            KeyCode::PageUp => (0..page).for_each(|_| ip.input.up_visual(self.input_wrap)),
            KeyCode::PageDown => (0..page).for_each(|_| ip.input.down_visual(self.input_wrap)),
            KeyCode::Tab => {
                ip.input.insert("  ");
            }
            _ => {
                ip.input.key(k);
            }
        }
    }

    pub(super) fn save_body(&mut self) {
        let Some(ip) = self.input.take() else { return };
        let body = ip.input.text();
        if body == self.editor_original {
            return self.info("No changes");
        }
        let Some(it) = self.project.as_ref().and_then(|p| p.items.iter().find(|i| i.id == ip.item_id)) else {
            return;
        };
        let title = it.title.clone();
        let num = it.number.map(|n| format!("#{n}")).unwrap_or_default();
        // refused or asking first: that message stays
        if self.apply_group(vec![Change::Text { item: ip.item_id, title, body }], true) > 0 {
            self.info(format!("Saved description of {num}"));
        }
    }

    /// Text came back from $EDITOR for the input popup.
    pub fn set_input_text(&mut self, text: &str) {
        if let Some(ip) = self.input.as_mut() {
            let t: Vec<char> = text.trim_end().chars().collect();
            let end = t.len();
            ip.input.replace(t, end); // one undo step: Ctrl+Z brings back the text before
            self.completion = None;
        }
    }

    pub fn input_text(&self) -> Option<String> {
        self.input.as_ref().map(|ip| ip.input.text())
    }

    /// Suggest the next version after the highest "vX.Y" milestone.
    pub(super) fn suggest_milestone(&self) -> String {
        let Some(p) = &self.project else { return String::new() };
        let mut best: Option<Vec<u64>> = None;
        for (t, _) in p.milestones() {
            let core = t.trim_start_matches(['v', 'V']);
            let parts: Option<Vec<u64>> = core.split('.').map(|x| x.parse().ok()).collect();
            if let Some(v) = parts.filter(|v| !v.is_empty()) {
                if best.as_ref().map_or(true, |b| v > *b) {
                    best = Some(v);
                }
            }
        }
        match best {
            Some(mut v) => {
                *v.last_mut().unwrap() += 1;
                format!("v{}", v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join("."))
            }
            None => String::new(),
        }
    }

    pub(super) fn new_milestone(&mut self) {
        if self.project.is_none() {
            return;
        }
        let text = self.suggest_milestone();
        self.input = Some(InputPopup { body: TextInput::new(""), in_body: false,
            kind: InputKind::NewMilestone,
            item_id: String::new(),
            title: "New milestone".into(),
            input: TextInput::new(&text),
        });
    }

    pub(super) fn submit_milestone_input(&mut self, ip: InputPopup) {
        let text = ip.input.text().trim().to_string();
        let Some(p) = &self.project else { return };
        match ip.kind {
            InputKind::NewMilestone => {
                if text.is_empty() {
                    return;
                }
                if p.milestones().iter().any(|(t, _)| *t == text) {
                    self.input = Some(ip);
                    return self.error(format!("Milestone {text} already exists"));
                }
                self.input = Some(InputPopup { body: TextInput::new(""), in_body: false,
                    kind: InputKind::MilestoneDue,
                    title: format!("Due date for {text} (optional)"),
                    item_id: text,
                    input: TextInput::default(),
                });
            }
            _ => {
                let valid = text.is_empty()
                    || (text.len() == 10
                        && text.chars().enumerate().all(|(i, c)| if i == 4 || i == 7 { c == '-' } else { c.is_ascii_digit() }));
                if !valid {
                    self.input = Some(ip);
                    return self.error("Use YYYY-MM-DD, or leave empty");
                }
                // Create in the repo that holds most of the project's items.
                let mut counts: HashMap<&str, usize> = HashMap::new();
                for it in &p.items {
                    if let Some(r) = &it.repo {
                        *counts.entry(r.as_str()).or_default() += 1;
                    }
                }
                let Some(repo) = counts.into_iter().max_by_key(|(_, c)| *c).map(|(r, _)| r.to_string()) else {
                    return self.error("No repository found");
                };
                let title = ip.item_id;
                let due = (!text.is_empty()).then_some(text);
                let (backend, tx) = (self.backend.clone(), self.msg_tx.clone());
                self.info(format!("Creating milestone {title}…"));
                self.rt.spawn(async move {
                    let r = backend
                        .create_milestone(&repo, &title, due.as_deref())
                        .await
                        .map_err(|e| format!("{e:#}"));
                    let _ = tx.send(Msg::MilestoneCreated(repo, r));
                });
            }
        }
    }

    pub(super) fn submit_input(&mut self) {
        let Some(ip) = self.input.take() else { return };
        if matches!(ip.kind, InputKind::NewMilestone | InputKind::MilestoneDue) {
            return self.submit_milestone_input(ip);
        }
        if ip.kind == InputKind::Separator {
            return self.submit_separator(ip);
        }
        if ip.kind == InputKind::NewIssue {
            let (title, body) = (ip.input.text(), ip.body.text());
            if let Some(why) = self.create_refused(&title, &body) {
                // the text stays in the box
                self.input = Some(ip);
                return self.info(why);
            }
            return self.submit_new_issues(&title, &body);
        }
        let text = ip.input.text().trim().to_string();
        let Some(p) = self.project.as_mut() else { return };
        let Some(it) = p.items.iter_mut().find(|i| i.id == ip.item_id) else { return };
        let num = it.number.map(|n| format!("#{n}")).unwrap_or_default();
        match ip.kind {
            InputKind::Rename => {
                if text.is_empty() || text == it.title.trim() {
                    return;
                }
                let body = it.body.clone();
                if self.apply_group(vec![Change::Text { item: ip.item_id, title: text, body }], true) > 0 {
                    self.info(format!("Renamed {num}"));
                }
            }
            InputKind::NewMilestone | InputKind::MilestoneDue | InputKind::Separator | InputKind::Body | InputKind::NewIssue => {}
            InputKind::Comment => {
                if text.is_empty() {
                    return;
                }
                let Some(cid) = it.content_id.clone() else { return };
                it.comment_count += 1;
                let author = if p.viewer.is_empty() { "me".to_string() } else { p.viewer.clone() };
                if let Some(CommentState::Loaded(cs)) = self.comments.get_mut(&ip.item_id) {
                    cs.push(Comment { author, body: text.clone(), created_at: "just now".into() });
                }
                self.send_op(RemoteOp::AddComment { content_id: cid, body: text });
                self.info(format!("Commented on {num}"));
            }
        }
    }

    pub fn finish_edit(&mut self, id: &str, original: &str, edited: &str) {
        if edited.trim_end() == original.trim_end() {
            self.info("No changes");
            return;
        }
        let mut lines = edited.splitn(2, '\n');
        let title = lines.next().unwrap_or("").trim().to_string();
        let body = lines.next().unwrap_or("").trim_start_matches('\n').trim_end().to_string();
        if title.is_empty() {
            self.error("Empty title — edit discarded");
            return;
        }
        if self.apply_group(vec![Change::Text { item: id.to_string(), title, body }], true) > 0 {
            self.info("Saved title/body");
        }
    }

    // ───────────────────────── keys ─────────────────────────

}
