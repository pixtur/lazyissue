use crate::app::*;
use crate::model::*;
use crate::theme::*;
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{
    Block, BorderType, Cell, Clear, List, ListItem, ListState, Paragraph, Row, Scrollbar, ScrollbarOrientation,
    ScrollbarState, Table, TableState, Wrap,
};
use unicode_width::UnicodeWidthStr;

fn fg(c: Color) -> Style {
    Style::default().fg(c)
}

/// Drop emoji whose display width terminals disagree on (emoji + VS16 like "🛣️",
/// or text-presentation emoji). Mismatched widths leave stray characters behind.
pub fn clean(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut changed = false;
    for (i, &c) in chars.iter().enumerate() {
        let next_vs16 = chars.get(i + 1) == Some(&'\u{FE0F}');
        let narrow_emoji = (c as u32) >= 0x1F000 && unicode_width::UnicodeWidthChar::width(c) == Some(1);
        if c == '\u{FE0F}' || c == '\u{200D}' || next_vs16 || narrow_emoji {
            changed = true;
            continue;
        }
        out.push(c);
    }
    if changed { out.trim().to_string() } else { out }
}

fn trunc(s: &str, max: usize) -> String {
    let s = &clean(s);
    if s.width() <= max {
        return s.to_string();
    }
    let mut out = String::new();
    let mut w = 0;
    for ch in s.chars() {
        let cw = unicode_width::UnicodeWidthChar::width(ch).unwrap_or(0);
        if w + cw + 1 > max {
            break;
        }
        out.push(ch);
        w += cw;
    }
    out.push('…');
    out
}

fn panel_block(focused: bool) -> Block<'static> {
    Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(fg(if focused { LAVENDER } else { SURFACE1 }))
}

/// Draw a "├────┤" rule joining the borders of `outer` at row `y`.
/// `text` with every occurrence of the search words marked (case-insensitive).
/// The background of a search match.
pub fn search_mark_bg() -> Color {
    blend(PEACH, BASE, 0.28)
}

fn highlight(text: &str, query: &str, base: Style) -> Vec<Span<'static>> {
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars.iter().map(|c| c.to_lowercase().next().unwrap_or(*c)).collect();
    let mut hit = vec![false; chars.len()];
    for term in query.split_whitespace() {
        let t: Vec<char> = term.chars().map(|c| c.to_lowercase().next().unwrap_or(c)).collect();
        if t.is_empty() || t.len() > lower.len() {
            continue;
        }
        for i in 0..=lower.len() - t.len() {
            if lower[i..i + t.len()] == t[..] {
                hit[i..i + t.len()].iter_mut().for_each(|h| *h = true);
            }
        }
    }
    // a light shade behind the match; the text keeps its color
    let mark = base.bg(search_mark_bg());
    let mut out = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let j = (i..chars.len()).find(|&j| hit[j] != hit[i]).unwrap_or(chars.len());
        out.push(Span::styled(chars[i..j].iter().collect::<String>(), if hit[i] { mark } else { base }));
        i = j;
    }
    out
}

fn rule(f: &mut Frame, outer: Rect, y: u16, focused: bool) {
    rule_color(f, outer, y, if focused { LAVENDER } else { SURFACE1 });
}

fn rule_color(f: &mut Frame, outer: Rect, y: u16, color: Color) {
    let w = outer.width as usize;
    if w < 2 {
        return;
    }
    let s = format!("├{}┤", "─".repeat(w - 2));
    f.render_widget(
        Paragraph::new(s).style(fg(color)),
        Rect { x: outer.x, y, width: outer.width, height: 1 },
    );
}

fn segs(parts: &[(String, Color)], border: Color) -> Line<'static> {
    let mut spans = Vec::new();
    for (t, c) in parts {
        spans.push(Span::styled("┤ ", fg(border)));
        spans.push(Span::styled(t.clone(), fg(*c)));
        spans.push(Span::styled(" ├", fg(border)));
    }
    Line::from(spans).right_aligned()
}

pub fn draw(f: &mut Frame, app: &mut App) {
    // the rows and search matches, computed once for all panels of this frame
    app.begin_frame();
    draw_frame(f, app);
    app.end_frame();
}

fn draw_frame(f: &mut Frame, app: &mut App) {
    let area = f.area();
    app.hits = Hits::default();
    f.render_widget(Block::default().style(Style::default().bg(BASE).fg(TEXT)), area);
    let rows = Layout::vertical([Constraint::Min(1), Constraint::Length(1)]).split(area);
    let (main, footer) = (rows[0], rows[1]);

    if app.project.is_none() {
        draw_loading(f, main, app);
    } else {
        let show_detail = main.width >= 110;
        let cols = if show_detail {
            // the detail panel: 28% of the width plus 10 columns
            let detail = main.width as u32 * 28 / 100 + 10;
            Layout::horizontal([Constraint::Length(25), Constraint::Min(50), Constraint::Length(detail as u16)]).split(main)
        } else {
            Layout::horizontal([Constraint::Length(25), Constraint::Min(30)]).split(main)
        };
        draw_sidebar(f, cols[0], app);
        draw_list(f, cols[1], app);
        app.hits.links.clear();
        if show_detail {
            set_issue_urls(app);
            LINKS.with(|l| l.borrow_mut().clear());
            draw_detail(f, cols[2], app);
            app.hits.detail = cols[2];
            app.hits.links = link_hits(f.buffer_mut(), cols[2]);
            if app.group_prefix {
                draw_group_picker(f, cols[2], app, true);
            }
        } else if app.group_prefix {
            draw_group_picker(f, centered(main, 50, 16), app, false);
        }
    }
    draw_footer(f, footer, app);

    if app.popup.is_some() {
        draw_popup(f, area, app);
    }
    if app.input.as_ref().is_some_and(|ip| ip.kind == InputKind::Body) {
        draw_editor(f, main, app);
    } else if app.input.is_some() {
        draw_input(f, area, app);
    }
    draw_toast(f, main, app);
    draw_confirm_details(f, main, app);
    if app.help {
        draw_help(f, area);
    }
}

fn draw_loading(f: &mut Frame, area: Rect, app: &App) {
    let ic = icons();
    let text = match &app.load_error {
        Some(e) => {
            let mut t = vec![
                Line::styled(format!("{} Could not load {}", ic.app, app.name), fg(RED).bold()),
                Line::raw(""),
            ];
            t.extend(e.lines().map(|l| Line::styled(l.to_string(), fg(SUBTEXT))));
            t.extend([Line::raw(""), Line::styled("r retry · q quit", fg(OVERLAY0))]);
            t
        }
        None => vec![Line::styled(
            format!("{} Loading {} …", ic.app, app.name),
            fg(BLUE).bold(),
        )],
    };
    let h = text.len() as u16;
    let r = Rect { y: area.y + area.height.saturating_sub(h) / 2, height: h.min(area.height), ..area };
    f.render_widget(Paragraph::new(text).alignment(Alignment::Center).wrap(Wrap { trim: true }), r);
}

// ───────────────────────── sidebar ─────────────────────────

