//! Change groups, undo and closing issues; applying a `Change` to the local model.
use super::*;

impl App {
    pub(super) fn apply_group(&mut self, changes: Vec<Change>, record_undo: bool) -> usize {
        let changes = match self.expand_versions(changes) {
            Ok(c) => c,
            Err(e) => {
                self.info(e);
                return 0;
            }
        };
        if self.read_only.is_some() {
            if let Err(e) = self.limited_writes_ok(&changes) {
                self.info(e);
                return 0;
            }
            // a description lazyissue can't show whole: ask, and show what else changes
            if let Some(q) = self.description_loss(&changes).filter(|_| self.confirmed & ASK_LOSS == 0) {
                self.ask(ASK_LOSS, q, changes, record_undo);
                return 0;
            }
            // one action on many issues: ask, and name them
            let issues = self.changed_keys(&changes);
            if issues.len() > CONFIRM_OVER && self.confirmed & ASK_MANY == 0 {
                let shown: Vec<&str> = issues.iter().take(6).map(String::as_str).collect();
                let more = if issues.len() > 6 { format!(" and {} more", issues.len() - 6) } else { String::new() };
                let q = format!("Change {} issues in the tracker ({}{more})?", issues.len(), shown.join(", "));
                self.ask(ASK_MANY, q, changes, record_undo);
                return 0;
            }
            // rate limit: ask before going on
            if let Some(max) = self.backend.writes_per_minute().filter(|_| self.confirmed & ASK_RATE == 0) {
                self.write_times.retain(|t| t.elapsed() < Duration::from_secs(60));
                if self.write_times.len() >= max {
                    let q = format!("{} writes in the last minute. Send this one too?", self.write_times.len());
                    self.ask(ASK_RATE, q, changes, record_undo);
                    return 0;
                }
            }
        }
        let before: Vec<RowKey> = self.rows().into_iter().map(|r| self.key(r)).collect();
        // Remember which filter entries the edited issues matched, to flash new ones.
        let ids: Vec<String> = changes
            .iter()
            .filter_map(|c| match c {
                Change::Status { item, .. }
                | Change::Milestone { item, .. }
                | Change::Versions { item, .. }
                | Change::IssueType { item, .. }
                | Change::Labels { item, .. }
                | Change::Assignee { item, .. }
                | Change::Closed { item, .. } => Some(item.clone()),
                _ => None,
            })
            .collect();
        let was = self.matched_entries(&ids);
        let n = self.apply_group_inner(changes, record_undo);
        if !ids.is_empty() {
            let now = self.matched_entries(&ids);
            let new: Vec<(Focus, String)> = now.difference(&was).cloned().collect();
            if !new.is_empty() {
                self.flash = new;
                self.flash_start = Some(Instant::now());
            }
        }
        self.fix_anchors(&before);
        self.clamp_cursor();
        n
    }

    pub(super) fn apply_group_inner(&mut self, changes: Vec<Change>, record_undo: bool) -> usize {
        // the focused issue keeps the cursor if it is still shown (e.g. moved into
        // another status section)
        let followed = self.focused_id();
        let mut inverses = Vec::new();
        for c in changes {
            let Some(p) = self.project.as_mut() else { return 0 };
            match apply_change(p, c) {
                Ok(Some((inv, ops))) => {
                    inverses.push(inv);
                    for op in ops {
                        self.send_op(op);
                    }
                }
                Ok(None) => {}
                Err(e) => self.error(e),
            }
        }
        let n = inverses.len();
        if record_undo && n > 0 {
            inverses.reverse();
            let after = match &self.project {
                Some(p) if !self.backend.refuses_stale_writes() => inverses.iter().map(|c| field_state(p, c)).collect(),
                _ => vec![None; n],
            };
            self.push_undo(UndoGroup { changes: inverses, after });
        }
        self.clamp_cursor();
        if let Some(id) = followed.filter(|_| n > 0) {
            let at = self.view_rows().iter().position(|&r| matches!(r, RowRef::Item(i) | RowRef::Extra(i) if self.item(i).id == id));
            if let Some(i) = at {
                self.list_cursor = i;
                self.list_free = None;
            }
        }
        n
    }

