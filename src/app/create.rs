//! Creating issues (one or a list), pasting, renaming.
use super::*;

impl App {
    /// `n` (or `a`): ask for the title of a new issue (inserted below the cursor).
    pub(super) fn open_new_issue(&mut self) {
        if self.project.as_ref().is_none_or(|p| p.repos.is_empty()) {
            return self.error("No repository known yet — wait for the project to load");
        }
        let where_ = match self.focused_sep().and_then(|s| self.sep(s)) {
            Some(s) if !s.name.is_empty() => format!(" (top of \"{}\")", s.name),
            Some(_) => " (top of this group)".into(),
            None => String::new(),
        };
        self.input = Some(InputPopup { body: TextInput::new(""), in_body: false,
            kind: InputKind::NewIssue,
            item_id: String::new(),
            title: format!("New issue{where_}"),
            input: TextInput::new(""),
        });
    }

    /// Insert a placeholder issue below the cursor (or at the top of the group when
    /// on a separator) with milestone / status / label from the active filters, and
    /// queue its creation on GitHub.
    pub(super) fn create_issue(&mut self, title: &str, body: &str) {
        if title.is_empty() {
            return;
        }
        let rows = self.rows();
        let cur = self.list_cursor.min(rows.len().saturating_sub(1));
        let Some(p) = self.project.as_ref() else { return };
        let id_at = |r: &RowRef| if let RowRef::Item(i) = r { Some(p.items[*i].id.clone()) } else { None };
        // position: after which project item (global order), and separator to re-anchor
        let (after, reanchor): (Option<String>, Option<u64>) = match rows.get(cur) {
            Some(RowRef::Item(i)) | Some(RowRef::Extra(i)) => (Some(p.items[*i].id.clone()), None),
            Some(RowRef::Divider) | Some(RowRef::Section(..)) => (p.items.last().map(|i| i.id.clone()), None),
            Some(RowRef::Sep(sid)) => {
                let anchor = self.sep(*sid).and_then(|s| s.before.clone());
                let after = match &anchor {
                    Some(x) => p.index_of(x).and_then(|k| k.checked_sub(1)).map(|k| p.items[k].id.clone()),
                    None => rows.iter().rev().find_map(id_at).or_else(|| p.items.last().map(|i| i.id.clone())),
                };
                (after, Some(*sid))
            }
            None => (p.items.last().map(|i| i.id.clone()), None),
        };
        // repo: that of the nearest issue, else the first
        // (an empty project has no rows at all)
        let repo_name = rows[..(cur + 1).min(rows.len())]
            .iter()
            .rev()
            .chain(rows.iter())
            .find_map(|r| if let RowRef::Item(i) = r { p.items[*i].repo.clone() } else { None })
            .or_else(|| p.repos.first().map(|r| r.name.clone()));
        let Some(repo) = p.repo(repo_name.as_deref()) else { return self.error("No repository for the new issue") };
        let milestone = match self.filter_of(Focus::Milestones) {
            Filt::Is(m) => Some(m),
            _ => None,
        };
        let milestone_id = milestone.as_ref().and_then(|m| repo.milestones.iter().find(|x| &x.title == m)).map(|m| m.id.clone());
        let issue_type = match self.filter_of(Focus::Type) {
            Filt::Is(t) => p.issue_types.iter().find(|x| x.name == t),
            _ => None,
        };
        let labels: Vec<&LabelDef> = match self.filter_of(Focus::Labels) {
            Filt::Is(l) => repo.labels.iter().filter(|x| x.name == l).collect(),
            _ => vec![],
        };
        let status_name = match self.filter_of(Focus::Status) {
            Filt::Is(s) => Some(s),
            Filt::Missing => None, // "No status" view: keep it visible there
            Filt::Any => p.start_status().map(String::from),
        };
        let status = status_name.as_ref().and_then(|s| {
            let f = p.status_field.as_ref()?;
            Some((f.id.clone(), f.option_id(s)?, s.clone()))
        });
        // the section the issue is created in: the status section around the cursor
        // (its header above), else the status of the issue it goes after
        let section = rows[..(cur + 1).min(rows.len())]
            .iter()
            .rev()
            .find_map(|r| match r {
                RowRef::Section(c, _) => p.columns.get(*c).map(|c| c.name.clone()),
                _ => None,
            })
            .or_else(|| after.as_ref().and_then(|a| p.items.iter().find(|i| &i.id == a)).and_then(|i| i.status.clone()));
        self.temp_counter += 1;
        let (temp_item, temp_content) = (format!("tmp:item:{}", self.temp_counter), format!("tmp:content:{}", self.temp_counter));
        let item = Item {
            id: temp_item.clone(),
            content_id: Some(temp_content.clone()),
            kind: Kind::Issue,
            number: None,
            title: title.to_string(),
            body: body.to_string(),
            url: None,
            repo: Some(repo.name.clone()),
            closed: false,
            state_reason: None,
            milestone: milestone_id.as_ref().and(milestone.clone()),
            issue_type: issue_type.map(|t| t.name.clone()),
            labels: labels.iter().map(|l| Label { name: l.name.clone(), color: l.color.clone() }).collect(),
            assignees: vec![],
            author: Some(p.viewer.clone()).filter(|v| !v.is_empty()),
            // without a status field (Jira) the status follows later (a transition)
            status: status.as_ref().map(|s| s.2.clone()).or_else(|| p.status_field.is_none().then(|| section.clone()).flatten()),
            size: None,
            parent: None,
            sub_issues: None,
            comment_count: 0,
            updated_at: String::new(),
            created_at: String::new(),
            key: None,
            priority: None,
            versions: Vec::new(),
            status_name: None,
            body_source: None,
            rank: None,
            attachments: Vec::new(),
        };
        let op = RemoteOp::CreateIssue {
            temp_item: temp_item.clone(),
            temp_content,
            repo_id: repo.id.clone(),
            title: title.to_string(),
            body: body.to_string(),
            milestone_id,
            issue_type_id: issue_type.map(|t| t.id.clone()),
            label_ids: labels.iter().map(|l| l.id.clone()).collect(),
            project_id: p.id.clone(),
            status: status.map(|s| (s.0, s.1)),
            after_id: after.clone(),
            section,
        };
        let p = self.project.as_mut().unwrap();
        let pos = after.as_ref().and_then(|a| p.index_of(a)).map_or(0, |k| k + 1);
        p.items.insert(pos, item);
        if let Some(sid) = reanchor {
            if let Some(s) = self.seps.list.iter_mut().find(|s| s.id == sid) {
                s.before = Some(temp_item.clone());
            }
            self.save_seps();
        }
        self.send_op(op);
        if let Some(k) = self.row_index(&RowKey::Item(temp_item)) {
            self.list_cursor = k;
        }
        self.info("Creating issue… (e to add a description)");
    }