fn draw_sidebar(f: &mut Frame, area: Rect, app: &mut App) {
    let ic = icons();
    let area = Rect { x: area.x + 1, width: area.width.saturating_sub(2), ..area };
    let title = app.project.as_ref().map(|p| p.title.clone()).unwrap_or_default();
    let header = vec![
        Line::from(vec![
            Span::styled(format!("{} ", ic.app), fg(BLUE)),
            Span::styled("lazyissue", fg(BLUE).bold()),
            Span::styled(format!(" {}", crate::VERSION), fg(SURFACE1)),
        ]),
        // under the name: as far in as the icon (an emoji is two columns wide) and a space
        Line::styled(
            format!("{}{}", " ".repeat(ic.app.width() + 1), trunc(&title, (area.width as usize).saturating_sub(ic.app.width() + 1))),
            fg(SUBTEXT),
        ),
    ];
    let entries: Vec<(Focus, Vec<Entry>)> = SIDEBAR.iter().map(|&f| (f, app.entries(f))).collect();
    let mut cons = vec![Constraint::Length(3)];
    // the full label list takes the room of the other panels (they show their filter only)
    let labels_open = app.labels_more && app.focus == Focus::Labels;
    let is_folded = |f: &Focus| app.collapsed.contains(f) && app.focus != *f;
    for (i, (f, e)) in entries.iter().enumerate() {
        let folded = is_folded(f);
        // a blank line after a folded title, unless another folded title follows
        let next_folded = entries.get(i + 1).is_none_or(|(n, _)| is_folded(n));
        cons.push(if folded {
            Constraint::Length(if next_folded { 1 } else { 2 })
        } else if labels_open && *f != Focus::Labels {
            Constraint::Length(3.min(e.len() as u16 + 2))
        } else if *f == Focus::Labels {
            Constraint::Min(3)
        } else if *f == Focus::Milestones {
            Constraint::Max(e.len() as u16 + 2)
        } else {
            Constraint::Length(e.len() as u16 + 2)
        });
    }
    let parts = Layout::vertical(cons).split(area);
    f.render_widget(Paragraph::new(header), parts[0]);
    for (i, (panel, e)) in entries.iter().enumerate() {
        let (name, icon) = match panel {
            Focus::Milestones => (if app.is_jira() { "Versions" } else { "Milestones" }, ic.milestone),
            Focus::Status => ("Status", ic.status),
            Focus::State => ("State", ic.state),
            Focus::Type => ("Type", ic.tag),
            _ => ("Labels", ic.tag),
        };
        let hit = draw_section(f, parts[i + 1], app, *panel, i + 1, name, icon, e);
        if let Some((list_rect, offset)) = hit {
            app.sidebar_offsets.insert(*panel, offset);
            app.hits.sidebar.push((*panel, parts[i + 1], list_rect, offset));
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_section(
    f: &mut Frame,
    area: Rect,
    app: &App,
    panel: Focus,
    num: usize,
    name: &str,
    icon: &str,
    entries: &[Entry],
) -> Option<(Rect, usize)> {
    let focused = app.focus == panel;
    if area.height < if app.collapsed.contains(&panel) && !focused { 1 } else { 2 } {
        return None;
    }
    let hc = if focused { LAVENDER } else { BLUE };
    let w = area.width as usize;
    let _ = icon;
    let collapsed = app.collapsed.contains(&panel);
    let folded = collapsed && !focused;
    // the number key as a keycap
    let key = Span::styled(num.to_string(), Style::default().fg(MANTLE).bg(if focused { LAVENDER } else { blend(OVERLAY0, BASE, 0.55) }));
    // a filter other than the panel's default (its first entry: All, or State's Open)
    let filtered = app.cursor(panel) != 0;
    let name_style = fg(if filtered && folded { YELLOW } else { hc }).add_modifier(if focused { Modifier::BOLD } else { Modifier::empty() });
    // ▸ folded; ▾ folded but open while focused
    let mark = if folded { "▸ " } else if collapsed { "▾ " } else { "" };
    // the mark sits in the padding left of the sidebar
    if !mark.is_empty() && area.x > 0 {
        f.render_widget(Paragraph::new(Span::styled(mark.trim_end(), fg(OVERLAY0))), Rect { x: area.x - 1, y: area.y, width: 1, height: 1 });
    }
    let mut header = vec![Span::styled(name.to_string(), name_style)];
    if folded {
        // one line: the values of the issue under the cursor (or the selection)
        let described = app.described_items();
        let values: Vec<&str> = if described.is_empty() {
            vec![]
        } else {
            entries
                .iter()
                .filter(|e| e.filter != Filt::Any && described.iter().any(|it| app.panel_match(panel, &e.filter, it)))
                .map(|e| e.label.as_str())
                .collect()
        };
        if !values.is_empty() {
            header.push(Span::styled(": ", fg(OVERLAY0)));
            let room = w.saturating_sub(header.iter().map(|s| s.width()).sum::<usize>() + 4); // " ══" + keycap
            header.push(Span::styled(trunc(&values.join(", "), room), fg(TEXT)));
        }
    }
    let used: usize = header.iter().map(|s| s.width()).sum::<usize>() + key.width();
    header.push(Span::raw(" "));
    // a folded panel: a dark double line
    let rule = if folded { "═" } else { "─" };
    header.push(Span::styled(rule.repeat(w.saturating_sub(used + 1)), fg(if focused { LAVENDER } else { SURFACE1 })));
    header.push(key);
    f.render_widget(Paragraph::new(Line::from(header)), Rect { height: 1, ..area });
    if folded {
        return Some((Rect { y: area.y, height: 0, ..area }, 0));
    }

    let counts = app.counts(panel, entries);
    let sections = app.sections_active(&app.active_filters());
    let cur = app.cursor(panel);
    // Which entries describe the issue under the cursor (Some(true)) or only other
    // selected issues (Some(false))?
    let described = app.described_items();
    let cursor_issue = app.focused();
    let describes = |e: &Entry| -> Option<bool> {
        if e.filter == Filt::Any || described.is_empty() {
            return None;
        }
        // the issue under the cursor (the one in the detail panel): filled
        if let Some(f) = cursor_issue {
            if app.panel_match(panel, &e.filter, f) {
                return Some(true);
            }
        }
        let n = described.iter().filter(|it| app.panel_match(panel, &e.filter, it)).count();
        match cursor_issue {
            // other selected issues: outlined
            Some(_) => (n > 0).then_some(false),
            // no issue under the cursor (a group line): filled = all of them, outlined = some
            None => (n > 0).then_some(n == described.len()),
        }
    };
    let items: Vec<ListItem> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let active = i == cur;
            let count = if e.more { String::new() } else { counts[i].to_string() };
            let marker = if active { "▍" } else { " " };
            let left_w = w.saturating_sub(count.width() + 4);
            let label = trunc(&e.label, left_w);
            let pad = w.saturating_sub(label.width() + count.width() + 3);
            // Status / label entries keep their color; milestones are plain text.
            let base = if e.dim {
                OVERLAY0
            } else if matches!(panel, Focus::Status | Focus::Labels | Focus::Type) {
                e.color
            } else {
                TEXT
            };
            let mut lstyle = if e.more { fg(OVERLAY0).italic() } else { fg(base) };
            // Status "All" with sections: the open ones are bold, like a table of contents
            if panel == Focus::Status && sections {
                let open = app.project.as_ref().and_then(|p| p.column(&e.label)).is_some_and(|c| !app.is_folded(c));
                if open {
                    lstyle = lstyle.bold();
                }
            }
            if active {
                lstyle = lstyle.fg(if e.color == TEXT { LAVENDER } else { e.color }).bold();
            }
            // Flash entries an edit just moved issues into (fades out).
            let flash = app
                .flash_t()
                .filter(|_| app.flash.iter().any(|(f, l)| *f == panel && *l == e.label));
            if let Some(t) = flash {
                let k = (1.0 - t).powi(2);
                lstyle = lstyle.bg(blend(PEACH, BASE, k * 0.55)).bold();
            }
            ListItem::new(Line::from(vec![
                Span::styled(marker, fg(if focused { LAVENDER } else { BLUE })),
                match describes(e) {
                    Some(true) => Span::styled("•", fg(PEACH).bold()),
                    Some(false) => Span::styled("◦", fg(PEACH)),
                    None => Span::raw(" "),
                },
                Span::styled(label, lstyle),
                Span::raw(" ".repeat(pad)),
                Span::styled(count, fg(if counts[i] == 0 { SURFACE1 } else { OVERLAY0 })),
            ]))
        })
        .collect();
    let r = Rect { y: area.y + 1, height: area.height - 1, ..area };
    let lr = Rect { height: r.height.saturating_sub(1), ..r };
    // scrolled with the wheel: keep the view, don't pull it back to the active entry
    let free = app.sidebar_free.contains(&panel);
    let n = items.len();
    let mut items = items;
    if free && focused {
        if let Some(it) = items.get_mut(cur) {
            *it = std::mem::replace(it, ListItem::new("")).style(Style::default().bg(SURFACE0));
        }
    }
    let offset = *app.sidebar_offsets.get(&panel).unwrap_or(&0);
    let offset = if free { offset.min(n.saturating_sub(lr.height as usize)) } else { offset };
    let mut st = ListState::default().with_offset(offset).with_selected(if free { None } else { Some(cur) });
    let list = List::new(items).highlight_style(if focused {
        Style::default().bg(SURFACE0)
    } else {
        Style::default()
    });
    f.render_stateful_widget(list, lr, &mut st);
    Some((lr, st.offset()))
}

// ───────────────────────── list ─────────────────────────

fn item_icon(it: &Item) -> (&'static str, Color) {
    let ic = icons();
    match (&it.kind, it.closed, it.state_reason.as_deref()) {
        (Kind::Draft, _, _) => (ic.draft, OVERLAY0),
        (Kind::PullRequest, false, _) => (ic.pr, GREEN),
        (Kind::PullRequest, true, Some("MERGED")) => (ic.pr, MAUVE),
        (Kind::PullRequest, true, _) => (ic.pr, RED),
        (_, false, _) => (ic.open, GREEN),
        (_, true, Some("NOT_PLANNED")) => (ic.closed, OVERLAY0),
        (_, true, _) => (ic.closed, MAUVE),
    }
}

/// Everything the rows of one frame share: the columns and per-project lookups.
struct RowCtx {
    cols: Vec<crate::config::ListColumn>,
    /// assignee display name → short name
    people: std::collections::HashMap<String, String>,
    /// all issues share one Jira project: the key column shows only the number
    number_only: bool,
    /// the focused issue (emphasized: bar, bold title, bright number)
    cursor: Option<String>,
    list_focused: bool,
    /// width of the title column (longer titles end in a fade and `…`)
    title_w: usize,
}

/// Person colors: calm, distinct on the dark background.
const PEOPLE: [Color; 6] = [TEAL, PEACH, MAUVE, BLUE, YELLOW, SAPPHIRE];

impl RowCtx {
    fn new(app: &App, show_ms: bool) -> Self {
        use crate::config::ListColumn as C;
        let p = app.project.as_ref();
        let jira = p.is_some_and(|p| p.jira);
        let mut cols = match &app.display.list.columns {
            Some(c) => c.clone(),
            None if jira => vec![C::Type, C::Priority, C::Key, C::Title, C::Assignee, C::Labels, C::Milestone],
            None => vec![C::State, C::Key, C::Type, C::Title, C::Labels, C::StatusName, C::Size, C::Milestone],
        };
        if !show_ms {
            cols.retain(|c| *c != C::Milestone);
        }
        let names = p.into_iter().flat_map(|p| p.items.iter()).flat_map(|i| i.assignees.iter().map(String::as_str));
        let people = crate::people::short_names(names, &app.display.people);
        let mut prefixes = p.into_iter().flat_map(|p| p.items.iter()).filter_map(|i| i.key.as_deref()?.rsplit_once('-').map(|x| x.0));
        let first = prefixes.next();
        let number_only = first.is_some() && prefixes.all(|x| Some(x) == first);
        RowCtx { cols, people, number_only, cursor: app.focused_id(), list_focused: app.focus == Focus::List, title_w: usize::MAX }
    }

    fn key_text(&self, it: &Item) -> String {
        match (&it.key, it.number) {
            (Some(_), Some(n)) if self.number_only => n.to_string(),
            _ if it.id.starts_with("tmp:") => "#…".into(),
            _ => it.display_id(),
        }
    }

    /// Column widths, given what the table has room for.
    fn widths(&self, app: &App, table_w: u16) -> Vec<Constraint> {
        use crate::config::ListColumn as C;
        let p = app.project.as_ref();
        let items = p.map(|p| p.items.as_slice()).unwrap_or(&[]);
        let w = |c: C| -> u16 {
            match c {
                C::State | C::Priority => 1,
                C::Type => app.display.list.type_icons.values().map(|i| i.width()).max().unwrap_or(1).max(1) as u16,
                C::Key => items.iter().map(|i| self.key_text(i).width()).max().unwrap_or(4).clamp(3, 14) as u16,
                C::Assignee => self.people.values().map(|s| s.width()).max().unwrap_or(0).min(5) as u16,
                C::StatusName => 11,
                C::Size => 3,
                C::Milestone => items.iter().filter_map(|i| i.milestone.as_ref()).map(|m| m.width()).max().unwrap_or(0).clamp(4, 12) as u16,
                C::Title | C::Labels => 0,
            }
        };
        // selection marker + fixed columns + spacing; labels only while the title keeps >= 40
        let fixed: i32 = 1 + self.cols.iter().map(|&c| w(c) as i32 + 1).sum::<i32>();
        let labels_w = (table_w as i32 - fixed - 40).clamp(0, 18) as u16;
        let labels_w = if labels_w < 8 { 0 } else { labels_w };
        let mut v = vec![Constraint::Length(1)];
        for &c in &self.cols {
            v.push(match c {
                C::Title => Constraint::Fill(1),
                C::Labels => Constraint::Length(labels_w),
                c => Constraint::Length(w(c)),
            });
        }
        v
    }
}

/// Color of an issue's status: by its board column's role (Jira), else the option's color.
fn status_col(app: &App, it: &Item) -> Color {
    match app.project.as_ref().and_then(|p| p.column(it.status.as_deref()?)) {
        Some(c) => role_color(c.role),
        None => app.project.as_ref().map_or(OVERLAY0, |p| status_color(p, it.status.as_deref())),
    }
}

/// Priority symbol by distance to the usual priority: ‼ / ↑ above, nothing, ↓ below.
fn priority_mark(app: &App, it: &Item) -> (&'static str, Color) {
    let Some(p) = &app.project else { return (" ", OVERLAY0) };
    let pos = |name: &str| p.priorities.iter().position(|x| x == name);
    match (it.priority.as_deref().and_then(pos), p.usual_priority.as_deref().and_then(pos)) {
        (Some(i), Some(u)) if i + 1 < u => ("‼", PEACH),
        (Some(i), Some(u)) if i < u => ("↑", YELLOW),
        (Some(i), Some(u)) if i > u => ("↓", OVERLAY0),
        _ => (" ", OVERLAY0),
    }
}

/// One issue row of the list table. `bg`: the row's background when the caller paints
/// one (cursor, glow); otherwise the selection tint or the list background.
fn item_row(app: &App, it: &Item, ctx: &RowCtx, bg: Option<Color>) -> Row<'static> {
    use crate::config::ListColumn as C;
    let ic = icons();
    let is_sel = app.selected.contains(&it.id);
    let tcol = if is_sel {
        YELLOW
    } else if it.closed {
        OVERLAY0
    } else {
        TEXT
    };
    let is_cur = ctx.cursor.as_deref() == Some(it.id.as_str());
    let mark = if is_sel {
        Span::styled(ic.selected, fg(YELLOW).bold())
    } else if is_cur {
        Span::styled("▍", fg(if ctx.list_focused { LAVENDER } else { OVERLAY0 }))
    } else {
        Span::raw(" ")
    };
    let row_bg = bg.unwrap_or(if is_sel { blend(YELLOW, BASE, SELECT_TINT) } else { BASE });
    let mut cells = vec![Cell::from(mark)];
    for &c in &ctx.cols {
        cells.push(match c {
            C::State => {
                let (icon, icol) = item_icon(it);
                Cell::from(Span::styled(icon, fg(icol)))
            }
            C::Type => Cell::from(match &it.issue_type {
                Some(t) => match app.display.list.type_icons.get(t) {
                    Some(icon) => Span::styled(icon.clone(), fg(type_col(app, t))),
                    None => Span::styled("●", fg(type_col(app, t))),
                },
                None => Span::raw(" "),
            }),
            C::Priority => {
                let (m, col) = priority_mark(app, it);
                Cell::from(Span::styled(m, fg(col)))
            }
            C::Key => Cell::from(Span::styled(ctx.key_text(it), fg(if is_cur { SUBTEXT } else { OVERLAY0 }))),
            C::Title => {
                let title = clean(&it.title);
                let base = if is_sel || is_cur { fg(tcol).bold() } else { fg(tcol) };
                // a prefix naming the issue's labels takes their accent color
                let mut spans = Vec::new();
                let rest = match title_prefix_labels(&title, &it.labels) {
                    Some((n, _)) => {
                        let at = title.char_indices().nth(n).map_or(title.len(), |(i, _)| i);
                        spans.extend(highlight(&title[..at], &app.search, base.fg(PREFIX_COLOR)));
                        title[at..].to_string()
                    }
                    None => title,
                };
                spans.extend(highlight(&rest, &app.search, base));
                Cell::from(Line::from(fade_trunc(spans, ctx.title_w, row_bg)))
            }
            C::Assignee => Cell::from(match it.assignees.first().and_then(|a| Some((a, ctx.people.get(a)?))) {
                Some((a, s)) => {
                    let style = fg(PEOPLE[crate::people::color_index(s, PEOPLE.len())]);
                    // your own issues stand out
                    let me = app.project.as_ref().is_some_and(|p| !p.viewer.is_empty() && *a == p.viewer);
                    Span::styled(s.clone(), if me { style.bold() } else { style })
                }
                None => Span::raw(""),
            }),
            C::Labels => Cell::from(Line::from(match title_prefix_labels(&clean(&it.title), &it.labels) {
                // the labels the title names come first, in the prefix's color
                Some((_, named)) => {
                    let mut v: Vec<Span> = Vec::new();
                    for n in &named {
                        if !v.is_empty() {
                            v.push(Span::raw(" "));
                        }
                        v.push(Span::styled(clean(n), fg(PREFIX_COLOR)));
                    }
                    let others: Vec<Label> = it.labels.iter().filter(|l| !named.contains(&l.name)).cloned().collect();
                    if !others.is_empty() && !v.is_empty() {
                        v.push(Span::raw(" "));
                    }
                    v.extend(label_spans(&others));
                    v
                }
                None => label_spans(&it.labels),
            })),
            C::StatusName => Cell::from(Span::styled(it.status.clone().unwrap_or_default(), fg(app.project.as_ref().map_or(OVERLAY0, |p| status_color(p, it.status.as_deref()))))),
            C::Size => Cell::from(Span::styled(
                it.size.clone().unwrap_or_default(),
                fg(match (&app.project, it.size.as_deref()) {
                    (Some(p), Some(s)) => size_color(p, s),
                    _ => OVERLAY0,
                }),
            )),
            C::Milestone => Cell::from(Span::styled(clean(&it.milestone.clone().unwrap_or_default()), fg(BLUE))),
        });
    }
    if is_sel {
        // faint yellow tint across the whole row
        Row::new(cells).style(Style::default().bg(blend(YELLOW, BASE, SELECT_TINT)))
    } else {
        Row::new(cells)
    }
}

/// Cells at the end of a cut-off title that fade toward the background.
const FADE_CELLS: usize = 4;

/// Cut `spans` to `max` display cells. A cut line ends in `…`, and the last few cells
/// before it fade from their color toward the background (`bg`, or a span's own
/// background such as a search mark). Lines that fit are returned unchanged.
fn fade_trunc(spans: Vec<Span<'static>>, max: usize, bg: Color) -> Vec<Span<'static>> {
    use unicode_width::UnicodeWidthChar;
    let total: usize = spans.iter().map(|s| s.content.width()).sum();
    if max == 0 {
        return Vec::new();
    }
    if total <= max {
        return spans;
    }
    // whole characters, leaving one cell for the ellipsis
    let keep = max - 1;
    let mut chars: Vec<(char, usize, Style)> = Vec::new();
    let mut w = 0;
    'outer: for s in &spans {
        for ch in s.content.chars() {
            let cw = ch.width().unwrap_or(0);
            if w + cw > keep {
                break 'outer;
            }
            chars.push((ch, cw, s.style));
            w += cw;
        }
    }
    // short columns fade less, so most of the title stays readable
    let n = FADE_CELLS.min(w / 3);
    // k: share of the original color left (1 = unchanged, 0 = background)
    let faded = |style: Style, k: f32| style.fg(blend(style.fg.unwrap_or(TEXT), style.bg.unwrap_or(bg), k));
    // the ellipsis: the color of the last character kept, half faded, on the row background
    let last = chars.last().map_or(spans[0].style, |c| c.2);
    let ell = faded(Style { bg: None, ..last }, 0.5);
    let mut out: Vec<Span<'static>> = Vec::new();
    let mut at = 0;
    for (ch, cw, style) in chars {
        // cells from this character's start to the cut
        let d = w - at;
        at += cw;
        let style = if d <= n { faded(style, d as f32 / (n + 1) as f32) } else { style };
        match out.last_mut() {
            Some(s) if s.style == style => s.content.to_mut().push(ch),
            _ => out.push(Span::styled(ch.to_string(), style)),
        }
    }
    out.push(Span::styled("…", ell));
    out
}

/// Background tint of selected rows (share of YELLOW over BASE).
const SELECT_TINT: f32 = 0.13;
/// The same, under the cursor: brighter than both a selected row and the cursor alone.
const SELECT_CURSOR_TINT: f32 = 0.24;

/// Background of the row under the cursor (a selected one keeps its tint, brighter).
fn cursor_bg(app: &App, focused: bool) -> Color {
    let selected = app.focused().is_some_and(|it| app.selected.contains(&it.id));
    match (selected, focused) {
        (true, true) => blend(YELLOW, BASE, SELECT_CURSOR_TINT),
        (true, false) => blend(YELLOW, BASE, (SELECT_TINT + SELECT_CURSOR_TINT) / 2.0),
        (false, true) => SURFACE0,
        (false, false) => Color::Rgb(0x28, 0x28, 0x3a),
    }
}

/// A detail field with several values: whole values packed into lines of `width`;
/// wrapped lines start in the value column (under the first value, not the name).
fn field_lines(key: Span<'static>, values: Vec<Span<'static>>, sep: &str, width: usize) -> Vec<Line<'static>> {
    let indent = key.width();
    let room = width.saturating_sub(indent).max(10);
    let mut out: Vec<Line> = Vec::new();
    let mut cur: Vec<Span> = vec![key];
    let mut used = 0;
    let n = values.len();
    for (i, v) in values.into_iter().enumerate() {
        let tail = if i + 1 < n { sep.trim_end() } else { "" };
        let wid = v.width() + tail.width();
        if used > 0 && used + 1 + wid > room {
            out.push(Line::from(std::mem::replace(&mut cur, vec![Span::raw(" ".repeat(indent))])));
            used = 0;
        }
        if used > 0 {
            cur.push(Span::raw(" "));
            used += 1;
        }
        let style = v.style;
        cur.push(v);
        if !tail.is_empty() {
            cur.push(Span::styled(tail.to_string(), style));
        }
        used += wid;
    }
    out.push(Line::from(cur));
    out
}

/// Mark the search words in rendered lines (detail panel), keeping each span's style.
fn mark_matches(lines: Vec<Line<'static>>, query: &str) -> Vec<Line<'static>> {
    if query.trim().is_empty() {
        return lines;
    }
    lines
        .into_iter()
        .map(|l| {
            let spans: Vec<Span> = l.spans.into_iter().flat_map(|s| highlight(&s.content, query, s.style)).collect();
            Line { spans, ..l }
        })
        .collect()
}

/// Color of a title prefix and the labels it names.
const PREFIX_COLOR: Color = SAPPHIRE;

/// A title prefix that names the issue's labels, like `Summary:` or `Admintool/Codes:`:
/// (prefix length in chars, including the colon; the labels it names). Every part
/// (split at `/` and `,`) must be a label of the issue, ignoring case, spaces, `-`, `_`.
pub fn title_prefix_labels(title: &str, labels: &[Label]) -> Option<(usize, Vec<String>)> {
    let colon = title.find(": ")?;
    let prefix = &title[..colon];
    if prefix.trim().is_empty() || prefix.chars().count() > 40 {
        return None;
    }
    let norm = |s: &str| s.chars().filter(|c| !matches!(c, ' ' | '-' | '_')).flat_map(char::to_lowercase).collect::<String>();
    let mut found = Vec::new();
    for part in prefix.split(['/', ',']).map(str::trim) {
        let l = labels.iter().find(|l| !part.is_empty() && norm(&l.name) == norm(part))?;
        found.push(l.name.clone());
    }
    Some((prefix.chars().count() + 1, found))
}

fn label_spans(labels: &[Label]) -> Vec<Span<'static>> {
    let mut v = Vec::new();
    for (i, l) in labels.iter().enumerate() {
        if i > 0 {
            v.push(Span::raw(" "));
        }
        v.push(Span::styled(clean(&l.name), fg(label_color(&l.color))));
    }
    v
}

