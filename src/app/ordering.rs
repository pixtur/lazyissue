//! Mouse, moving issues and groups, separators.
use super::*;

impl App {
    pub fn on_mouse(&mut self, m: MouseEvent) {
        self.on_mouse_inner(m);
        self.update_more();
    }

    pub(super) fn on_mouse_inner(&mut self, m: MouseEvent) {
        let pos = Position::new(m.column, m.row);
        let row_in = |r: Rect, offset: usize| -> Option<usize> {
            r.contains(pos).then(|| offset + (pos.y - r.y) as usize)
        };
        let down = matches!(m.kind, MouseEventKind::Down(MouseButton::Left));
        let scroll = match m.kind {
            MouseEventKind::ScrollDown => 1i32,
            MouseEventKind::ScrollUp => -1,
            _ => 0,
        };

        if self.help {
            if down {
                self.help = false;
            }
            return;
        }
        if self.input.is_some() {
            return; // don't lose typed text to a stray click
        }

        // Popup is modal: clicks outside close it.
        if let Some(pp) = self.popup.as_mut() {
            let n = pp.visible().len();
            if scroll != 0 && self.hits.popup.contains(pos) {
                pp.cursor = (pp.cursor as i32 + scroll).clamp(0, n.saturating_sub(1) as i32) as usize;
            } else if down {
                if let Some(row) = row_in(self.hits.popup_list, self.popup_offset).filter(|&r| r < n) {
                    pp.cursor = row;
                    let i = pp.visible()[row];
                    if pp.is_more(i) {
                        pp.expand();
                    } else if pp.multi() {
                        pp.toggle(i);
                    } else {
                        self.confirm_popup();
                    }
                } else if !self.hits.popup.contains(pos) {
                    self.popup = None;
                }
            }
            return;
        }

        // Dragging list rows to reorder.
        if self.drag.is_some() {
            match m.kind {
                MouseEventKind::Drag(MouseButton::Left) => {
                    let n = self.rows().len();
                    let t = self.hits.table;
                    // Clamp to the list; auto-scroll at the edges.
                    let row = if pos.y < t.y {
                        self.list_offset.saturating_sub(1)
                    } else if pos.y >= t.y + t.height {
                        self.list_offset + t.height as usize
                    } else {
                        self.list_offset + (pos.y - t.y) as usize
                    };
                    self.drag.as_mut().unwrap().over = Some(row.min(n.saturating_sub(1)));
                    return;
                }
                MouseEventKind::Up(MouseButton::Left) => {
                    let d = self.drag.take().unwrap();
                    match d.over {
                        Some(to) if to != d.from_row => self.move_row(d.from_row, to),
                        _ => {}
                    }
                    return;
                }
                _ => {}
            }
        }

        // Sidebar sections
        for (panel, section, list, offset) in self.hits.sidebar.clone() {
            if !section.contains(pos) {
                continue;
            }
            let n = self.entries(panel).len();
            if scroll != 0 {
                // the wheel scrolls the panel; the filter stays (clamped when drawn)
                let o = self.sidebar_offsets.get(&panel).copied().unwrap_or(0) as i32;
                let height = list.height as usize;
                let max = n.saturating_sub(height) as i32;
                self.sidebar_offsets.insert(panel, (o + scroll * 3).clamp(0, max.max(0)) as usize);
                self.sidebar_free.insert(panel);
            } else if down && pos.y == section.y {
                // the title line folds / unfolds the panel
                if self.collapsed.remove(&panel) {
                    self.focus = panel;
                    self.last_sidebar = panel;
                } else {
                    self.collapsed.insert(panel);
                    if self.focus == panel {
                        self.focus = Focus::List;
                    }
                }
            } else if down {
                self.focus = panel;
                self.last_sidebar = panel;
                if let Some(row) = row_in(list, offset).filter(|&r| r < n) {
                    if row != self.cursor(panel) {
                        self.set_cursor(panel, row);
                        self.list_cursor = 0;
                    }
                }
            }
            return;
        }

        // Issue list
        if self.hits.list.contains(pos) {
            let n = self.view_rows().len();
            if scroll != 0 {
                // the wheel scrolls the view; the focused issue stays
                let height = self.hits.table.height as usize;
                let max = n.saturating_sub(height) as i32;
                self.list_offset = (self.list_offset as i32 + scroll * 3).clamp(0, max.max(0)) as usize;
                self.list_free = Some(self.list_cursor);
            } else if down {
                self.focus = Focus::List;
                if self.hits.search.contains(pos) {
                    self.search_active = true;
                } else if let Some(row) = row_in(self.hits.table, self.list_offset).filter(|&r| r < n) {
                    self.search_active = false;
                    // Clicking the marker column (or ctrl-click) toggles selection.
                    if pos.x <= self.hits.table.x + 1 || m.modifiers.contains(KeyModifiers::CONTROL) {
                        if let Some(&(RowRef::Item(i) | RowRef::Extra(i))) = self.view_rows().get(row) {
                            let id = self.item(i).id.clone();
                            if !self.selected.remove(&id) {
                                self.selected.insert(id);
                            }
                        }
                    }
                    self.list_cursor = row;
                    // a click on a section header folds / unfolds it
                    if let Some(RowRef::Section(c, _)) = self.view_rows().get(row).copied() {
                        return self.toggle_section(c);
                    }
                    // only the filtered list can be reordered by dragging
                    // read-only: separators may still be dragged (they are local)
                    let sep = matches!(self.rows().get(row), Some(RowRef::Sep(_)));
                    if row < self.rows().len() && (self.read_only.is_none() || sep || self.may_rank().is_ok()) {
                        self.drag = Some(Drag { from_row: row, over: None });
                    }
                }
            }
            return;
        }

        // Detail
        if self.hits.detail.contains(pos) {
            if scroll > 0 {
                self.detail_scroll += 3;
            } else if scroll < 0 {
                self.detail_scroll = self.detail_scroll.saturating_sub(3);
            } else if down {
                let hit = self.hits.links.iter().find(|(r, _)| r.contains(pos)).map(|(_, a)| a.clone());
                match hit {
                    Some(LinkAction::Open(url)) => self.open_url(&url),
                    Some(LinkAction::Copy(url)) => self.copy(url, "link"),
                    Some(LinkAction::Reveal(id)) => self.reveal(&id),
                    None => self.focus = Focus::Detail,
                }
            }
        }
    }