    /// Hold an edit until the user answers `question` (one of the `ASK_*` bits).
    pub(super) fn ask(&mut self, ask: u8, question: String, changes: Vec<Change>, record_undo: bool) {
        self.confirm = Some(Confirm { question, changes, record_undo, ask, answered: self.confirmed, from_undo: self.undoing.clone() });
    }

    pub(super) fn push_undo(&mut self, group: UndoGroup) {
        self.undo.push(group);
        if self.undo.len() > MAX_UNDO {
            self.undo.remove(0);
        }
    }

    pub(super) fn undo(&mut self) {
        let Some(UndoGroup { changes, after }) = self.undo.pop() else {
            return self.info("Nothing to undo");
        };
        // fields that changed since the edit (someone else, or a reload): undoing would
        // overwrite that change, so the whole step is refused
        let mut stale: Vec<String> = Vec::new();
        if let Some(p) = &self.project {
            for (c, was) in changes.iter().zip(&after) {
                let Some(was) = was else { continue };
                if field_state(p, c).as_ref() != Some(was) {
                    if let Some(id) = change_item(c).filter(|id| !stale.contains(id)) {
                        stale.push(id.clone());
                    }
                }
            }
        }
        if !stale.is_empty() {
            let subject = self.subject(&stale);
            return self.error(format!("Not undone: {subject} changed since (undoing would overwrite that)"));
        }
        self.undoing = Some(after);
        let n = self.apply_group(changes, false);
        self.undoing = None;
        // a question first: "Undone" only once it is answered
        if self.confirm.is_none() {
            self.info(format!("Undone ({n} change{})", if n == 1 { "" } else { "s" }));
        }
    }

    /// `d` (not_planned=false) / `x` (not_planned=true): make the targets fully
    /// resolved — closed with that reason AND matching Status (Done / Closed).
    /// If they all already are, reopen them (Status Todo).
    pub(super) fn resolve(&mut self, not_planned: bool) {
        if self.board_columns() {
            return self.resolve_on_board(not_planned);
        }
        let targets = self.targets();
        let Some((changes, reopen)) = self.resolve_changes(&targets, not_planned) else { return };
        let subject = self.subject(&targets);
        if self.apply_group(changes, true) > 0 {
            self.info(match (reopen, not_planned) {
                (true, _) => format!("Reopened {subject}"),
                (false, false) => format!("Done: {subject}"),
                (false, true) => format!("Closed {subject} as not planned"),
            });
        }
    }

    /// A board without a status field (Jira): columns are moved into with transitions.
    pub(super) fn board_columns(&self) -> bool {
        self.project.as_ref().is_some_and(|p| p.status_field.is_none() && !p.columns.is_empty())
    }

    /// The first column (board order, never *Off board*) with one of the roles, tried
    /// in the order given.
    pub(super) fn column_with_role(&self, roles: &[Role]) -> Option<String> {
        let p = self.project.as_ref()?;
        let role = |n: &String| p.columns.iter().find(|c| &c.name == n).map(|c| c.role);
        let order: Vec<&String> = if p.board_order.is_empty() { p.columns.iter().map(|c| &c.name).collect() } else { p.board_order.iter().collect() };
        roles
            .iter()
            .find_map(|want| order.iter().find(|n| role(n) == Some(*want) && n.as_str() != crate::jira::OFF_BOARD))
            .map(|n| n.to_string())
    }

    /// The column `d` moves to: in the board's order, the first with the role done,
    /// else the first with the role closed.
    pub fn done_column(&self) -> Option<String> {
        self.column_with_role(&[Role::Done, Role::Closed])
    }

    /// The column `x` moves to: in the board's order, the first with the role closed.
    pub fn closed_column(&self) -> Option<String> {
        self.column_with_role(&[Role::Closed])
    }

