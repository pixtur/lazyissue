//! Popups (status, milestone, labels, links, …), copying and opening links.
use super::*;

impl App {
    /// `L` (Jira): link the selected (or focused) issues to another loaded issue. First
    /// the issue (searched like the `#` completion), then the link type and direction.
    pub(super) fn open_link_popup(&mut self) {
        let targets = self.targets();
        let Some(p) = &self.project else { return };
        if targets.is_empty() {
            return self.info("No issue under the cursor");
        }
        if p.link_types.is_empty() {
            return self.info("No link types loaded from Jira (links need \"links\" in jira.writes.fields; R reloads)");
        }
        let (mut options, mut refs) = (Vec::new(), Vec::new());
        for it in p.items.iter().filter(|i| !targets.contains(&i.id) && i.content_id.is_some()) {
            let Some(n) = it.number.filter(|&n| n > 0) else { continue };
            options.push(PopOpt { name: format!("{}  {}", it.display_id(), it.title), value: Some(it.id.clone()), color: theme::TEXT, checked: false });
            refs.push((n, it.key.clone(), it.title.clone()));
        }
        let title = format!("Link {} to …", self.subject(&targets));
        self.link_to = None;
        self.popup_offset = 0;
        self.popup = Some(Popup {
            kind: PopupKind::LinkTarget,
            title,
            options,
            filter: String::new(),
            cursor: 0,
            targets,
            initial: HashSet::new(),
            col: 0,
            gcursor: 0,
            top: vec![],
            more: None,
            mixed_initial: HashSet::new(),
            mixed: HashSet::new(),
            link_refs: refs,
        });
    }