    /// What the new-issue box creates: Ok((title, description) per issue) = a title
    /// starting with `- ` is a list: each item line is an issue, the indented lines under
    /// it its description (markdown, indentation kept relative). Err((title, body)) =
    /// one issue.
    pub fn new_issue_plan(title: &str, body: &str) -> Result<Vec<(String, String)>, (String, String)> {
        fn bullet(l: &str) -> Option<&str> {
            l.strip_prefix("- ").or_else(|| l.strip_prefix("* ")).or_else(|| (l == "-" || l == "*").then_some("")).map(str::trim)
        }
        if is_issue_list(title) {
            let desc = issue_list_desc_lines(title);
            let mut items: Vec<(String, Vec<&str>)> = Vec::new();
            for (l, &is_desc) in title.lines().zip(&desc) {
                match items.last_mut() {
                    Some(last) if is_desc || (l.trim().is_empty() && !last.1.is_empty()) => last.1.push(l),
                    _ if l.trim().is_empty() => {}
                    _ => items.push((bullet(l.trim()).unwrap_or(l.trim()).to_string(), Vec::new())),
                }
            }
            Ok(items.into_iter().filter(|(t, _)| !t.is_empty()).map(|(t, d)| (t, dedent(&d))).collect())
        } else {
            let title = title.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
            Err((title, body.trim().to_string()))
        }
    }