    /// `d` / `x` on a board: done = into the done column, not planned = into the
    /// closed column, each found by role (config or status category), never by name.
    /// The backend picks one of Jira's own transitions; one whose screen asks for a
    /// field (e.g. a resolution) is refused there, nothing sent.
    pub(super) fn resolve_on_board(&mut self, not_planned: bool) {
        let target = if not_planned { self.closed_column() } else { self.done_column() };
        let Some(to) = target else {
            return self.info(if not_planned { "The board has no closed column; s picks another" } else { "The board has no done or closed column" });
        };
        let targets = self.targets();
        let Some(p) = &self.project else { return };
        // already there: closed counts for d and x, done only for d
        let finished = |i: &Item| {
            p.columns
                .iter()
                .find(|c| Some(&c.name) == i.status.as_ref())
                .is_some_and(|c| c.role == Role::Closed || (!not_planned && c.role == Role::Done))
        };
        let changes: Vec<Change> = p
            .items
            .iter()
            .filter(|i| targets.contains(&i.id) && !finished(i))
            .map(|i| Change::Status { item: i.id.clone(), to: Some(to.clone()) })
            .collect();
        if changes.is_empty() {
            return self.info(if not_planned { "Already closed; s picks another column" } else { "Already done; s picks another column" });
        }
        let subject = self.subject(&targets);
        if self.apply_group(changes, true) > 0 {
            self.info(format!("Moving {subject} to {to}"));
        }
    }

    /// Changes that close `targets` as done / not planned — or reopen them if they
    /// all already are. Returns (changes, reopen).
    pub(super) fn resolve_changes(&self, targets: &[String], not_planned: bool) -> Option<(Vec<Change>, bool)> {
        let p = self.project.as_ref()?;
        // the status options by role (config, else option order), never by name
        let done = p.status_with_role(Role::Done);
        let status = if not_planned { p.status_with_role(Role::Closed).or(done) } else { done };
        let items: Vec<&Item> = p.items.iter().filter(|i| targets.contains(&i.id)).collect();
        let reason = if not_planned { "NOT_PLANNED" } else { "COMPLETED" };
        let resolved = |i: &Item| {
            i.closed
                && (i.kind == Kind::PullRequest || i.state_reason.as_deref() == Some(reason))
                && (status.is_none() || i.status.as_deref() == status)
        };
        let reopen = !items.is_empty() && items.iter().all(|i| resolved(i));
        let mut changes = Vec::new();
        for it in &items {
            if matches!(it.kind, Kind::Draft | Kind::Other) {
                continue;
            }
            // A different close reason on GitHub needs reopen + close.
            if !reopen && it.closed && it.kind == Kind::Issue && it.state_reason.as_deref() != Some(reason) {
                changes.push(Change::Closed { item: it.id.clone(), closed: false, not_planned: false });
            }
            changes.push(Change::Closed { item: it.id.clone(), closed: !reopen, not_planned });
            if let Some(to) = if reopen { p.start_status() } else { status } {
                changes.push(Change::Status { item: it.id.clone(), to: Some(to.into()) });
            }
        }
        Some((changes, reopen))
    }

    /// "#1162" for one item, "3 issues" for several.
    pub(super) fn subject(&self, ids: &[String]) -> String {
        match ids {
            [one] => self
                .project
                .as_ref()
                .and_then(|p| p.items.iter().find(|i| &i.id == one))
                .and_then(|i| i.number)
                .map(|n| format!("#{n}"))
                .unwrap_or_else(|| "1 item".into()),
            _ => format!("{} issues", ids.len()),
        }
    }

    /// `A`: assign the targets to me; if they all are mine already, unassign them.
    pub(super) fn assign_to_me(&mut self) {
        let Some(p) = &self.project else { return };
        if p.viewer.is_empty() {
            return self.info("Unknown who you are in this tracker");
        }
        let me = p.viewer.clone();
        let targets = self.targets();
        let mine = targets.iter().all(|id| p.items.iter().find(|i| &i.id == id).is_some_and(|i| i.assignees == [me.clone()]));
        let to = if mine { None } else { Some(me.clone()) };
        let changes: Vec<Change> = targets.iter().map(|id| Change::Assignee { item: id.clone(), to: to.clone() }).collect();
        let subj = self.subject(&targets);
        if self.apply_group(changes, true) > 0 {
            self.info(if mine { format!("Unassigned {subj}") } else { format!("Assigned {subj} to you") });
        }
    }