    /// The second step of `L`: every link type of Jira in both directions, e.g.
    /// "blocks PROJ-7" and "is blocked by PROJ-7".
    pub(super) fn open_link_type_popup(&mut self, targets: Vec<String>, other: String) {
        let Some(p) = &self.project else { return };
        let Some(o) = p.items.iter().find(|i| i.id == other) else { return };
        let shown = o.display_id();
        let mut options = Vec::new();
        for t in &p.link_types {
            options.push(PopOpt { name: format!("{} {shown}", t.outward), value: Some(format!("out:{}", t.name)), color: theme::BLUE, checked: false });
            if t.inward != t.outward {
                options.push(PopOpt { name: format!("{} {shown}", t.inward), value: Some(format!("in:{}", t.name)), color: theme::SAPPHIRE, checked: false });
            }
        }
        let title = format!("{} …", self.subject(&targets));
        self.link_to = Some(other);
        self.popup_offset = 0;
        self.popup = Some(Popup {
            kind: PopupKind::LinkType,
            title,
            options,
            filter: String::new(),
            cursor: 0,
            targets,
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

    /// Send the links picked with `L`: through the write checks (allowlists, the
    /// question for many issues, the rate limit), without an undo entry.
    pub(super) fn apply_links(&mut self, targets: &[String], other: &str, value: &str) {
        let (outward, name) = match value.split_once(':') {
            Some(("out", n)) => (true, n),
            Some(("in", n)) => (false, n),
            _ => return,
        };
        let Some(p) = &self.project else { return };
        let Some(lt) = p.link_types.iter().find(|t| t.name == name).cloned() else { return };
        let shown = p.items.iter().find(|i| i.id == other).map(|i| i.display_id()).unwrap_or_default();
        let changes: Vec<Change> = targets
            .iter()
            .filter(|t| t.as_str() != other)
            .map(|t| Change::Link { item: t.clone(), other: other.to_string(), link_type: name.to_string(), outward })
            .collect();
        let verb = if outward { lt.outward } else { lt.inward };
        let subj = self.subject(targets);
        if self.apply_group(changes, false) > 0 {
            self.info(format!("Linked: {subj} {verb} {shown} (a link can't be undone here; remove it in Jira)"));
        }
    }

    pub(super) fn open_popup(&mut self, kind: PopupKind) {
        let targets = self.targets();
        let Some(p) = &self.project else { return };
        if targets.is_empty() {
            return;
        }
        let first = p.items.iter().find(|i| i.id == targets[0]).unwrap();
        let none = |label: &str| PopOpt {
            name: label.into(),
            value: None,
            color: theme::OVERLAY0,
            checked: false,
        };
        let mut short: (Vec<usize>, usize) = (vec![], 0);
        let mut mixed: HashSet<usize> = HashSet::new();
        let (title, options, current): (&str, Vec<PopOpt>, Option<String>) = match kind {
            PopupKind::CloseMilestone | PopupKind::LinkTarget | PopupKind::LinkType => return,
            PopupKind::Attachments => return self.open_attachments(),
            PopupKind::Status | PopupKind::Size => {
                let (field, cur, title) = if kind == PopupKind::Status {
                    (&p.status_field, first.status.clone(), "Status")
                } else {
                    (&p.size_field, first.size.clone(), "Size")
                };
                match field {
                    // a board (Jira): its columns, moved into with transitions
                    None if kind == PopupKind::Status && !p.columns.is_empty() => {
                        let o: Vec<PopOpt> = p
                            .columns
                            .iter()
                            .filter(|c| c.name != crate::jira::OFF_BOARD)
                            .map(|c| PopOpt { name: c.name.clone(), value: Some(c.name.clone()), color: theme::role_color(c.role), checked: false })
                            .collect();
                        (title, o, cur)
                    }
                    None => {
                        self.error(format!("Project has no {title} field"));
                        return;
                    }
                    Some(field) => {
                        let mut o = vec![none("(none)")];
                        for n in field.names() {
                            let color = if kind == PopupKind::Status {
                                theme::status_color(p, Some(&n))
                            } else {
                                theme::size_color(p, &n)
                            };
                            o.push(PopOpt { name: n.clone(), value: Some(n), color, checked: false });
                        }
                        (title, o, cur)
                    }
                }
            }
            PopupKind::Milestone | PopupKind::MilestoneDone => {
                let done = kind == PopupKind::MilestoneDone;
                let mut o = if done { vec![] } else { vec![none("(none)")] };
                // latest first, like the panel
                for (t, open) in p.milestones().into_iter().rev() {
                    if open || done || first.milestone.as_deref() == Some(&t) {
                        o.push(PopOpt {
                            name: t.clone(),
                            value: Some(t),
                            color: if open { theme::BLUE } else { theme::OVERLAY0 },
                            checked: false,
                        });
                    }
                }
                (if done { "Mark as done in milestone" } else { "Milestone" }, o, first.milestone.clone())
            }
            PopupKind::Type => {
                if p.issue_types.is_empty() {
                    self.error("This organization has no issue types");
                    return;
                }
                let mut o = vec![none("(none)")];
                for t in &p.issue_types {
                    o.push(PopOpt {
                        name: t.name.clone(),
                        value: Some(t.name.clone()),
                        color: theme::type_color(&t.color),
                        checked: false,
                    });
                }
                ("Type", o, first.issue_type.clone())
            }
            PopupKind::Assignee => {
                // you first, then everyone assigned in this project (by name)
                let me = (!p.viewer.is_empty()).then(|| p.viewer.clone());
                let mut people: Vec<String> = p.items.iter().flat_map(|i| i.assignees.iter().cloned()).collect();
                people.sort_by_key(|n| n.to_lowercase());
                people.dedup();
                people.retain(|n| Some(n) != me.as_ref());
                let mut o = vec![none("(nobody)")];
                for n in me.iter().chain(&people) {
                    let label = if Some(n) == me.as_ref() { format!("{n} (me)") } else { n.clone() };
                    o.push(PopOpt { name: label, value: Some(n.clone()), color: theme::TEXT, checked: false });
                }
                // the current assignee: ● all targets, ◐ some of them
                let items: Vec<&Item> = p.items.iter().filter(|i| targets.contains(&i.id)).collect();
                for (i, opt) in o.iter_mut().enumerate() {
                    let has = |it: &&Item| it.assignees.first() == opt.value.as_ref();
                    if items.iter().all(has) {
                        opt.checked = true;
                    } else if items.iter().any(has) {
                        mixed.insert(i);
                    }
                }
                ("Assign to", o, first.assignees.first().cloned())
            }
            PopupKind::Labels => {
                let items: Vec<&Item> = p.items.iter().filter(|i| targets.contains(&i.id)).collect();
                let mut o: Vec<PopOpt> = p
                    .labels()
                    .into_iter()
                    .map(|l| PopOpt {
                        checked: items.iter().all(|i| i.labels.iter().any(|x| x.name == l.name)),
                        name: l.name.clone(),
                        value: Some(l.name),
                        color: theme::label_color(&l.color),
                    })
                    .collect();
                // some targets have it, not all: partly checked
                mixed = (0..o.len())
                    .filter(|&i| !o[i].checked && items.iter().any(|it| it.labels.iter().any(|l| l.name == o[i].name)))
                    .collect();
                // Many labels: the most used in the current list (sorted by name, like the
                // rest), those on the targets, then "show all N…". Typing searches all.
                let filters = self.active_filters();
                let mut count: HashMap<&str, usize> = HashMap::new();
                for it in p.items.iter().filter(|it| self.matches(it, Some(Focus::Labels), &filters)) {
                    for l in &it.labels {
                        *count.entry(l.name.as_str()).or_default() += 1;
                    }
                }
                if o.len() > POPUP_LABELS + 3 {
                    let mut by_use: Vec<usize> = (0..o.len()).filter(|&i| count.contains_key(o[i].name.as_str())).collect();
                    by_use.sort_by_key(|&i| std::cmp::Reverse(count[o[i].name.as_str()]));
                    let on_targets = |i: &usize| items.iter().any(|it| it.labels.iter().any(|l| l.name == o[*i].name));
                    let mut top: Vec<usize> = by_use.into_iter().take(POPUP_LABELS).collect();
                    top.extend((0..o.len()).filter(on_targets));
                    top.sort();
                    top.dedup();
                    let n = o.len();
                    short = (top, n);
                    o.push(PopOpt { name: format!("show all {n}…"), value: None, color: theme::OVERLAY0, checked: false });
                }
                ("Labels", o, None)
            }
        };
        let cursor = options
            .iter()
            .position(|o| o.value.is_some() && o.value == current)
            .unwrap_or(0);
        let initial = options
            .iter()
            .filter(|o| o.checked)
            .filter_map(|o| o.value.clone())
            .collect();
        let suffix = if targets.len() > 1 { format!(" · {} items", targets.len()) } else { String::new() };
        self.popup_offset = 0;
        let (top, more) = if short.0.is_empty() { (vec![], None) } else { (short.0, Some(short.1)) };
        self.popup = Some(Popup {
            kind,
            title: format!("{title}{suffix}"),
            options,
            filter: String::new(),
            cursor,
            targets,
            initial,
            col: 0,
            gcursor: 0,
            top,
            more,
            mixed_initial: mixed.clone(),
            mixed,
            link_refs: Vec::new(),
        });
    }

    /// Groups of `milestone`'s list (other filters as now, moved issues left out):
    /// (group number, name, issue count).
    pub fn milestone_groups(&self, milestone: &Option<String>, exclude: &[String]) -> Vec<(usize, String, usize)> {
        let rows = self.rows_for(&self.filters_for_milestone(milestone), exclude);
        let mut out = vec![(0, String::new(), 0)];
        for r in rows {
            match r {
                RowRef::Sep(s) => out.push((out.len(), self.sep(s).map(|x| x.name.clone()).unwrap_or_default(), 0)),
                RowRef::Item(_) => out.last_mut().unwrap().2 += 1,
                RowRef::Divider | RowRef::Extra(_) | RowRef::Section(..) => {}
            }
        }
        out
    }

    pub(super) fn filters_for_milestone(&self, milestone: &Option<String>) -> Vec<(Focus, Filt)> {
        let mut f = self.active_filters();
        for (focus, filt) in f.iter_mut() {
            if *focus == Focus::Milestones {
                *filt = match milestone {
                    Some(m) => Filt::Is(m.clone()),
                    None => Filt::Missing,
                };
            }
        }
        f
    }

    /// Set the milestone of `targets` and place them at the top of group `n` of
    /// that milestone's list (one undo step). Separator `n` is re-anchored to them.
    pub(super) fn move_to_milestone_group(&mut self, targets: &[String], milestone: Option<String>, n: usize) {
        let rows = self.rows_for(&self.filters_for_milestone(&milestone), targets);
        let seps: Vec<u64> = rows.iter().filter_map(|r| if let RowRef::Sep(s) = r { Some(*s) } else { None }).collect();
        let start = if n == 0 {
            0
        } else {
            match seps.get(n - 1).and_then(|s| rows.iter().position(|r| *r == RowRef::Sep(*s))) {
                Some(k) => k + 1,
                None => return self.error(format!("No group {n} there")),
            }
        };
        let Some(p) = &self.project else { return };
        let id_at = |r: &RowRef| if let RowRef::Item(i) = r { Some(p.items[*i].id.clone()) } else { None };
        // first issue at/after the group start → insert before it; else after the last issue
        let next = rows[start.min(rows.len())..].iter().find_map(id_at);
        let mut after: Option<String> = match &next {
            Some(x) => {
                let order: Vec<&String> = p.items.iter().map(|i| &i.id).filter(|id| !targets.contains(id)).collect();
                let k = order.iter().position(|id| *id == x).unwrap_or(0);
                k.checked_sub(1).map(|k| order[k].clone())
            }
            None => rows.iter().rev().find_map(id_at),
        };
        if next.is_none() && after.is_none() {
            // empty list: nothing to order against
            after = None;
        }
        let mut changes: Vec<Change> =
            targets.iter().map(|id| Change::Milestone { item: id.clone(), to: milestone.clone() }).collect();
        if next.is_some() || after.is_some() {
            for id in targets {
                changes.push(Change::Move { item: id.clone(), after: after.clone() });
                after = Some(id.clone());
            }
        }
        let subj = self.subject(targets);
        let name = milestone.clone().unwrap_or_else(|| self.no_milestone_label().into());
        let group = if n == 0 {
            String::new()
        } else {
            match seps.get(n - 1).and_then(|s| self.sep(*s)) {
                Some(s) if !s.name.is_empty() => format!(" › {}", s.name),
                _ => format!(" › group {n}"),
            }
        };
        self.apply_group(changes, true);
        if n > 0 {
            if let (Some(sid), Some(first)) = (seps.get(n - 1), targets.first()) {
                if let Some(s) = self.seps.list.iter_mut().find(|s| s.id == *sid) {
                    s.before = Some(first.clone());
                }
                self.save_seps();
            }
        }
        self.info(format!("Moved {subj} to {name}{group}"));
    }

    pub(super) fn confirm_popup(&mut self) {
        let Some(pp) = self.popup.take() else { return };
        let vis = pp.visible();
        if pp.kind == PopupKind::Attachments {
            if let Some(url) = vis.get(pp.cursor).and_then(|&i| pp.options[i].value.clone()) {
                self.open_url(&url);
            }
            return;
        }
        if matches!(pp.kind, PopupKind::LinkTarget | PopupKind::LinkType) {
            let Some(value) = vis.get(pp.cursor).and_then(|&i| pp.options[i].value.clone()) else { return };
            if pp.kind == PopupKind::LinkTarget {
                return self.open_link_type_popup(pp.targets, value);
            }
            let Some(other) = self.link_to.take() else { return };
            return self.apply_links(&pp.targets, &other, &value);
        }
        if pp.kind == PopupKind::CloseMilestone {
            let Some(value) = vis.get(pp.cursor).and_then(|&i| pp.options[i].value.clone()) else { return };
            let title = pp.targets[0].clone();
            let mut changes = Vec::new();
            let mut toast = format!("Marked milestone {title} as done");
            if let Some(next) = value.strip_prefix("move:") {
                let ids: Vec<String> = self
                    .project
                    .as_ref()
                    .map(|p| {
                        p.items
                            .iter()
                            .filter(|i| !i.closed && i.milestone.as_deref() == Some(title.as_str()))
                            .map(|i| i.id.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                toast = format!("Moved {} to {next}, marked {title} as done", self.subject(&ids));
                for id in ids {
                    changes.push(Change::Milestone { item: id, to: Some(next.to_string()) });
                }
            }
            changes.push(Change::MilestoneOpen { title, open: false });
            if self.apply_group(changes, true) > 0 {
                self.info(toast);
            }
            return;
        }
        let mut changes = Vec::new();
        let toast: String;
        if pp.multi() {
            let now: HashSet<String> = pp
                .options
                .iter()
                .filter(|o| o.checked)
                .filter_map(|o| o.value.clone())
                .collect();
            let added: Vec<&String> = now.difference(&pp.initial).collect();
            // removed: was on all or some targets, now plainly off (a partly checked
            // option that wasn't touched stays as it is)
            let still_mixed: HashSet<&String> = pp.mixed.iter().filter_map(|&i| pp.options[i].value.as_ref()).collect();
            let was_mixed: HashSet<String> = pp.mixed_initial.iter().filter_map(|&i| pp.options[i].value.clone()).collect();
            let removed: HashSet<&String> =
                pp.initial.iter().chain(&was_mixed).filter(|v| !now.contains(*v) && !still_mixed.contains(v)).collect();
            let p = self.project.as_ref().unwrap();
            for id in &pp.targets {
                let Some(it) = p.items.iter().find(|i| &i.id == id) else { continue };
                let mut to: Vec<String> = it
                    .labels
                    .iter()
                    .map(|l| l.name.clone())
                    .filter(|n| !removed.contains(n))
                    .collect();
                for a in &added {
                    if !to.contains(a) {
                        to.push((*a).clone());
                    }
                }
                changes.push(Change::Labels { item: id.clone(), to });
            }
            // sorted by name ("−" is several bytes: sort by the names, then add the sign)
            let mut parts: Vec<(&str, &str)> = added.iter().map(|a| ("+", a.as_str())).collect();
            parts.extend(removed.iter().map(|r| ("−", r.as_str())));
            parts.sort_by(|a, b| a.1.cmp(b.1));
            let parts: Vec<String> = parts.into_iter().map(|(sign, name)| format!("{sign}{name}")).collect();
            toast = if parts.is_empty() {
                String::new()
            } else {
                format!("Labels on {}: {}", self.subject(&pp.targets), parts.join(" "))
            };
        } else {
            let Some(&i) = vis.get(pp.cursor) else { return };
            let value = pp.options[i].value.clone();
            if pp.kind == PopupKind::Milestone && pp.gcursor > 0 {
                return self.move_to_milestone_group(&pp.targets, value, pp.gcursor - 1);
            }
            if pp.kind == PopupKind::MilestoneDone {
                // milestone + done as one undo step; never reopens
                let mut changes: Vec<Change> = pp
                    .targets
                    .iter()
                    .map(|id| Change::Milestone { item: id.clone(), to: value.clone() })
                    .collect();
                if let Some((done, false)) = self.resolve_changes(&pp.targets, false) {
                    changes.extend(done);
                }
                let subj = self.subject(&pp.targets);
                if self.apply_group(changes, true) > 0 {
                    self.info(format!("Done in {}: {subj}", value.unwrap_or_default()));
                } else {
                    self.info(format!("{subj} already done in {}", value.unwrap_or_default()));
                }
                return;
            }
            for id in &pp.targets {
                let (item, to) = (id.clone(), value.clone());
                changes.push(match pp.kind {
                    PopupKind::Status => Change::Status { item, to },
                    PopupKind::Size => Change::Size { item, to },
                    PopupKind::Type => Change::IssueType { item, to },
                    PopupKind::Assignee => Change::Assignee { item, to },
                    _ => Change::Milestone { item, to },
                });
            }
            let subj = self.subject(&pp.targets);
            toast = match (pp.kind, &value) {
                (PopupKind::Milestone, Some(v)) => format!("Moved {subj} to {v}"),
                (PopupKind::Milestone, None) => format!("Removed milestone from {subj}"),
                (PopupKind::Type, Some(v)) => format!("{subj} is now a {v}"),
                (PopupKind::Type, None) => format!("Cleared type of {subj}"),
                (PopupKind::Status, Some(v)) => format!("Set {subj} to {v}"),
                (PopupKind::Status, None) => format!("Cleared status of {subj}"),
                (PopupKind::Assignee, Some(v)) => format!("Assigned {subj} to {v}"),
                (PopupKind::Assignee, None) => format!("Unassigned {subj}"),
                (_, Some(v)) => format!("Sized {subj} as {v}"),
                (_, None) => format!("Cleared size of {subj}"),
            };
        }
        let n = self.apply_group(changes, true);
        if n > 0 && !toast.is_empty() {
            self.info(toast);
        }
    }

    pub(super) fn popup_key(&mut self, k: KeyEvent) {
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let Some(pp) = self.popup.as_mut() else { return };
        // "show all N…": Space / Enter open the whole list (the cursor stays on that row)
        if matches!(k.code, KeyCode::Char(' ') | KeyCode::Enter) && pp.visible().get(pp.cursor).is_some_and(|&i| pp.is_more(i)) {
            pp.expand();
            return;
        }
        let n = pp.visible().len();
        if pp.kind == PopupKind::Milestone {
            let groups = pp
                .visible()
                .get(pp.cursor)
                .map(|&i| pp.options[i].value.clone())
                .map(|v| {
                    let t = pp.targets.clone();
                    (v, t)
                });
            let gcount = groups.map(|(v, t)| self.milestone_groups(&v, &t).len()).unwrap_or(0);
            let pp = self.popup.as_mut().unwrap();
            match k.code {
                KeyCode::Right | KeyCode::Tab if pp.col == 0 => {
                    pp.col = 1;
                    pp.gcursor = pp.gcursor.max(1).min(gcount);
                    return;
                }
                KeyCode::Left | KeyCode::BackTab if pp.col == 1 => {
                    pp.col = 0;
                    pp.gcursor = 0;
                    return;
                }
                KeyCode::Char('j') | KeyCode::Down if pp.col == 1 => {
                    pp.gcursor = (pp.gcursor + 1).min(gcount);
                    return;
                }
                KeyCode::Char('k') | KeyCode::Up if pp.col == 1 => {
                    pp.gcursor = pp.gcursor.saturating_sub(1);
                    return;
                }
                KeyCode::Char('l') if pp.col == 1 => return,
                           KeyCode::Esc | KeyCode::Char('h') if pp.col == 1 => {
                    pp.col = 0;
                    pp.gcursor = 0;
                    return;
                }
                KeyCode::Char(c @ '0'..='9') if pp.col == 1 => {
                    let d = c as usize - '0' as usize;
                    if d < gcount {
                        pp.gcursor = d + 1;
                        self.confirm_popup();
                    }
                    return;
                }
                KeyCode::Char(_) | KeyCode::Backspace if pp.col == 1 => return,
                KeyCode::Down | KeyCode::Up | KeyCode::Char(_) | KeyCode::Backspace => pp.gcursor = 0,
                _ => {}
            }
        }
        let Some(pp) = self.popup.as_mut() else { return };
        match k.code {
            KeyCode::Esc => self.popup = None,
            KeyCode::Enter => self.confirm_popup(),
            KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('n') if ctrl || k.code == KeyCode::Down => {
                if n > 0 {
                    pp.cursor = (pp.cursor + 1).min(n - 1)
                }
            }
            KeyCode::Up | KeyCode::Char('k') | KeyCode::Char('p') if ctrl || k.code == KeyCode::Up => {
                pp.cursor = pp.cursor.saturating_sub(1)
            }
            KeyCode::Tab | KeyCode::Char(' ') if pp.multi() => {
                if let Some(&i) = pp.visible().get(pp.cursor) {
                    pp.toggle(i);
                }
            }
            KeyCode::Backspace => {
                pp.filter.pop();
                pp.cursor = 0;
            }
            KeyCode::Char('j') if pp.kind == PopupKind::CloseMilestone => {
                pp.cursor = (pp.cursor + 1).min(n.saturating_sub(1))
            }
            KeyCode::Char('k') if pp.kind == PopupKind::CloseMilestone => pp.cursor = pp.cursor.saturating_sub(1),
            KeyCode::Char(c) if !ctrl && pp.kind != PopupKind::CloseMilestone => {
                pp.filter.push(c);
                pp.cursor = 0;
            }
            _ => {}
        }
    }

    // ───────────────────────── clipboard / external ─────────────────────────

    pub fn markdown_for(&self, it: &Item) -> String {
        let mut s = String::new();
        let id = it.display_id();
        let num = if id.is_empty() { id } else { format!("{id} ") };
        s += &format!("## {num}{}\n", it.title);
        if let Some(u) = &it.url {
            s += &format!("{u}\n");
        }
        let mut meta = vec![format!("State: {}", if it.closed { "closed" } else { "open" })];
        if let Some(t) = &it.issue_type {
            meta.push(format!("Type: {t}"));
        }
        if let Some(m) = &it.milestone {
            meta.push(format!("Milestone: {m}"));
        }
        if let Some(st) = &it.status {
            meta.push(format!("Status: {st}"));
        }
        if let Some(sz) = &it.size {
            meta.push(format!("Size: {sz}"));
        }
        if let Some(pr) = &it.priority {
            meta.push(format!("Priority: {pr}"));
        }
        if !it.labels.is_empty() {
            meta.push(format!(
                "Labels: {}",
                it.labels.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(", ")
            ));
        }
        if let Some((n, t)) = &it.parent {
            meta.push(format!("Parent: #{n} {t}"));
        }
        s += &format!("{}\n\n", meta.join(" · "));
        s += it.body.replace("\r\n", "\n").trim();
        s += "\n";
        if let Some(CommentState::Loaded(cs)) = self.comments.get(&it.id) {
            if !cs.is_empty() {
                s += "\n### Comments\n";
                for c in cs {
                    s += &format!(
                        "\n**@{}** ({}):\n{}\n",
                        c.author,
                        c.created_at.get(..10).unwrap_or(""),
                        c.body.replace("\r\n", "\n").trim()
                    );
                }
            }
        }
        s
    }

    pub(super) fn copy(&mut self, text: String, what: &str) {
        self.copy_rich(text, None, what);
    }

    /// Plain text, and optionally an HTML form of it for apps that paste rich text.
    /// Without a system clipboard (OSC 52) only the plain text arrives.
    pub(super) fn copy_rich(&mut self, text: String, html: Option<String>, what: &str) {
        #[cfg(test)]
        {
            self.last_copy = Some((text, html));
            return self.info(format!("Copied {what}"));
        }
        #[allow(unreachable_code)]
        if self.clipboard.is_none() {
            self.clipboard = arboard::Clipboard::new().ok();
        }
        let ok = self
            .clipboard
            .as_mut()
            .map(|c| match &html {
                Some(h) => c.set_html(h.as_str(), Some(text.as_str())).is_ok(),
                None => c.set_text(text.clone()).is_ok(),
            })
            .unwrap_or(false);
        if !ok {
            // Fallback: OSC 52 (handled by the terminal).
            use base64::Engine;
            use std::io::Write;
            let b = base64::engine::general_purpose::STANDARD.encode(text.as_bytes());
            let mut out = std::io::stdout();
            let _ = write!(out, "\x1b]52;c;{b}\x07");
            let _ = out.flush();
        }
        self.info(format!("Copied {what}"));
    }

    pub(super) fn copy_markdown(&mut self) {
        let targets = self.targets();
        let Some(p) = &self.project else { return };
        let parts: Vec<String> = p
            .items
            .iter()
            .filter(|i| targets.contains(&i.id))
            .map(|i| self.markdown_for(i))
            .collect();
        let n = parts.len();
        if n == 0 {
            return;
        }
        self.copy(parts.join("\n---\n\n"), &format!("{n} issue{} as markdown", if n == 1 { "" } else { "s" }));
    }

    /// `y` / Ctrl+L: the URLs of the target issues, one per line. Apps that paste
    /// rich text get the id and title as a link instead.
    pub(super) fn copy_url(&mut self) {
        let targets = self.targets();
        let Some(p) = &self.project else { return };
        let items: Vec<&Item> = p.items.iter().filter(|i| targets.contains(&i.id)).collect();
        if let Some((text, html, n)) = link_clip(&items) {
            self.copy_rich(text, Some(html), &format!("{n} URL{}", if n == 1 { "" } else { "s" }));
        }
    }

    pub(super) fn open_browser(&mut self) {
        if let Some(url) = self.focused().and_then(|i| i.url.clone()) {
            self.open_url(&url);
        }
    }

    /// `O`: the focused issue's attachments and the images / files its description
    /// links to, in a popup; Enter opens one in the system browser or viewer.
    pub(super) fn open_attachments(&mut self) {
        let Some((list, id, item_id)) = self.focused().map(|it| (crate::attach::of_item(it), it.display_id(), it.id.clone())) else { return };
        let what = if id.is_empty() { "this issue".to_string() } else { id.clone() };
        if list.is_empty() {
            return self.info(format!("No attachments or images in {what}"));
        }
        let options = list
            .into_iter()
            .map(|a| {
                let size = a.size.map(|n| format!("  {}", crate::attach::human_size(n))).unwrap_or_default();
                let icon = if a.image { "▣" } else { "▤" };
                PopOpt { name: format!("{icon} {}{size}", a.name), value: Some(a.url), color: if a.image { theme::PEACH } else { theme::TEXT }, checked: false }
            })
            .collect();
        self.popup_offset = 0;
        self.popup = Some(Popup {
            kind: PopupKind::Attachments,
            title: format!("Attachments · {what}"),
            options,
            filter: String::new(),
            cursor: 0,
            targets: vec![item_id],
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

    pub fn open_url(&mut self, url: &str) {
        if !crate::attach::openable(url) {
            self.error(format!("Not opened: only web links (http, https, mailto) are opened, not {}", crate::ui::short_url(url)));
            return;
        }
        // explorer.exe copes with '&' in URLs (cmd's `start` doesn't)
        let opener = if cfg!(windows) {
            "explorer"
        } else if cfg!(target_os = "macos") {
            "open"
        } else {
            "xdg-open"
        };
        let child = std::process::Command::new(opener)
            .arg(url)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match child {
            // reap it, so no zombie is left until lazyissue exits
            Ok(mut child) => {
                std::thread::spawn(move || child.wait());
                self.info(format!("Opened {}", crate::ui::short_url(url)));
            }
            Err(e) => self.error(format!("Can't start {opener}: {e}")),
        }
    }

}