fn draw_list(f: &mut Frame, area: Rect, app: &mut App) {
    let ic = icons();
    let focused = app.focus == Focus::List;
    // Modes color the whole frame, so they can't be missed: typing a search (peach),
    // issues selected (yellow).
    let mode = if app.search_active {
        Some(PEACH)
    } else if !app.selected.is_empty() {
        Some(YELLOW)
    } else {
        None
    };
    let border = mode.unwrap_or(if focused { LAVENDER } else { SURFACE1 });
    let vis = app.view_rows();

    let mut crumbs: Vec<String> = Vec::new();
    for &pf in &SIDEBAR {
        let es = app.entries(pf);
        if let Some(e) = es.get(app.cursor(pf)) {
            if e.filter != Filt::Any || pf == Focus::Milestones {
                crumbs.push(if pf == Focus::Milestones && e.filter == Filt::Any {
                    "All milestones".into()
                } else {
                    e.label.clone()
                });
            }
        }
    }

    let sel = app.selected.len();
    let mut bottom = vec![("manual order".to_string(), SUBTEXT)];
    if sel > 0 {
        bottom.push((format!("{} {sel} selected", ic.selected), YELLOW));
    }
    let pos = if vis.is_empty() { 0 } else { app.list_cursor + 1 };
    bottom.push((format!("{pos}/{}", vis.len()), SUBTEXT));

    let block = panel_block(focused)
        .border_style(fg(border))
        .title(Line::from(vec![
            Span::styled("┤", fg(border)),
            Span::styled(" 0 ", fg(if mode.is_some() || focused { border } else { OVERLAY0 })),
            Span::styled("├", fg(border)),
        ]))
        .title_bottom(segs(&bottom, border));
    let inner = block.inner(area);
    f.render_widget(block, area);
    if inner.height < 4 {
        return;
    }

    // Title row, rule, search row, table
    let title = Line::from(vec![
        Span::styled(format!(" {} ", ic.milestone), fg(GREEN)),
        Span::styled(clean(&crumbs.join("  ›  ")), fg(BLUE).bold()),
    ]);
    f.render_widget(Paragraph::new(title), Rect { height: 1, ..inner });
    rule_color(f, area, inner.y + 1, border);
    // all matching issues, including those in folded sections and outside the filters
    let matches = app.visible().len() + app.extra_matches().len();
    let found = if app.search.trim().is_empty() {
        String::new()
    } else {
        format!("   {matches} match{}", if matches == 1 { "" } else { "es" })
    };
    let search = if app.search_active {
        Line::from(vec![
            Span::styled(format!(" {} ", ic.search), fg(PEACH).bold()),
            Span::styled(app.search.clone(), fg(TEXT).bold()),
            Span::styled("▏", fg(PEACH)),
            Span::styled(found, fg(PEACH)),
            Span::styled(
                if app.search.is_empty() { "title, description, labels, people" } else { "   enter keep · esc clear" },
                fg(if app.search.is_empty() { OVERLAY0 } else { SUBTEXT }),
            ),
        ])
        .style(Style::default().bg(blend(PEACH, BASE, 0.22)))
    } else if !app.search.is_empty() {
        Line::from(vec![
            Span::styled(format!(" {} ", ic.search), fg(YELLOW).bold()),
            Span::styled(app.search.clone(), fg(YELLOW).bold()),
            Span::styled(found, fg(YELLOW)),
            Span::styled("   esc clear", fg(OVERLAY0)),
        ])
        .style(Style::default().bg(blend(YELLOW, BASE, 0.12)))
    } else {
        Line::from(vec![
            Span::styled(format!(" {} ", ic.search), fg(GREEN)),
            Span::styled("Search", fg(OVERLAY0)),
        ])
    };
    f.render_widget(Paragraph::new(search), Rect { y: inner.y + 2, height: 1, ..inner });
    app.hits.list = area;
    app.hits.search = Rect { y: inner.y + 2, height: 1, ..inner };

    let table_area = Rect { y: inner.y + 3, height: inner.height - 3, ..inner };
    app.list_height = table_area.height as usize;
    if vis.is_empty() {
        f.render_widget(
            Paragraph::new(Line::styled("No issues match", fg(OVERLAY0))).alignment(Alignment::Center),
            Rect { y: table_area.y + 1, height: 1, ..table_area },
        );
        return;
    }

    let show_ms = app.filter_of(Focus::Milestones) == Filt::Any;
    let mut ctx = RowCtx::new(app, show_ms);
    let p = app.project.as_ref().unwrap();
    // Items currently gliding (drawn on top later; their slot stays empty).
    let anim_t = app
        .anim
        .as_ref()
        .map(|a| a.start.elapsed().as_secs_f32() / ANIM_DURATION.as_secs_f32())
        .filter(|t| *t < 1.0);
    let flying: Vec<(String, i32)> = match (anim_t, &app.anim) {
        (Some(_), Some(a)) => a.items.clone(),
        _ => vec![],
    };
    // Landed: highlight fading out (k = 1 → 0).
    let landed: Option<(f32, &Vec<(String, i32)>)> = app.anim.as_ref().and_then(|a| {
        let since = a.start.elapsed().checked_sub(ANIM_DURATION)?;
        let k = 1.0 - since.as_secs_f32() / LAND_FADE.as_secs_f32();
        (k > 0.0).then_some((k * k, &a.items))
    });
    // scrolled with the wheel: keep the view instead of pulling it back to the cursor
    let free = app.list_free == Some(app.list_cursor);
    // the cursor row's background is its row style: the table's highlight style would be
    // painted over the search marks
    let cur_bg = Style::default().bg(cursor_bg(app, focused));
    // the cursor row after a wheel scroll: tinted over the table below
    let free_bg = if focused { SURFACE0 } else { Color::Rgb(0x28, 0x28, 0x3a) };
    let free_cur = |k: usize| (free && k == app.list_cursor).then_some(free_bg);
    // the title column's width, where long titles are cut with a fade
    let widths = ctx.widths(app, table_area.width);
    if let Some(t) = ctx.cols.iter().position(|&c| c == crate::config::ListColumn::Title) {
        let cols = Layout::horizontal(widths.clone()).spacing(1).split(Rect::new(0, 0, table_area.width, 1));
        ctx.title_w = cols.get(t + 1).map_or(usize::MAX, |r| r.width as usize);
    }
    let ctx = ctx;
    let flying_ids: std::collections::HashSet<&str> = flying.iter().map(|(id, _)| id.as_str()).collect();
    let landed = landed.map(|(k, ids)| (k, ids.iter().map(|(id, _)| id.as_str()).collect::<std::collections::HashSet<&str>>()));
    // Only the rows on screen are built (the table would drop the others): the window
    // follows the cursor like ratatui's own scrolling, or stays put after a wheel scroll.
    let h = table_area.height as usize;
    let offset = if free {
        app.list_offset.min(vis.len().saturating_sub(h))
    } else {
        let o = app.list_offset.min(vis.len().saturating_sub(1));
        if app.list_cursor < o {
            app.list_cursor
        } else if app.list_cursor >= o + h {
            app.list_cursor + 1 - h
        } else {
            o
        }
    };
    let window = offset..(offset + h).min(vis.len());
    let rows: Vec<Row> = vis[window.clone()]
        .iter()
        .zip(window.clone())
        .map(|(&r, k)| (k, !free && k == app.list_cursor, r))
        .map(|(k_row, is_cur, r)| match r {
            RowRef::Item(i) if is_cur && !flying_ids.contains(p.items[i].id.as_str()) => {
                item_row(app, &p.items[i], &ctx, cur_bg.bg).style(cur_bg)
            }
            RowRef::Extra(i) if is_cur => item_row(app, &p.items[i], &ctx, cur_bg.bg).style(cur_bg.add_modifier(Modifier::DIM)),
            RowRef::Item(i) if !flying_ids.contains(p.items[i].id.as_str()) => match &landed {
                Some((k, ids)) if ids.contains(p.items[i].id.as_str()) => {
                    let bg = blend(LAVENDER, BASE, MOVE_GLOW * k);
                    item_row(app, &p.items[i], &ctx, Some(bg)).style(Style::default().bg(bg))
                }
                _ => item_row(app, &p.items[i], &ctx, free_cur(k_row)),
            },
            // search match outside the filters: dimmed a little
            RowRef::Extra(i) => item_row(app, &p.items[i], &ctx, free_cur(k_row)).style(Style::default().add_modifier(Modifier::DIM)),
            // separators, section headers: drawn on top later, the cursor tint below them
            _ if is_cur => Row::new(vec![Cell::from("")]).style(cur_bg),
            _ => Row::new(vec![Cell::from("")]),
        })
        .collect();

    let table = Table::new(rows, widths.clone()).column_spacing(1);
    if !free {
        app.list_free = None;
    }
    let mut st = TableState::default().with_selected(if free { None } else { Some(app.list_cursor - offset) });
    f.render_stateful_widget(table, table_area, &mut st);
    app.list_offset = offset;
    if free && app.list_cursor >= app.list_offset && app.list_cursor < app.list_offset + table_area.height as usize {
        let y = table_area.y + (app.list_cursor - app.list_offset) as u16;
        f.buffer_mut().set_style(Rect { y, height: 1, ..table_area }, Style::default().bg(free_bg));
    }
    // Rows changed from outside (another person, another tool): a fading glow.
    if let Some(p) = app.project.as_ref() {
        for k in app.list_offset..(app.list_offset + table_area.height as usize).min(vis.len()) {
            let (RowRef::Item(i) | RowRef::Extra(i)) = vis[k] else { continue };
            if let Some(t) = app.remote_flash_t(&p.items[i].id) {
                let glow = (1.0 - t).powi(2) * 0.45;
                let y = table_area.y + (k - app.list_offset) as u16;
                f.buffer_mut().set_style(Rect { y, height: 1, ..table_area }, Style::default().bg(blend(SAPPHIRE, BASE, glow)));
            }
        }
    }
    // Gliding items: ease-out from old to new screen row.
    if let Some(t) = anim_t {
        let e = 1.0 - (1.0 - t).powi(3);
        let p = app.project.as_ref().unwrap();
        let row_of: std::collections::HashMap<&str, usize> = vis
            .iter()
            .enumerate()
            .filter_map(|(k, r)| match r {
                RowRef::Item(i) if flying_ids.contains(p.items[*i].id.as_str()) => Some((p.items[*i].id.as_str(), k)),
                _ => None,
            })
            .collect();
        for (id, old_y) in &flying {
            let Some(&new_idx) = row_of.get(id.as_str()) else {
                continue;
            };
            // Off-screen targets: glide to just past the visible edge over the full
            // duration instead of leaving the screen within a frame or two.
            let new_y = (new_idx as i32 - app.list_offset as i32).clamp(0, table_area.height as i32 - 1);
            let y = (*old_y as f32 + (new_y - old_y) as f32 * e).round() as i32;
            if y < 0 || y >= table_area.height as i32 {
                continue;
            }
            let Some(it) = p.items.iter().find(|i| i.id == *id) else { continue };
            let r = Rect { y: table_area.y + y as u16, height: 1, ..table_area };
            f.render_widget(Clear, r);
            f.render_widget(
                Table::new(vec![item_row(app, it, &ctx, Some(blend(LAVENDER, BASE, MOVE_GLOW)))], widths.clone())
                    .column_spacing(1)
                    .style(Style::default().bg(blend(LAVENDER, BASE, MOVE_GLOW))),
                r,
            );
        }
    }
    // Scrollbar on the right border of the list frame (only when it overflows).
    let total = vis.len();
    let view = table_area.height as usize;
    if total > view {
        let mut sb = ScrollbarState::new(total.saturating_sub(view))
            .position(app.list_offset)
            .viewport_content_length(view);
        f.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│"))
                .thumb_symbol("┃")
                .track_style(fg(border))
                .thumb_style(fg(if focused { LAVENDER } else { OVERLAY0 })),
            Rect { y: table_area.y, height: table_area.height, ..area },
            &mut sb,
        );
    }
    app.hits.table = table_area;
    // Separator rows: a full-width numbered line with the group name.
    let mut group = 0;
    for (k, r) in vis.iter().enumerate() {
        if *r == RowRef::Divider && k >= app.list_offset && k < app.list_offset + table_area.height as usize {
            let n = vis.len() - k - 1;
            let label = format!(" {n} more match{} outside the filters ", if n == 1 { "" } else { "es" });
            let w = table_area.width as usize;
            let line = Line::from(vec![
                Span::styled("╌╌", fg(OVERLAY0)),
                Span::styled(label.clone(), fg(SUBTEXT).italic()),
                Span::styled("╌".repeat(w.saturating_sub(2 + label.width())), fg(OVERLAY0)),
            ]);
            let y = table_area.y + (k - app.list_offset) as u16;
            f.render_widget(Paragraph::new(line), Rect { y, height: 1, ..table_area });
            continue;
        }
        if let RowRef::Section(c, n) = *r {
            if k < app.list_offset || k >= app.list_offset + table_area.height as usize {
                continue;
            }
            let Some(col) = app.project.as_ref().and_then(|p| p.columns.get(c)) else { continue };
            let folded = app.is_folded(col);
            let color = if col.role == Role::Closed { OVERLAY0 } else { role_color(col.role) };
            let y = table_area.y + (k - app.list_offset) as u16;
            let w = table_area.width as usize;
            let head = format!("{} {} ", if folded { "▸" } else { "▾" }, clean(&col.name));
            let count = format!(" {n} ");
            let line = Line::from(vec![
                Span::styled(head.clone(), fg(color).bold()),
                Span::styled(count.clone(), fg(OVERLAY0)),
                Span::styled("─".repeat(w.saturating_sub(head.width() + count.width())), fg(SURFACE0)),
            ]);
            let mut style = Style::default().bg(blend(color, BASE, 0.07));
            if k == app.list_cursor {
                style = style.bg(if focused { SURFACE0 } else { Color::Rgb(0x28, 0x28, 0x3a) });
            }
            f.render_widget(Paragraph::new(line).style(style), Rect { y, height: 1, ..table_area });
            continue;
        }
        let RowRef::Sep(sid) = r else { continue };
        group += 1;
        if k < app.list_offset || k >= app.list_offset + table_area.height as usize {
            continue;
        }
        let name = app.sep(*sid).map(|s| clean(&s.name)).unwrap_or_default();
        let y = table_area.y + (k - app.list_offset) as u16;
        let w = table_area.width as usize;
        let label = if name.is_empty() { String::new() } else { format!(" {name} ") };
        let num = format!("{group} ");
        let line = Line::from(vec![
            Span::styled(num.clone(), fg(PEACH).bold()),
            Span::styled("──", fg(OVERLAY0)),
            Span::styled(label.clone(), fg(YELLOW).bold()),
            Span::styled("─".repeat(w.saturating_sub(2 + num.width() + label.width())), fg(OVERLAY0)),
        ]);
        let mut style = Style::default();
        if k == app.list_cursor {
            style = style.bg(if focused { SURFACE0 } else { Color::Rgb(0x28, 0x28, 0x3a) });
        }
        f.render_widget(Paragraph::new(line).style(style), Rect { y, height: 1, ..table_area });
    }
    // Drop indicator while dragging a row
    if let Some(d) = &app.drag {
        if let Some(over) = d.over.filter(|&o| o != d.from_row) {
            if over >= app.list_offset && over < app.list_offset + table_area.height as usize {
                let y = table_area.y + (over - app.list_offset) as u16;
                let below = over > d.from_row;
                let r = Rect { y, height: 1, ..table_area };
                f.buffer_mut().set_style(r, Style::default().bg(SURFACE1));
                let mark = if below { "▼" } else { "▲" };
                f.render_widget(Paragraph::new(Span::styled(mark, fg(LAVENDER).bold())), Rect { width: 1, ..r });
            }
        }
    }
}

// ───────────────────────── detail ─────────────────────────

/// What a link in rendered markdown points to.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkTarget {
    Url(String),
    /// an issue of the project: (item id, its URL)
    Issue(String, String),
}

/// A loaded issue that links in the detail panel point to.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KnownIssue {
    pub id: String,
    /// how it is named: `#123` (GitHub) or its key `PROJ-123` (Jira)
    pub name: String,
    pub url: String,
    pub title: String,
}

/// The project's issues, for links and references to them in descriptions and comments.
#[derive(Default)]
pub struct IssueIndex {
    /// by URL (`url_key`)
    by_url: std::collections::HashMap<String, KnownIssue>,
    /// by reference: `#123` (the focused issue's repository) or `PROJ-123`
    by_ref: std::collections::HashMap<String, KnownIssue>,
    /// Jira: references are keys (`PROJ-123`), only with these project keys
    /// (so `UTF-8` stays text); GitHub: references are `#123`
    jira: bool,
    key_prefixes: std::collections::HashSet<String>,
    /// URL of an issue not loaded = `ref_base` + its number or key (from the focused
    /// issue's URL: `…/owner/repo/issues/`, `…/browse/`)
    ref_base: Option<String>,
}