    pub(super) fn step_milestone(&mut self, dir: i32) {
        let Some(p) = &self.project else { return };
        let ms = p.milestones();
        let mut changes = Vec::new();
        for id in self.targets() {
            let Some(it) = p.items.iter().find(|i| i.id == id) else { continue };
            let cur = it.milestone.as_ref().and_then(|m| ms.iter().position(|(t, _)| t == m));
            let next = match (cur, dir > 0) {
                (None, true) => ms.iter().position(|(_, o)| *o),
                (None, false) => ms.iter().rposition(|(_, o)| *o),
                (Some(c), true) => (c + 1..ms.len()).find(|&i| ms[i].1),
                (Some(c), false) => (0..c).rev().find(|&i| ms[i].1),
            };
            if let Some(n) = next {
                changes.push(Change::Milestone { item: id, to: Some(ms[n].0.clone()) });
            }
        }
        let ids: Vec<String> = changes
            .iter()
            .filter_map(|c| if let Change::Milestone { item, .. } = c { Some(item.clone()) } else { None })
            .collect();
        let mut dests: Vec<String> = changes
            .iter()
            .filter_map(|c| if let Change::Milestone { to, .. } = c { to.clone() } else { None })
            .collect();
        dests.dedup();
        let subject = self.subject(&ids);
        let n = self.apply_group(changes, true);
        match (n, dests.as_slice()) {
            (0, _) => self.info(format!("No {} open milestone", if dir > 0 { "later" } else { "earlier" })),
            (_, [d]) => self.info(format!("Moved {subject} to {d}")),
            _ => self.info(format!("Moved {subject} to their {} milestone", if dir > 0 { "next" } else { "previous" })),
        }
    }

    /// Move the item at visible row `from` to visible row `to` (drag & drop).
    pub(super) fn move_row(&mut self, from: usize, to: usize) {
        let mut rows = self.rows();
        if from == to || from >= rows.len() || to >= rows.len() {
            return;
        }
        let r = rows.remove(from);
        rows.insert(to, r);
        let key = self.key(r);
        let moved: HashSet<String> = match &key {
            RowKey::Item(id) => [id.clone()].into(),
            _ => HashSet::new(),
        };
        self.apply_sequence(rows, &moved, Some(key));
    }

    // ───────────────────────── mouse ─────────────────────────

}

pub(super) type Applied = Option<(Change, Vec<RemoteOp>)>;

/// The moves that produce the order of `rows` for the `moved` issues: each goes after
/// the issue above it. The list is split into segments at status section headers;
/// the first issue of a segment goes directly before the next issue of its segment
/// (= after that issue's predecessor in the project order), so hidden issues and other
/// sections keep their place.
pub(super) fn placements(p: &Project, rows: &[RowRef], moved: &HashSet<String>) -> Result<Vec<Change>, String> {
    let id_at = |k: usize| match rows[k] {
        RowRef::Item(i) => Some(p.items[i].id.clone()),
        _ => None,
    };
    let mut out = Vec::new();
    let mut prev: Option<String> = None; // issue above, in this segment
    for k in 0..rows.len() {
        if matches!(rows[k], RowRef::Section(..)) {
            prev = None;
            continue;
        }
        let Some(id) = id_at(k) else { continue };
        if moved.contains(&id) {
            let after = match &prev {
                Some(a) => Some(a.clone()),
                None => {
                    // first in its segment: before the next unmoved issue of the segment
                    let next = (k + 1..rows.len())
                        .take_while(|&j| !matches!(rows[j], RowRef::Section(..)))
                        .filter_map(id_at)
                        .find(|x| !moved.contains(x));
                    let Some(next) = next else {
                        prev = Some(id);
                        continue; // nothing unmoved here to place against
                    };
                    let ix = p.index_of(&next).ok_or("issue vanished")?;
                    p.items[..ix].iter().rev().map(|i| i.id.clone()).find(|x| !moved.contains(x))
                }
            };
            out.push(Change::Move { item: id.clone(), after });
        }
        prev = Some(id);
    }
    Ok(out)
}

/// Does the remote version of an issue differ from the shown one in something visible?
/// (Not just `updated`: after an own change both match, and nothing should flash.)
pub(super) fn visibly_different(a: &Item, b: &Item) -> bool {
    let names = |l: &[Label]| l.iter().map(|x| x.name.clone()).collect::<Vec<_>>();
    a.title != b.title
        || a.body != b.body
        || a.status != b.status
        || a.closed != b.closed
        || a.issue_type != b.issue_type
        || a.priority != b.priority
        || a.assignees != b.assignees
        || a.milestone != b.milestone
        || a.versions != b.versions
        || a.size != b.size
        || names(&a.labels) != names(&b.labels)
}

