//! Rows under the cursor, the separators file, applied sequences, the targets of an action.
use super::*;

impl App {
    /// Clear the search but keep the cursor on the issue it was on.
    pub(super) fn clear_search(&mut self) {
        let focused = self.rows().get(self.list_cursor).map(|&r| self.key(r));
        self.search.clear();
        self.list_cursor = focused.and_then(|k| self.row_index(&k)).unwrap_or(0);
        self.list_offset = self.list_cursor.saturating_sub(self.list_height / 2);
    }

    pub(super) fn row_index(&self, k: &RowKey) -> Option<usize> {
        self.rows().iter().position(|&r| self.key(r) == *k)
    }

    pub fn sep(&self, id: u64) -> Option<&Separator> {
        self.seps.list.iter().find(|s| s.id == id)
    }

    /// Search matches hidden by the sidebar filters (project order).
    pub fn extra_matches(&self) -> Vec<usize> {
        if let Some(v) = self.frame.as_ref().and_then(|f| f.extra.clone()) {
            return v;
        }
        let Some(p) = &self.project else { return vec![] };
        if self.search.trim().is_empty() {
            return vec![];
        }
        let filters = self.active_filters();
        (0..p.items.len())
            .filter(|&i| {
                let it = &p.items[i];
                self.search_match(it) && !filters.iter().all(|(f, filt)| self.panel_match(*f, filt, it))
            })
            .collect()
    }

    /// What the list shows: the filtered rows, then (while searching) a divider and
    /// the matches outside the filters. Reordering only ever uses `rows()`.
    pub fn view_rows(&self) -> Vec<RowRef> {
        let mut v = self.rows();
        let extra = self.extra_matches();
        if !extra.is_empty() {
            v.push(RowRef::Divider);
            v.extend(extra.into_iter().map(RowRef::Extra));
        }
        v
    }

    /// Cursor is below the divider (on a match outside the filters).
    pub fn cursor_in_extras(&self) -> bool {
        self.list_cursor >= self.rows().len() && !self.search.trim().is_empty()
    }

    pub fn focused_sep(&self) -> Option<u64> {
        match self.rows().get(self.list_cursor) {
            Some(RowRef::Sep(s)) => Some(*s),
            _ => None,
        }
    }

    pub fn focused_id(&self) -> Option<String> {
        self.focused().map(|i| i.id.clone())
    }

    pub fn focused(&self) -> Option<&Item> {
        match self.view_rows().get(self.list_cursor) {
            Some(RowRef::Item(i)) | Some(RowRef::Extra(i)) => Some(self.item(*i)),
            _ => None,
        }
    }

    pub(super) fn save_seps(&mut self) {
        // Merge-safe-ish: if another instance changed the file since we read it,
        // keep its separators that we don't know about.
        let disk_mtime = crate::cache::separators_mtime(&self.cache_key);
        if disk_mtime.is_some() && disk_mtime != self.seps_mtime {
            let disk = match crate::cache::load_separators(&self.cache_key) {
                Ok(d) => d,
                Err(e) => {
                    self.error(e);
                    SeparatorFile::default()
                }
            };
            for s in disk.list {
                if s.id > self.seps.next_id || !self.known_sep_ids.contains(&s.id) {
                    if !self.seps.list.iter().any(|x| x.id == s.id) {
                        self.seps.list.push(s);
                    }
                }
            }
            self.seps.next_id = self.seps.next_id.max(disk.next_id);
        }
        if let Err(e) = crate::cache::save_separators(&self.cache_key, &self.seps) {
            self.error(e);
        }
        self.seps_mtime = crate::cache::separators_mtime(&self.cache_key);
        self.known_sep_ids = self.seps.list.iter().map(|s| s.id).collect();
    }

    /// Pick up separator changes made by another running instance.
    pub(super) fn sync_seps_from_disk(&mut self) {
        if self.seps_checked.elapsed() < Duration::from_secs(1) {
            return;
        }
        self.seps_checked = Instant::now();
        let m = crate::cache::separators_mtime(&self.cache_key);
        if m.is_some() && m != self.seps_mtime {
            match crate::cache::load_separators(&self.cache_key) {
                Ok(s) => self.seps = s,
                // keep the groups shown; the next save writes them again
                Err(e) => self.error(e),
            }
            self.seps_mtime = m;
            self.known_sep_ids = self.seps.list.iter().map(|s| s.id).collect();
            self.clamp_cursor();
        }
    }

    /// After a change, separators whose anchor item left the list are re-anchored
    /// to the next item that is still visible, so they stay where they were.
    pub(super) fn fix_anchors(&mut self, before: &[RowKey]) {
        let visible: HashSet<String> = self.rows().iter().filter_map(|&r| match r {
            RowRef::Item(i) => Some(self.item(i).id.clone()),
            _ => None,
        }).collect();
        let mut changed = false;
        for (k, key) in before.iter().enumerate() {
            let RowKey::Sep(sid) = key else { continue };
            let Some(s) = self.seps.list.iter().find(|s| s.id == *sid) else { continue };
            if s.before.as_ref().is_none_or(|a| visible.contains(a)) {
                continue;
            }
            let anchor = before[k + 1..].iter().find_map(|r| match r {
                RowKey::Item(id) if visible.contains(id) => Some(id.clone()),
                _ => None,
            });
            if let Some(s) = self.seps.list.iter_mut().find(|s| s.id == *sid) {
                s.before = anchor;
                changed = true;
            }
        }
        if changed {
            self.save_seps();
        }
    }