impl IssueIndex {
    pub fn new(p: &Project, focused: Option<&Item>) -> Self {
        let mut ix = IssueIndex { jira: p.jira, ..Default::default() };
        let here = focused.and_then(|f| f.repo.as_deref());
        for it in &p.items {
            let (Some(url), Some(name)) = (it.url.as_deref(), it.key.clone().or_else(|| it.number.map(|n| format!("#{n}")))) else {
                continue;
            };
            let known = KnownIssue { id: it.id.clone(), name: name.clone(), url: url.to_string(), title: clean(&it.title) };
            ix.by_url.insert(url_key(url).to_string(), known.clone());
            if let Some(k) = &it.key {
                if let Some((prefix, _)) = k.rsplit_once('-') {
                    ix.key_prefixes.insert(prefix.to_string());
                }
                ix.by_ref.insert(name, known);
            } else if it.repo.as_deref() == here {
                ix.by_ref.insert(name, known);
            }
        }
        ix.ref_base = focused.and_then(|f| f.url.as_deref()).and_then(|u| {
            let u = url_key(u);
            if p.jira {
                u.rsplit_once('/').map(|(b, _)| format!("{b}/"))
            } else {
                ["/issues/", "/pull/"].iter().find_map(|m| u.rfind(m).map(|at| format!("{}/issues/", &u[..at])))
            }
        });
        ix
    }

    /// The length of an issue reference at the start of `s` (`#123` on GitHub,
    /// `PROJ-123` on Jira with a project key of this project), if there is one.
    pub fn ref_len(&self, s: &str) -> Option<usize> {
        let digits = |t: &str| t.bytes().take_while(u8::is_ascii_digit).count();
        let n = if self.jira {
            let prefix = s.bytes().take_while(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || *b == b'_').count();
            if prefix == 0 || !s.as_bytes()[0].is_ascii_uppercase() || !self.key_prefixes.contains(&s[..prefix]) {
                return None;
            }
            let rest = s[prefix..].strip_prefix('-')?;
            let d = digits(rest);
            (d > 0).then_some(prefix + 1 + d)?
        } else {
            let d = digits(s.strip_prefix('#')?);
            (d > 0).then_some(1 + d)?
        };
        // not glued to more of a word (`#12a`, `PROJ-1x`)
        let next = s[n..].chars().next();
        next.is_none_or(|c| !c.is_alphanumeric() && c != '_').then_some(n)
    }

    /// What a reference points to: a loaded issue, else the URL of one not loaded.
    pub fn resolve(&self, r: &str) -> Option<Result<KnownIssue, String>> {
        if let Some(k) = self.by_ref.get(r) {
            return Some(Ok(k.clone()));
        }
        let tail = if self.jira { r } else { r.strip_prefix('#')? };
        self.ref_base.as_ref().map(|b| Err(format!("{b}{tail}")))
    }
}

thread_local! {
    /// Links of the frame being drawn (ids are their positions), and the project's
    /// issues for links and references, set before the detail panel draws.
    static LINKS: std::cell::RefCell<Vec<LinkTarget>> = const { std::cell::RefCell::new(Vec::new()) };
    static ISSUES: std::cell::RefCell<IssueIndex> = std::cell::RefCell::new(IssueIndex::default());
}

/// A URL without query, fragment and trailing slash: how issue links are matched.
fn url_key(url: &str) -> &str {
    url.split(['?', '#']).next().unwrap_or(url).trim_end_matches('/')
}

/// The project's issues, for links and references in descriptions and comments.
pub fn set_issue_index(ix: IssueIndex) {
    ISSUES.with(|m| *m.borrow_mut() = ix);
}

fn set_issue_urls(app: &App) {
    let ix = app.project.as_ref().map(|p| IssueIndex::new(p, app.focused())).unwrap_or_default();
    set_issue_index(ix);
}

/// Where the links ended up on screen (after wrapping): each copy icon carries its
/// link's id; the underlined text before it (also its end on the row above) is the link.
fn link_hits(buf: &ratatui::buffer::Buffer, area: Rect) -> Vec<(Rect, crate::app::LinkAction)> {
    use crate::app::LinkAction as A;
    let links = LINKS.with(|l| l.borrow().clone());
    let title = link_title_style();
    let is_text = |x: u16, y: u16| {
        let c = &buf[(x, y)];
        (c.fg == LINK_COLOR && c.modifier.contains(Modifier::UNDERLINED))
            || (Some(c.fg) == title.fg && c.modifier.contains(Modifier::ITALIC))
    };
    let tag = |x: u16, y: u16| -> Option<usize> {
        let c = &buf[(x, y)];
        match c.underline_color {
            Color::Rgb(a, b, d) if !c.modifier.contains(Modifier::UNDERLINED) => {
                Some(((a as usize) << 16) | ((b as usize) << 8) | d as usize)
            }
            _ => None,
        }
    };
    let mut out = Vec::new();
    for y in area.top()..area.bottom() {
        let mut x = area.left();
        while x < area.right() {
            let Some(id) = tag(x, y) else {
                x += 1;
                continue;
            };
            let start = x;
            while x < area.right() && tag(x, y) == Some(id) {
                x += 1;
            }
            let Some(target) = links.get(id) else { continue };
            let (text_action, url) = match target {
                LinkTarget::Url(u) => (A::Open(u.clone()), u.clone()),
                LinkTarget::Issue(i, u) => (A::Reveal(i.clone()), u.clone()),
            };
            out.push((Rect::new(start, y, x - start, 1), A::Copy(url)));
            // the text: left of the space before the icon
            let mut l = start.saturating_sub(1);
            while l > area.left() && is_text(l - 1, y) {
                l -= 1;
            }
            if l + 1 < start {
                out.push((Rect::new(l, y, start - 1 - l, 1), text_action.clone()));
            }
            // wrapped: its beginning ends the row above
            if y > area.top() && (area.left()..l).all(|x| !is_text(x, y)) {
                let py = y - 1;
                if let Some(end) = (area.left()..area.right()).rev().find(|&x| buf[(x, py)].symbol().trim() != "" && buf[(x, py)].symbol() != "│") {
                    if is_text(end, py) {
                        let mut b = end;
                        while b > area.left() && is_text(b - 1, py) {
                            b -= 1;
                        }
                        out.push((Rect::new(b, py, end + 1 - b, 1), text_action));
                    }
                }
            }
        }
    }
    out
}

/// The color of links.
const LINK_COLOR: Color = SAPPHIRE;

/// A URL shortened for display: the domain without `www.`, then `/…` if there is more.
pub fn short_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.strip_prefix("www.").unwrap_or(rest);
    match rest.split_once(['/', '?', '#']) {
        Some((host, more)) if !more.is_empty() => format!("{host}/…"),
        Some((host, _)) => host.to_string(),
        None => rest.to_string(),
    }
}

/// The shaded title after a link to a loaded issue (part of the link for clicks).
fn link_title_style() -> Style {
    fg(OVERLAY0).italic()
}

/// How long the shaded title of a linked issue may be.
const LINK_TITLE_MAX: usize = 30;

/// A link: its text (underlined), then a copy icon that carries the link's id.
/// A link without text to a loaded issue shows its number or key and its title, shaded.
fn link_spans(text: Option<&str>, url: &str, base: Style) -> Vec<Span<'static>> {
    let issue = ISSUES.with(|m| m.borrow().by_url.get(url_key(url)).cloned());
    match issue {
        Some(k) => {
            let title = text.is_none().then_some(k.title.as_str());
            issue_link(text.unwrap_or(&k.name), LinkTarget::Issue(k.id.clone(), url.to_string()), title, base)
        }
        None => issue_link(&text.map(str::to_string).unwrap_or_else(|| short_url(url)), LinkTarget::Url(url.to_string()), None, base),
    }
}

/// The spans of a link: text, the shaded title of a loaded issue, the copy icon with the id.
fn issue_link(shown: &str, target: LinkTarget, title: Option<&str>, base: Style) -> Vec<Span<'static>> {
    let id = LINKS.with(|l| {
        let mut l = l.borrow_mut();
        l.push(target);
        l.len() - 1
    });
    // the id rides in the icon's underline color (invisible: the icon isn't underlined)
    let tag = Color::Rgb((id >> 16) as u8, (id >> 8) as u8, id as u8);
    let mut out = vec![Span::styled(shown.to_string(), base.fg(LINK_COLOR).underlined())];
    if let Some(t) = title.filter(|t| !t.is_empty()) {
        out.push(Span::styled(format!(" {}", trunc(t, LINK_TITLE_MAX)), link_title_style()));
    }
    out.push(Span::raw(" "));
    out.push(Span::styled(icons().copy.to_string(), Style { underline_color: Some(tag), ..fg(OVERLAY0) }));
    out
}

/// An issue reference in text (`#123`, `PROJ-123`) at the start of `s`, as a link:
/// to the loaded issue (with its title, shaded), else to its URL. Returns the spans
/// and the reference's length.
fn ref_spans(s: &str, base: Style) -> Option<(Vec<Span<'static>>, usize)> {
    let (n, target) = ISSUES.with(|m| {
        let ix = m.borrow();
        let n = ix.ref_len(s)?;
        Some((n, ix.resolve(&s[..n])?))
    })?;
    let spans = match target {
        Ok(k) => issue_link(&s[..n], LinkTarget::Issue(k.id, k.url), Some(&k.title), base),
        Err(url) => issue_link(&s[..n], LinkTarget::Url(url), None, base),
    };
    Some((spans, n))
}

/// The end of a bare URL starting at the beginning of `s`.
fn url_len(s: &str) -> usize {
    let end = s.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '\'' | ')' | ']' | '|')).unwrap_or(s.len());
    s[..end].trim_end_matches(['.', ',', ';', ':', '!', '?']).len()
}

fn inline(s: &str, base: Style) -> Vec<Span<'static>> {
    let ic = icons();
    let mut out = Vec::new();
    let mut buf = String::new();
    let mut rest = s;
    macro_rules! flush {
        () => {
            if !buf.is_empty() {
                out.push(Span::styled(std::mem::take(&mut buf), base));
            }
        };
    }
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix('`') {
            if let Some(end) = r.find('`') {
                flush!();
                out.push(Span::styled(r[..end].to_string(), base.fg(PEACH)));
                rest = &r[end + 1..];
                continue;
            }
        }
        if let Some(r) = rest.strip_prefix("**") {
            if let Some(end) = r.find("**") {
                flush!();
                out.push(Span::styled(r[..end].to_string(), base.bold()));
                rest = &r[end + 2..];
                continue;
            }
        }
        let img = rest.starts_with("![");
        if img || rest.starts_with('[') {
            let start = if img { 2 } else { 1 };
            if let Some(close) = rest.find("](") {
                if let Some(end) = rest[close..].find(')') {
                    let text = &rest[start..close];
                    if !text.contains('[') {
                        flush!();
                        if img {
                            let alt = if text.is_empty() { "image" } else { text };
                            out.push(Span::styled(format!("{} {alt}", ic.image), base.fg(TEAL)));
                        } else {
                            let url = &rest[close + 2..close + end];
                            out.extend(link_spans(Some(text), url, base));
                        }
                        rest = &rest[close + end + 1..];
                        continue;
                    }
                }
            }
        }
        // <https://…> and bare URLs (at a word start)
        if rest.starts_with("<http://") || rest.starts_with("<https://") {
            if let Some(end) = rest.find('>') {
                flush!();
                out.extend(link_spans(None, &rest[1..end], base));
                rest = &rest[end + 1..];
                continue;
            }
        }
        if (rest.starts_with("http://") || rest.starts_with("https://")) && buf.chars().last().is_none_or(|c| c.is_whitespace() || c == '(') {
            let n = url_len(rest);
            flush!();
            out.extend(link_spans(None, &rest[..n], base));
            rest = &rest[n..];
            continue;
        }
        // issue references (#123, PROJ-123) at a word start
        let word_start = buf.chars().last().is_none_or(|c| c.is_whitespace() || "([{,;:".contains(c));
        if let Some((spans, n)) = word_start.then(|| ref_spans(rest, base)).flatten() {
            flush!();
            out.extend(spans);
            rest = &rest[n..];
            continue;
        }
        if rest.starts_with("<img") {
            if let Some(end) = rest.find('>') {
                flush!();
                out.push(Span::styled(format!("{} image", ic.image), base.fg(TEAL)));
                rest = &rest[end + 1..];
                continue;
            }
        }
        let ch = rest.chars().next().unwrap();
        buf.push(ch);
        rest = &rest[ch.len_utf8()..];
    }
    flush!();
    out
}

pub fn markdown(body: &str) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let (mut in_code, mut in_comment) = (false, false);
    let body = clean(&body.replace("\r\n", "\n"));
    for l in body.lines() {
        let t = l.trim_start();
        if in_comment {
            if l.contains("-->") {
                in_comment = false;
            }
            continue;
        }
        if t.starts_with("<!--") {
            in_comment = !l.contains("-->");
            continue;
        }
        if t.starts_with("```") {
            in_code = !in_code;
            out.push(Line::styled(format!("  {}", "╌".repeat(20)), fg(SURFACE1)));
            continue;
        }
        if in_code {
            out.push(Line::styled(format!("  {l}"), fg(PEACH)));
            continue;
        }
        let indent = " ".repeat(l.len() - t.len());
        let base = fg(TEXT);
        // a heading needs a space after its #s (`#123 fixed` is a reference)
        let hashes = t.len() - t.trim_start_matches('#').len();
        if (1..=6).contains(&hashes) && (t.len() == hashes || t[hashes..].starts_with(' ')) {
            let h = t.trim_start_matches('#').trim();
            out.push(Line::from(inline(h, fg(BLUE).bold())));
        } else if let Some(r) = t.strip_prefix("- [ ] ").or_else(|| t.strip_prefix("* [ ] ")) {
            let mut s = vec![Span::raw(indent), Span::styled("☐ ", fg(OVERLAY0))];
            s.extend(inline(r, base));
            out.push(Line::from(s));
        } else if let Some(r) = t
            .strip_prefix("- [x] ")
            .or_else(|| t.strip_prefix("- [X] "))
            .or_else(|| t.strip_prefix("* [x] "))
        {
            let mut s = vec![Span::raw(indent), Span::styled("☑ ", fg(GREEN))];
            s.extend(inline(r, fg(SUBTEXT)));
            out.push(Line::from(s));
        } else if let Some(r) = t.strip_prefix("- ").or_else(|| t.strip_prefix("* ")) {
            let mut s = vec![Span::raw(indent), Span::styled("• ", fg(LAVENDER))];
            s.extend(inline(r, base));
            out.push(Line::from(s));
        } else if let Some(r) = t.strip_prefix('>') {
            let mut s = vec![Span::styled("▎ ", fg(SURFACE1))];
            s.extend(inline(r.trim_start(), fg(SUBTEXT).italic()));
            out.push(Line::from(s));
        } else {
            let mut s = vec![Span::raw(indent)];
            s.extend(inline(t, base));
            out.push(Line::from(s));
        }
    }
    // collapse runs of blank lines
    let mut res: Vec<Line> = Vec::new();
    for l in out {
        let blank = l.width() == 0 || l.spans.iter().all(|s| s.content.trim().is_empty());
        let prev_blank = res
            .last()
            .map_or(true, |p| p.width() == 0 || p.spans.iter().all(|s| s.content.trim().is_empty()));
        if !(blank && prev_blank) {
            res.push(l);
        }
    }
    res
}

/// Wrap list items and quotes to `width` with a hanging indent: continuation lines
/// start under the item's text (quotes repeat their bar). Other lines are left to the
/// paragraph's own wrapping.
pub fn hang_wrap(lines: Vec<Line<'static>>, width: usize) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    for line in lines {
        let text: String = line.spans.iter().map(|s| s.content.as_ref()).collect();
        let lead = text.len() - text.trim_start().len();
        let rest = &text[lead..];
        let marker = ["• ", "☐ ", "☑ ", "▎ "].iter().find(|m| rest.starts_with(**m)).map(|m| m.width()).or_else(|| {
            let digits = rest.chars().take_while(|c| c.is_ascii_digit()).count();
            (digits > 0 && rest[digits..].starts_with(". ")).then_some(digits + 2)
        });
        let Some(marker) = marker else {
            out.push(line);
            continue;
        };
        let hang = text[..lead].width() + marker;
        if line.width() <= width || hang + 10 > width {
            out.push(line);
            continue;
        }
        let quote = rest.starts_with("▎ ");
        let prefix = |style: Style| -> Vec<Span<'static>> {
            if quote {
                vec![Span::raw(" ".repeat(hang - 2)), Span::styled("▎ ", style)]
            } else {
                vec![Span::raw(" ".repeat(hang))]
            }
        };
        let bar_style = line.spans.iter().find(|s| s.content.contains('▎')).map_or(Style::default(), |s| s.style);
        // words (with their trailing spaces), each with its span's style
        let mut words: Vec<(String, Style)> = Vec::new();
        for s in &line.spans {
            let mut cur = String::new();
            for ch in s.content.chars() {
                if ch != ' ' && cur.ends_with(' ') {
                    words.push((std::mem::take(&mut cur), s.style));
                }
                cur.push(ch);
            }
            if !cur.is_empty() {
                words.push((cur, s.style));
            }
        }
        let mut row: Vec<Span> = Vec::new();
        let mut used = 0;
        for (wd, st) in words {
            let ww = wd.trim_end().width();
            if used > hang && used + ww > width {
                out.push(Line::from(std::mem::take(&mut row)));
                row = prefix(bar_style);
                used = hang;
                if wd.trim().is_empty() {
                    continue;
                }
            }
            used += wd.width();
            row.push(Span::styled(wd, st));
        }
        if !row.is_empty() {
            out.push(Line::from(row));
        }
    }
    out
}