pub(super) fn apply_change(p: &mut Project, c: Change) -> Result<Applied, String> {
    let project_id = p.id.clone();
    let idx_of = |p: &Project, id: &str| p.index_of(id).ok_or_else(|| "item vanished".to_string());
    match c {
        Change::Status { item, to } if p.status_field.is_none() && !p.columns.is_empty() => set_column(p, item, to),
        Change::Status { item, to } => set_select(p, item, to, true),
        Change::Size { item, to } => set_select(p, item, to, false),
        Change::Milestone { item, to } => {
            let i = idx_of(p, &item)?;
            let it = &p.items[i];
            if it.milestone == to {
                return Ok(None);
            }
            let cid = it.content_id.clone().ok_or("drafts have no milestone")?;
            let is_pr = match it.kind {
                Kind::Issue => false,
                Kind::PullRequest => true,
                _ => return Err("drafts have no milestone".into()),
            };
            let milestone_id = match &to {
                None => None,
                Some(t) => Some(
                    p.repo(it.repo.as_deref())
                        .and_then(|r| r.milestones.iter().find(|m| &m.title == t))
                        .map(|m| m.id.clone())
                        .ok_or_else(|| format!("milestone '{t}' not in this repo"))?,
                ),
            };
            let old = std::mem::replace(&mut p.items[i].milestone, to);
            Ok(Some((
                Change::Milestone { item, to: old },
                vec![RemoteOp::SetMilestone { content_id: cid, is_pr, milestone_id }],
            )))
        }
        Change::Versions { item, milestone, to } => {
            let i = idx_of(p, &item)?;
            let it = &p.items[i];
            if it.milestone == milestone && it.versions == to {
                return Ok(None);
            }
            let cid = it.content_id.clone().ok_or("drafts have no versions")?;
            let add: Vec<String> = to.iter().filter(|v| !it.versions.contains(v)).cloned().collect();
            let remove: Vec<String> = it.versions.iter().filter(|v| !to.contains(v)).cloned().collect();
            let old_milestone = std::mem::replace(&mut p.items[i].milestone, milestone);
            let old = std::mem::replace(&mut p.items[i].versions, to);
            let ops = if add.is_empty() && remove.is_empty() {
                vec![]
            } else {
                vec![RemoteOp::SetVersions { content_id: cid, add, remove }]
            };
            Ok(Some((Change::Versions { item, milestone: old_milestone, to: old }, ops)))
        }
        Change::Assignee { item, to } => {
            let i = idx_of(p, &item)?;
            let it = &p.items[i];
            if it.assignees.first() == to.as_ref() && it.assignees.len() <= 1 {
                return Ok(None);
            }
            let cid = it.content_id.clone().ok_or("drafts have no assignee")?;
            let old = it.assignees.first().cloned();
            p.items[i].assignees = to.iter().cloned().collect();
            Ok(Some((Change::Assignee { item, to: old }, vec![RemoteOp::SetAssignee { content_id: cid, to }])))
        }
        Change::IssueType { item, to } => {
            let i = idx_of(p, &item)?;
            let it = &p.items[i];
            if it.issue_type == to {
                return Ok(None);
            }
            if it.kind != Kind::Issue {
                return Err("only issues have a type".into());
            }
            let cid = it.content_id.clone().ok_or("issue has no id")?;
            let type_id = match &to {
                None => None,
                Some(t) => Some(
                    p.issue_types
                        .iter()
                        .find(|x| &x.name == t)
                        .map(|x| x.id.clone())
                        .ok_or_else(|| format!("unknown issue type '{t}'"))?,
                ),
            };
            let old = std::mem::replace(&mut p.items[i].issue_type, to);
            Ok(Some((Change::IssueType { item, to: old }, vec![RemoteOp::SetIssueType { content_id: cid, type_id }])))
        }
        Change::Labels { item, to } => {
            let i = idx_of(p, &item)?;
            let it = &p.items[i];
            let cid = it.content_id.clone().ok_or("drafts have no labels")?;
            let repo = p.repo(it.repo.as_deref()).ok_or("unknown repo")?;
            let cur: Vec<String> = it.labels.iter().map(|l| l.name.clone()).collect();
            let add: Vec<&String> = to.iter().filter(|n| !cur.contains(n)).collect();
            let rem: Vec<&String> = cur.iter().filter(|n| !to.contains(n)).collect();
            if add.is_empty() && rem.is_empty() {
                return Ok(None);
            }
            // a label without an id can't be sent: refuse, instead of showing a change
            // that never reaches the tracker
            let id_of = |n: &&String| {
                repo.labels
                    .iter()
                    .find(|l| &l.name == *n)
                    .map(|l| l.id.clone())
                    .ok_or_else(|| format!("label '{n}' isn't in the loaded labels of {}", repo.name))
            };
            let mut ops = Vec::new();
            let add_ids: Vec<String> = add.iter().map(id_of).collect::<Result<_, _>>()?;
            let rem_ids: Vec<String> = rem.iter().map(id_of).collect::<Result<_, _>>()?;
            if !add_ids.is_empty() {
                ops.push(RemoteOp::AddLabels { content_id: cid.clone(), label_ids: add_ids });
            }
            if !rem_ids.is_empty() {
                ops.push(RemoteOp::RemoveLabels { content_id: cid, label_ids: rem_ids });
            }
            let new_labels: Vec<Label> = to
                .iter()
                .map(|n| Label {
                    name: n.clone(),
                    color: repo
                        .labels
                        .iter()
                        .find(|l| &l.name == n)
                        .map(|l| l.color.clone())
                        .unwrap_or_default(),
                })
                .collect();
            p.items[i].labels = new_labels;
            Ok(Some((Change::Labels { item, to: cur }, ops)))
        }
        Change::Closed { item, closed, not_planned } => {
            let i = idx_of(p, &item)?;
            let it = &mut p.items[i];
            if it.closed == closed {
                return Ok(None);
            }
            let old_np = it.state_reason.as_deref() == Some("NOT_PLANNED");
            let cid = it.content_id.clone().ok_or("drafts can't be closed")?;
            let is_pr = match it.kind {
                Kind::Issue => false,
                Kind::PullRequest => true,
                _ => return Err("drafts can't be closed".into()),
            };
            it.closed = closed;
            it.state_reason = match (closed, not_planned) {
                (false, _) => Some("REOPENED".into()),
                (true, true) if !is_pr => Some("NOT_PLANNED".into()),
                (true, _) => Some("COMPLETED".into()),
            };
            Ok(Some((
                Change::Closed { item, closed: !closed, not_planned: old_np },
                vec![RemoteOp::SetClosed { content_id: cid, is_pr, closed, not_planned }],
            )))
        }
        Change::Move { item, after } => {
            let i = idx_of(p, &item)?;
            let old_after = if i > 0 { Some(p.items[i - 1].id.clone()) } else { None };
            if old_after == after || after.as_deref() == Some(item.as_str()) {
                return Ok(None);
            }
            let it = p.items.remove(i);
            let pos = match &after {
                None => 0,
                Some(a) => p.index_of(a).map(|x| x + 1).unwrap_or(i),
            };
            p.items.insert(pos, it);
            let before_id = p.items.get(pos + 1).map(|x| x.id.clone());
            Ok(Some((
                Change::Move { item: item.clone(), after: old_after },
                vec![RemoteOp::Move { project_id, item_id: item, after_id: after, before_id }],
            )))
        }
        // nothing changes locally (links aren't shown yet); the returned change is no
        // inverse: links are applied without an undo entry
        Change::Link { item, other, link_type, outward } => {
            let cid = p.items[idx_of(p, &item)?].content_id.clone().ok_or("drafts can't be linked")?;
            let oid = p.items[idx_of(p, &other)?].content_id.clone().ok_or("drafts can't be linked")?;
            if cid == oid {
                return Ok(None);
            }
            let op = RemoteOp::AddLink { content_id: cid, other: oid, link_type: link_type.clone(), outward };
            Ok(Some((Change::Link { item, other, link_type, outward }, vec![op])))
        }
        Change::MilestoneOpen { title, open } => {
            let mut ops = Vec::new();
            for r in p.repos.iter_mut() {
                for m in r.milestones.iter_mut().filter(|m| m.title == title && m.open != open) {
                    if m.number == 0 {
                        return Err("milestone number unknown — press R to refresh first".into());
                    }
                    m.open = open;
                    ops.push(RemoteOp::SetMilestoneOpen { repo: r.name.clone(), number: m.number, open });
                }
            }
            if ops.is_empty() {
                return Ok(None);
            }
            Ok(Some((Change::MilestoneOpen { title, open: !open }, ops)))
        }
        Change::Text { item, title, body } => {
            let i = idx_of(p, &item)?;
            let it = &mut p.items[i];
            let cid = it.content_id.clone().ok_or("can't edit this item")?;
            let is_pr = it.kind == Kind::PullRequest;
            let old_t = std::mem::replace(&mut it.title, title.clone());
            let old_b = std::mem::replace(&mut it.body, body.clone());
            Ok(Some((
                Change::Text { item, title: old_t, body: old_b },
                vec![RemoteOp::UpdateText { content_id: cid, is_pr, title, body }],
            )))
        }
    }
}