    /// Put the cursor on an issue (a link in the detail panel): its section unfolds;
    /// an issue the filters hide is named, not shown.
    pub fn reveal(&mut self, id: &str) {
        let Some(p) = &self.project else { return };
        let Some(it) = p.items.iter().find(|i| i.id == id) else { return };
        let name = it.display_id();
        let col = it.status.as_deref().and_then(|s| p.columns.iter().find(|c| c.name == s)).cloned();
        if let Some(col) = col {
            if self.is_folded(&col) {
                let mut f: HashSet<String> = match &self.folded {
                    Some(f) => f.clone(),
                    None => p.columns.iter().filter(|c| self.is_folded(c)).map(|c| c.name.clone()).collect(),
                };
                f.remove(&col.name);
                self.folded = Some(f);
            }
        }
        let at = self
            .view_rows()
            .iter()
            .position(|&r| matches!(r, RowRef::Item(i) | RowRef::Extra(i) if self.item(i).id == id));
        match at {
            Some(i) => {
                self.list_cursor = i;
                self.list_free = None;
                self.focus = Focus::List;
                self.info(format!("Showing {name}"));
            }
            None => self.info(format!("{name} is hidden by the filters")),
        }
    }

    /// Ctrl+K / Ctrl+J: move the focused issue, or all selected visible issues
    /// as a block, to the top / bottom of the cursor's group (between separators).
    pub(super) fn move_to_group_edge(&mut self, bottom: bool) {
        if self.selected.is_empty() {
            if let Some(sid) = self.focused_sep() {
                return self.move_group(sid, bottom);
            }
        }
        let rows = self.rows();
        let cur = self.list_cursor;
        if rows.is_empty() {
            return;
        }
        let ids: HashSet<String> = if self.selected.is_empty() {
            self.focused_id().into_iter().collect()
        } else {
            self.selected.clone()
        };
        let block: Vec<RowRef> = rows
            .iter()
            .copied()
            .filter(|r| matches!(r, RowRef::Item(i) if ids.contains(&self.item(*i).id)))
            .collect();
        if block.is_empty() {
            return;
        }
        let sep_above = (0..=cur.min(rows.len() - 1)).rev().find_map(|k| match rows[k] {
            RowRef::Sep(s) => Some(s),
            _ => None,
        });
        let sep_below = (cur + 1..rows.len()).find_map(|k| match rows[k] {
            RowRef::Sep(s) => Some(s),
            _ => None,
        });
        let mut rest: Vec<RowRef> = rows.iter().copied().filter(|r| !block.contains(r)).collect();
        let pos = if bottom {
            sep_below
                .and_then(|s| rest.iter().position(|r| *r == RowRef::Sep(s)))
                .unwrap_or(rest.len())
        } else {
            sep_above
                .and_then(|s| rest.iter().position(|r| *r == RowRef::Sep(s)))
                .map_or(0, |p| p + 1)
        };
        let moved_ids: Vec<String> = block.iter().filter_map(|&r| match r {
            RowRef::Item(i) => Some(self.item(i).id.clone()),
            _ => None,
        }).collect();
        // the cursor goes along with the moved issue (scrolled into view): moving on to
        // the next one made a second press move the wrong issue
        let focus = Some(self.key(rows[cur.min(rows.len() - 1)]));
        for (k, r) in block.into_iter().enumerate() {
            rest.insert(pos + k, r);
        }
        let group = if bottom { sep_below } else { sep_above }
            .and_then(|s| self.sep(s))
            .map(|s| if s.name.is_empty() { "group".to_string() } else { format!("\"{}\"", s.name) });
        let subject = self.subject(&moved_ids);
        let moved: HashSet<String> = moved_ids.into_iter().collect();
        self.apply_sequence(rest, &moved, focus);
        let edge = if bottom { "bottom" } else { "top" };
        let has_group = if bottom { sep_below.is_some() } else { sep_above.is_some() };
        self.info(match group {
            Some(g) if has_group => format!("Moved {subject} to the {edge} of {g}"),
            _ => format!("Moved {subject} to the {edge}"),
        });
    }