/// Nothing to show (cursor on a group header): a cat, washing itself. Hidden when
/// the panel is too small.
const IDLE_CAT: [&str; 7] = [
    r"  /\_/\  ",
    r" ( -.- ) ",
    r"  \ ~°)  ",
    r"  /   \  ",
    r" (  |  ) ",
    r"  ^^ ^^  ",
    "",
];

fn draw_idle_cat(f: &mut Frame, area: Rect) {
    let caption = "*lick* *lick*";
    let h = IDLE_CAT.len() as u16 + 1;
    if area.height < h + 6 || area.width < caption.width() as u16 + 2 {
        return;
    }
    let mut lines: Vec<Line> = IDLE_CAT.iter().map(|l| Line::styled(*l, fg(OVERLAY0))).collect();
    lines.push(Line::styled(caption, fg(SURFACE1).italic()));
    let y = area.y + (area.height.saturating_sub(h)) / 2;
    f.render_widget(Paragraph::new(lines).alignment(Alignment::Center), Rect { y, height: h, ..area });
}

fn draw_detail(f: &mut Frame, area: Rect, app: &App) {
    let ic = icons();
    let focused = app.focus == Focus::Detail;
    // Frameless: a sidebar-style header line, content below.
    let area = Rect { x: area.x + 2, width: area.width.saturating_sub(3), ..area };
    let num = app
        .focused()
        .map(|it| Some(it.display_id()).filter(|s| !s.is_empty()).unwrap_or_else(|| "draft".into()))
        .unwrap_or_default();
    let head = format!("{num} ");
    let tail = " 6";
    let fill = (area.width as usize).saturating_sub(head.width() + tail.width());
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(head, if focused { fg(LAVENDER).bold() } else { fg(BLUE) }),
            Span::styled("─".repeat(fill), fg(if focused { LAVENDER } else { SURFACE1 })),
            Span::styled(tail, fg(if focused { LAVENDER } else { OVERLAY0 })),
        ])),
        Rect { height: 1, ..area },
    );
    let Some(it) = app.focused() else { return draw_idle_cat(f, area) };
    let inner = Rect { y: area.y + 2, height: area.height.saturating_sub(2), ..area };

    let (icon, icol) = item_icon(it);
    let w = inner.width as usize;
    let mut lines: Vec<Line> = vec![
        Line::from(vec![
            Span::styled(format!("{icon} "), fg(icol)),
            Span::styled(clean(&it.title), fg(TEXT).bold()),
        ]),
        Line::raw(""),
    ];
    // field names right-aligned against their values: as wide as the longest shown
    // ("Milestone", or "Sub-issues" when there are some)
    let name_w = if it.sub_issues.is_some() { 10 } else { 9 };
    let key = |k: &str| Span::styled(format!("{k:>name_w$}  "), fg(OVERLAY0));
    let state = match (it.closed, it.state_reason.as_deref()) {
        (false, _) => ("Open".to_string(), GREEN),
        (true, Some(r)) => (format!("Closed ({})", r.to_lowercase().replace('_', " ")), MAUVE),
        (true, None) => ("Closed".into(), MAUVE),
    };
    lines.push(Line::from(vec![key("State"), Span::styled(state.0, fg(state.1))]));
    let mut st = vec![key("Status"), Span::styled(it.status.clone().unwrap_or("—".into()), fg(status_col(app, it)))];
    // Jira: the workflow status, when it differs from the board column
    if let Some(n) = it.status_name.as_ref().filter(|n| Some(*n) != it.status.as_ref()) {
        st.push(Span::styled(format!("  ({n})"), fg(OVERLAY0)));
    }
    lines.push(Line::from(st));
    let jira = app.project.as_ref().is_some_and(|p| p.jira);
    if !jira || it.size.is_some() {
        lines.push(Line::from(vec![
            key("Size"),
            Span::styled(
                it.size.clone().unwrap_or("—".into()),
                fg(match (&app.project, it.size.as_deref()) {
                    (Some(p), Some(s)) => size_color(p, s),
                    _ => OVERLAY0,
                }),
            ),
        ]));
    }
    if let Some(pr) = &it.priority {
        let (m, c) = priority_mark(app, it);
        let m = if m.trim().is_empty() { String::new() } else { format!("{m} ") };
        lines.push(Line::from(vec![key("Priority"), Span::styled(format!("{m}{pr}"), fg(if m.is_empty() { SUBTEXT } else { c }))]));
    }
    if it.kind == Kind::Issue {
        lines.push(Line::from(match &it.issue_type {
            Some(t) => vec![key("Type"), Span::styled(clean(t), fg(type_col(app, t)))],
            None => vec![key("Type"), Span::styled("—", fg(OVERLAY0))],
        }));
    }
    lines.push(Line::from(vec![
        key("Milestone"),
        Span::styled(clean(&it.milestone.clone().unwrap_or("—".into())), fg(BLUE)),
    ]));
    // Jira: all Fix Versions, including those the milestone panel doesn't show
    let others: Vec<&String> = it.versions.iter().filter(|v| Some(*v) != it.milestone.as_ref()).collect();
    if !others.is_empty() {
        let vs: Vec<Span> = others.iter().map(|v| Span::styled(clean(v), fg(SUBTEXT))).collect();
        lines.extend(field_lines(key("Versions"), vs, ", ", w));
    }
    if it.labels.is_empty() {
        lines.push(Line::from(vec![key("Labels"), Span::styled("—", fg(OVERLAY0))]));
    } else {
        // the labels the title names first, in their accent color
        let named = title_prefix_labels(&clean(&it.title), &it.labels).map(|(_, n)| n).unwrap_or_default();
        let mut ls: Vec<Span> = named.iter().map(|n| Span::styled(clean(n), fg(PREFIX_COLOR))).collect();
        ls.extend(it.labels.iter().filter(|l| !named.contains(&l.name)).map(|l| Span::styled(clean(&l.name), fg(label_color(&l.color)))));
        lines.extend(field_lines(key("Labels"), ls, " ", w));
    }
    if !it.assignees.is_empty() {
        lines.push(Line::from(vec![
            key(if it.assignees.len() == 1 { "Assignee" } else { "Assignees" }),
            Span::styled(
                if jira { it.assignees.join(", ") } else { it.assignees.iter().map(|a| format!("@{a}")).collect::<Vec<_>>().join(" ") },
                fg(TEAL),
            ),
        ]));
    }
    if let Some(a) = &it.author {
        let a = if jira { a.clone() } else { format!("@{a}") };
        lines.push(Line::from(vec![key("Author"), Span::styled(a, fg(SUBTEXT))]));
    }
    if let Some((n, t)) = &it.parent {
        lines.push(Line::from(vec![
            key("Parent"),
            Span::styled(format!("#{n} "), fg(OVERLAY0)),
            Span::styled(t.clone(), fg(SUBTEXT)),
        ]));
    }
    if let Some((done, total)) = it.sub_issues {
        let bar_w = 10usize;
        let filled = (done as usize * bar_w) / total.max(1) as usize;
        lines.push(Line::from(vec![
            key("Sub-issues"),
            Span::styled("■".repeat(filled), fg(GREEN)),
            Span::styled("■".repeat(bar_w - filled), fg(SURFACE1)),
            Span::styled(format!(" {done}/{total}"), fg(SUBTEXT)),
        ]));
    }
    lines.push(Line::from(vec![
        key("Updated"),
        Span::styled(it.updated_at.get(..10).unwrap_or("").to_string(), fg(SUBTEXT)),
        Span::styled("  created ", fg(OVERLAY0)),
        Span::styled(it.created_at.get(..10).unwrap_or("").to_string(), fg(SUBTEXT)),
    ]));
    lines.push(Line::styled("─".repeat(w), fg(SURFACE1)));
    let mut desc: Vec<Line> = Vec::new();
    if it.body.trim().is_empty() {
        desc.push(Line::styled("No description.", fg(OVERLAY0).italic()));
    } else {
        desc.extend(hang_wrap(markdown(&it.body), w));
    }

    // Jira doesn't report a count up front: show the number once they are loaded.
    let loaded = match app.comments.get(&it.id) {
        Some(CommentState::Loaded(cs)) => Some(cs.len()),
        _ => None,
    };
    let has = loaded.map_or(it.comment_count > 0, |n| n > 0);
    // the comments' heading (and loading / failure), then one block per comment
    let mut comment_head: Vec<Line> = Vec::new();
    let mut blocks: Vec<Vec<Line>> = Vec::new();
    if has {
        let head = match loaded {
            Some(n) => format!(" {} Comments ({n}) ", ic.comment),
            None if jira => format!(" {} Comments ", ic.comment),
            None => format!(" {} Comments ({}) ", ic.comment, it.comment_count),
        };
        comment_head.push(Line::raw(""));
        comment_head.push(Line::from(vec![
            Span::styled("──", fg(SURFACE1)),
            Span::styled(head.clone(), fg(BLUE).bold()),
            Span::styled("─".repeat(w.saturating_sub(head.width() + 2)), fg(SURFACE1)),
        ]));
        match app.comments.get(&it.id) {
            None | Some(CommentState::Loading) => comment_head.push(Line::styled("loading…", fg(OVERLAY0).italic())),
            Some(CommentState::Failed(e)) => comment_head.push(Line::styled(format!("failed: {e}"), fg(RED))),
            Some(CommentState::Loaded(cs)) => {
                for c in cs {
                    let mut b = vec![
                        Line::raw(""),
                        Line::from(vec![
                            Span::styled(format!("@{}", c.author), fg(TEAL).bold()),
                            Span::styled(format!("  {}", c.created_at.get(..10).unwrap_or("")), fg(OVERLAY0)),
                        ]),
                    ];
                    b.extend(hang_wrap(markdown(&c.body), w));
                    blocks.push(b);
                }
            }
        }
    }

    // Compact (not focused, not scrolled): the latest comments matter most. More than
    // COMMENTS_SHOWN: only the last ones; a long description is shortened to the room
    // they leave. `6` (focus) or scrolling shows everything.
    let compact = !focused && app.detail_scroll == 0;
    let width = inner.width.max(1) as usize;
    // rows after word wrapping, as the paragraph will render them
    let rows = |ls: &[Line]| -> usize {
        if ls.is_empty() {
            0
        } else {
            Paragraph::new(ls.to_vec()).wrap(Wrap { trim: false }).line_count(width as u16)
        }
    };
    let height = inner.height as usize;
    let mut shown = blocks.len();
    if compact {
        shown = shown.min(COMMENTS_SHOWN);
        let fixed = rows(&lines) + rows(&comment_head);
        let earlier_line = |n: usize| (n > 0) as usize;
        // fewer comments while even the newest ones don't fit (keep at least one)
        while shown > 1
            && fixed + DESC_MIN + 1 + earlier_line(blocks.len() - shown) + blocks[blocks.len() - shown..].iter().map(|b| rows(b)).sum::<usize>() > height
        {
            shown -= 1;
        }
    }
    let skipped = blocks.len() - shown;
    let mut tail: Vec<Line> = comment_head;
    if skipped > 0 {
        tail.push(Line::styled(
            format!("↑ {skipped} earlier comment{} · 6 shows all", if skipped == 1 { "" } else { "s" }),
            fg(OVERLAY0).italic(),
        ));
    }
    for b in blocks.into_iter().skip(skipped) {
        tail.extend(b);
    }
    if compact && rows(&lines) + rows(&desc) + rows(&tail) > height {
        let room = height.saturating_sub(rows(&lines) + rows(&tail) + 1).max(DESC_MIN);
        let mut used = 0;
        let mut keep = 0;
        for l in &desc {
            let r = rows(std::slice::from_ref(l));
            if used + r > room {
                break;
            }
            used += r;
            keep += 1;
        }
        let more = rows(&desc[keep..]);
        desc.truncate(keep);
        if more > 0 {
            desc.push(Line::styled(format!("… {more} more line{} · 6 shows all", if more == 1 { "" } else { "s" }), fg(OVERLAY0).italic()));
        }
    }
    lines.extend(desc);
    lines.extend(tail);

    f.render_widget(
        Paragraph::new(mark_matches(lines, &app.search)).wrap(Wrap { trim: false }).scroll((app.detail_scroll, 0)),
        inner,
    );
}

/// Comments shown in the compact detail panel (the latest ones).
const COMMENTS_SHOWN: usize = 3;
/// Rows of a shortened description, at least.
const DESC_MIN: usize = 3;

// ───────────────────────── footer / popups ─────────────────────────

fn ago(t: std::time::Instant) -> String {
    let s = t.elapsed().as_secs();
    if s < 60 {
        format!("{s}s ago")
    } else {
        format!("{}m ago", s / 60)
    }
}