/// A board without a status field (Jira): the issue moves into a column; the backend
/// finds the workflow transition. Closed follows the column's role.
pub(super) fn set_column(p: &mut Project, item: String, to: Option<String>) -> Result<Applied, String> {
    let to = to.ok_or("an issue on a board is always in a column")?;
    let role = p.columns.iter().find(|c| c.name == to).map(|c| c.role).ok_or_else(|| format!("the board has no column \"{to}\""))?;
    let i = p.index_of(&item).ok_or("item vanished")?;
    let it = &mut p.items[i];
    if it.status.as_deref() == Some(to.as_str()) {
        return Ok(None);
    }
    let cid = it.content_id.clone().ok_or("this item can't move")?;
    let old = std::mem::replace(&mut it.status, Some(to.clone()));
    it.closed = role == Role::Closed;
    Ok(Some((Change::Status { item, to: old }, vec![RemoteOp::Transition { content_id: cid, to }])))
}

pub(super) fn set_select(p: &mut Project, item: String, to: Option<String>, status: bool) -> Result<Applied, String> {
    let field = if status { &p.status_field } else { &p.size_field };
    let name = if status { "Status" } else { "Size" };
    let field = field.as_ref().ok_or_else(|| format!("project has no {name} field"))?;
    let option_id = match &to {
        None => None,
        Some(n) => Some(field.option_id(n).ok_or_else(|| format!("no {name} option '{n}'"))?),
    };
    let field_id = field.id.clone();
    let i = p.index_of(&item).ok_or("item vanished")?;
    let slot = if status { &mut p.items[i].status } else { &mut p.items[i].size };
    if *slot == to {
        return Ok(None);
    }
    let old = std::mem::replace(slot, to);
    let inv = if status {
        Change::Status { item: item.clone(), to: old }
    } else {
        Change::Size { item: item.clone(), to: old }
    };
    Ok(Some((
        inv,
        vec![RemoteOp::SetSelect { project_id: p.id.clone(), item_id: item, field_id, option_id }],
    )))
}