    /// Rearrange list rows: re-anchor separators to the new order and send
    /// GitHub moves for the items in `moved` (only if item order changed).
    pub(super) fn apply_sequence(&mut self, new_rows: Vec<RowRef>, moved: &HashSet<String>, focus: Option<RowKey>) {
        let Some(p) = &self.project else { return };
        let id_of = |r: &RowRef| match r {
            RowRef::Item(i) => Some(p.items[*i].id.clone()),
            _ => None,
        };
        // separators: anchor to the next item below them
        let mut new_list: Vec<Separator> = Vec::new();
        for (k, r) in new_rows.iter().enumerate() {
            if let RowRef::Sep(sid) = r {
                if let Some(mut s) = self.seps.list.iter().find(|s| s.id == *sid).cloned() {
                    s.before = new_rows[k + 1..].iter().find_map(id_of);
                    new_list.push(s);
                }
            }
        }
        for s in &self.seps.list {
            if !new_list.iter().any(|x| x.id == s.id) {
                new_list.push(s.clone());
            }
        }
        // remember where moved items are on screen now (for the glide animation)
        let old_rows = self.rows();
        let old_screen: Vec<(String, i32)> = old_rows
            .iter()
            .enumerate()
            .filter_map(|(k, r)| id_of(r).filter(|id| moved.contains(id)).map(|id| (id, k as i32 - self.list_offset as i32)))
            .collect();
        // items
        let old_items: Vec<String> = old_rows.iter().filter_map(id_of).collect();
        let new_items: Vec<String> = new_rows.iter().filter_map(id_of).collect();
        let mut changes = Vec::new();
        // Status sections: an issue can't leave its section (that would be a status
        // change), and its neighbours come from its own section only.
        if let Some(why) = self.crosses_section(&new_rows, moved) {
            return self.info(why);
        }
        if old_items != new_items {
            match placements(p, &new_rows, moved) {
                Ok(c) => changes = c,
                Err(e) => return self.info(e),
            }
        }
        self.seps.list = new_list;
        self.save_seps();
        if !changes.is_empty() {
            self.apply_group(changes, true);
        }
        if let Some(i) = focus.and_then(|f| self.row_index(&f)) {
            self.list_cursor = i;
        }
        // Animate items that travelled more than one row.
        let rows = self.rows();
        let p = self.project.as_ref().unwrap();
        // row of each moved issue: one pass, not a search per issue
        let now_at: HashMap<&str, usize> = rows
            .iter()
            .enumerate()
            .filter_map(|(k, r)| match r {
                RowRef::Item(i) if moved.contains(&p.items[*i].id) => Some((p.items[*i].id.as_str(), k)),
                _ => None,
            })
            .collect();
        let far: Vec<(String, i32)> = old_screen
            .into_iter()
            .filter(|(id, old)| now_at.get(id.as_str()).is_some_and(|&k| (k as i32 - self.list_offset as i32 - old).abs() > 1))
            .collect();
        if !far.is_empty() {
            self.anim = Some(MoveAnim { start: Instant::now(), items: far });
        }
    }

    pub(super) fn clamp_cursor(&mut self) {
        let n = self.view_rows().len();
        if self.list_cursor >= n {
            self.list_cursor = n.saturating_sub(1);
        }
    }

    /// Selected items (in project order), or the focused one.
    pub(super) fn targets(&self) -> Vec<String> {
        let Some(p) = &self.project else { return vec![] };
        if !self.selected.is_empty() {
            return p
                .items
                .iter()
                .filter(|i| self.selected.contains(&i.id))
                .map(|i| i.id.clone())
                .collect();
        }
        self.focused_id().into_iter().collect()
    }

    // ───────────────────────── changes ─────────────────────────

    /// Milestone changes on trackers where the milestone is one of several versions
    /// become `Versions` changes with the complete new list (e.g. with a paired version).
    pub(super) fn expand_versions(&self, changes: Vec<Change>) -> Result<Vec<Change>, String> {
        let Some(p) = self.project.as_ref() else { return Ok(changes) };
        let mut out = Vec::with_capacity(changes.len());
        for c in changes {
            if let Change::Milestone { item, to } = &c {
                if let Some(it) = p.items.iter().find(|i| &i.id == item) {
                    let cid = it.content_id.clone().unwrap_or_default();
                    if let Some(list) = self.backend.versions_after(&cid, &it.versions, to.as_deref())? {
                        out.push(Change::Versions { item: item.clone(), milestone: to.clone(), to: list });
                        continue;
                    }
                }
            }
            out.push(c);
        }
        Ok(out)
    }

}