fn draw_footer(f: &mut Frame, area: Rect, app: &App) {
    f.render_widget(Block::default().style(Style::default().bg(MANTLE)), area);
    // A question (rate limit of a write): the whole footer asks it.
    if let Some(q) = app.confirm.as_ref().map(|c| &c.question) {
        // the first line asks; more lines are details (`draw_confirm_details`)
        let q = q.lines().next().unwrap_or("");
        let line = Line::from(vec![
            Span::styled(format!(" ⚠ {q} "), fg(BASE).bg(PEACH).bold()),
            Span::styled("  y", fg(LAVENDER).bold()),
            Span::styled(" send   ", fg(OVERLAY0)),
            Span::styled("any other key", fg(LAVENDER).bold()),
            Span::styled(" cancel", fg(OVERLAY0)),
        ]);
        f.render_widget(Paragraph::new(line), area);
        return;
    }
    let writes = app.backend.write_mode();
    // only some fields may be written: their keys first
    let limited: Vec<(&str, &str)> = {
        let w = writes.as_deref().unwrap_or("");
        let mut v = Vec::new();
        for (field, key, what) in [("rank", "JK", "rank"), ("title", "r", "rename"), ("description", "e", "description"), ("milestone", "m/M", "milestone"), ("labels", "t", "labels"), ("comments", "c", "comment"), ("assignee", "a/A", "assign"), ("create", "n", "new"), ("links", "L", "link")] {
            if w.contains(field) {
                v.push((key, what));
            }
        }
        v.extend([("u", "undo"), ("spc", "select"), ("-", "separator"), ("C", "copy"), ("o", "open"), ("/", "search"), ("R", "refresh"), ("?", "help"), ("q", "quit")]);
        v
    };
    let hints: &[(&str, &str)] = if let Some(ip) = &app.input {
        if ip.kind == InputKind::Body {
            &[("ctrl-enter/ctrl-s", "save"), ("enter", "newline"), ("ctrl-x ctrl-e", "$EDITOR"), ("pgup/pgdn", "scroll"), ("esc", "cancel")]
        } else if ip.kind == InputKind::Comment {
            if crate::KITTY_KEYS.load(std::sync::atomic::Ordering::Relaxed) {
                &[("ctrl-enter", "send"), ("enter", "newline"), ("ctrl-x ctrl-e", "$EDITOR"), ("esc", "cancel")]
            } else {
                &[("alt-enter/ctrl-s", "send"), ("enter", "newline"), ("ctrl-x ctrl-e", "$EDITOR"), ("esc", "cancel")]
            }
        } else {
            &[("enter", "save"), ("ctrl-u", "clear"), ("esc", "cancel")]
        }
    } else if app.popup.as_ref().is_some_and(|p| p.multi()) {
        &[("type", "filter"), ("↑↓", "move"), ("space", "toggle"), ("enter", "apply"), ("esc", "cancel")]
    } else if app.popup.as_ref().is_some_and(|p| p.kind == PopupKind::Attachments) {
        &[("type", "filter"), ("↑↓", "move"), ("enter", "open"), ("esc", "cancel")]
    } else if app.popup.is_some() {
        &[("type", "filter"), ("↑↓", "move"), ("enter", "apply"), ("esc", "cancel")]
    } else if app.group_prefix {
        &[("0-9", "move to group"), ("jk", "pick"), ("enter", "move"), ("esc", "cancel")]
    } else if app.search_active {
        &[("type", "search"), ("enter", "done"), ("esc", "clear")]
    } else if app.read_only.is_some() && SIDEBAR.contains(&app.focus) {
        &[("jk", "filter"), ("enter", "list"), ("1-5", "panels"), ("/", "search"), ("R", "refresh"), ("?", "help"), ("q", "quit")]
    } else if matches!(app.view_rows().get(app.list_cursor), Some(RowRef::Section(..))) {
        &[("spc/enter", "fold/unfold"), ("jk", "move"), ("/", "search"), ("?", "help"), ("q", "quit")]
    } else if app.read_only.is_some() && writes.is_some() {
        &limited
    } else if app.read_only.is_some() {
        &[
            ("spc", "select"),
            ("-", "separator"),
            ("C", "copy"),
            ("y", "copy URL"),
            ("o", "open"),
            ("/", "search"),
            ("R", "refresh"),
            ("?", "help"),
            ("q", "quit"),
        ]
    } else if app.focus == Focus::Milestones {
        &[("jk", "filter"), ("n", "new milestone"), ("d", "mark done/reopen"), ("enter", "list"), ("/", "search"), ("?", "help"), ("q", "quit")]
    } else if SIDEBAR.contains(&app.focus) {
        &[("jk", "filter"), ("enter", "list"), ("1-4", "panels"), ("/", "search"), ("?", "help"), ("q", "quit")]
    } else {
        &[
            ("spc", "select"),
            ("JK", "reorder"),
            ("d/D", "done"),
            ("x", "not planned"),
            ("m/M", "milestone"),
            ("t", "labels"),
            ("s", "status"),
            ("z", "size"),
            ("r", "rename"),
            ("c", "comment"),
            ("C", "copy"),
            ("e", "edit"),
            ("u", "undo"),
            ("?", "help"),
        ]
    };

    let right = if let Some(t) = app.offline_since {
        // no connection: say so first, with how long already
        let s = t.elapsed().as_secs();
        let since = if s < 60 { format!("{s}s") } else { format!("{}m", s / 60) };
        Span::styled(format!("⚠ offline · {since} "), fg(RED).bold())
    } else if app.sync_error {
        Span::styled("⚠ sync error ", fg(PEACH).bold())
    } else if app.loading {
        Span::styled("⟳ loading… ", fg(YELLOW))
    } else if app.read_only.is_some() && app.pending > 0 {
        Span::styled(format!("⟳ {} syncing ", app.pending), fg(YELLOW))
    } else if let Some(w) = &writes {
        // writes allowed: say so loudly when they are real
        // the hints show which writes are on; here only whether they are real
        let synced = sync_mark(app);
        let live = w.contains("LIVE");
        let mode = if live { "writes LIVE" } else { "writes · dry run" };
        Span::styled(format!("{mode}{synced} "), if live { fg(RED).bold() } else { fg(PEACH) })
    } else if app.read_only.is_some() {
        let synced = sync_mark(app);
        Span::styled(format!("read-only{synced} "), fg(PEACH))
    } else if app.pending > 0 {
        Span::styled(format!("⟳ {} syncing ", app.pending), fg(YELLOW))
    } else if let Some(t) = app.last_loaded {
        Span::styled(format!("✓ synced {} ", ago(t)), fg(OVERLAY0))
    } else {
        Span::styled("cached ", fg(OVERLAY0))
    };
    // hints in the room left of it, whole ones only
    let room = (area.width as usize).saturating_sub(right.width() + 1);
    let mut spans = vec![Span::raw(" ")];
    let mut used = 1;
    for (k, d) in hints {
        let (key, desc) = (Span::styled(*k, fg(LAVENDER).bold()), Span::styled(format!(" {d}  "), fg(OVERLAY0)));
        let wid = key.width() + desc.width();
        if used + wid - 2 > room {
            break;
        }
        used += wid;
        spans.push(key);
        spans.push(desc);
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
    let w = right.width() as u16;
    if w < area.width {
        let r = Rect { x: area.x + area.width - w, width: w, ..area };
        f.render_widget(Clear, r);
        f.render_widget(Paragraph::new(right).style(Style::default().bg(MANTLE)), r);
    }
}

/// A pending question with details (its lines after the first, e.g. the lines a
/// description save would change: `- ` now, `+ ` after): a box above the footer.
fn draw_confirm_details(f: &mut Frame, area: Rect, app: &App) {
    let Some(q) = app.confirm.as_ref().map(|c| &c.question) else { return };
    let lines: Vec<&str> = q.lines().skip(1).collect();
    if lines.is_empty() {
        return;
    }
    let max = area.height.saturating_sub(4).max(1) as usize;
    let mut shown: Vec<Line> = lines
        .iter()
        .take(max)
        .map(|l| {
            let color = if l.starts_with("- ") { RED } else if l.starts_with("+ ") { GREEN } else { TEXT };
            Line::from(Span::styled(l.to_string(), fg(color)))
        })
        .collect();
    if lines.len() > max {
        shown.pop();
        shown.push(Line::from(Span::styled(format!("… and {} more lines", lines.len() - max + 1), fg(OVERLAY0))));
    }
    let w = (lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as u16 + 4).clamp(40, area.width.saturating_sub(4).max(1));
    let r = centered(area, w, shown.len() as u16 + 2);
    f.render_widget(Clear, r);
    let block = Block::bordered()
        .title(Span::styled(" What saving would change (y send, any other key cancel) ", fg(PEACH).bold()))
        .border_style(fg(PEACH))
        .style(Style::default().bg(MANTLE));
    f.render_widget(Paragraph::new(shown).block(block).wrap(Wrap { trim: false }), r);
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 3, width: w, height: h }
}

fn draw_popup(f: &mut Frame, area: Rect, app: &mut App) {
    let ic = icons();
    let Some(pp) = &app.popup else { return };
    let vis = pp.visible();
    let is_confirm = pp.kind == PopupKind::CloseMilestone;
    // as high as its rows (a shortened list: its rows and "show all"), up to 26 lines;
    // the height stays while typing a filter
    let rows = if pp.top.is_empty() { pp.options.len() - pp.more.map_or(0, |_| 1) } else { pp.top.len() + 1 };
    let h = if is_confirm { pp.options.len() as u16 + 2 } else { (rows as u16 + 4).clamp(6, 26) };
    let miller = pp.kind == PopupKind::Milestone;
    let wide = matches!(pp.kind, PopupKind::Assignee | PopupKind::Attachments | PopupKind::LinkType);
    let r = centered(area, if is_confirm { 60 } else if miller || pp.kind == PopupKind::LinkTarget { 78 } else if wide { 52 } else { 44 }, h);
    f.render_widget(Clear, r);
    let hint = if pp.multi() {
        "space toggle · enter apply"
    } else if miller && pp.col == 1 {
        "jk/0-9 group · ← back · enter apply"
    } else if miller {
        "→ pick group · enter apply · esc cancel"
    } else if pp.kind == PopupKind::Attachments {
        "enter open · esc cancel"
    } else {
        "enter apply · esc cancel"
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(fg(LAVENDER))
        .style(Style::default().bg(BASE))
        .title(Line::styled(format!(" {} ", pp.title), fg(BLUE).bold()))
        .title_bottom(segs(&[(hint.into(), SUBTEXT)], LAVENDER));
    let inner = block.inner(r);
    f.render_widget(block, r);
    // the cursor sits where typing goes: before the placeholder, after typed text
    let search = Line::from(if pp.filter.is_empty() {
        vec![
            Span::styled(format!(" {} ", ic.search), fg(GREEN)),
            Span::styled("▏", fg(LAVENDER)),
            Span::styled("type to filter", fg(OVERLAY0)),
        ]
    } else {
        vec![
            Span::styled(format!(" {} ", ic.search), fg(GREEN)),
            Span::styled(pp.filter.clone(), fg(TEXT)),
            Span::styled("▏", fg(LAVENDER)),
        ]
    });
    let confirm = pp.kind == PopupKind::CloseMilestone;
    if !confirm {
        f.render_widget(Paragraph::new(search), Rect { height: 1, ..inner });
        rule(f, r, inner.y + 1, true);
    }
    // initials as in the list's assignee column (the viewer too)
    let people = if pp.kind == PopupKind::Assignee {
        let p = app.project.as_ref();
        let names = p.into_iter().flat_map(|p| p.items.iter().flat_map(|i| i.assignees.iter().map(String::as_str)).chain([p.viewer.as_str()]));
        crate::people::short_names(names.filter(|n| !n.is_empty()), &app.display.people)
    } else {
        Default::default()
    };
    let items: Vec<ListItem> = vis
        .iter()
        .map(|&i| {
            let o = &pp.options[i];
            let mut s = vec![Span::raw(" ")];
            if pp.is_more(i) {
                s.push(Span::styled(format!("  {}", o.name), fg(OVERLAY0).italic()));
                return ListItem::new(Line::from(s));
            }
            if pp.kind == PopupKind::Assignee {
                // one assignee: a radio mark, the colored initials as in the list,
                // the name with its bracketed parts faded
                s.push(if o.checked {
                    Span::styled("● ", fg(GREEN))
                } else if pp.mixed.contains(&i) {
                    Span::styled("◐ ", fg(YELLOW))
                } else {
                    Span::styled("○ ", fg(OVERLAY0))
                });
                let short = o.value.as_ref().and_then(|v| people.get(v));
                s.push(match short {
                    Some(sh) => Span::styled(format!("{sh:<3} "), fg(PEOPLE[crate::people::color_index(sh, PEOPLE.len())]).bold()),
                    None => Span::raw("    "),
                });
                let name = clean(&o.name);
                if o.value.is_none() {
                    s.push(Span::styled(name, fg(OVERLAY0).italic()));
                } else {
                    let cut = [" (", " ["].iter().filter_map(|b| name.find(b)).min().unwrap_or(name.len());
                    s.push(Span::styled(name[..cut].to_string(), fg(o.color)));
                    s.push(Span::styled(name[cut..].to_string(), fg(OVERLAY0)));
                }
                return ListItem::new(Line::from(s));
            }
            if pp.multi() {
                s.push(if pp.mixed.contains(&i) {
                    Span::styled("◪ ", fg(YELLOW)) // some of the targets have it
                } else if o.checked {
                    Span::styled("▣ ", fg(GREEN))
                } else {
                    Span::styled("□ ", fg(OVERLAY0))
                });
            }
            s.push(Span::styled(clean(&o.name), fg(o.color)));
            ListItem::new(Line::from(s))
        })
        .collect();
    let mut st = ListState::default()
        .with_offset(app.popup_offset)
        .with_selected(if vis.is_empty() { None } else { Some(pp.cursor) });
    let top = if confirm { 0 } else { 2 };
    let mut lr = Rect { y: inner.y + top, height: inner.height.saturating_sub(top), ..inner };
    if miller {
        let left_w = 34.min(lr.width);
        let gr = Rect { x: lr.x + left_w + 1, width: lr.width.saturating_sub(left_w + 1), ..lr };
        lr.width = left_w;
        // divider
        for y in gr.y..gr.y + gr.height {
            f.render_widget(Paragraph::new(Span::styled("│", fg(SURFACE1))), Rect { x: gr.x - 1, y, width: 1, height: 1 });
        }
        if let Some(&i) = vis.get(pp.cursor) {
            let value = pp.options[i].value.clone();
            let groups = app.milestone_groups(&value, &pp.targets);
            let gw = gr.width as usize;
            let active = pp.col == 1;
            let mut lines = vec![{
                let sel = pp.gcursor == 0;
                Line::from(Span::styled(" keep position", fg(if sel { TEXT } else { OVERLAY0 }).italic()))
                    .style(if sel { Style::default().bg(if active { SURFACE0 } else { MANTLE }) } else { Style::default() })
            }];
            for (n, name, count) in &groups {
                let label = if *n == 0 { "(no group)".to_string() } else if name.is_empty() { format!("Group {n}") } else { clean(name) };
                let key = if *n <= 9 { format!(" {n} ") } else { "   ".into() };
                let cnt = count.to_string();
                let label = trunc(&label, gw.saturating_sub(key.width() + cnt.width() + 3));
                let pad = gw.saturating_sub(key.width() + 1 + label.width() + cnt.width() + 1);
                let sel = pp.gcursor == n + 1;
                let mut l = Line::from(vec![
                    Span::styled(key, fg(if active { PEACH } else { OVERLAY0 }).bold()),
                    Span::raw(" "),
                    Span::styled(label, if *n == 0 { fg(SUBTEXT) } else { fg(YELLOW) }),
                    Span::raw(" ".repeat(pad)),
                    Span::styled(cnt, fg(OVERLAY0)),
                ]);
                if sel {
                    l = l.style(Style::default().bg(SURFACE0).bold());
                }
                lines.push(l);
            }
            // keep the selected group visible
            let skip = pp.gcursor.saturating_sub(gr.height as usize - 1);
            f.render_widget(Paragraph::new(lines.into_iter().skip(skip).collect::<Vec<_>>()), gr);
        }
    }
    let left_hl = if miller && pp.col == 1 { Style::default().bg(MANTLE).bold() } else { Style::default().bg(SURFACE0).bold() };
    f.render_stateful_widget(List::new(items).highlight_style(left_hl), lr, &mut st);
    app.popup_offset = st.offset();
    app.hits.popup = r;
    app.hits.popup_list = lr;
}

fn draw_help(f: &mut Frame, area: Rect) {
    let keys: &[(&str, &str)] = &[
        ("", "Navigation"),
        ("1 2 3 4 5", "Milestones / Status / State / Type / Labels (again: list)"),
        ("-", "Sidebar: fold / unfold the panel"),
        ("0  6", "Issue list / detail panel"),
        ("tab  h l", "Cycle / move between panels"),
        ("j k  g G", "Move, top, bottom"),
        ("ctrl-d/u", "Half page down / up"),
        ("/", "Search (title, #, labels, people)"),
        ("", "Selection"),
        ("space", "Toggle select (and move down); on a separator: its group"),
        ("V", "Select / unselect all visible"),
        ("esc", "Clear selection, then search"),
        ("", "Actions (apply to selection or focused)"),
        ("J K  shift-↓↑", "Move down / up (selection: gather, then move as block)"),
        ("ctrl-kj ctrl-↑↓", "Move to top / bottom of its group"),
        ("ctrl-k/j (sep)", "On a separator: move the whole group up / down"),
        ("-", "Insert separator above (on a separator: remove it)"),
        ("r  x", "On a separator: rename / remove it"),
        ("! @ # …", "Move to group 1, 2, 3… (end if above, top if below)"),
        (", 0-9", "Same on any layout, with a group picker"),
        ("d", "Done: close completed + Status Done (again: reopen)"),
        ("D", "Done in milestone: pick a milestone, then mark as done"),
        ("x", "Not planned: close + Status Closed (again: reopen)"),
        ("m", "Set milestone (→ pick a group in it)"),
        ("M  >  <", "Next / next / previous open milestone"),
        ("t", "Labels"),
        ("T", "Type (Bug, Feature, …)"),
        ("a", "Assign (Jira)"),
        ("A", "Assign to me; again: unassign (Jira)"),
        ("L", "Link to another issue: pick it, then the type (Jira)"),
        ("s  z", "Status / Size"),
        ("n", "New issue below (on a separator: top of group)"),
        ("r", "Rename (edit title inline)"),
        ("c", "Comment (ctrl/alt-enter or ctrl-s sends)"),
        ("e", "Edit description inline (ctrl-s save, ctrl-x ctrl-e $EDITOR)"),
        ("@  # (typing)", "In comments / descriptions: complete people / issues (tab)"),
        ("E", "Edit title & description in $EDITOR"),
        ("C", "Copy as markdown (incl. loaded comments)"),
        ("y  o", "Copy URL / open in browser"),
        ("ctrl-l", "Copy link (URL; rich text: id + title as link)"),
        ("O", "Attachments and images: pick one to open"),
        ("u", "Undo last action"),
        ("d (sidebar)", "On a milestone: mark as done / reopen"),
        ("n (sidebar)", "In Milestones: create a new milestone"),
        ("R", "Refresh from GitHub"),
        ("q", "Quit"),
        ("", "Mouse"),
        ("click", "Pick filter / issue / popup entry"),
        ("ctrl-click", "Toggle selection (or click the ● column)"),
        ("drag", "Drag an issue up/down to reorder"),
        ("wheel", "Move in lists, scroll the detail"),
    ];
    let lines: Vec<Line> = keys
        .iter()
        .map(|(k, d)| {
            if k.is_empty() {
                Line::styled(format!(" {d}"), fg(BLUE).bold())
            } else {
                Line::from(vec![
                    Span::styled(format!("   {k:<17}"), fg(LAVENDER).bold()),
                    Span::styled(d.to_string(), fg(SUBTEXT)),
                ])
            }
        })
        .collect();
    // wide enough for the longest entry: indent 3 + key column 17 + text + borders
    let w = keys.iter().map(|(k, d)| if k.is_empty() { d.width() + 1 } else { 3 + 17 + d.width() }).max().unwrap_or(70) + 3;
    let r = centered(area, w as u16, lines.len() as u16 + 2);
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(fg(LAVENDER))
                .style(Style::default().bg(BASE))
                .title(Line::from(vec![
                    Span::styled(" Keys ", fg(BLUE).bold()),
                    Span::styled(format!("· lazyissue {} ", crate::VERSION), fg(OVERLAY0)),
                ]))
                .title_bottom(segs(&[("any key to close".into(), SUBTEXT)], LAVENDER)),
        ),
        r,
    );
}