    /// Shift+digit (US symbols) or `,` + digit: move the focused issue / selection
    /// to the top of group `n` (below the n-th visible separator; 0 = top of list).
    /// The cursor stays on the same row so you can keep triaging downwards.
    pub(super) fn move_to_group(&mut self, n: usize) {
        let rows = self.rows();
        let ids: HashSet<String> = if self.selected.is_empty() {
            self.focused_id().into_iter().collect()
        } else {
            self.selected.clone()
        };
        let block: Vec<RowRef> = rows
            .iter()
            .copied()
            .filter(|r| matches!(r, RowRef::Item(i) if ids.contains(&self.item(*i).id)))
            .collect();
        if block.is_empty() {
            return;
        }
        let seps: Vec<u64> = rows.iter().filter_map(|r| if let RowRef::Sep(s) = r { Some(*s) } else { None }).collect();
        if n > seps.len() {
            return self.info(format!("No group {n} — add separators with -"));
        }
        let sep = if n == 0 { None } else { Some(seps[n - 1]) };
        // Group of the (first) moved issue = number of separators above it.
        let first_row = rows.iter().position(|r| *r == block[0]).unwrap_or(0);
        let current = rows[..first_row].iter().filter(|r| matches!(r, RowRef::Sep(_))).count();
        if n == current && block.len() == 1 {
            return self.info(format!("Already in group {n}"));
        }
        let from_below = n < current;
        let mut rest: Vec<RowRef> = rows.iter().copied().filter(|r| !block.contains(r)).collect();
        let pos = if from_below {
            // target is above: append at its end (just above the next separator)
            seps.get(n)
                .and_then(|s| rest.iter().position(|r| *r == RowRef::Sep(*s)))
                .unwrap_or(rest.len())
        } else {
            // target is below (or same): insert at its top (just below its separator)
            sep.and_then(|s| rest.iter().position(|r| *r == RowRef::Sep(s)))
                .map_or(0, |p| p + 1)
        };
        let moved_ids: Vec<String> = block
            .iter()
            .filter_map(|&r| if let RowRef::Item(i) = r { Some(self.item(i).id.clone()) } else { None })
            .collect();
        for (k, r) in block.into_iter().enumerate() {
            rest.insert(pos + k, r);
        }
        let subject = self.subject(&moved_ids);
        let edge = if from_below { "end" } else { "top" };
        let target = match sep.and_then(|s| self.sep(s)) {
            Some(s) if !s.name.is_empty() => format!("the {edge} of group {n} \"{}\"", s.name),
            Some(_) => format!("the {edge} of group {n}"),
            None => format!("the {edge} of the ungrouped issues"),
        };
        let focus = self.sift_focus(&rows, &ids);
        let moved: HashSet<String> = moved_ids.into_iter().collect();
        self.apply_sequence(rest, &moved, focus);
        self.info(format!("Moved {subject} to {target}"));
    }

