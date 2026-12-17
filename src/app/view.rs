//! The sidebar entries, filters, list rows, sections and search.
use super::*;

impl App {
    /// The issues the sidebar describes: the selected ones, else those of the
    /// separator group under the cursor, else the focused issue.
    pub fn described_items(&self) -> Vec<&Item> {
        let Some(p) = &self.project else { return vec![] };
        if !self.selected.is_empty() {
            return p.items.iter().filter(|i| self.selected.contains(&i.id)).collect();
        }
        match self.focused_sep() {
            Some(_) => {
                let ids = self.group_ids_at_cursor();
                p.items.iter().filter(|i| ids.contains(&i.id)).collect()
            }
            None => self.focused().into_iter().collect(),
        }
    }

    pub fn entries(&self, f: Focus) -> Vec<Entry> {
        self.entries_with(f, true)
    }

    /// Entries of a sidebar panel; `shorten`: the milestone list may end in "show N more…".
    pub(super) fn entries_with(&self, f: Focus, shorten: bool) -> Vec<Entry> {
        let ic = theme::icons();
        let Some(p) = &self.project else { return vec![] };
        let e = |label: &str, filter: Filt, color: Color, icon: &'static str| Entry {
            label: label.to_string(),
            filter,
            color,
            icon,
            dim: false,
            more: false,
        };
        match f {
            Focus::Milestones => {
                let mut v = vec![
                    e("All", Filt::Any, theme::TEXT, ic.all),
                    e(self.no_milestone_label(), Filt::Missing, theme::PEACH, ic.inbox),
                ];
                // latest first
                let ms: Vec<(String, bool)> = p.milestones().into_iter().rev().collect();
                // Shortened unless the user opened the rest, or a hidden one is the filter.
                let fixed = v.len();
                let expanded = !shorten
                    || (self.ms_more && self.focus == Focus::Milestones)
                    || self.cursor(Focus::Milestones) >= fixed + MILESTONES_SHOWN;
                let shown = if expanded { ms.len() } else { ms.len().min(MILESTONES_SHOWN) };
                for (t, open) in &ms[..shown] {
                    v.push(Entry {
                        dim: !open,
                        ..e(t, Filt::Is(t.clone()), theme::BLUE, ic.milestone)
                    });
                }
                if shown < ms.len() {
                    v.push(Entry {
                        dim: true,
                        more: true,
                        ..e(&format!("show {} more…", ms.len() - shown), Filt::Any, theme::OVERLAY0, ic.all)
                    });
                }
                v
            }
            Focus::Status => {
                let mut v = vec![e("All", Filt::Any, theme::TEXT, ic.all)];
                if !p.columns.is_empty() {
                    for c in &p.columns {
                        v.push(Entry {
                            dim: c.role == Role::Closed,
                            ..e(&c.name, Filt::Is(c.name.clone()), theme::role_color(c.role), "●")
                        });
                    }
                    return v;
                }
                if let Some(sf) = &p.status_field {
                    for n in sf.names() {
                        v.push(e(&n, Filt::Is(n.clone()), theme::status_color(p, Some(&n)), "●"));
                    }
                }
                v.push(e("No status", Filt::Missing, theme::OVERLAY0, "○"));
                v
            }
            Focus::State => {
                let mut v = vec![
                    e("Open", Filt::Is("open".into()), theme::GREEN, ic.open),
                    e("Closed", Filt::Is("closed".into()), theme::MAUVE, ic.closed),
                    e("All", Filt::Any, theme::TEXT, ic.all),
                ];
                // Jira: resolution vs. status is too inconsistent to be useful
                if !p.jira {
                    v.push(e("Mismatch", Filt::Is("mismatch".into()), theme::PEACH, ic.warn));
                }
                v
            }
            Focus::Labels => {
                let mut v = vec![
                    e("All", Filt::Any, theme::TEXT, ic.all),
                    e("No labels", Filt::Missing, theme::OVERLAY0, ic.tag),
                ];
                // most frequent in the current list first (other filters and search apply)
                let filters = self.active_filters();
                let mut count: HashMap<&str, usize> = HashMap::new();
                for it in p.items.iter().filter(|it| self.matches(it, Some(Focus::Labels), &filters)) {
                    for l in &it.labels {
                        *count.entry(l.name.as_str()).or_default() += 1;
                    }
                }
                let mut labels = p.labels();
                labels.sort_by_key(|l| std::cmp::Reverse(count.get(l.name.as_str()).copied().unwrap_or(0)));
                // Shortened: the most frequent, the focused / selected issues' labels and
                // the active filter.
                let expanded = !shorten || (self.labels_more && self.focus == Focus::Labels);
                // the whole list (opened with "show N more…"): alphabetical, to find a label
                if self.labels_more && self.focus == Focus::Labels {
                    labels.sort_by(|a, b| crate::model::natural_cmp(&a.name.to_lowercase(), &b.name.to_lowercase()));
                }
                let keep: HashSet<String> = if expanded {
                    HashSet::new()
                } else {
                    let mut k: HashSet<String> = self
                        .described_items()
                        .into_iter()
                        .chain(self.focused())
                        .flat_map(|it| it.labels.iter().map(|l| l.name.clone()))
                        .collect();
                    if let Filt::Is(t) = &self.label_filter {
                        k.insert(t.clone());
                    }
                    k
                };
                // hidden: (used by some issue, used by none: e.g. a repository's defaults)
                let (mut hidden, mut unused) = (0, 0);
                for (k, l) in labels.iter().enumerate() {
                    let used = count.get(l.name.as_str()).is_some_and(|&n| n > 0);
                    if expanded || (k < LABELS_SHOWN && used) || keep.contains(&l.name) {
                        v.push(e(&l.name, Filt::Is(l.name.clone()), theme::label_color(&l.color), ic.tag));
                    } else if used {
                        hidden += 1;
                    } else {
                        unused += 1;
                    }
                }
                let more = match (hidden, unused) {
                    (0, 0) => None,
                    (h, 0) => Some(format!("show {h} more…")),
                    (0, u) => Some(format!("show {u} unused…")),
                    (h, u) => Some(format!("show {h} more, {u} unused…")),
                };
                if let Some(more) = more {
                    v.push(Entry { dim: true, more: true, ..e(&more, Filt::Any, theme::OVERLAY0, ic.all) });
                }
                v
            }
            Focus::Type => {
                let mut v = vec![e("All", Filt::Any, theme::TEXT, ic.all)];
                for t in &p.issue_types {
                    v.push(e(&t.name, Filt::Is(t.name.clone()), theme::type_color(&t.color), ic.tag));
                }
                v.push(e("No type", Filt::Missing, theme::OVERLAY0, ic.tag));
                v
            }
            _ => vec![],
        }
    }

    pub fn filter_of(&self, f: Focus) -> Filt {
        if f == Focus::Labels {
            return self.label_filter.clone();
        }
        self.entries(f)
            .get(self.cursor(f))
            .map(|e| e.filter.clone())
            .unwrap_or(Filt::Any)
    }

    pub fn panel_match(&self, f: Focus, filt: &Filt, it: &Item) -> bool {
        match (f, filt) {
            (_, Filt::Any) => true,
            (Focus::Milestones, Filt::Missing) => it.milestone.is_none(),
            (Focus::Milestones, Filt::Is(t)) => it.milestone.as_deref() == Some(t),
            (Focus::Status, Filt::Missing) => it.status.is_none(),
            (Focus::Status, Filt::Is(t)) => it.status.as_deref() == Some(t),
            (Focus::Labels, Filt::Missing) => it.labels.is_empty(),
            (Focus::Labels, Filt::Is(t)) => it.labels.iter().any(|l| &l.name == t),
            // PRs and drafts have no type: not "untyped"
            (Focus::Type, Filt::Missing) => it.issue_type.is_none() && it.kind == Kind::Issue,
            (Focus::Type, Filt::Is(t)) => it.issue_type.as_deref() == Some(t),
            (Focus::State, Filt::Is(t)) => match t.as_str() {
                "open" => !it.closed,
                "closed" => it.closed,
                _ => self.project.as_ref().is_some_and(|p| is_mismatch(p, it)),
            },
            _ => true,
        }
    }

    /// Compute the rows and search matches once for the frame about to be drawn. Drawing
    /// changes only layout state (offsets, hit areas), never what these depend on, and
    /// the panels ask for them many times per frame.
    pub fn begin_frame(&mut self) {
        self.frame = None;
        let search = match &self.project {
            Some(p) if !self.search.trim().is_empty() => Some(p.items.iter().filter(|it| self.search_match(it)).map(|it| it.id.clone()).collect()),
            _ => None,
        };
        self.frame = Some(FrameView { search, ..Default::default() });
        let (rows, visible, extra) = (self.rows(), self.visible(), self.extra_matches());
        if let Some(f) = self.frame.as_mut() {
            (f.rows, f.visible, f.extra) = (Some(rows), Some(visible), Some(extra));
        }
    }

    /// After drawing: back to computing on demand (key handling changes the state).
    pub fn end_frame(&mut self) {
        self.frame = None;
    }

    pub(super) fn search_match(&self, it: &Item) -> bool {
        if self.search.trim().is_empty() {
            return true;
        }
        if let Some(hits) = self.frame.as_ref().and_then(|f| f.search.as_ref()) {
            return hits.contains(&it.id);
        }
        let hay = format!(
            "#{} {} {} {} {} {} {}",
            it.number.unwrap_or(0),
            it.key.as_deref().unwrap_or(""),
            it.title,
            it.body,
            it.labels.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(" "),
            it.assignees.join(" "),
            it.author.clone().unwrap_or_default()
        )
        .to_lowercase();
        self.search
            .to_lowercase()
            .split_whitespace()
            .all(|t| hay.contains(t))
    }

    /// Does the item pass all filters, except the one of panel `skip`?
    pub fn matches(&self, it: &Item, skip: Option<Focus>, filters: &[(Focus, Filt)]) -> bool {
        filters
            .iter()
            .filter(|(f, _)| Some(*f) != skip)
            .all(|(f, filt)| self.panel_match(*f, filt, it))
            && self.search_match(it)
    }

    /// (closed, total) issues in a milestone entry, regardless of other filters
    /// (like GitHub's milestone progress).
    /// The milestone panel's entry for issues without one.
    pub fn no_milestone_label(&self) -> &'static str {
        if self.is_jira() { "No version" } else { "No milestone" }
    }

    pub fn is_jira(&self) -> bool {
        self.project.as_ref().is_some_and(|p| p.jira)
    }

    pub fn active_filters(&self) -> Vec<(Focus, Filt)> {
        SIDEBAR.iter().map(|&f| (f, self.filter_of(f))).collect()
    }

    pub fn visible(&self) -> Vec<usize> {
        if let Some(v) = self.frame.as_ref().and_then(|f| f.visible.clone()) {
            return v;
        }
        let Some(p) = &self.project else { return vec![] };
        let filters = self.active_filters();
        (0..p.items.len())
            .filter(|&i| self.matches(&p.items[i], None, &filters))
            .collect()
    }

    /// Count per sidebar entry (respecting the other panels' filters).
    pub fn counts(&self, f: Focus, entries: &[Entry]) -> Vec<usize> {
        let Some(p) = &self.project else { return vec![0; entries.len()] };
        let filters = self.active_filters();
        let base: Vec<&Item> = p
            .items
            .iter()
            .filter(|it| self.matches(it, Some(f), &filters))
            .collect();
        entries
            .iter()
            .map(|e| base.iter().filter(|it| self.panel_match(f, &e.filter, it)).count())
            .collect()
    }

    pub fn item(&self, idx: usize) -> &Item {
        &self.project.as_ref().unwrap().items[idx]
    }

    /// List rows: visible items with separators interleaved.
    pub fn rows(&self) -> Vec<RowRef> {
        if let Some(r) = self.frame.as_ref().and_then(|f| f.rows.clone()) {
            return r;
        }
        self.rows_for(&self.active_filters(), &[])
    }

    /// Rows (issues + separators) for the given filters, leaving out `exclude`d items.
    /// A reorder that would move an issue into another status section: why it is refused.
    pub(super) fn crosses_section(&self, rows: &[RowRef], moved: &HashSet<String>) -> Option<String> {
        let p = self.project.as_ref()?;
        let mut section: Option<usize> = None;
        for r in rows {
            match *r {
                RowRef::Section(c, _) => section = Some(c),
                RowRef::Item(i) if moved.contains(&p.items[i].id) => {
                    let own = p.items[i].status.as_deref().and_then(|s| p.columns.iter().position(|c| c.name == s));
                    if section.is_some() && own.is_some() && own != section {
                        return Some("That would move the issue into another status: change the status instead".into());
                    }
                }
                _ => {}
            }
        }
        None
    }

    /// Is the list split into status sections? With board columns and Status "All".
    pub fn sections_active(&self, filters: &[(Focus, Filt)]) -> bool {
        self.project.as_ref().is_some_and(|p| !p.columns.is_empty())
            && filters.iter().any(|(f, x)| *f == Focus::Status && *x == Filt::Any)
    }

    /// Is a status section folded? Never while searching: matches must stay visible.
    pub fn is_folded(&self, column: &Column) -> bool {
        if !self.search.trim().is_empty() {
            return false;
        }
        match &self.folded {
            Some(f) => f.contains(&column.name),
            None => matches!(column.role, Role::Muted | Role::Closed),
        }
    }

    pub(super) fn toggle_section(&mut self, c: usize) {
        let Some(col) = self.project.as_ref().and_then(|p| p.columns.get(c)).cloned() else { return };
        if !self.search.trim().is_empty() {
            return self.info("Sections stay open while searching");
        }
        let mut f: HashSet<String> = match &self.folded {
            Some(f) => f.clone(),
            None => self.project.as_ref().unwrap().columns.iter().filter(|c| self.is_folded(c)).map(|c| c.name.clone()).collect(),
        };
        if !f.remove(&col.name) {
            f.insert(col.name.clone());
        }
        self.folded = Some(f);
        if let Some(i) = self.row_index(&RowKey::Section(c)) {
            self.list_cursor = i;
        }
        self.clamp_cursor();
    }

    pub fn rows_for(&self, filters: &[(Focus, Filt)], exclude: &[String]) -> Vec<RowRef> {
        let Some(p) = &self.project else { return vec![] };
        let vis: Vec<usize> = (0..p.items.len())
            .filter(|&i| self.matches(&p.items[i], None, filters) && !exclude.contains(&p.items[i].id))
            .collect();
        if self.sections_active(filters) {
            return self.section_rows(p, &vis);
        }
        let mut out = Vec::with_capacity(vis.len() + self.seps.list.len());
        let mut seen = HashSet::new();
        // separators by the item they stand above (in list order), not a scan per item
        let mut above: HashMap<&str, Vec<u64>> = HashMap::new();
        for s in &self.seps.list {
            if let Some(b) = s.before.as_deref() {
                above.entry(b).or_default().push(s.id);
            }
        }
        for &i in &vis {
            let id = &p.items[i].id;
            if !seen.insert(id.as_str()) {
                continue; // never show an item (and its separators) twice
            }
            if let Some(seps) = above.get(id.as_str()) {
                out.extend(seps.iter().map(|&s| RowRef::Sep(s)));
            }
            out.push(RowRef::Item(i));
        }
        for s in &self.seps.list {
            if s.before.is_none() {
                out.push(RowRef::Sep(s.id));
            }
        }
        out
    }

    /// Rows split into one section per board column (in `columns` order). Each section
    /// keeps the rank order; separators show inside the section of the issue they are
    /// attached to. Folded sections show only their header.
    pub(super) fn section_rows(&self, p: &Project, vis: &[usize]) -> Vec<RowRef> {
        let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); p.columns.len() + 1];
        let mut seen = HashSet::new();
        for &i in vis {
            if !seen.insert(p.items[i].id.as_str()) {
                continue;
            }
            let c = p.items[i].status.as_deref().and_then(|s| p.columns.iter().position(|c| c.name == s));
            buckets[c.unwrap_or(p.columns.len())].push(i);
        }
        let mut out = Vec::new();
        for (c, items) in buckets.iter().enumerate() {
            if items.is_empty() {
                continue;
            }
            // issues without a known column: at the end, without a header
            if let Some(col) = p.columns.get(c) {
                out.push(RowRef::Section(c, items.len()));
                if self.is_folded(col) {
                    continue;
                }
            }
            for &i in items {
                let id = p.items[i].id.as_str();
                for s in &self.seps.list {
                    if s.before.as_deref() == Some(id) {
                        out.push(RowRef::Sep(s.id));
                    }
                }
                out.push(RowRef::Item(i));
            }
        }
        for s in &self.seps.list {
            if s.before.is_none() {
                out.push(RowRef::Sep(s.id));
            }
        }
        out
    }

    pub(super) fn key(&self, r: RowRef) -> RowKey {
        match r {
            RowRef::Item(i) | RowRef::Extra(i) => RowKey::Item(self.item(i).id.clone()),
            RowRef::Sep(s) => RowKey::Sep(s),
            RowRef::Divider => RowKey::Sep(u64::MAX), // never stored; just a stable key
            RowRef::Section(c, _) => RowKey::Section(c),
        }
    }

    /// Issues of the group whose separator is under the cursor (empty otherwise).
    pub fn group_ids_at_cursor(&self) -> Vec<String> {
        if self.focused_sep().is_none() {
            return vec![];
        }
        self.rows()
            .iter()
            .skip(self.list_cursor + 1)
            .map_while(|&r| if let RowRef::Item(i) = r { Some(self.item(i).id.clone()) } else { None })
            .collect()
    }

}