/// Small notification box in the bottom-right corner, above the footer.
fn draw_toast(f: &mut Frame, area: Rect, app: &App) {
    let Some((msg, err, _)) = &app.message else { return };
    let (icon, color) = if *err { ("✗", RED) } else { ("✓", GREEN) };
    let max_w = area.width.saturating_sub(4).min(70) as usize;
    // one line: the first of a longer message (the load screen shows all of it)
    let text = trunc(msg.lines().next().unwrap_or(""), max_w.saturating_sub(6));
    let w = (text.width() + 6) as u16;
    if area.height < 4 || w > area.width {
        return;
    }
    let r = Rect { x: area.x + area.width - w - 1, y: area.y + area.height - 4, width: w, height: 3 };
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(format!(" {icon} "), fg(color).bold()),
            Span::styled(text, fg(TEXT)),
        ]))
        .block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(fg(color))
                .style(Style::default().bg(MANTLE)),
        ),
        r,
    );
}

/// After the mode in the footer: with the live refresh a spinner while it runs (the
/// state is current otherwise); without it, the age of the last load.
fn sync_mark(app: &App) -> String {
    const SPIN: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];
    if app.poll_supported() {
        match app.refresh_spin() {
            Some(i) => format!(" {}", SPIN[i % SPIN.len()]),
            None => "  ".into(), // same width: the text doesn't jump
        }
    } else {
        app.last_loaded.map(|t| format!(" · loaded {}", ago(t))).unwrap_or_default()
    }
}

/// The misspelled words of a text box among the rows `rows` (wrapped rows as from
/// `wrap_rows`). The word at the cursor of a focused box is still being typed.
/// A box's key hints with its spelling label (`de (detected) · ctrl-t`) in front.
fn with_spell(hint: &str, label: Option<&str>) -> String {
    match label {
        Some(l) if hint.is_empty() => l.to_string(),
        Some(l) => format!("{l} · {hint}"),
        None => hint.to_string(),
    }
}

/// A speller and the language that checks a text box (None: not checked).
type SpellLang<'a> = Option<(&'a crate::spell::Speller, usize)>;

/// The speller and language for the open text box, and the label for its border.
fn spell_for_box(app: &mut App) -> (Option<usize>, Option<String>) {
    match app.spell_active() {
        Some(a) => (a.lang, Some(a.label)),
        None => (None, None),
    }
}

fn spell_marks(spell: SpellLang, chars: &[char], rows: &[(usize, usize, bool)], cursor: Option<usize>) -> Vec<std::ops::Range<usize>> {
    match (spell, rows.first(), rows.last()) {
        (Some((sp, lang)), Some(first), Some(last)) => sp.misspelled(lang, chars, first.0..last.1, cursor),
        _ => Vec::new(),
    }
}

/// A misspelled word: underlined in the marker color (curly in the terminal, see
/// `spell::UndercurlWriter`).
/// The letters of a misspelled word are also shaded orange, by this share of PEACH:
/// visible in terminals that draw underlines without their color.
const SPELL_TINT: f32 = 0.55;

fn spell_style(style: Style) -> Style {
    let tinted = blend(PEACH, style.fg.unwrap_or(TEXT), SPELL_TINT);
    style.fg(tinted).underlined().underline_color(crate::spell::MARK)
}

/// The spans of the text box row `chars[s..e]`: the text in `style`, misspelled words
/// (`bad`) marked, the cursor (when it is on this row) as a block.
fn text_spans(chars: &[char], (s, e): (usize, usize), cursor: Option<usize>, style: Style, bad: &[std::ops::Range<usize>]) -> Vec<Span<'static>> {
    let cursor_style = Style::default().bg(LAVENDER).fg(BASE);
    let cursor = cursor.filter(|&c| c >= s && c <= e);
    let mut cuts = vec![s, e];
    cuts.extend(cursor.into_iter().flat_map(|c| [c, (c + 1).min(e)]));
    cuts.extend(bad.iter().flat_map(|r| [r.start, r.end]).filter(|&k| k > s && k < e));
    cuts.sort_unstable();
    cuts.dedup();
    let mut spans: Vec<Span<'static>> = cuts
        .windows(2)
        .map(|w| {
            let st = if cursor == Some(w[0]) {
                cursor_style
            } else if bad.iter().any(|r| r.start <= w[0] && w[1] <= r.end) {
                spell_style(style)
            } else {
                style
            };
            Span::styled(chars[w[0]..w[1]].iter().collect::<String>(), st)
        })
        .collect();
    if cursor == Some(e) {
        spans.push(Span::styled(" ", cursor_style));
    }
    spans
}

/// Rows of a text input wrapped to `width`, scrolled so the cursor (shown only when
/// `focused`) stays inside `view` rows.
/// `hangs`: per logical line, how far its wrapped rows are indented (empty: none).
fn input_rows(
    inp: &crate::app::TextInput,
    width: usize,
    view: usize,
    focused: bool,
    style: Style,
    hangs: &[usize],
    spell: SpellLang,
) -> Vec<Line<'static>> {
    let chars = &inp.chars;
    let cursor = inp.cursor;
    let rows = wrap_rows(chars, width);
    let cur_row = rows.iter().position(|&(s, e, last)| s <= cursor && (cursor < e || (cursor == e && last))).unwrap_or(0);
    let top = if focused { cur_row.saturating_sub(view.saturating_sub(1)) } else { 0 };
    let shown = &rows[top.min(rows.len())..(top + view).min(rows.len())];
    let bad = spell_marks(spell, chars, shown, focused.then_some(cursor));
    rows.iter()
        .enumerate()
        .skip(top)
        .take(view)
        .map(|(row, &(s, e, _))| {
            let mut spans = vec![Span::raw(" ")];
            // a wrapped row (not the start of a line): under the line's text
            if s > 0 && chars[s - 1] != '\n' {
                let line = chars[..s].iter().filter(|&&c| c == '\n').count();
                let hang = hangs.get(line).copied().unwrap_or(0);
                if hang > 0 {
                    spans.push(Span::raw(" ".repeat(hang)));
                }
            }
            let cur = (focused && row == cur_row).then_some(cursor);
            spans.extend(text_spans(chars, (s, e), cur, style, &bad));
            Line::from(spans)
        })
        .collect()
}

/// Description lines in a new-issue list: a step below the bold titles.
const DESC_COLOR: Color = Color::Rgb(0x8a, 0x8f, 0xa8);

/// For each row `input_rows` shows: the logical line (index) it belongs to.
fn input_row_lines(inp: &crate::app::TextInput, width: usize, view: usize, focused: bool) -> Vec<usize> {
    let rows = wrap_rows(&inp.chars, width);
    let cursor = inp.cursor;
    let cur_row = rows.iter().position(|&(s, e, last)| s <= cursor && (cursor < e || (cursor == e && last))).unwrap_or(0);
    let top = if focused { cur_row.saturating_sub(view.saturating_sub(1)) } else { 0 };
    rows.iter().skip(top).take(view).map(|&(s, _, _)| inp.chars[..s].iter().filter(|&&c| c == '\n').count()).collect()
}

/// The new-issue box: the title, a rule, the description (gone while the title is a
/// `- ` list: one issue per line).
fn draw_new_issue(f: &mut Frame, area: Rect, app: &mut App) {
    let (spell_lang, spell_label) = spell_for_box(app);
    let spell = app.spell.as_ref().zip(spell_lang);
    let Some(ip) = app.input.as_ref() else { return };
    let w = area.width.saturating_sub(4).min(76);
    // borders (2) + left pad (1) + room for the end-of-line cursor (1)
    let width = (w as usize).saturating_sub(4).max(1);
    let title = ip.input.text();
    let list = crate::app::is_issue_list(&title);
    // a list: wrapped rows hang under their text (at most HANG columns), so the list
    // wraps that much narrower
    const HANG: usize = 4;
    let title_w = if list { width.saturating_sub(HANG).max(1) } else { width };
    let hangs: Vec<usize> = if list {
        title
            .lines()
            .map(|l| {
                let t = l.trim_start();
                // under an item's text; a description line's wrapped rows 2 deeper than
                // the line, so they don't look like a line break
                let lead = l.chars().count() - t.chars().count();
                (lead + 2).min(HANG)
            })
            .collect()
    } else {
        Vec::new()
    };
    // a list may take the screen's height (a pasted list stays readable)
    let max_rows = if list { (area.height as usize).saturating_sub(8).max(12) } else { 4 };
    let title_rows = wrap_rows(&ip.input.chars, title_w).len().clamp(1, max_rows);
    let body_rows = if list { 0 } else { wrap_rows(&ip.body.chars, width).len().clamp(3, (area.height as usize / 3).max(10)) };
    let h = (2 + title_rows + if list { 0 } else { 1 + body_rows }) as u16;
    let r = centered(area, w, h.min(area.height));
    let placeholder = |text: &str, focused: bool| {
        let mut s = vec![Span::raw(" ")];
        if focused {
            s.push(Span::styled(" ", Style::default().bg(LAVENDER).fg(BASE)));
        }
        s.push(Span::styled(text.to_string(), fg(OVERLAY0)));
        Line::from(s)
    };
    let mut lines = if title.is_empty() {
        vec![placeholder("Title  (start with - for several issues, one per line)", !ip.in_body)]
    } else {
        let style = fg(TEXT).bold();
        let mut rows = input_rows(&ip.input, title_w, title_rows, !ip.in_body, style, &hangs, spell);
        if list {
            // description lines dimmed (their wrapped rows too)
            let desc = crate::app::issue_list_desc_lines(&title);
            let starts = input_row_lines(&ip.input, title_w, title_rows, !ip.in_body);
            for (row, line) in rows.iter_mut().zip(starts) {
                if desc.get(line).copied().unwrap_or(false) {
                    for s in row.spans.iter_mut().filter(|s| s.style.bg.is_none()) {
                        // a spelling mark stays
                        let marked = s.style.underline_color == Some(crate::spell::MARK);
                        s.style = if marked { spell_style(fg(DESC_COLOR)) } else { fg(DESC_COLOR) };
                    }
                }
            }
        }
        rows
    };
    if !list {
        lines.push(Line::styled(format!(" {}", "─".repeat(width)), fg(SURFACE1)));
        if ip.body.chars.is_empty() {
            lines.push(placeholder("Description  (markdown, optional)", ip.in_body));
        } else {
            lines.extend(input_rows(&ip.body, width, body_rows, ip.in_body, fg(TEXT), &[], spell));
        }
    }
    let create = if crate::KITTY_KEYS.load(std::sync::atomic::Ordering::Relaxed) { "ctrl-enter" } else { "alt-enter / ctrl-s" };
    // hint parts by importance (1 = always); the least important go first when the box
    // is too narrow
    let parts: Vec<(u8, String)> = match crate::app::App::new_issue_plan(&title, &ip.body.text()) {
        Ok(t) => {
            let n = t.len();
            let with = t.iter().filter(|(_, d)| !d.is_empty()).count();
            let with = if with == 0 { String::new() } else { format!(", {with} with description") };
            let mut v = vec![
                (1, format!("{create} create {n} issue{}{with}", if n == 1 { "" } else { "s" })),
                (3, "enter next".into()),
                (4, "tab description".into()),
                (2, "esc".into()),
            ];
            if !ip.body.chars.is_empty() {
                v.push((5, "description below set aside".into()));
            }
            v
        }
        Err(_) if ip.in_body => vec![(1, format!("{create} create")), (3, "enter new line".into()), (4, "shift-tab title".into()), (2, "esc".into())],
        Err(_) => vec![(1, "enter create".into()), (3, "tab description".into()), (2, "esc".into())],
    };
    let room = (w as usize).saturating_sub(6);
    let mut parts = parts;
    // the spelling language: after the main action, before the rest
    if let Some(l) = spell_label {
        parts.insert(1, (2, l));
    }
    let joined = |p: &[(u8, String)]| p.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join(" · ");
    while joined(&parts).width() > room && parts.len() > 1 {
        let worst = parts.iter().enumerate().max_by_key(|(_, (k, _))| *k).map(|(i, _)| i).unwrap();
        parts.remove(worst);
    }
    let hint = joined(&parts);
    // several issues: "New issues"
    let several = crate::app::App::new_issue_plan(&title, "").is_ok_and(|t| t.len() > 1);
    let head = match ip.title.strip_prefix("New issue") {
        Some(rest) if several => format!("New issues{rest}"),
        _ => ip.title.clone(),
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(fg(LAVENDER))
        .style(Style::default().bg(BASE))
        .title(Line::styled(format!(" {} ", trunc(&head, r.width as usize - 6)), fg(BLUE).bold()))
        .title_bottom(segs(&[(hint, SUBTEXT)], LAVENDER));
    f.render_widget(Clear, r);
    f.render_widget(Paragraph::new(lines).block(block), r);
    // up/down move by these rows: the list's narrower ones while in the title
    app.input_wrap = if ip.in_body { width } else { title_w };
    draw_completion(f, area, r, app);
}

/// The completion list (`@` people, `#` issues) of a text box: below the box when
/// there is room, else over its lower part.
fn draw_completion(f: &mut Frame, area: Rect, anchor: Rect, app: &App) {
    let Some(c) = app.completion.as_ref() else { return };
    let w = anchor.width.min(64).max(20).min(area.width);
    let h = (c.items.len() as u16 + 2).min(area.height);
    let below = anchor.y + anchor.height;
    let y = if below + h <= area.y + area.height { below } else { (anchor.y + anchor.height).saturating_sub(h + 1).max(area.y) };
    let r = Rect { x: anchor.x + 1, y, width: w.min((area.x + area.width).saturating_sub(anchor.x + 1)), height: h };
    let inner = (r.width as usize).saturating_sub(4);
    let lines: Vec<Line> = c
        .items
        .iter()
        .enumerate()
        .map(|(i, it)| {
            let label = trunc(&it.label, inner);
            let room = inner.saturating_sub(label.width() + 2);
            let color = if it.insert.is_err() { OVERLAY0 } else if c.trigger == crate::complete::Trigger::Person { PEACH } else { BLUE };
            let mut spans = vec![Span::raw(" "), Span::styled(label, fg(color))];
            if room > 2 && !it.detail.is_empty() {
                spans.push(Span::styled(format!("  {}", trunc(&it.detail, room)), fg(if it.insert.is_err() { OVERLAY0 } else { SUBTEXT })));
            }
            let line = Line::from(spans);
            if i == c.cursor { line.style(Style::default().bg(SURFACE1)) } else { line }
        })
        .collect();
    let title = match c.trigger {
        crate::complete::Trigger::Person => " @ mention ",
        crate::complete::Trigger::Issue => " # issue ",
    };
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(fg(SURFACE1))
                .style(Style::default().bg(MANTLE))
                .title(Line::styled(title, fg(LAVENDER)))
                .title_bottom(segs(&[("tab insert · esc close".into(), SUBTEXT)], SURFACE1)),
        ),
        r,
    );
}