    /// Where the cursor should go after moving `moved` away: if the focused issue
    /// is being moved, the next issue below that stays (else the previous one);
    /// otherwise the cursor keeps its row. Makes "move away" a sifting action.
    pub(super) fn sift_focus(&self, rows: &[RowRef], moved: &HashSet<String>) -> Option<RowKey> {
        let cur = self.list_cursor.min(rows.len().checked_sub(1)?);
        let key = self.key(rows[cur]);
        let is_moved = matches!(&key, RowKey::Item(id) if moved.contains(id));
        if !is_moved {
            return Some(key);
        }
        let stays = |r: &&RowRef| matches!(**r, RowRef::Item(i) if !moved.contains(&self.item(i).id));
        rows[cur + 1..]
            .iter()
            .find(stays)
            .or_else(|| rows[..cur].iter().rev().find(stays))
            .map(|r| self.key(*r))
    }

    /// Ctrl+J / Ctrl+K on a separator: swap its whole group (separator + issues up to
    /// the next separator) with the group below / above.
    pub(super) fn move_group(&mut self, sid: u64, down: bool) {
        let rows = self.rows();
        let Some(cur) = rows.iter().position(|r| *r == RowRef::Sep(sid)) else { return };
        let len = rows.len();
        let group_end = |start: usize| (start + 1..len).find(|&k| matches!(rows[k], RowRef::Sep(_))).unwrap_or(len);
        let this = cur..group_end(cur);
        let other = if down {
            if this.end == len {
                return self.info("Group is already at the bottom");
            }
            this.end..group_end(this.end)
        } else {
            if cur == 0 {
                return self.info("Group is already at the top");
            }
            let start = (0..cur).rev().find(|&k| matches!(rows[k], RowRef::Sep(_))).unwrap_or(0);
            start..cur
        };
        let (first, second) = if down { (this.clone(), other.clone()) } else { (other.clone(), this.clone()) };
        let mut new_rows: Vec<RowRef> = rows[..first.start].to_vec();
        new_rows.extend_from_slice(&rows[second.clone()]);
        new_rows.extend_from_slice(&rows[first.clone()]);
        new_rows.extend_from_slice(&rows[second.end..]);
        // Move whichever group has fewer issues; the result is the same order.
        let items_in = |r: &std::ops::Range<usize>| -> Vec<String> {
            rows[r.clone()]
                .iter()
                .filter_map(|&x| if let RowRef::Item(i) = x { Some(self.item(i).id.clone()) } else { None })
                .collect()
        };
        let (a, b) = (items_in(&this), items_in(&other));
        let moved: HashSet<String> = if a.len() <= b.len() { a } else { b }.into_iter().collect();
        let name = self.sep(sid).map(|s| s.name.clone()).unwrap_or_default();
        self.apply_sequence(new_rows, &moved, Some(RowKey::Sep(sid)));
        let what = if name.is_empty() { "group".to_string() } else { format!("group \"{name}\"") };
        self.info(format!("Moved {what} {}", if down { "down" } else { "up" }));
    }

    /// Groups of the current list: (number, name, issue count). Group 0 is
    /// everything above the first separator.
    pub fn groups(&self) -> Vec<(usize, String, usize)> {
        let mut out = vec![(0, String::new(), 0)];
        for r in self.rows() {
            match r {
                RowRef::Sep(s) => {
                    let name = self.sep(s).map(|x| x.name.clone()).unwrap_or_default();
                    out.push((out.len(), name, 0));
                }
                RowRef::Item(_) => out.last_mut().unwrap().2 += 1,
                RowRef::Divider | RowRef::Extra(_) | RowRef::Section(..) => {}
            }
        }
        out
    }

    /// J / K: swap the focused row (issue or separator) with its neighbour.
    pub(super) fn move_focused(&mut self, down: bool) {
        if !self.selected.is_empty() {
            return self.move_selection(down);
        }
        let rows = self.rows();
        let cur = self.list_cursor;
        if rows.is_empty() || (down && cur + 1 >= rows.len()) || (!down && cur == 0) {
            return;
        }
        let to = if down { cur + 1 } else { cur - 1 };
        self.move_row(cur, to);
    }