/// Issue state and project Status disagree: open in a `done` / `closed` status, or
/// closed in another one (by the roles of the status options, never by name).
pub fn is_mismatch(p: &Project, it: &Item) -> bool {
    if !matches!(it.kind, Kind::Issue | Kind::PullRequest) || p.status_roles.is_empty() {
        return false;
    }
    let finished = it.status.as_deref().and_then(|s| p.status_role(s)).is_some_and(|r| matches!(r, Role::Done | Role::Closed));
    finished != it.closed
}

/// Clipboard text for "copy link": the URLs one per line, and an HTML form with
/// "PROJ-123 Title" as a link per line. Issues without a URL are left out.
/// None if no issue has one; else also the number of links.
pub fn link_clip(items: &[&Item]) -> Option<(String, String, usize)> {
    let with_url: Vec<(&Item, &str)> = items.iter().filter_map(|i| i.url.as_deref().map(|u| (*i, u))).collect();
    if with_url.is_empty() {
        return None;
    }
    let text = with_url.iter().map(|(_, u)| *u).collect::<Vec<_>>().join("\n");
    let html = with_url
        .iter()
        .map(|(i, u)| {
            let id = i.display_id();
            let label = if id.is_empty() { i.title.clone() } else { format!("{id} {}", i.title) };
            format!("<a href=\"{}\">{}</a>", html_escape(u), html_escape(&label))
        })
        .collect::<Vec<_>>()
        .join("<br>\n");
    Some((text, html, with_url.len()))
}

pub(super) fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