fn draw_input(f: &mut Frame, area: Rect, app: &mut App) {
    let Some(ip) = app.input.as_ref() else { return };
    if ip.kind == InputKind::NewIssue {
        return draw_new_issue(f, area, app);
    }
    let (spell_lang, spell_label) = spell_for_box(app);
    let spell = app.spell.as_ref().zip(spell_lang);
    let Some(ip) = app.input.as_ref() else { return };
    let comment = ip.kind == InputKind::Comment;
    let cursor_style = Style::default().bg(LAVENDER).fg(BASE);
    let w = area.width.saturating_sub(4).min(76);
    let h = if comment {
        12
    } else {
        // as high as the wrapped text (a long title stays readable as a whole)
        let rows = wrap_rows(&ip.input.chars, (w as usize).saturating_sub(4).max(1)).len();
        (rows as u16 + 2).clamp(4, 12)
    };
    let r = centered(area, w, h);
    // inner text width: borders (2) + left pad (1) + room for the end-of-line cursor (1)
    let width = (w as usize).saturating_sub(4).max(1);
    let view = (h as usize).saturating_sub(2);
    let chars = &ip.input.chars;
    let cursor = ip.input.cursor;
    let mut lines: Vec<Line> = Vec::new();
    if chars.is_empty() && comment {
        lines.push(Line::from(vec![
            Span::raw(" "),
            Span::styled(" ", cursor_style),
            Span::styled("Write a comment… (markdown)", fg(OVERLAY0)),
        ]));
    } else {
        let rows = wrap_rows(chars, width);
        let cur_row = rows
            .iter()
            .position(|&(s, e, last)| s <= cursor && (cursor < e || (cursor == e && last)))
            .unwrap_or(0);
        if cur_row < app.editor_scroll {
            app.editor_scroll = cur_row;
        } else if cur_row >= app.editor_scroll + view {
            app.editor_scroll = cur_row + 1 - view;
        }
        let shown = &rows[app.editor_scroll.min(rows.len())..(app.editor_scroll + view).min(rows.len())];
        let bad = spell_marks(spell, chars, shown, Some(cursor));
        for (row, &(s, e, _)) in rows.iter().enumerate().skip(app.editor_scroll).take(view) {
            let mut spans = vec![Span::raw(" ")];
            spans.extend(text_spans(chars, (s, e), (row == cur_row).then_some(cursor), fg(TEXT), &bad));
            lines.push(Line::from(spans));
        }
    }
    app.input_wrap = width;
    let ip = app.input.as_ref().unwrap();
    let hint: &str = match ip.kind {
        // its keys are in the footer; the border keeps the spelling label
        InputKind::Comment if spell_label.is_some() => "",
        InputKind::Comment if crate::KITTY_KEYS.load(std::sync::atomic::Ordering::Relaxed) => {
            "ctrl-enter send · enter newline · ctrl-x ctrl-e editor"
        }
        InputKind::Comment => "alt-enter / ctrl-s send · enter newline · ctrl-x ctrl-e editor",
        InputKind::NewMilestone => "enter next · esc cancel",
        InputKind::MilestoneDue => "YYYY-MM-DD or empty · enter create",
        InputKind::Rename => "enter save · esc cancel",
        InputKind::Separator => "enter save (empty = plain line) · esc cancel",
        InputKind::NewIssue | InputKind::Body => "",
    };
    // room for the spelling label: a new line on Enter goes without saying
    let hint = if spell_label.is_some() { hint.replace(" · enter newline", "") } else { hint.to_string() };
    f.render_widget(Clear, r);
    f.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(fg(LAVENDER))
                .style(Style::default().bg(BASE))
                .title(Line::styled(format!(" {} ", ip.title), fg(BLUE).bold()))
                .title_bottom(segs(&[(with_spell(&hint, spell_label.as_deref()), SUBTEXT)], LAVENDER)),
        ),
        r,
    );
    draw_completion(f, area, r, app);
}

/// Line style for the inline markdown editor.
#[derive(Clone, Copy)]
enum MdKind {
    Normal,
    Heading,
    Code,
    Quote,
    Comment,
}

fn md_style(k: MdKind) -> Style {
    match k {
        MdKind::Normal => fg(TEXT),
        MdKind::Heading => fg(LAVENDER).bold(),
        MdKind::Code => fg(PEACH),
        MdKind::Quote => fg(SUBTEXT).italic(),
        MdKind::Comment => fg(OVERLAY0),
    }
}

/// Full-size inline editor for an issue description (soft-wrapped, scrolling).
fn draw_editor(f: &mut Frame, area: Rect, app: &mut App) {
    let (spell_lang, spell_label) = spell_for_box(app);
    let spell = app.spell.as_ref().zip(spell_lang);
    let Some(ip) = app.input.as_ref() else { return };
    let r = Rect {
        x: area.x + 2,
        y: area.y + 1,
        width: area.width.saturating_sub(4),
        height: area.height.saturating_sub(2),
    };
    if r.width < 20 || r.height < 5 {
        return;
    }
    // its keys are in the footer; the border keeps the spelling label
    let hint = if spell_label.is_some() {
        ""
    } else if crate::KITTY_KEYS.load(std::sync::atomic::Ordering::Relaxed) {
        "ctrl-enter save · ctrl-x ctrl-e $EDITOR · esc cancel"
    } else {
        "ctrl-s / alt-enter save · ctrl-x ctrl-e $EDITOR · esc cancel"
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(fg(LAVENDER))
        .style(Style::default().bg(BASE))
        .title(Line::styled(format!(" {} ", trunc(&ip.title, r.width as usize - 6)), fg(BLUE).bold()))
        .title_bottom(segs(&[(with_spell(hint, spell_label.as_deref()), SUBTEXT)], LAVENDER));
    f.render_widget(Clear, r);
    let inner = block.inner(r);
    f.render_widget(block, r);
    let inner = Rect { x: inner.x + 1, width: inner.width.saturating_sub(2), ..inner };
    let width = (inner.width as usize).saturating_sub(1).max(1);
    let chars = &ip.input.chars;
    let cursor = ip.input.cursor;

    // Visual (wrapped) lines with a markdown kind per logical line.
    app.input_wrap = width;
    let (mut in_code, mut in_comment) = (false, false);
    let mut kind = MdKind::Normal;
    let segs_v: Vec<(usize, usize, bool, MdKind)> = wrap_rows(chars, width)
        .into_iter()
        .map(|(s, e, last)| {
            if s == 0 || chars[s - 1] == '\n' {
                let end = (s..chars.len()).find(|&i| chars[i] == '\n').unwrap_or(chars.len());
                let line: String = chars[s..end].iter().collect();
                let t = line.trim_start();
                kind = if in_comment || t.starts_with("<!--") {
                    in_comment = !line.contains("-->");
                    MdKind::Comment
                } else if t.starts_with("```") {
                    in_code = !in_code;
                    MdKind::Code
                } else if in_code {
                    MdKind::Code
                } else if t.starts_with('#') {
                    MdKind::Heading
                } else if t.starts_with('>') {
                    MdKind::Quote
                } else {
                    MdKind::Normal
                };
            }
            (s, e, last, kind)
        })
        .collect();

    let cur_row = segs_v
        .iter()
        .position(|&(s, e, last, _)| s <= cursor && (cursor < e || (cursor == e && last)))
        .unwrap_or(0);
    let h = inner.height as usize;
    app.editor_height = h;
    if cur_row < app.editor_scroll {
        app.editor_scroll = cur_row;
    } else if cur_row >= app.editor_scroll + h {
        app.editor_scroll = cur_row + 1 - h;
    }
    let shown: Vec<(usize, usize, bool)> = segs_v.iter().skip(app.editor_scroll).take(h).map(|&(s, e, l, _)| (s, e, l)).collect();
    let bad = spell_marks(spell, chars, &shown, Some(cursor));
    let lines: Vec<Line> = segs_v
        .iter()
        .enumerate()
        .skip(app.editor_scroll)
        .take(h)
        .map(|(row, &(s, e, _, kind))| Line::from(text_spans(chars, (s, e), (row == cur_row).then_some(cursor), md_style(kind), &bad)))
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
    // scroll indicator
    if segs_v.len() > h {
        let mut sb = ScrollbarState::new(segs_v.len().saturating_sub(h))
            .position(app.editor_scroll)
            .viewport_content_length(h);
        f.render_stateful_widget(
            Scrollbar::new(ScrollbarOrientation::VerticalRight)
                .begin_symbol(None)
                .end_symbol(None)
                .track_symbol(Some("│"))
                .thumb_symbol("┃")
                .track_style(fg(LAVENDER))
                .thumb_style(fg(TEXT)),
            Rect { y: r.y + 1, height: r.height.saturating_sub(2), ..r },
            &mut sb,
        );
    }
    // completion under the cursor row
    let row = inner.y + cur_row.saturating_sub(app.editor_scroll) as u16;
    draw_completion(f, area, Rect { x: inner.x, y: row, width: inner.width.min(66), height: 1 }, app);
}

/// Group picker shown after `,` (in the detail panel area, or as a popup).
fn draw_group_picker(f: &mut Frame, area: Rect, app: &App, in_panel: bool) {
    let groups = app.groups();
    let who = if app.selected.is_empty() {
        app.focused().and_then(|i| i.number).map(|n| format!("#{n}")).unwrap_or_default()
    } else {
        format!("{} issues", app.selected.len())
    };
    f.render_widget(Clear, area);
    let (inner, w) = if in_panel {
        let a = Rect { x: area.x + 2, width: area.width.saturating_sub(3), ..area };
        f.render_widget(Block::default().style(Style::default().bg(BASE)), area);
        let head = format!("Move {who} to … ");
        let fill = (a.width as usize).saturating_sub(head.width() + 2);
        f.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(head, fg(LAVENDER).bold()),
                Span::styled("─".repeat(fill), fg(LAVENDER)),
                Span::styled(" ,", fg(LAVENDER)),
            ])),
            Rect { height: 1, ..a },
        );
        (Rect { y: a.y + 2, height: a.height.saturating_sub(2), ..a }, a.width as usize)
    } else {
        let block = Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(fg(LAVENDER))
            .style(Style::default().bg(BASE))
            .title(Line::styled(format!(" Move {who} to … "), fg(BLUE).bold()));
        let inner = block.inner(area);
        f.render_widget(block, area);
        (inner, inner.width as usize)
    };
    let mut lines: Vec<Line> = Vec::new();
    for (n, name, count) in &groups {
        let label = if *n == 0 {
            "(no group)".to_string()
        } else if name.is_empty() {
            format!("Group {n}")
        } else {
            clean(name)
        };
        let key = if *n <= 9 { format!(" {n} ") } else { "   ".into() };
        let cnt = count.to_string();
        let pad = w.saturating_sub(key.width() + 2 + label.width() + cnt.width() + 1);
        let sel = *n == app.group_cursor;
        let mut l = Line::from(vec![
            Span::styled(key, fg(PEACH).bold()),
            Span::raw("  "),
            Span::styled(label, if *n == 0 { fg(SUBTEXT) } else { fg(YELLOW).bold() }),
            Span::raw(" ".repeat(pad)),
            Span::styled(cnt, fg(OVERLAY0)),
        ]);
        if sel {
            l = l.style(Style::default().bg(SURFACE0));
        }
        lines.push(l);
    }
    if groups.len() == 1 {
        lines.push(Line::raw(""));
        lines.push(Line::styled("No separators yet — add one with -", fg(OVERLAY0).italic()));
    }
    lines.push(Line::raw(""));
    lines.push(Line::styled("digit or j/k + enter · esc cancel", fg(OVERLAY0)));
    f.render_widget(Paragraph::new(lines), inner);
}

/// Background strength of a moving issue (share of LAVENDER over BASE).
const MOVE_GLOW: f32 = 0.35;

/// Mix `a` into `b` by `k` (0 = b, 1 = a).
fn blend(a: Color, b: Color, k: f32) -> Color {
    match (a, b) {
        (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
            let m = |x: u8, y: u8| (y as f32 + (x as f32 - y as f32) * k).round() as u8;
            Color::Rgb(m(r1, r2), m(g1, g2), m(b1, b2))
        }
        _ => if k > 0.5 { a } else { b },
    }
}

/// Color of an issue type by name (from the organization's type definitions).
fn type_col(app: &App, name: &str) -> Color {
    app.project
        .as_ref()
        .and_then(|p| p.issue_types.iter().find(|t| t.name == name))
        .map_or(SUBTEXT, |t| type_color(&t.color))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(spans: &[Span]) -> String {
        spans.iter().map(|s| s.content.as_ref()).collect()
    }

    fn width(spans: &[Span]) -> usize {
        spans.iter().map(|s| s.content.width()).sum()
    }

    /// The foreground of each display cell's character, in order.
    fn colors(spans: &[Span]) -> Vec<(char, Color)> {
        spans.iter().flat_map(|s| s.content.chars().map(move |c| (c, s.style.fg.unwrap()))).collect()
    }

    fn dist(a: Color, b: Color) -> i32 {
        match (a, b) {
            (Color::Rgb(r1, g1, b1), Color::Rgb(r2, g2, b2)) => {
                (r1 as i32 - r2 as i32).abs() + (g1 as i32 - g2 as i32).abs() + (b1 as i32 - b2 as i32).abs()
            }
            _ => panic!("rgb expected"),
        }
    }

    #[test]
    fn fitting_title_is_unchanged() {
        let spans = vec![Span::styled("Fix login", fg(TEXT))];
        let out = fade_trunc(spans.clone(), 9, BASE);
        assert_eq!(out, spans);
        assert_eq!(fade_trunc(spans.clone(), 40, SURFACE0), spans);
    }

    #[test]
    fn cut_title_fades_toward_the_background_and_ends_in_ellipsis() {
        let out = fade_trunc(vec![Span::styled("Crash when saving a large project file", fg(TEXT))], 20, BASE);
        assert_eq!(width(&out), 20);
        assert_eq!(text(&out), "Crash when saving a…");
        let c = colors(&out);
        // the start keeps its color
        assert!(c[..15].iter().all(|&(_, col)| col == TEXT));
        // the last four cells before the ellipsis get closer to the background, step by step
        let fade: Vec<i32> = c[15..19].iter().map(|&(_, col)| dist(col, BASE)).collect();
        assert!(fade.windows(2).all(|w| w[0] > w[1]), "{fade:?}");
        assert!(fade[0] < dist(TEXT, BASE));
        assert!(fade[3] > 0, "the last letter stays visible");
        assert_eq!(c[19].0, '…');
        assert_ne!(c[19].1, BASE);
    }

    #[test]
    fn fade_follows_the_row_background() {
        let title = || vec![Span::styled("Update the dependencies of the build", fg(YELLOW).bold())];
        let tint = blend(YELLOW, BASE, SELECT_TINT);
        let mut lasts = Vec::new();
        for bg in [BASE, SURFACE0, tint] {
            let out = fade_trunc(title(), 16, bg);
            let c = colors(&out);
            // the letter next to the cut keeps a fifth of its color, the rest is background
            assert_eq!(c[14].1, blend(YELLOW, bg, 0.2));
            assert_eq!(c[11].1, blend(YELLOW, bg, 0.8));
            assert!(out.iter().all(|s| s.style.add_modifier.contains(Modifier::BOLD)));
            lasts.push(c[14].1);
        }
        lasts.dedup();
        assert_eq!(lasts.len(), 3);
    }

    #[test]
    fn wide_characters_count_by_display_width() {
        // 🚀 and the CJK letters take two cells each
        let out = fade_trunc(vec![Span::styled("🚀 漢字の長いタイトル text", fg(TEXT))], 12, BASE);
        assert_eq!(text(&out), "🚀 漢字の長…");
        assert_eq!(width(&out), 12);
        // a wide letter is faded as a whole, by where it starts (2 cells before the cut of 11)
        assert_eq!(colors(&out)[5].1, blend(TEXT, BASE, 0.5));
        // a wide char that would overflow is dropped, never split: one cell stays empty
        let out = fade_trunc(vec![Span::styled("🚀 漢字の長いタイトル text", fg(TEXT))], 13, BASE);
        assert_eq!(text(&out), "🚀 漢字の長…");
        assert_eq!(width(&out), 12);
        let out = fade_trunc(vec![Span::styled("漢字漢字漢字", fg(TEXT))], 6, BASE);
        assert_eq!(text(&out), "漢字…");
        assert_eq!(width(&out), 5);
    }

    #[test]
    fn styled_prefix_and_search_marks_keep_their_parts() {
        let mark = fg(TEXT).bg(search_mark_bg());
        let spans = vec![
            Span::styled("UI: ", fg(PREFIX_COLOR)),
            Span::styled("sidebar ", fg(TEXT)),
            Span::styled("scroll", mark),
            Span::styled("s too far on resize", fg(TEXT)),
        ];
        let out = fade_trunc(spans, 16, BASE);
        assert_eq!(text(&out), "UI: sidebar scr…");
        assert_eq!(out[0], Span::styled("UI: ", fg(PREFIX_COLOR)));
        // faded marked letters move toward the mark's background, not the row's
        let last = out.iter().rev().nth(1).unwrap();
        assert_eq!(last.style.bg, Some(search_mark_bg()));
        assert!(dist(last.style.fg.unwrap(), search_mark_bg()) < dist(last.style.fg.unwrap(), BASE));
        // the ellipsis sits on the row background
        assert_eq!(out.last().unwrap().style.bg, None);
    }

    #[test]
    fn narrow_columns_fade_less_and_never_overflow() {
        for max in 1..8 {
            let out = fade_trunc(vec![Span::styled("A very long title indeed", fg(TEXT))], max, BASE);
            assert_eq!(width(&out), max, "max {max}");
            assert!(text(&out).ends_with('…'));
        }
        // 5 cells: 4 letters kept, only one of them faded
        let c = colors(&fade_trunc(vec![Span::styled("Abcdefgh", fg(TEXT))], 5, BASE));
        assert_eq!(c.iter().filter(|&&(_, col)| col == TEXT).count(), 3);
        assert!(fade_trunc(vec![Span::raw("abc")], 0, BASE).is_empty());
    }
}