    /// J/K with a selection: gather scattered selected issues into one block at the
    /// cursor; once they form a block, move the block one row down / up.
    pub(super) fn move_selection(&mut self, down: bool) {
        let rows = self.rows();
        if rows.is_empty() {
            return;
        }
        let is_sel = |r: &RowRef| matches!(r, RowRef::Item(i) if self.selected.contains(&self.item(*i).id));
        let pos: Vec<usize> = (0..rows.len()).filter(|&k| is_sel(&rows[k])).collect();
        let Some(&first) = pos.first() else {
            return self.info("Selected issues are not in this list");
        };
        let last = *pos.last().unwrap();
        let cur = self.list_cursor.min(rows.len() - 1);
        let block: Vec<RowRef> = pos.iter().map(|&k| rows[k]).collect();
        let mut rest: Vec<RowRef> = rows.iter().copied().filter(|r| !is_sel(r)).collect();
        let contiguous = last - first + 1 == pos.len();
        let at = if !contiguous {
            // gather at the cursor: as many non-selected rows above it as now
            (0..cur).filter(|&k| !is_sel(&rows[k])).count()
        } else if down {
            if last + 1 >= rows.len() {
                return;
            }
            first + 1
        } else {
            if first == 0 {
                return;
            }
            first - 1
        };
        rest.splice(at..at, block);
        let moved: HashSet<String> = pos.iter().filter_map(|&k| match rows[k] {
            RowRef::Item(i) => Some(self.item(i).id.clone()),
            _ => None,
        }).collect();
        // keep the cursor on the same row (if it was on the block, it moves along)
        let focus = Some(self.key(rows[cur]));
        self.apply_sequence(rest, &moved, focus);
        if !contiguous {
            self.info(format!("Gathered {} issues", moved.len()));
        }
    }

    // ───────────────────────── separators ─────────────────────────

    /// `-`: insert a separator above the focused row (or delete the focused separator).
    pub(super) fn separator_key(&mut self) {
        if let Some(sid) = self.focused_sep() {
            return self.delete_separator(sid);
        }
        self.input = Some(InputPopup { body: TextInput::new(""), in_body: false,
            kind: InputKind::Separator,
            item_id: String::new(),
            title: "New separator (name optional)".into(),
            input: TextInput::default(),
        });
    }

    pub(super) fn delete_separator(&mut self, sid: u64) {
        let name = self.sep(sid).map(|s| s.name.clone()).unwrap_or_default();
        self.seps.list.retain(|s| s.id != sid);
        self.save_seps();
        self.clamp_cursor();
        self.info(if name.is_empty() { "Removed separator".to_string() } else { format!("Removed separator \"{name}\"") });
    }

    pub(super) fn rename_separator(&mut self, sid: u64) {
        let name = self.sep(sid).map(|s| s.name.clone()).unwrap_or_default();
        self.input = Some(InputPopup { body: TextInput::new(""), in_body: false,
            kind: InputKind::Separator,
            item_id: sid.to_string(),
            title: "Rename separator".into(),
            input: TextInput::new(&name),
        });
    }

    pub(super) fn submit_separator(&mut self, ip: InputPopup) {
        let name = ip.input.text().trim().to_string();
        if let Ok(sid) = ip.item_id.parse::<u64>() {
            if let Some(s) = self.seps.list.iter_mut().find(|s| s.id == sid) {
                s.name = name;
            }
            self.save_seps();
            return;
        }
        let rows = self.rows();
        let (before, insert_at) = match rows.get(self.list_cursor) {
            Some(RowRef::Item(i)) => (Some(self.item(*i).id.clone()), self.seps.list.len()),
            Some(RowRef::Sep(s)) => {
                let at = self.seps.list.iter().position(|x| x.id == *s).unwrap_or(0);
                (self.seps.list[at].before.clone(), at)
            }
            _ => (None, self.seps.list.len()),
        };
        self.seps.next_id += 1;
        let id = self.seps.next_id;
        self.seps.list.insert(insert_at, Separator { id, before, name });
        self.save_seps();
        if let Some(i) = self.row_index(&RowKey::Sep(id)) {
            self.list_cursor = i;
        }
    }

    // ───────────────────────── popups ─────────────────────────

}