    /// Limited writes (Jira): a few new issues at a time, within the rate limit.
    pub(super) fn create_refused(&mut self, title: &str, body: &str) -> Option<String> {
        self.read_only?;
        let n = Self::new_issue_plan(title, body).map_or(1, |t| t.len());
        // (each new issue is one write; a description goes with it)
        if n > CONFIRM_OVER {
            return Some(format!("Create at most {CONFIRM_OVER} issues at once here ({n} given)"));
        }
        let max = self.backend.writes_per_minute()?;
        self.write_times.retain(|t| t.elapsed() < Duration::from_secs(60));
        (self.write_times.len() + n > max).then(|| format!("{} writes in the last minute; try again in a moment", self.write_times.len()))
    }

    pub(super) fn submit_new_issues(&mut self, title: &str, body: &str) {
        match Self::new_issue_plan(title, body) {
            Ok(items) if items.is_empty() => {}
            Ok(items) => {
                for (t, body) in &items {
                    // each new issue gets focused, so the next one goes right below it
                    self.create_issue(t, body);
                }
                self.info(format!("Creating {} issues…", items.len()));
            }
            Err((title, body)) => self.create_issue(&title, &body),
        }
    }

    /// Text pasted into the terminal (bracketed paste): goes into the open input.
    pub fn on_paste(&mut self, text: &str) {
        self.on_paste_inner(text);
        // a pasted text ends the token being completed (or starts one)
        self.update_completion();
    }

    pub(super) fn on_paste_inner(&mut self, text: &str) {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        if let Some(ip) = self.input.as_mut() {
            if ip.kind == InputKind::NewIssue {
                return paste_new_issue(ip, &text);
            }
            let multi = matches!(ip.kind, InputKind::Comment | InputKind::Body);
            let text = if multi { text } else { text.lines().map(str::trim).collect::<Vec<_>>().join(" ") };
            ip.input.insert(&text);
        } else if self.search_active {
            self.search.push_str(text.lines().next().unwrap_or(""));
        } else if let Some(pp) = self.popup.as_mut() {
            pp.filter.push_str(text.lines().next().unwrap_or(""));
            pp.cursor = 0;
        }
    }

    /// Replace a placeholder id everywhere (items, separators, selection, undo).
    pub(super) fn rename_item(&mut self, from: &str, to: &str, content: Option<&str>) {
        if let Some(it) = self.project.as_mut().and_then(|p| p.items.iter_mut().find(|i| i.id == from)) {
            it.id = to.to_string();
            if let Some(c) = content {
                it.content_id = Some(c.to_string());
            }
        }
        let mut seps_changed = false;
        for s in self.seps.list.iter_mut() {
            if s.before.as_deref() == Some(from) {
                s.before = Some(to.to_string());
                seps_changed = true;
            }
        }
        if seps_changed {
            self.save_seps();
        }
        if self.selected.remove(from) {
            self.selected.insert(to.to_string());
        }
        let ren = |x: &mut String| {
            if x == from {
                *x = to.to_string();
            }
        };
        for group in self.undo.iter_mut() {
            for c in group.changes.iter_mut() {
                match c {
                    Change::Status { item, .. }
                    | Change::Size { item, .. }
                    | Change::Milestone { item, .. }
                    | Change::Versions { item, .. }
                    | Change::IssueType { item, .. }
                    | Change::Labels { item, .. }
                    | Change::Assignee { item, .. }
                    | Change::Closed { item, .. }
                    | Change::Text { item, .. } => ren(item),
                    Change::Move { item, after } => {
                        ren(item);
                        if let Some(a) = after {
                            ren(a);
                        }
                    }
                    Change::Link { item, other, .. } => {
                        ren(item);
                        ren(other);
                    }
                    Change::MilestoneOpen { .. } => {}
                }
            }
        }
    }

}
