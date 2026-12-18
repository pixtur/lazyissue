use super::*;
use ratatui::style::Modifier;
/// Copy link (y / Ctrl+L): GitHub and Jira URLs, one line per issue, an HTML
/// form with id + title as the link text, issues without a URL left out.
#[test]
fn link_clip_text_and_html() {
    let mut gh = item("A");
    gh.number = Some(27);
    gh.key = None;
    gh.title = "Fix <b> & \"quotes\"".into();
    gh.url = Some("https://github.com/example-org/repo/issues/27".into());
    let mut jira = item("B");
    jira.key = Some("PROJ-123".into());
    jira.title = "Frontend crash".into();
    jira.url = Some("https://jira.example.com/browse/PROJ-123".into());
    let mut draft = item("C");
    draft.url = None;

    assert!(link_clip(&[&draft]).is_none());
    let (text, html, n) = link_clip(&[&jira]).unwrap();
    assert_eq!((text.as_str(), n), ("https://jira.example.com/browse/PROJ-123", 1));
    assert_eq!(html, "<a href=\"https://jira.example.com/browse/PROJ-123\">PROJ-123 Frontend crash</a>");

    let (text, html, n) = link_clip(&[&gh, &draft, &jira]).unwrap();
    assert_eq!(n, 2);
    assert_eq!(text, "https://github.com/example-org/repo/issues/27\nhttps://jira.example.com/browse/PROJ-123");
    assert_eq!(
        html,
        "<a href=\"https://github.com/example-org/repo/issues/27\">#27 Fix &lt;b&gt; &amp; &quot;quotes&quot;</a><br>\n\
         <a href=\"https://jira.example.com/browse/PROJ-123\">PROJ-123 Frontend crash</a>"
    );
}

/// Ctrl+L copies the links of the selected issues and does not move focus like
/// plain `l`; with nothing selected, the focused one.
#[test]
fn ctrl_l_copies_link() {
    let (mut a, _rt) = app(&["A", "B", "C"]);
    for it in &mut a.project.as_mut().unwrap().items {
        it.url = Some(format!("https://jira.example.com/browse/{}", it.id));
    }
    a.focus = Focus::List;
    let ctrl_l = KeyEvent::new(KeyCode::Char('l'), KeyModifiers::CONTROL);
    a.on_key(ctrl_l);
    assert_eq!(a.focus, Focus::List);
    let (text, html) = a.last_copy.take().unwrap();
    assert_eq!(text.lines().count(), 1);
    assert!(html.unwrap().contains("<a href="));
    a.selected.extend(["A".to_string(), "C".to_string()]);
    a.on_key(ctrl_l);
    let (text, _) = a.last_copy.take().unwrap();
    assert_eq!(text, "https://jira.example.com/browse/A\nhttps://jira.example.com/browse/C");
}

fn item(id: &str) -> Item {
    Item {
        id: id.into(),
        content_id: Some(format!("C_{id}")),
        kind: Kind::Issue,
        number: Some(id.bytes().map(|b| b as u64).sum()),
        title: id.into(),
        body: String::new(),
        url: None,
        repo: Some("o/r".into()),
        closed: false,
        state_reason: None,
        milestone: Some("v1".into()),
        issue_type: None,
        labels: vec![],
        assignees: vec![],
        author: None,
        status: Some("Todo".into()),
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
    }
}

/// App with fake data; remote ops go into a channel nobody executes.
fn app(ids: &[&str]) -> (App, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let (msg_tx, _m) = tokio::sync::mpsc::unbounded_channel();
    let (op_tx, op_rx) = tokio::sync::mpsc::unbounded_channel();
    OPS.with(|o| *o.borrow_mut() = Some(op_rx));
    std::mem::forget(_m);
    static N: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(1);
    let num = N.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // own project number per test → own separator/state files (tests run in parallel)
    let backend = crate::github::GitHub::new(crate::github::Client::new("x".into()), "test-org".into(), num, Default::default());
    let mut a = App::new(Arc::new(backend), Default::default(), rt.handle().clone(), msg_tx, op_tx);
    a.project = Some(Project {
        id: "P".into(),
        title: "t".into(),
        status_field: None,
        size_field: None,
        repos: vec![crate::model::RepoMeta {
            id: "R".into(),
            name: "o/r".into(),
            milestones: ["v1", "v2"]
                .iter()
                .enumerate()
                .map(|(k, t)| crate::model::Milestone { id: format!("M{k}"), title: t.to_string(), open: true, number: k as u64 + 1 })
                .collect(),
            labels: vec![],
        }],
        items: ids.iter().map(|i| item(i)).collect(),
        viewer: String::new(),
        issue_types: vec![],
        ..Default::default()
    });
    a.seps = SeparatorFile::default();
    a.cursors.clear();
    (a, rt)
}

fn sep(a: &mut App, id: u64, before: Option<&str>, name: &str) {
    a.seps.list.push(Separator { id, before: before.map(String::from), name: name.into() });
    a.seps.next_id = a.seps.next_id.max(id);
}

fn layout(a: &App) -> String {
    a.rows()
        .iter()
        .map(|&r| match r {
            RowRef::Item(i) => a.item(i).id.clone(),
            RowRef::Sep(s) => format!("[{}]", a.sep(s).unwrap().name),
            RowRef::Section(c, n) => format!("<{} {n}>", a.project.as_ref().unwrap().columns[c].name),
            _ => "?".into(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn focus(a: &mut App, id: &str) {
    a.list_cursor = a.rows().iter().position(|&r| matches!(r, RowRef::Item(i) if a.item(i).id == id)).unwrap();
}

#[test]
fn move_down_to_group_lands_on_top_without_duplicates() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E", "F", "G"]);
    sep(&mut a, 1, Some("C"), "g1");
    sep(&mut a, 2, Some("F"), "maybe");
    assert_eq!(layout(&a), "A B [g1] C D E [maybe] F G");
    focus(&mut a, "D");
    a.move_to_group(2);
    assert_eq!(layout(&a), "A B [g1] C E [maybe] D F G");
    // D was screen row 4, lands on row 6 → glides
    assert_eq!(a.anim.as_ref().map(|x| x.items.clone()), Some(vec![("D".to_string(), 4)]));
}

#[test]
fn move_down_to_empty_last_group() {
    let (mut a, _rt) = app(&["A", "B", "C", "D"]);
    sep(&mut a, 1, Some("C"), "g1");
    sep(&mut a, 2, None, "maybe");
    assert_eq!(layout(&a), "A B [g1] C D [maybe]");
    focus(&mut a, "C");
    a.move_to_group(2);
    assert_eq!(layout(&a), "A B [g1] D [maybe] C");
}

/// Regression: an item listed twice (GitHub pagination overlap) made its
/// separator show twice, and moving into that group looked like a copy.
#[test]
fn duplicated_item_shows_once_with_one_separator() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E"]);
    let dup = a.project.as_ref().unwrap().items[3].clone(); // "D"
    a.project.as_mut().unwrap().items.insert(1, dup);
    sep(&mut a, 1, Some("D"), "maybe");
    // shown once (first copy wins), one separator
    assert_eq!(layout(&a), "A [maybe] D B C E");
    assert_eq!(crate::model::dedup_items(&mut a.project.as_mut().unwrap().items), 1);
    assert_eq!(layout(&a), "A [maybe] D B C E");
    focus(&mut a, "A");
    a.move_to_group(1);
    assert_eq!(layout(&a), "[maybe] A D B C E");
}

#[test]
fn moves_start_animation_both_directions() {
    for (from, bottom) in [("B", true), ("F", false)] {
        let (mut a, _rt) = app(&["A", "B", "C", "D", "E", "F", "G"]);
        focus(&mut a, from);
        a.move_to_group_edge(bottom);
        let anim = a.anim.as_ref().map(|x| x.items.clone());
        println!("{from} bottom={bottom}: {} anim={anim:?}", layout(&a));
        assert!(anim.is_some(), "no animation when moving {}", if bottom { "down" } else { "up" });
    }
}

/// Only the rows on screen are built: the window still follows the cursor down and
/// up (scrolling no more than needed), and a wheel scroll keeps its place.
#[test]
fn list_window_follows_the_cursor() {
    let names: Vec<String> = (0..80).map(|i| format!("Issue{i:02}")).collect();
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let (mut a, _rt) = app(&refs);
    a.focus = Focus::List;
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 24)).unwrap();
    let screen = |term: &ratatui::Terminal<ratatui::backend::TestBackend>| {
        let buf = term.backend().buffer().clone();
        (0..24u16).map(|y| (0..120u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>()
    };
    for target in ["Issue70", "Issue05", "Issue79", "Issue00"] {
        focus(&mut a, target);
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let lines = screen(&term);
        let shown = |k: usize| lines.iter().any(|l| l.contains(&format!("Issue{k:02}")));
        assert!(lines.iter().any(|l| l.contains(target)), "{target} not on screen");
        assert!(a.list_offset <= a.list_cursor && a.list_cursor < a.list_offset + a.list_height, "{target}");
        // exactly the window: its first and last rows, nothing just outside
        let (first, last) = (a.list_offset, (a.list_offset + a.list_height).min(80) - 1);
        assert!(shown(first) && shown(last), "{target}: {first}..={last}");
        assert!(first == 0 || !shown(first - 1), "{target}");
        assert!(last == 79 || !shown(last + 1), "{target}");
    }
    // a wheel scroll keeps its place
    a.list_free = Some(a.list_cursor);
    a.list_offset = 10;
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    assert_eq!(a.list_offset, 10);
    assert!(screen(&term).iter().any(|l| l.contains("Issue10")));
}

/// Render mid-glide: a move into a group far below must stay visible on screen,
/// sliding toward the bottom edge.
#[test]
fn glide_into_offscreen_group_is_visible() {
    let names: Vec<String> = (0..60).map(|i| format!("Issue{i:02}")).collect();
    let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
    let (mut a, _rt) = app(&refs);
    sep(&mut a, 1, Some("Issue55"), "maybe");
    focus(&mut a, "Issue03");
    a.move_to_group(1);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 20)).unwrap();
    let mut rows_seen = vec![];
    for ms in [20u64, 60, 120, 200] {
        a.anim.as_mut().unwrap().start = Instant::now() - Duration::from_millis(ms);
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer().clone();
        let row = (0..20u16).find(|&y| {
            let line: String = (0..120u16).map(|x| buf[(x, y)].symbol().to_string()).collect();
            line.contains("Issue03")
        });
        rows_seen.push((ms, row));
    }
    println!("{rows_seen:?}");
    assert!(rows_seen.iter().all(|(_, r)| r.is_some()), "glide not visible: {rows_seen:?}");
    let ys: Vec<u16> = rows_seen.iter().map(|(_, r)| r.unwrap()).collect();
    assert!(ys.windows(2).all(|w| w[0] <= w[1]) && ys[0] < ys[3], "not moving down: {ys:?}");
}

#[test]
fn edit_flashes_entry_the_issue_moved_into() {
    let (mut a, _rt) = app(&["A", "B"]);
    a.apply_group(vec![Change::Closed { item: "A".into(), closed: true, not_planned: false }], false);
    assert!(a.flash_t().is_some());
    assert!(a.flash.contains(&(Focus::State, "Closed".to_string())), "{:?}", a.flash);
    assert!(!a.flash.iter().any(|(_, l)| l == "Open"), "{:?}", a.flash);
}

#[test]
fn landed_issue_fades_out() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E", "F", "G", "H"]);
    sep(&mut a, 1, Some("C"), "g1");
    focus(&mut a, "H");
    a.move_to_group(0); // up to the end of the ungrouped issues → visible
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 20)).unwrap();
    let mut bgs = vec![];
    for ms in [400u64, 1000, 1900] {
        a.anim.as_mut().unwrap().start = Instant::now() - Duration::from_millis(ms);
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer().clone();
        let bg = (0..20u16).find_map(|y| {
            let line: String = (0..120u16).map(|x| buf[(x, y)].symbol().to_string()).collect();
            line.find(" H ").map(|_| {
                let x = (0..120u16).find(|&x| buf[(x, y)].symbol() == "H" && buf[(x + 1, y)].symbol() == " " && x > 30).unwrap();
                buf[(x, y)].bg
            })
        });
        bgs.push((ms, bg));
    }
    let lum = |c: Option<ratatui::style::Color>| match c {
        Some(ratatui::style::Color::Rgb(r, g, b)) => r as u32 + g as u32 + b as u32,
        other => panic!("unexpected bg {other:?}: {bgs:?}"),
    };
    let (l0, l1, l2) = (lum(bgs[0].1), lum(bgs[1].1), lum(bgs[2].1));
    assert!(l0 > l1 && l1 > l2, "highlight should fade: {bgs:?}");
    assert_eq!(bgs[2].1, Some(crate::theme::BASE), "fully faded after landing: {bgs:?}");
    assert!(!a.animating());
}

/// Ctrl+J / Ctrl+K: the moved issue keeps the cursor and is scrolled into view.
#[test]
fn ctrl_jk_keeps_the_moved_issue_focused() {
    let names: Vec<String> = (0..60).map(|n| format!("Issue{n:02}x")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut a, _rt) = app(&refs);
    a.focus = Focus::List;
    focus(&mut a, "Issue03x");
    let ctrl = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let visible = |a: &mut App| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 20)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..20u16).map(|y| (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>().join("\n")
    };
    visible(&mut a);
    a.on_key(ctrl('j'));
    assert_eq!(a.focused().unwrap().title, "Issue03x");
    let order: Vec<String> = a.view_rows().iter().filter_map(|&r| match r { RowRef::Item(i) => Some(a.item(i).title.clone()), _ => None }).collect();
    assert_eq!(order.last().unwrap(), "Issue03x");
    assert!(visible(&mut a).contains("Issue03x"), "scrolled to the moved issue");
    a.on_key(ctrl('k'));
    assert_eq!(a.focused().unwrap().title, "Issue03x");
    let s = visible(&mut a);
    assert!(s.contains("Issue03x") && s.contains("Issue00x"), "{s}");
}

/// Sidebar: `-` folds a panel to one title line with the focused issue's values;
/// focused it opens; `-` there unfolds it. Labels is the last panel (5).
#[test]
fn sidebar_panels_fold() {
    let (mut a, _rt) = app(&["A", "B"]);
    a.project.as_mut().unwrap().items[0].closed = true;
    a.focus = Focus::List;
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    let side = |a: &mut App| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..30u16).map(|y| (0..34u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().trim_end().to_string()).collect::<Vec<_>>()
    };
    assert_eq!(SIDEBAR[4], Focus::Labels);
    let all = a.entries(Focus::State).iter().position(|e| e.label == "All").unwrap();
    a.cursors.insert(Focus::State, all);
    focus(&mut a, "A");
    a.on_key(k('3'));
    assert_eq!(a.focus, Focus::State);
    a.on_key(k('-'));
    assert_eq!(a.focus, Focus::List, "folding goes back to the list");
    let s = side(&mut a);
    println!("{}", s.join("\n"));
    let line = s.iter().find(|l| l.contains("State")).unwrap();
    assert!(line.contains("▸State: Closed") && line.trim_end_matches(['│', ' ']).ends_with("═3"), "{line}");
    assert!(!s.iter().any(|l| l.contains("Open ")), "no State entries while folded");
    assert!(line.contains('═'), "a folded panel has a double line");
    // two folded panels: no blank line between them, one after the last
    a.collapsed.insert(Focus::Type);
    let s = side(&mut a);
    let at = |name: &str| s.iter().position(|l| l.contains(name)).unwrap();
    assert_eq!(at("▸Type"), at("▸State") + 1, "{s:?}");
    assert!(s[at("▸Type") + 1].trim_end_matches(['│', ' ']).is_empty() && s[at("▸Type") + 2].contains("Labels"), "{s:?}");
    a.collapsed.remove(&Focus::Type);
    a.on_key(k('3'));
    let s = side(&mut a);
    assert!(s.iter().any(|l| l.contains("Open")), "focused: open");
    assert!(s.iter().any(|l| l.contains("▾State")) && !s.iter().any(|l| l.contains("▸State")), "{s:?}");
    a.on_key(k('-'));
    assert!(!a.collapsed.contains(&Focus::State));
    // a click on the title line folds and unfolds
    let click = |a: &mut App| {
        side(a);
        let (_, section, _, _) = *a.hits.sidebar.iter().find(|h| h.0 == Focus::State).unwrap();
        a.on_mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: section.x + 3, row: section.y, modifiers: KeyModifiers::NONE });
    };
    a.focus = Focus::List;
    click(&mut a);
    assert!(a.collapsed.contains(&Focus::State) && a.focus == Focus::List);
    click(&mut a);
    assert!(!a.collapsed.contains(&Focus::State) && a.focus == Focus::State);
}

/// A title prefix naming the issue's labels ("Summary: …") is found (case, spaces,
/// `-` and `_` ignored; every part of `A/B:` must be a label) and drawn in the
/// accent color, like those labels, which come first in the labels column.
#[test]
fn title_prefix_names_labels() {
    use crate::ui::title_prefix_labels as tp;
    let labs = |names: &[&str]| names.iter().map(|n| Label { name: n.to_string(), color: String::new() }).collect::<Vec<_>>();
    let l = labs(&["Design", "Summary", "Admintool", "NationalCodes", "MAN-Code"]);
    assert_eq!(tp("Summary: Link step 2", &l), Some((8, vec!["Summary".into()])));
    assert_eq!(tp("Admin Tool: Improve landing", &l).unwrap().1, ["Admintool"]);
    assert_eq!(tp("Admintool/NationalCodes: Options", &l).unwrap().1, ["Admintool", "NationalCodes"]);
    assert_eq!(tp("man code: re-evaluate", &l).unwrap().1, ["MAN-Code"]);
    assert_eq!(tp("Admintool/Printing: x", &l), None, "every part must be a label");
    assert_eq!(tp("Printing: flags", &l), None);
    assert_eq!(tp("Summary without colon", &l), None);
    assert_eq!(tp("Summary:no space", &l), None);
    // on screen: the prefix and the label share the accent color
    let (mut a, _rt) = app(&["Summary: Link families", "Plain title"]);
    a.project.as_mut().unwrap().items[0].labels = labs(&["Design", "Summary"]);
    a.focus = Focus::List;
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 20)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    // the list row: it holds the title and the labels column
    let (y, row) = (0..20u16)
        .map(|y| (y, (0..200u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()))
        .find(|(_, r)| r.contains("Summary Design"))
        .expect("labels column");
    let col = |text: &str| row[..row.find(text).unwrap()].chars().count() as u16;
    let (x, lx, ly) = (col("Summary: Link"), col("Summary Design"), y);
    assert_eq!(buf[(x, y)].fg, buf[(lx, ly)].fg, "prefix and label: one color");
    assert_ne!(buf[(x + 9, y)].fg, buf[(x, y)].fg, "the rest of the title keeps its color");
}

/// Detail panel: field names right-aligned; many labels wrap in the value column,
/// whole labels only.
#[test]
fn detail_labels_wrap_in_the_value_column() {
    let (mut a, _rt) = app(&["A"]);
    let names = ["Admintool", "BigFeature", "Design", "NationalCodes", "NeedsDesign", "UX-Roundtable", "Printing", "Settings"];
    a.project.as_mut().unwrap().items[0].labels = names.iter().map(|n| Label { name: n.to_string(), color: String::new() }).collect();
    a.focus = Focus::List;
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(130, 30)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let rows: Vec<String> = (0..30u16).map(|y| (0..130u16).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
    let first = rows.iter().position(|r| r.contains("Labels ")).unwrap();
    // the name column starts 3 left of "Labels" (names are right-aligned in 9)
    let x = rows[first][..rows[first].find("Labels").unwrap()].chars().count() + 6 - 9;
    let value_x = x + 11;
    let mut seen = Vec::new();
    for r in &rows[first..] {
        let chars: Vec<char> = r.chars().collect();
        let rest: String = chars[x.min(chars.len())..].iter().collect();
        let (name, values) = rest.split_at(11.min(rest.len()));
        if !seen.is_empty() && !name.trim().is_empty() {
            break; // the next field
        }
        let words: Vec<String> = values.split_whitespace().filter(|w| names.contains(w)).map(String::from).collect();
        if words.is_empty() {
            break;
        }
        assert!(name.trim().is_empty() || name.trim() == "Labels", "{r}");
        let _ = value_x;
        seen.extend(words);
    }
    assert_eq!(seen.len(), names.len(), "every label whole: {seen:?}");
    // the labels start in the value column on every line; the name ends right before it
    let label_rows: Vec<&String> = rows[first..].iter().take_while(|r| names.iter().any(|n| r.contains(n))).collect();
    assert!(label_rows.len() > 1, "it does wrap here");
    for r in &label_rows {
        let c: Vec<char> = r.chars().collect();
        assert!(c[value_x] != ' ' && c[value_x - 1] == ' ' && c[value_x - 2] == ' ', "{r}");
    }
    let c: Vec<char> = rows[first].chars().collect();
    assert_eq!(c[value_x - 3], 's', "\"Labels\", two spaces, then the values: {}", rows[first]);
    // the longest name ("Milestone") starts the column
    let ms = rows.iter().find(|r| r.contains("Milestone  ")).unwrap();
    assert_eq!(ms[..ms.find("Milestone  ").unwrap()].chars().count(), x, "{ms}");
}

/// Search words are marked in the cursor row too (its background no longer covers
/// them) and in the detail panel (title, description).
#[test]
fn search_marks_in_cursor_row_and_detail() {
    let (mut a, _rt) = app(&["Improve display of tire-check result", "Other"]);
    a.project.as_mut().unwrap().items[0].body = "The integrated tire-check".into();
    a.focus = Focus::List;
    a.search = "tire".into();
    focus(&mut a, "Improve display of tire-check result");
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 24)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let mark = crate::ui::search_mark_bg();
    let marked: Vec<(u16, u16)> = (0..24u16)
        .flat_map(|y| (0..160u16).map(move |x| (x, y)))
        .filter(|&(x, y)| buf[(x, y)].bg == mark && buf[(x, y)].symbol() == "t")
        .collect();
    let detail_x = 100;
    assert!(marked.iter().any(|&(x, _)| x < detail_x), "the cursor row: {marked:?}");
    let in_detail = marked.iter().filter(|&&(x, _)| x >= detail_x).count();
    assert!(in_detail >= 2, "detail title and description: {marked:?}");
}

/// Wrapped list items and quotes in the detail panel: continuation lines start under
/// the item's text (quotes repeat their bar); words stay whole.
#[test]
fn detail_lists_wrap_with_hanging_indent() {
    let md = "- first item that is long enough to wrap\n  - nested item that wraps around too\n1. numbered entry that also wraps\n> a quote that is long enough\nplain";
    let rows: Vec<String> = crate::ui::hang_wrap(crate::ui::markdown(md), 20)
        .iter()
        .map(|l| l.spans.iter().map(|s| s.content.as_ref()).collect())
        .collect();
    let rows: Vec<&str> = rows.iter().map(|r| r.trim_end()).collect();
    assert_eq!(
        rows,
        [
            "• first item that is",
            "  long enough to",
            "  wrap",
            "  • nested item that",
            "    wraps around too",
            "1. numbered entry",
            "   that also wraps",
            "▎ a quote that is",
            "▎ long enough",
            "plain",
        ]
    );
}

/// Links in the detail panel: shortened to the domain, underlined, a copy icon after
/// them. A link to an issue of the project reads "#2: title"; clicking it shows that
/// issue in the list (its folded section opens). Works for two made-up projects.
#[test]
fn detail_links_short_and_clickable() {
    for (host, key, park) in [("jira.example.com", "PROJ-2", "Parked"), ("tracker.example.org", "OPS-2", "Someday")] {
        let (mut a, _rt) = app(&["Host", "Other"]);
        let url = format!("https://{host}/browse/{key}");
        {
            let p = a.project.as_mut().unwrap();
            p.columns = vec![
                Column { name: "Todo".into(), role: Role::Active },
                Column { name: park.into(), role: Role::Muted },
            ];
            let mut t = item("Target");
            t.key = Some(key.into());
            t.url = Some(url.clone());
            t.title = "Second issue".into();
            t.status = Some(park.into());
            p.items.push(t);
            p.items[0].body = format!(
                "Figma\n\n<https://www.figma.com/design/abc/x?node-id=1-2&t=z>\n\nSee {url}?focusedCommentId=5 and [the docs](https://example.org/x)."
            );
        }
        a.focus = Focus::List;
        focus(&mut a, "Host");
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer().clone();
        let d = a.hits.detail;
        let text: String = (d.top()..d.bottom())
            .map(|y| (d.left()..d.right()).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n")
            .collect();
        assert!(text.contains("figma.com/…") && !text.contains("https://"), "{text}");
        assert!(text.contains(&format!("{key} Second issue")) && text.contains("the docs"), "{text}");
        // the key underlined in the link color, the title shaded
        let row = (d.top()..d.bottom()).find(|&y| row_text(&buf, d, y).contains(key)).unwrap();
        let x = d.left() + row_text(&buf, d, row).find(key).unwrap() as u16;
        assert!(buf[(x, row)].modifier.contains(Modifier::UNDERLINED));
        let t = x + key.len() as u16 + 1;
        assert!(buf[(t, row)].modifier.contains(Modifier::ITALIC) && !buf[(t, row)].modifier.contains(Modifier::UNDERLINED));
        let links = a.hits.links.clone();
        let figma = "https://www.figma.com/design/abc/x?node-id=1-2&t=z".to_string();
        assert!(links.iter().any(|(_, l)| *l == LinkAction::Open(figma.clone())), "{links:?}");
        assert!(links.iter().any(|(_, l)| *l == LinkAction::Copy(figma.clone())), "{links:?}");
        assert!(links.iter().any(|(_, l)| *l == LinkAction::Open("https://example.org/x".into())), "{links:?}");
        // the issue link: a click shows it, its folded section opens
        let (r, _) = links.iter().find(|(_, l)| *l == LinkAction::Reveal("Target".into())).cloned().expect("issue link");
        assert!(!a.rows().iter().any(|&r| matches!(r, RowRef::Item(i) if a.item(i).id == "Target")), "folded before");
        a.on_mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: r.x, row: r.y, modifiers: KeyModifiers::NONE });
        assert_eq!(a.focused().map(|i| i.id.as_str()), Some("Target"));
        assert_eq!(a.focus, Focus::List);
    }
    assert_eq!(crate::ui::short_url("https://example.org"), "example.org");
    assert_eq!(crate::ui::short_url("http://www.example.org/"), "example.org");
    assert_eq!(crate::ui::short_url("https://example.org?q=1"), "example.org/…");
}

/// One row of the buffer inside `area`, as text (ASCII rows: byte offset = column).
fn row_text(buf: &ratatui::buffer::Buffer, area: Rect, y: u16) -> String {
    (area.left()..area.right()).map(|x| buf[(x, y)].symbol().to_string()).collect()
}

/// Issue references in a description: `#12` on GitHub, `PROJ-12` on Jira (only with
/// a key of the project, so `UTF-8` stays text). A loaded issue shows its title shaded
/// and is revealed on click; another one opens its URL. Two made-up projects each.
#[test]
fn issue_references_are_links_with_the_title() {
    // (jira, target's name, its URL, the focused issue's URL, body, URL of an unloaded ref)
    let cases = [
        (false, "#12", "https://github.com/example-org/tool/issues/12", "https://github.com/example-org/tool/issues/1",
         "Blocked by #12, see #99. Not #12a. UTF-8.", "https://github.com/example-org/tool/issues/99"),
        (false, "#7", "https://github.com/acme/app/pull/7", "https://github.com/acme/app/issues/3",
         "After #7 (and #40)", "https://github.com/acme/app/issues/40"),
        (true, "PROJ-12", "https://jira.example.com/browse/PROJ-12", "https://jira.example.com/browse/PROJ-1",
         "Blocked by PROJ-12, see PROJ-99. Not UTF-8 or #12.", "https://jira.example.com/browse/PROJ-99"),
        (true, "OPS-7", "https://tracker.example.org/browse/OPS-7", "https://tracker.example.org/browse/OPS-3",
         "After OPS-7 (and OPS-40)", "https://tracker.example.org/browse/OPS-40"),
    ];
    for (jira, name, target_url, host_url, body, other_url) in cases {
        let (mut a, _rt) = app(&["Host"]);
        {
            let p = a.project.as_mut().unwrap();
            p.jira = jira;
            let repo = (!jira).then(|| target_url.split('/').skip(3).take(2).collect::<Vec<_>>().join("/"));
            let mut t = item("Target");
            t.title = "Fix the login crash".into();
            t.url = Some(target_url.into());
            t.repo = repo.clone();
            let h = &mut p.items[0];
            h.url = Some(host_url.into());
            h.repo = repo;
            h.body = body.into();
            if jira {
                t.key = Some(name.into());
                h.key = Some(format!("{}-1", name.split('-').next().unwrap()));
                t.number = None;
                h.number = None;
            } else {
                t.number = name[1..].parse().ok();
                t.key = None;
                h.key = None;
                h.number = Some(1);
            }
            p.items.push(t);
        }
        a.focus = Focus::List;
        focus(&mut a, "Host");
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(220, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer().clone();
        let d = a.hits.detail;
        let text: String = (d.top()..d.bottom()).map(|y| row_text(&buf, d, y) + "\n").collect();
        assert!(text.contains(&format!("{name} Fix the login crash")), "{name}: {text}");
        let links = a.hits.links.clone();
        assert!(links.iter().any(|(_, l)| *l == LinkAction::Reveal("Target".into())), "{name}: {links:?}");
        assert!(links.iter().any(|(_, l)| *l == LinkAction::Open(other_url.into())), "{name}: {links:?}");
        // nothing else became a link: not `#12a`, `UTF-8`, nor `#12` on Jira
        assert_eq!(links.iter().filter(|(_, l)| matches!(l, LinkAction::Open(_) | LinkAction::Reveal(_))).count(), 2, "{name}: {links:?}");
    }
}

/// A line starting with `#` is a heading only with a space after the #s.
#[test]
fn hash_number_at_line_start_is_no_heading() {
    let text = |l: &ratatui::text::Line| l.spans.iter().map(|s| s.content.as_ref()).collect::<String>();
    crate::ui::set_issue_index(Default::default()); // no references known on this thread
    let lines = crate::ui::markdown("# Title\n#12 is fixed\n##");
    assert_eq!(text(&lines[0]), "Title");
    assert_eq!(text(&lines[1]), "#12 is fixed");
    assert!(lines[1].spans.iter().all(|s| !s.style.add_modifier.contains(Modifier::BOLD)));
}

/// Undo / redo in a text box: a typed word (with its space) is one step, a run of
/// Backspace another, a paste another; a move ends a step; a new edit drops the redo.
#[test]
fn text_box_undo_redo() {
    let ctrl = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    let typ = |t: &mut TextInput, s: &str| s.chars().for_each(|c| _ = t.key(KeyEvent::from(KeyCode::Char(c))));
    let mut t = TextInput::new("");
    typ(&mut t, "hello world");
    t.key(KeyEvent::from(KeyCode::Backspace));
    t.key(KeyEvent::from(KeyCode::Backspace));
    assert_eq!(t.text(), "hello wor");
    t.key(ctrl('z'));
    assert_eq!((t.text().as_str(), t.cursor), ("hello world", 11), "both Backspaces in one step");
    t.key(ctrl('z'));
    assert_eq!(t.text(), "hello ");
    t.key(ctrl('z'));
    assert_eq!(t.text(), "");
    t.key(ctrl('z')); // nothing left: no change
    assert_eq!(t.text(), "");
    t.key(ctrl('y'));
    t.key(KeyEvent::new(KeyCode::Char('Z'), KeyModifiers::CONTROL | KeyModifiers::SHIFT));
    assert_eq!(t.text(), "hello world", "Ctrl+Y and Ctrl+Shift+Z redo");
    // a move ends the step: typing after it is undone on its own
    t.key(KeyEvent::from(KeyCode::Home));
    typ(&mut t, "Oh");
    t.key(KeyEvent::from(KeyCode::End));
    typ(&mut t, "!");
    t.key(ctrl('z'));
    assert_eq!(t.text(), "Ohhello world");
    // a new edit after undo forgets the redo
    typ(&mut t, "?");
    assert!(!t.redo());
    // a paste is one step, a whole new text from outside too
    t.insert("pasted text");
    t.replace("from the editor".chars().collect(), 15);
    t.undo();
    assert!(t.text().ends_with("pasted text"));
    t.undo();
    assert_eq!(t.text(), "Ohhello world?");
}

/// Alt+A adds the word at the cursor (or just before it) to the personal word list:
/// it isn't marked any more; a right word or no word says so.
#[test]
fn alt_a_adds_the_word_at_the_cursor() {
    struct Known;
    impl crate::spell::Checker for Known {
        fn check(&self, w: &str) -> bool {
            ["the", "with", "a"].contains(&w)
        }
    }
    let alt_a = KeyEvent::new(KeyCode::Char('a'), KeyModifiers::ALT);
    let (mut a, _rt) = app(&["A"]);
    a.spell = Some(crate::spell::Speller::ready(&["xx-YY"], vec![Box::new(Known)]));
    let mut input = TextInput::new("the Sixel with a");
    input.cursor = 9; // right after "Sixel"
    a.input = Some(InputPopup { body: TextInput::new(""), in_body: false, kind: InputKind::Comment, item_id: "A".into(), title: "t".into(), input });
    let sp = |a: &App| a.spell.as_ref().unwrap().correct(0, "Sixel");
    assert_eq!(sp(&a), Some(false));
    a.on_key(alt_a);
    assert_eq!(sp(&a), Some(true));
    assert!(a.message.as_ref().unwrap().0.contains("Added 'Sixel'"), "{:?}", a.message);
    assert_eq!(a.input.as_ref().unwrap().input.text(), "the Sixel with a", "nothing typed");
    // a right word, and a space between words
    a.input.as_mut().unwrap().input.cursor = 1;
    a.on_key(alt_a);
    assert!(a.message.as_ref().unwrap().0.contains("already spelled right"), "{:?}", a.message);
    a.input = Some(InputPopup { body: TextInput::new(""), in_body: false, kind: InputKind::Comment, item_id: "A".into(), title: "t".into(), input: TextInput::new("the   ") });
    a.on_key(alt_a);
    assert!(a.message.as_ref().unwrap().0.contains("No word"), "{:?}", a.message);
}

/// Spell checking: misspelled words in comments, titles and descriptions are drawn
/// with the marker underline; names (groups) are not checked; nothing without a speller.
#[test]
fn misspelled_words_marked_in_text_boxes() {
    struct Known;
    impl crate::spell::Checker for Known {
        fn check(&self, w: &str) -> bool {
            ["the", "cat", "sat", "more", "text"].contains(&w)
        }
    }
    let marked = |kind: InputKind, spell: bool| {
        let (mut a, _rt) = app(&["A"]);
        a.focus = Focus::List;
        if spell {
            a.spell = Some(crate::spell::Speller::ready(&["xx-YY"], vec![Box::new(Known)]));
        }
        let mut input = TextInput::new("the cat sta on `teh` mat\nmore txt");
        input.cursor = 0;
        a.input = Some(InputPopup { body: TextInput::new(""), in_body: false, kind, item_id: "A".into(), title: "t".into(), input });
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer().clone();
        let mut words: Vec<String> = Vec::new();
        for y in 0..30u16 {
            let mut prev = false;
            for x in 0..120u16 {
                let c = &buf[(x, y)];
                let m = c.underline_color == crate::spell::MARK && c.modifier.contains(ratatui::style::Modifier::UNDERLINED);
                // shaded orange too, for terminals without underline colors
                if m && let Color::Rgb(r, _, b) = c.fg {
                    assert!(r > b, "{kind:?}: a marked letter is shaded orange: {:?}", c.fg);
                }
                if m && !prev {
                    words.push(String::new());
                }
                if m {
                    words.last_mut().unwrap().push_str(c.symbol());
                }
                prev = m;
            }
        }
        words
    };
    for kind in [InputKind::Comment, InputKind::Rename, InputKind::Body, InputKind::NewIssue] {
        assert_eq!(marked(kind, true), ["sta", "on", "mat", "txt"], "{kind:?}");
        assert!(marked(kind, false).is_empty(), "{kind:?}");
    }
    assert!(marked(InputKind::Separator, true).is_empty());
}

/// Two made-up languages for the spelling tests: their words, and a speller with them
/// in the order given.
struct Words(&'static [&'static str]);
impl crate::spell::Checker for Words {
    fn check(&self, w: &str) -> bool {
        self.0.contains(&w)
    }
}
const AA: &[&str] = &["the", "cat", "sat", "on", "a", "mat", "and", "looked", "at", "dog", "house", "here"];
const BB: &[&str] = &["die", "katze", "sass", "auf", "der", "matte", "und", "sah", "den", "hund", "haus", "hier"];
const AA_TEXT: &str = "the cat sat on the mat and looked at the dog";
const BB_TEXT: &str = "die katze sass auf der matte und sah den hund an";

fn speller(order: &[&str]) -> crate::spell::Speller {
    let checkers: Vec<Box<dyn crate::spell::Checker>> =
        order.iter().map(|l| Box::new(Words(if *l == "aa-AA" { AA } else { BB })) as Box<dyn crate::spell::Checker>).collect();
    crate::spell::Speller::ready(order, checkers)
}

fn open_box(a: &mut App, kind: InputKind, id: &str, text: &str) {
    a.input = Some(InputPopup { body: TextInput::new(""), in_body: false, kind, item_id: id.into(), title: "t".into(), input: TextInput::new(text) });
}

/// Auto: the language of the issue's text when a comment box opens, of the typed text
/// once there is enough of it; else the first language of the list. Only that language
/// checks the box.
#[test]
fn spelling_language_detected_per_box() {
    for order in [["aa-AA", "bb-BB"], ["bb-BB", "aa-AA"]] {
        let (mut a, _rt) = app(&["A", "B"]);
        a.spell = Some(speller(&order));
        let first = &order[0][..2];
        // nothing to go by: the first language
        open_box(&mut a, InputKind::Comment, "B", "");
        assert_eq!(a.spell_active().unwrap().label, format!("{first} (auto) · ctrl-t"));
        // the issue's description and comments are in bb
        a.project.as_mut().unwrap().items[0].body = BB_TEXT.into();
        let c = |b: &str| crate::model::Comment { author: "x".into(), body: b.into(), created_at: String::new() };
        a.comments.insert("A".into(), CommentState::Loaded(vec![c("der hund und die katze")]));
        open_box(&mut a, InputKind::Comment, "A", "");
        let s = a.spell_active().unwrap();
        assert_eq!(s.label, "bb (detected) · ctrl-t");
        let bb = order.iter().position(|l| *l == "bb-BB");
        assert_eq!(s.lang, bb);
        // typing enough aa: aa
        open_box(&mut a, InputKind::Comment, "A", AA_TEXT);
        a.spell_box = None;
        assert_eq!(a.spell_active().unwrap().label, "aa (detected) · ctrl-t");
        // a short text in a new issue box: not enough, the first language
        open_box(&mut a, InputKind::NewIssue, "", "the cat");
        assert_eq!(a.spell_active().unwrap().label, format!("{first} (auto) · ctrl-t"));
        a.input.as_mut().unwrap().body = TextInput::new(BB_TEXT);
        assert_eq!(a.spell_active().unwrap().label, "bb (detected) · ctrl-t");
        // boxes that aren't prose have no language
        open_box(&mut a, InputKind::Separator, "", BB_TEXT);
        assert!(a.spell_active().is_none());
    }
}

/// Ctrl+T (and F7) cycles Auto → languages → Off → Auto; the choice is saved for the
/// issue in the cache folder, Auto removes it; a new issue's choice isn't saved.
#[test]
fn spelling_language_cycled_and_saved_per_issue() {
    let (mut a, _rt) = app(&["A", "B"]);
    a.spell = Some(speller(&["aa-AA", "bb-BB"]));
    let key = a.cache_key.clone();
    let ctrl_t = KeyEvent::new(KeyCode::Char('t'), KeyModifiers::CONTROL);
    open_box(&mut a, InputKind::Comment, "A", BB_TEXT);
    let label = |a: &mut App| a.spell_active().unwrap().label;
    assert_eq!(label(&mut a), "bb (detected) · ctrl-t");
    a.on_key(ctrl_t);
    assert_eq!(label(&mut a), "aa · ctrl-t");
    assert_eq!(crate::cache::load_spell(&key).get("A").map(String::as_str), Some("aa-AA"));
    // the text is still the typed one: Ctrl+T didn't type a `t`
    assert_eq!(a.input.as_ref().unwrap().input.text(), BB_TEXT);
    a.on_key(KeyEvent::from(KeyCode::F(7)));
    assert_eq!(label(&mut a), "bb · ctrl-t");
    a.on_key(ctrl_t);
    assert_eq!(label(&mut a), "spelling off · ctrl-t");
    assert_eq!(a.spell_active().unwrap().lang, None);
    assert_eq!(crate::cache::load_spell(&key).get("A").map(String::as_str), Some("off"));
    // the next box of the same issue starts with the saved choice, also after a restart
    open_box(&mut a, InputKind::Rename, "A", "x");
    assert_eq!(label(&mut a), "spelling off · ctrl-t");
    assert_eq!(a.spell_saved.get("A").map(String::as_str), Some("off"));
    a.on_key(ctrl_t);
    assert_eq!(label(&mut a), "aa (auto) · ctrl-t");
    assert!(!crate::cache::load_spell(&key).contains_key("A"));
    // another issue keeps Auto; a new issue's choice stays in its box
    open_box(&mut a, InputKind::Comment, "B", "");
    assert_eq!(label(&mut a), "aa (auto) · ctrl-t");
    open_box(&mut a, InputKind::NewIssue, "", "");
    a.on_key(ctrl_t);
    assert_eq!(label(&mut a), "aa · ctrl-t");
    assert!(crate::cache::load_spell(&key).keys().all(|k| k == "A" || k == "B") && !crate::cache::load_spell(&key).contains_key(""));
}

/// Ctrl+E is the end of the line (with Ctrl+A the start, as in a shell); Ctrl+X Ctrl+E
/// continues in the external editor, in comments and descriptions.
#[test]
fn ctrl_e_end_of_line_ctrl_x_ctrl_e_editor() {
    let ctrl = |c: char| KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL);
    for kind in [InputKind::Comment, InputKind::Body] {
        let (mut a, _rt) = app(&["A"]);
        let mut input = TextInput::new("first line\nsecond");
        input.cursor = 2;
        a.input = Some(InputPopup { body: TextInput::new(""), in_body: false, kind, item_id: "A".into(), title: "t".into(), input });
        a.on_key(ctrl('e'));
        assert_eq!(a.input.as_ref().unwrap().input.cursor, 10, "{kind:?}: end of the first line");
        assert!(!a.compose_external);
        a.on_key(ctrl('a'));
        assert_eq!(a.input.as_ref().unwrap().input.cursor, 0);
        a.on_key(ctrl('x'));
        a.on_key(ctrl('e'));
        assert!(a.compose_external, "{kind:?}: Ctrl+X Ctrl+E opens the editor");
        // after Ctrl+X another key works as usual
        a.compose_external = false;
        a.on_key(ctrl('x'));
        a.on_key(KeyEvent::from(KeyCode::Char('q')));
        assert!(!a.compose_external);
        assert_eq!(a.input.as_ref().unwrap().input.text(), "qfirst line\nsecond");
        // the text from the editor is one undo step
        a.set_input_text("from the editor\n");
        a.on_key(ctrl('z'));
        assert_eq!(a.input.as_ref().unwrap().input.text(), "qfirst line\nsecond");
    }
}

/// Up/down in text boxes keep the screen column, also across a shorter line, and
/// work in the title box too (by wrapped line).
#[test]
fn text_box_up_down_keep_the_column() {
    let mut t = TextInput::new("abcdefghij\nxy\n0123456789");
    t.cursor = 7; // under 'h'
    t.down_visual(40);
    assert_eq!(t.cursor, 13, "end of the short line");
    t.down_visual(40);
    assert_eq!(t.chars[t.cursor], '7', "the column comes back");
    t.up_visual(40);
    t.up_visual(40);
    assert_eq!(t.cursor, 7);
    // another move forgets the column
    t.down_visual(40);
    t.key(KeyEvent::new(KeyCode::Left, KeyModifiers::NONE));
    t.down_visual(40);
    assert_eq!(t.chars[t.cursor], '1');
    // wrapped rows: "one two " / "three"
    let mut t = TextInput::new("one two three");
    t.cursor = 2;
    t.down_visual(8);
    assert_eq!(t.chars[t.cursor], 'r');
    t.up_visual(8);
    assert_eq!(t.cursor, 2);

    let (mut a, _rt) = app(&["A long title that wraps in the box"]);
    a.focus = Focus::List;
    a.input = Some(InputPopup { body: TextInput::new(""), in_body: false, kind: InputKind::Rename, item_id: "x".into(), title: String::new(), input: TextInput::new("one two three") });
    a.input_wrap = 8;
    a.input.as_mut().unwrap().input.cursor = 10;
    a.on_key(KeyEvent::new(KeyCode::Up, KeyModifiers::NONE));
    assert_eq!(a.input.as_ref().unwrap().input.cursor, 2, "title box: up a wrapped row");
}

/// The first issue of an empty project (a new one): goes into the project's
/// repository, no crash on the empty list.
#[test]
fn new_issue_in_an_empty_project() {
    let (mut a, _rt) = app(&["A"]);
    a.project.as_mut().unwrap().items.clear();
    a.focus = Focus::List;
    sent_ops();
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste("First idea");
    a.on_key(KeyEvent::from(KeyCode::Enter));
    let ops = sent_ops();
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert!(ops[0].contains("First idea") && ops[0].contains("repo_id: \"R\""), "{}", ops[0]);
    assert_eq!(a.focused().map(|i| i.title.as_str()), Some("First idea"));
}

/// The editor wraps at spaces; only a word longer than a row is split.
#[test]
fn editor_wraps_at_words() {
    let rows = |t: &str, w: usize| -> Vec<String> {
        let c: Vec<char> = t.chars().collect();
        wrap_rows(&c, w).iter().map(|&(s, e, _)| c[s..e].iter().collect()).collect()
    };
    assert_eq!(rows("the option tree is used", 12), ["the option ", "tree is used"]);
    assert_eq!(rows("the option tree is used", 11), ["the option ", "tree is ", "used"]);
    assert_eq!(rows("exactly ten and more", 10), ["exactly ", "ten and ", "more"]);
    assert_eq!(rows("abcdefghij klm", 10), ["abcdefghij ", "klm"], "a space at the edge hangs");
    assert_eq!(rows("abcdefghijklmnop qr", 10), ["abcdefghij", "klmnop qr"], "a long word is split");
    assert_eq!(rows("ab\ncd ef", 4), ["ab", "cd ", "ef"]);
    assert_eq!(rows("", 4), [""]);
}

#[test]
fn cursor_moves_by_wrapped_lines() {
    // width 10: "aaaaaaaaaa|bbbbbbbbbb|ccc" then "\n" "dd"
    let mut t = TextInput::new(&format!("{}{}ccc\ndd", "a".repeat(10), "b".repeat(10)));
    t.cursor = 3; // in the a's
    t.down_visual(10);
    assert_eq!(t.cursor, 13, "into the b's, same column");
    t.down_visual(10);
    assert_eq!(t.cursor, 23, "c row is short → clamp to its end");
    t.down_visual(10);
    assert_eq!(t.cursor, 26, "next logical line 'dd', clamped");
    t.up_visual(10);
    assert_eq!(t.cursor, 23, "column 3 kept across the short line");
    t.up_visual(10);
    assert_eq!(t.cursor, 13);
    t.cursor = 15;
    t.up_visual(10);
    assert_eq!(t.cursor, 5);
    t.up_visual(10);
    assert_eq!(t.cursor, 0, "top row → start");
}

thread_local! {
    static OPS: std::cell::RefCell<Option<tokio::sync::mpsc::UnboundedReceiver<RemoteOp>>> = const { std::cell::RefCell::new(None) };
}

/// Loads a real Jira scope (read-only: GET requests only) and renders it. Touches the
/// network, so never part of `cargo test`: run it with
/// `LS_LIVE_JIRA=<folder with a .lazyissue.toml> cargo test -- --ignored live_jira`
/// (the token as for the app; the host must be in the allowed hosts).
#[test]
#[ignore = "network: needs LS_LIVE_JIRA"]
fn live_jira_load_and_render() {
    let Ok(dir) = std::env::var("LS_LIVE_JIRA") else { return };
    let l = crate::config::find(std::path::Path::new(&dir)).unwrap().expect("no config file");
    let crate::config::Target::Jira(cfg) = l.target else { panic!("not a Jira config") };
    crate::jira::confirm_host(&cfg.url, &crate::jira::hosts_path().unwrap(), None).unwrap();
    let backend = crate::jira::Jira::new(cfg, crate::jira::get_token().unwrap());
    let t = std::time::Instant::now();
    let p = _rt_block(backend.load()).unwrap();
    println!("loaded {} issues in {:.1}s; warnings: {:?}", p.items.len(), t.elapsed().as_secs_f32(), p.warnings);
    // a new issue, prepared only (createmeta is read; nothing is sent)
    let repo = &p.repos[0];
    let ms = repo.milestones.iter().find(|m| m.open).map(|m| m.id.clone());
    let new = |milestone_id: Option<String>, issue_type_id: Option<String>| RemoteOp::CreateIssue {
        temp_item: "tmp:item:1".into(),
        temp_content: "tmp:content:1".into(),
        repo_id: repo.id.clone(),
        title: "lazyissue preview (never sent)".into(),
        body: "Some **text**".into(),
        milestone_id,
        issue_type_id,
        label_ids: vec![],
        project_id: String::new(),
        status: None,
        after_id: p.items.first().map(|i| i.id.clone()),
        section: None,
    };
    println!("create preview: {:?}", backend.preview_create(&new(None, None)).map(|f| f.to_string()));
    println!("create preview with milestone: {:?}", backend.preview_create(&new(ms, None)).map(|f| f["fixVersions"].to_string()));
    for t in &p.issue_types {
        println!("create preview as {}: {:?}", t.name, backend.preview_create(&new(None, Some(t.id.clone()))).map(|f| f["issuetype"].to_string()));
    }
    // into each active section from the first issue of another section: the transition
    for c in p.columns.iter().filter(|c| c.role == crate::model::Role::Active) {
        if let Some(it) = p.items.iter().find(|i| i.status.as_deref() != Some(c.name.as_str()) && !i.closed) {
            let key = it.key.clone().unwrap_or_default();
            println!("transition {key} ({:?}) → {}: {:?}", it.status, c.name, backend.preview_transition(&key, &c.name));
        }
    }
    let (known, ambiguous, me) = backend.people_summary(&p.viewer);
    let assignees: std::collections::HashSet<&String> = p.items.iter().flat_map(|i| &i.assignees).collect();
    println!("people: {known} known, {ambiguous} ambiguous, viewer known: {me}, {} distinct assignees", assignees.len());
    // milestones: each one with its paired version (or refused)
    let ms = p.milestones();
    let refused: Vec<String> = ms.iter().filter_map(|(m, _)| backend.versions_after("", &[], Some(m)).err()).collect();
    println!("milestones: {}, settable: {}, refused: {refused:?}", ms.len(), ms.len() - refused.len());
    if let Some(it) = p.items.iter().find(|i| i.versions.len() > 1) {
        let next = ms.iter().rev().find(|(m, _)| Some(m) != it.milestone.as_ref()).map(|(m, _)| m.as_str());
        println!("example: {:?} → {next:?} gives {:?}", it.versions, backend.versions_after("", &it.versions, next));
    }
    // rank values: loaded for every issue, and their string order is Jira's order
    let ranks: Vec<&str> = p.items.iter().filter_map(|i| i.rank.as_deref()).collect();
    println!("rank values: {} of {}, sorted: {}", ranks.len(), p.items.len(), ranks.windows(2).all(|w| w[0] <= w[1]));
    let t = std::time::Instant::now();
    let d = _rt_block(backend.poll(60, true)).unwrap().expect("Jira supports polling");
    println!(
        "poll: {} changed in the last hour, {} keys in scope, {} rank values, too many: {}, {:.2}s",
        d.changed.len(),
        d.keys.as_ref().map_or(0, Vec::len),
        d.ranks.as_ref().map_or(0, Vec::len),
        d.too_many,
        t.elapsed().as_secs_f32()
    );
    assert_eq!(d.keys.as_ref().map(Vec::len), Some(p.items.len()), "keys match the full load");
    let (mut a, _rt) = app(&["A"]);
    a.display = l.display;
    a.read_only = backend.read_only();
    a.project = Some(p);
    a.cursors.clear();
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(170, 45)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    for y in 0..45u16 {
        let line: String = (0..170u16).map(|x| buf[(x, y)].symbol().to_string()).collect();
        println!("{}", line.trim_end());
    }
}

fn _rt_block<T>(f: crate::backend::BoxFut<'_, T>) -> anyhow::Result<T> {
    tokio::runtime::Runtime::new().unwrap().block_on(f)
}

/// Read-only mode (Jira): no key may change anything, locally or remotely.
#[test]
fn read_only_refuses_every_edit_key() {
    let (mut a, _rt) = app(&["A", "B", "C"]);
    a.read_only = Some(crate::jira::READ_ONLY);
    focus(&mut a, "B");
    let before = layout(&a);
    let titles: Vec<String> = a.project.as_ref().unwrap().items.iter().map(|i| format!("{}{:?}{}", i.title, i.milestone, i.closed)).collect();
    let k = |c: KeyCode, m: KeyModifiers| KeyEvent::new(c, m);
    let none = KeyModifiers::NONE;
    let keys = [
        k(KeyCode::Char('J'), KeyModifiers::SHIFT),
        k(KeyCode::Char('K'), KeyModifiers::SHIFT),
        k(KeyCode::Char('j'), KeyModifiers::CONTROL),
        k(KeyCode::Char('k'), KeyModifiers::CONTROL),
        k(KeyCode::Down, KeyModifiers::SHIFT),
        k(KeyCode::Up, KeyModifiers::CONTROL),
        k(KeyCode::Char('d'), none),
        k(KeyCode::Char('D'), KeyModifiers::SHIFT),
        k(KeyCode::Char('x'), none),
        k(KeyCode::Char('m'), none),
        k(KeyCode::Char('M'), KeyModifiers::SHIFT),
        k(KeyCode::Char('<'), none),
        k(KeyCode::Char('t'), none),
        k(KeyCode::Char('s'), none),
        k(KeyCode::Char('z'), none),
        k(KeyCode::Char('T'), KeyModifiers::SHIFT),
        k(KeyCode::Char('u'), none),
        k(KeyCode::Char('r'), none),
        k(KeyCode::Char('c'), none),
        k(KeyCode::Char('e'), none),
        k(KeyCode::Char('E'), KeyModifiers::SHIFT),
        k(KeyCode::Char('n'), none),
        k(KeyCode::Char('a'), none),
        k(KeyCode::Char(','), none),
        k(KeyCode::Char(')'), KeyModifiers::SHIFT),
        k(KeyCode::Char('!'), KeyModifiers::SHIFT),
    ];
    for key in keys {
        a.on_key(key);
        assert!(a.popup.is_none(), "{key:?} opened a popup");
        assert!(a.input.is_none(), "{key:?} opened an input");
        assert!(a.editor_for.is_none(), "{key:?} opened the editor");
        assert!(!a.group_prefix, "{key:?} started a group move");
    }
    // with a selection, too
    a.on_key(k(KeyCode::Char(' '), none));
    a.on_key(k(KeyCode::Char('d'), none));
    a.on_key(k(KeyCode::Char('J'), KeyModifiers::SHIFT));
    // milestone panel: close / create
    a.focus = Focus::Milestones;
    a.on_key(k(KeyCode::Char('d'), none));
    a.on_key(k(KeyCode::Char('n'), none));
    assert!(a.popup.is_none() && a.input.is_none());
    a.focus = Focus::List;

    assert!(sent_ops().is_empty(), "nothing may be sent");
    assert_eq!(layout(&a), before, "order unchanged");
    let after: Vec<String> = a.project.as_ref().unwrap().items.iter().map(|i| format!("{}{:?}{}", i.title, i.milestone, i.closed)).collect();
    assert_eq!(after, titles, "issues unchanged");
    assert!(a.undo.is_empty());
    // navigation and local groups still work
    a.on_key(k(KeyCode::Char('j'), none));
    a.on_key(k(KeyCode::Char('-'), none));
    assert!(matches!(a.input.as_ref().map(|i| i.kind), Some(InputKind::Separator)));
    // the hard stop below the keys: a change that slips through is refused too
    assert_eq!(a.apply_group(vec![Change::Move { item: "A".into(), after: Some("C".into()) }], true), 0);
    a.send_op(RemoteOp::AddComment { content_id: "C_A".into(), body: "x".into() });
    assert!(sent_ops().is_empty());
}

/// Incremental refresh: changed issues are replaced in place and flash; the cursor
/// stays on its issue; an own change (same content) doesn't flash; new or vanished
/// issues and too many changes lead to a full reload; nothing merges while own
/// changes are in flight.
#[test]
fn remote_changes_merge_in_place_and_flash() {
    use crate::backend::Delta;
    let (mut a, _rt) = app(&["A", "B", "C", "D"]);
    a.focus = Focus::List;
    focus(&mut a, "C");
    let remote = |a: &App, id: &str, f: &dyn Fn(&mut Item)| {
        let mut it = a.project.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap().clone();
        it.updated_at = "later".into();
        f(&mut it);
        it
    };
    let polled = |a: &mut App, d: Delta| a.on_msg(Msg::Polled(Ok(Some(d)), Instant::now()));
    // someone renamed B, and closed A (it leaves the Open list)
    let b = remote(&a, "B", &|i| i.title = "B renamed".into());
    let closed = remote(&a, "A", &|i| i.closed = true);
    a.comments.insert("B".into(), CommentState::Loading);
    polled(&mut a, Delta { changed: vec![b, closed], ..Default::default() });
    assert_eq!(a.item(1).title, "B renamed", "replaced in place");
    assert_eq!(a.focused_id().as_deref(), Some("C"), "the cursor stays on its issue");
    assert!(a.remote_flash.contains_key("B") && a.remote_flash.contains_key("A"));
    assert!(!a.comments.contains_key("B"), "comments reload when looked at");
    assert!(!a.need_reload);
    // an own change came back (only `updated` differs): no flash
    a.remote_flash.clear();
    let d = remote(&a, "D", &|_| {});
    polled(&mut a, Delta { changed: vec![d], ..Default::default() });
    assert!(a.remote_flash.is_empty());
    // a new issue, a vanished one, or too many changes: full reload
    let mut new = remote(&a, "D", &|_| {});
    new.id = "E".into();
    polled(&mut a, Delta { changed: vec![new], ..Default::default() });
    assert!(std::mem::take(&mut a.need_reload));
    let keys = vec!["A".to_string(), "B".into(), "C".into()];
    polled(&mut a, Delta { keys: Some(keys), ..Default::default() });
    assert!(std::mem::take(&mut a.need_reload));
    let all = vec!["A".to_string(), "B".into(), "C".into(), "D".into()];
    polled(&mut a, Delta { keys: Some(all), ..Default::default() });
    assert!(!a.need_reload, "same issues: no reload");
    polled(&mut a, Delta { too_many: true, ..Default::default() });
    assert!(std::mem::take(&mut a.need_reload));
    // own changes in flight: nothing merges
    a.pending = 1;
    let c = remote(&a, "C", &|i| i.title = "C renamed".into());
    polled(&mut a, Delta { changed: vec![c], ..Default::default() });
    assert_eq!(a.item(2).title, "C");
    a.pending = 0;
    // a backend without incremental refresh: polling stops
    a.on_msg(Msg::Polled(Ok(None), Instant::now()));
    assert!(!a.poll_supported);
}

/// Offline (no connection) vs. an error answer, shown in the footer until the next
/// success.
#[test]
fn offline_and_sync_error_states() {
    let (mut a, _rt) = app(&["A"]);
    let footer = |a: &mut App| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 20)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..140u16).map(|x| buf[(x, 19)].symbol().to_string()).collect::<String>()
    };
    let net = "GET /rest/api/2/search: error sending request for url (https://jira.example.com/…): client error (Connect)";
    a.on_msg(Msg::Polled(Err(net.into()), Instant::now()));
    assert!(a.offline_since.is_some() && !a.sync_error);
    assert!(footer(&mut a).contains("⚠ offline · 0s"));
    // back: the next success clears it
    a.on_msg(Msg::Polled(Ok(Some(Default::default())), Instant::now()));
    assert!(a.offline_since.is_none());
    assert!(!footer(&mut a).contains("offline"));
    // an error answer is not "offline"
    a.on_msg(Msg::Loaded(Err("Jira HTTP 401 Unauthorized for /rest/api/2/myself: ".into())));
    assert!(a.offline_since.is_none() && a.sync_error);
    assert!(footer(&mut a).contains("⚠ sync error"));
    assert!(crate::app::is_offline_error("operation timed out"));
    assert!(!crate::app::is_offline_error("Jira HTTP 500 for /x"));
}

/// Moves: the refresh brings fresh rank values of all issues and the list is sorted
/// by them. Someone else's move flashes; an own move (already in place) doesn't.
/// Jira may change a neighbour's rank value silently (no `updated`): the sort uses
/// the fresh values, never the stale ones (that put an issue one place off before).
#[test]
fn remote_rank_changes_reposition() {
    use crate::backend::Delta;
    let (mut a, _rt) = app(&["A", "B", "C", "D"]);
    for (it, r) in a.project.as_mut().unwrap().items.iter_mut().zip(["0|a", "0|b", "0|c", "0|d"]) {
        it.rank = Some(r.into());
    }
    let changed = |a: &App, id: &str, rank: &str| {
        let mut it = a.project.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap().clone();
        it.updated_at = format!("later {rank}");
        it.rank = Some(rank.into());
        it
    };
    let ranks = |r: &[(&str, &str)]| Some(r.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>());
    let poll = |a: &mut App, d: Delta| a.on_msg(Msg::Polled(Ok(Some(d)), Instant::now()));
    // someone moved A between C and D
    let x = changed(&a, "A", "0|cm");
    poll(&mut a, Delta { changed: vec![x], ranks: ranks(&[("A", "0|cm"), ("B", "0|b"), ("C", "0|c"), ("D", "0|d")]), ..Default::default() });
    assert_eq!(layout(&a), "B C A D");
    assert!(a.remote_flash.contains_key("A"));
    // an own move, already in place locally: D after B. Jira gave D a value and moved
    // C's value, too (C's `updated` stays): local C still has the stale "0|c".
    a.remote_flash.clear();
    let i = a.project.as_ref().unwrap().items.iter().position(|i| i.id == "D").unwrap();
    let d = a.project.as_mut().unwrap().items.remove(i);
    a.project.as_mut().unwrap().items.insert(1, d);
    assert_eq!(layout(&a), "B D C A");
    let x = changed(&a, "D", "0|c");
    poll(&mut a, Delta { changed: vec![x], ranks: ranks(&[("A", "0|cm"), ("B", "0|b"), ("C", "0|ca"), ("D", "0|c")]), ..Default::default() });
    assert_eq!(layout(&a), "B D C A", "stale neighbour values don't move it");
    assert!(a.remote_flash.is_empty());
    // without rank values (nothing moved): the order stays
    let x = changed(&a, "B", "0|b");
    poll(&mut a, Delta { changed: vec![x], ..Default::default() });
    assert_eq!(layout(&a), "B D C A");
}

/// A full reload flashes the rows that differ from what was shown.
#[test]
fn full_reload_flashes_outside_changes() {
    let (mut a, _rt) = app(&["A", "B"]);
    let mut p = a.project.clone().unwrap();
    p.items[1].title = "B from outside".into();
    p.items[0].updated_at = "later".into(); // only `updated`: e.g. an own change
    a.on_msg(Msg::Loaded(Ok(p)));
    assert!(a.remote_flash.contains_key("B"));
    assert!(!a.remote_flash.contains_key("A"));
}

/// The worker stops at the first error: later ops are not sent until the flag is
/// cleared (by a reload).
#[test]
fn sync_worker_stops_at_the_first_error() {
    struct Fake(std::sync::Mutex<Vec<String>>);
    impl Backend for Fake {
        fn name(&self) -> String { "fake".into() }
        fn cache_key(&self) -> String { "fake".into() }
        fn load(&self) -> crate::backend::BoxFut<'_, Project> { Box::pin(async { Ok(Project::default()) }) }
        fn comments<'a>(&'a self, _: &'a str) -> crate::backend::BoxFut<'a, Vec<crate::model::Comment>> { Box::pin(async { Ok(vec![]) }) }
        fn create_issue<'a>(&'a self, _: &'a RemoteOp) -> crate::backend::BoxFut<'a, crate::backend::Created> { Box::pin(async { anyhow::bail!("no") }) }
        fn create_milestone<'a>(&'a self, _: &'a str, _: &'a str, _: Option<&'a str>) -> crate::backend::BoxFut<'a, crate::model::Milestone> { Box::pin(async { anyhow::bail!("no") }) }
        fn execute<'a>(&'a self, op: &'a RemoteOp) -> crate::backend::BoxFut<'a, ()> {
            Box::pin(async move {
                let RemoteOp::AddComment { body, .. } = op else { anyhow::bail!("unexpected") };
                self.0.lock().unwrap().push(body.clone());
                if body == "fail" { anyhow::bail!("boom") }
                if body == "panic" { panic!("bug in the backend") }
                Ok(())
            })
        }
    }
    let rt = tokio::runtime::Runtime::new().unwrap();
    let fake = Arc::new(Fake(Default::default()));
    let (op_tx, op_rx) = tokio::sync::mpsc::unbounded_channel();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let stopped = Arc::new(std::sync::atomic::AtomicBool::new(false));
    rt.spawn(sync_worker(fake.clone(), op_rx, tx, stopped.clone()));
    let send = |b: &str| op_tx.send(RemoteOp::AddComment { content_id: "C".into(), body: b.into() }).unwrap();
    let results = |n: usize, rx: &mut tokio::sync::mpsc::UnboundedReceiver<Msg>| -> Vec<Result<(), String>> {
        (0..n).map(|_| match rt.block_on(rx.recv()).unwrap() { Msg::OpDone(r) => r, _ => panic!() }).collect()
    };
    for b in ["one", "fail", "three", "four"] {
        send(b);
    }
    let r = results(4, &mut rx);
    assert!(r[0].is_ok() && r[1].as_ref().unwrap_err().contains("boom"));
    assert_eq!(r[2], Err(crate::backend::NOT_SENT.to_string()));
    assert_eq!(r[3], Err(crate::backend::NOT_SENT.to_string()));
    assert_eq!(*fake.0.lock().unwrap(), vec!["one", "fail"], "nothing after the error was sent");
    // after a reload the app clears the flag: the queue runs again
    stopped.store(false, std::sync::atomic::Ordering::SeqCst);
    send("five");
    assert!(results(1, &mut rx)[0].is_ok());
    assert_eq!(fake.0.lock().unwrap().last().unwrap(), "five");
    // a panic in the backend is an error of that op, the worker lives on
    send("panic");
    assert!(results(1, &mut rx)[0].as_ref().unwrap_err().contains("bug in the backend"));
    stopped.store(false, std::sync::atomic::Ordering::SeqCst);
    send("six");
    assert!(results(1, &mut rx)[0].is_ok());
}

fn sectioned(a: &mut App) {
    let p = a.project.as_mut().unwrap();
    p.columns = vec![
        Column { name: "Doing".into(), role: Role::Active },
        Column { name: "Todo".into(), role: Role::Active },
    ];
    for (id, st) in [("A", "Todo"), ("B", "Doing"), ("C", "Todo"), ("D", "Todo"), ("E", "Doing")] {
        p.items.iter_mut().find(|i| i.id == id).unwrap().status = Some(st.into());
    }
    a.cursors.clear();
}

/// Moves in status sections: neighbours come from the own section; the first issue
/// of a section goes before the next one ("before" for the top of the project);
/// a move across a section header (= a status change) is refused.
#[test]
fn moves_inside_status_sections() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E"]);
    sectioned(&mut a);
    a.focus = Focus::List;
    assert_eq!(layout(&a), "<Doing 2> B E <Todo 3> A C D");
    sent_ops();
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    // C up: first of Todo → directly before A, which is first in the project
    focus(&mut a, "C");
    a.on_key(k('K'));
    assert_eq!(layout(&a), "<Doing 2> B E <Todo 3> C A D");
    let ops = sent_ops();
    assert_eq!(ops.len(), 1);
    assert!(ops[0].contains("item_id: \"C\", after_id: None, before_id: Some(\"A\")"), "{ops:?}");
    // A down: after D, its neighbour in the same section (not E from Doing)
    focus(&mut a, "A");
    a.on_key(k('J'));
    assert_eq!(layout(&a), "<Doing 2> B E <Todo 3> C D A");
    let ops = sent_ops();
    assert!(ops[0].contains("item_id: \"A\", after_id: Some(\"D\")"), "{ops:?}");
    // C up again: across the "Todo" header into Doing → refused, nothing sent
    focus(&mut a, "C");
    a.on_key(k('K'));
    assert_eq!(layout(&a), "<Doing 2> B E <Todo 3> C D A");
    assert!(sent_ops().is_empty());
    assert!(a.message.as_ref().unwrap().0.contains("another status"));
}

/// A board (Jira): `d` moves into the first done column (board order), `x` into
/// the first closed one, `s` offers the columns; status writes obey the allowlist.
#[test]
fn board_status_moves_by_transition() {
    let (mut a, _rt) = app(&["A", "B", "C"]);
    let keys = ["PROJ-1", "PROJ-2", "PROJ-3"];
    let cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = PROJ".into(),
        fields: Default::default(),
        create: Default::default(),
        board: None,
        writes: crate::config::JiraWrites {
            enabled: true,
            issues: keys[..2].iter().map(|k| k.to_string()).collect(), // not PROJ-3
            fields: vec!["status".into()],
            per_minute: 100,
            ..Default::default()
        },
    };
    let backend = crate::jira::Jira::new(cfg, "t".into());
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    let p = a.project.as_mut().unwrap();
    p.status_field = None;
    // display order (sorted) differs from the board's
    p.columns = vec![
        Column { name: "Doing".into(), role: Role::Active },
        Column { name: "Review".into(), role: Role::Done },
        Column { name: "Shipped".into(), role: Role::Done },
        Column { name: "Gone".into(), role: Role::Closed },
    ];
    p.board_order = ["Doing", "Review", "Shipped", "Gone"].map(String::from).to_vec();
    for (it, key) in p.items.iter_mut().zip(keys) {
        it.content_id = Some(key.into());
        it.key = Some(key.into());
        it.status = Some("Doing".into());
    }
    a.cursors.clear();
    a.focus = Focus::List;
    assert_eq!(a.done_column().as_deref(), Some("Review"));
    sent_ops();
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    // d: into Review, one transition
    focus(&mut a, "A");
    a.on_key(k('d'));
    let ops = sent_ops();
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert!(ops[0].contains("Transition") && ops[0].contains("PROJ-1") && ops[0].contains("Review"), "{ops:?}");
    let st = |a: &App, id: &str| a.project.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap().status.clone();
    assert_eq!(st(&a, "A").as_deref(), Some("Review"));
    // the cursor follows it into the Review section
    assert_eq!(a.focused_id().as_deref(), Some("A"));
    // d again: already done, nothing sent
    focus(&mut a, "A");
    a.on_key(k('d'));
    assert!(sent_ops().is_empty());
    // undo moves it back (another transition)
    a.on_key(k('u'));
    assert_eq!(st(&a, "A").as_deref(), Some("Doing"));
    assert_eq!(a.focused_id().as_deref(), Some("A"), "undo follows it back");
    assert_eq!(sent_ops().len(), 1);
    // x: into the first closed column, one transition; undo moves it back
    assert_eq!(a.closed_column().as_deref(), Some("Gone"));
    a.on_key(k('x'));
    let ops = sent_ops();
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert!(ops[0].contains("Transition") && ops[0].contains("PROJ-1") && ops[0].contains("Gone"), "{ops:?}");
    assert_eq!(st(&a, "A").as_deref(), Some("Gone"));
    assert!(a.project.as_ref().unwrap().items.iter().find(|i| i.id == "A").unwrap().closed, "closed follows the role");
    // (closed issues are hidden by the Open filter: selected instead of focused)
    a.selected.insert("A".into());
    a.on_key(k('x'));
    assert!(sent_ops().is_empty(), "already closed");
    a.selected.clear();
    a.on_key(k('u'));
    assert_eq!(st(&a, "A").as_deref(), Some("Doing"));
    assert_eq!(sent_ops().len(), 1);
    // s: the board's columns
    focus(&mut a, "B");
    a.on_key(k('s'));
    let names: Vec<String> = a.popup.as_ref().expect("popup").options.iter().map(|o| o.name.clone()).collect();
    assert_eq!(names, ["Doing", "Review", "Shipped", "Gone"]);
    a.popup = None;
    // not allowlisted: refused before anything changes
    focus(&mut a, "C");
    a.on_key(k('d'));
    assert!(sent_ops().is_empty());
    assert_eq!(st(&a, "C").as_deref(), Some("Doing"));
    assert!(a.message.as_ref().unwrap().0.contains("PROJ-3"));
}

/// Project 2 (made up, other columns and board order): `d` / `x` follow the roles,
/// not names; four issues at once ask first; without `status` on the allowlist
/// `x` changes nothing; a board without a closed column refuses `x`.
#[test]
fn board_done_and_not_planned_follow_roles() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E"]);
    let keys = ["OPS-11", "OPS-12", "OPS-13", "OPS-14", "OPS-15"];
    let jira = |fields: &[&str]| {
        let cfg = crate::config::JiraConfig {
            url: "https://jira.example.com".into(),
            scope: "project = OPS".into(),
            fields: Default::default(),
            create: Default::default(),
            board: None,
            writes: crate::config::JiraWrites {
                enabled: true,
                issues: vec!["*".into()],
                fields: fields.iter().map(|f| f.to_string()).collect(),
                per_minute: 100,
                ..Default::default()
            },
        };
        crate::jira::Jira::new(cfg, "t".into())
    };
    let b = jira(&["status"]);
    a.read_only = b.read_only();
    a.backend = Arc::new(b);
    let p = a.project.as_mut().unwrap();
    p.status_field = None;
    p.columns = vec![
        Column { name: "Building".into(), role: Role::Active },
        Column { name: "Verify".into(), role: Role::Done },
        Column { name: "Queued".into(), role: Role::Muted },
        Column { name: "Archived".into(), role: Role::Closed },
        Column { name: crate::jira::OFF_BOARD.into(), role: Role::Closed },
    ];
    // the closed column comes before the done column on this board
    p.board_order = ["Queued", "Building", "Archived", "Verify", crate::jira::OFF_BOARD].map(String::from).to_vec();
    for (it, key) in p.items.iter_mut().zip(keys) {
        it.content_id = Some(key.into());
        it.key = Some(key.into());
        it.status = Some("Building".into());
    }
    a.cursors.clear();
    a.focus = Focus::List;
    assert_eq!(a.done_column().as_deref(), Some("Verify"), "done before closed");
    assert_eq!(a.closed_column().as_deref(), Some("Archived"), "never Off board");
    sent_ops();
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    let st = |a: &App, id: &str| a.project.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap().status.clone();
    // x on four selected issues: asks first, naming them; "y" sends one transition each
    for id in ["A", "B", "C", "D"] {
        a.selected.insert(id.into());
    }
    a.on_key(k('x'));
    let q = a.confirm.as_ref().expect("asks first").question.clone();
    assert!(q.contains("4 issues") && q.contains("OPS-11") && q.contains("OPS-14"), "{q}");
    assert!(sent_ops().is_empty());
    assert_eq!(st(&a, "A").as_deref(), Some("Building"), "nothing changes before the answer");
    a.on_key(k('y'));
    let ops = sent_ops();
    assert_eq!(ops.len(), 4, "{ops:?}");
    assert!(ops.iter().all(|o| o.contains("Transition") && o.contains("Archived")), "{ops:?}");
    // undo: four transitions back, asked again
    a.selected.clear();
    a.on_key(k('u'));
    if a.confirm.is_some() {
        a.on_key(k('y'));
    }
    assert_eq!(st(&a, "D").as_deref(), Some("Building"));
    assert_eq!(sent_ops().len(), 4);
    // d on a closed issue: already finished
    focus(&mut a, "E");
    a.on_key(k('x'));
    assert_eq!(sent_ops().len(), 1);
    // (closed issues are hidden by the Open filter: selected instead of focused)
    a.selected.insert("E".into());
    a.on_key(k('d'));
    assert!(sent_ops().is_empty(), "closed counts as done");
    a.selected.clear();
    // without status on the field allowlist: x changes nothing, sends nothing
    let b = jira(&["title"]);
    a.read_only = b.read_only();
    a.backend = Arc::new(b);
    focus(&mut a, "A");
    a.on_key(k('x'));
    assert!(sent_ops().is_empty());
    assert_eq!(st(&a, "A").as_deref(), Some("Building"));
    assert!(a.message.as_ref().unwrap().0.contains("status is not on the write allowlist"), "{:?}", a.message);
    // a board without a closed column (Off board doesn't count): x refuses
    let b = jira(&["status"]);
    a.read_only = b.read_only();
    a.backend = Arc::new(b);
    let p = a.project.as_mut().unwrap();
    p.columns.retain(|c| c.name != "Archived");
    p.board_order.retain(|c| c != "Archived");
    assert_eq!(a.closed_column(), None);
    focus(&mut a, "A");
    a.on_key(k('x'));
    assert!(sent_ops().is_empty());
    assert!(a.message.as_ref().unwrap().0.contains("no closed column"), "{:?}", a.message);
}

/// Jira with rank writes: J/K on allowlisted issues send Move ops; others are refused
/// before anything changes; more than CONFIRM_OVER issues ask first (naming them);
/// undo is a rank write, too.
#[test]
fn rank_writes_with_allowlist_and_confirmation() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E", "F"]);
    let keys = ["PROJ-1", "PROJ-2", "PROJ-3", "PROJ-4", "PROJ-5", "PROJ-6"];
    let cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = PROJ".into(),
        fields: Default::default(),
        create: Default::default(),
        board: None,
        writes: crate::config::JiraWrites {
            enabled: true,
            issues: keys[..5].iter().map(|k| k.to_string()).collect(), // not PROJ-6
            fields: vec!["rank".into()],
            per_minute: 100,
            ..Default::default()
        },
    };
    let backend = crate::jira::Jira::new(cfg, "t".into());
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    for (it, key) in a.project.as_mut().unwrap().items.iter_mut().zip(keys) {
        it.content_id = Some(key.into());
        it.key = Some(key.into());
    }
    a.focus = Focus::List;
    sent_ops();
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    // allowlisted: moves and sends
    focus(&mut a, "A");
    a.on_key(k('J'));
    assert_eq!(layout(&a), "B A C D E F");
    assert_eq!(sent_ops().len(), 1);
    // undo is allowed (and sent)
    a.on_key(k('u'));
    assert_eq!(layout(&a), "A B C D E F");
    assert_eq!(sent_ops().len(), 1);
    // not allowlisted: refused before anything changes
    focus(&mut a, "F");
    a.on_key(k('K'));
    assert_eq!(layout(&a), "A B C D E F");
    assert!(a.message.as_ref().unwrap().0.contains("PROJ-6"));
    assert!(sent_ops().is_empty());
    // four issues at once: a question that names them; "n" cancels
    for id in ["A", "B", "C", "D"] {
        a.selected.insert(id.into());
    }
    focus(&mut a, "E");
    a.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL)); // to the bottom
    let q = a.confirm.as_ref().expect("asks first").question.clone();
    assert!(q.contains("4 issues") && q.contains("PROJ-1") && q.contains("PROJ-4"), "{q}");
    a.on_key(k('n'));
    assert_eq!(layout(&a), "A B C D E F");
    assert!(sent_ops().is_empty());
    // ... "y" sends them
    a.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    a.on_key(k('y'));
    assert_ne!(layout(&a), "A B C D E F");
    assert_eq!(sent_ops().len(), 4);
    // other edits stay refused
    a.selected.clear();
    focus(&mut a, "A");
    a.on_key(k('d'));
    a.on_key(k('r'));
    assert!(a.input.is_none(), "title is not on the field allowlist");
    assert!(sent_ops().is_empty());
}

/// GitHub `d` / `x` / reopen, new issues and Mismatch go by the roles of the status
/// options, never by their names: two made-up projects, one with the defaults (last
/// option done), one with roles from config.
#[test]
fn github_status_by_role_not_name() {
    use std::collections::BTreeMap;
    let cases: [(&[&str], BTreeMap<String, Role>, &str, &str, &str); 2] = [
        // defaults: no closed option, so `x` uses the done one
        (&["Todo", "In Progress", "Done"], BTreeMap::new(), "Done", "Done", "Todo"),
        (
            &["Backlog", "Doing", "Shipped", "Dropped"],
            [("Backlog".to_string(), Role::Muted), ("Shipped".to_string(), Role::Done), ("Dropped".to_string(), Role::Closed)].into(),
            "Shipped",
            "Dropped",
            "Doing",
        ),
    ];
    for (options, configured, done, closed, start) in cases {
        let (mut a, _rt) = app(&["A", "B"]);
        let p = a.project.as_mut().unwrap();
        let names: Vec<String> = options.iter().map(|s| s.to_string()).collect();
        let (roles, unknown) = crate::model::status_roles(&names, &configured);
        assert!(unknown.is_empty());
        p.status_roles = roles;
        p.status_field = Some(SelectField {
            id: "F".into(),
            options: names.iter().map(|n| (format!("opt-{n}"), n.clone())).collect(),
            colors: Default::default(),
        });
        for it in p.items.iter_mut() {
            it.status = Some(start.into());
            it.content_id = Some(format!("I_{}", it.id));
        }
        assert_eq!(p.start_status(), Some(start));
        a.focus = Focus::List;
        let st = |a: &App| a.project.as_ref().unwrap().items[0].status.clone().unwrap_or_default();
        let k = |c: char| KeyEvent::from(KeyCode::Char(c));
        // selected, not focused: the Open filter hides A once it is closed
        a.selected.insert("A".into());
        a.on_key(k('d'));
        assert_eq!(st(&a), done, "{options:?}");
        assert!(a.project.as_ref().unwrap().items[0].closed);
        a.on_key(k('d')); // again: reopen
        assert_eq!(st(&a), start, "{options:?}");
        a.on_key(k('x'));
        assert_eq!(st(&a), closed, "{options:?}");
        // Mismatch: open in a finished status, closed in an unfinished one
        let p = a.project.as_mut().unwrap();
        assert!(!is_mismatch(p, &p.items[0]));
        p.items[0].closed = false;
        assert!(is_mismatch(p, &p.items[0]), "open but {closed}");
        p.items[1].closed = true;
        assert!(is_mismatch(p, &p.items[1]), "closed but {start}");
    }
    // a configured name that isn't an option: reported
    let (_, unknown) = crate::model::status_roles(&["Todo".into()], &[("Done".to_string(), Role::Done)].into());
    assert_eq!(unknown, vec!["Done".to_string()]);
}

/// Undo would overwrite a change someone else made since (a tracker without its own
/// check): refused, and the step dropped. Unchanged issues undo as before.
#[test]
fn undo_refused_after_an_outside_change() {
    let (mut a, _rt) = app(&["A", "B"]);
    let set = |a: &mut App, id: &str, to: &str| {
        a.apply_group(vec![Change::Milestone { item: id.into(), to: Some(to.into()) }], true);
    };
    let ms = |a: &App, id: &str| a.project.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap().milestone.clone();
    set(&mut a, "A", "v2");
    set(&mut a, "B", "v2");
    // a reload: someone moved B on to another milestone, A came back as we left it
    let mut p = a.project.clone().unwrap();
    p.items.iter_mut().find(|i| i.id == "B").unwrap().milestone = Some("v3".into());
    a.pending = 0; // both changes were sent
    a.on_msg(Msg::Loaded(Ok(p)));
    assert_eq!(ms(&a, "B").as_deref(), Some("v3"));
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    a.on_key(k('u'));
    assert_eq!(ms(&a, "B").as_deref(), Some("v3"), "the outside change stays");
    assert!(a.message.as_ref().unwrap().0.starts_with("Not undone"), "{:?}", a.message);
    // the next step (A) is untouched since: undone
    a.on_key(k('u'));
    assert_eq!(ms(&a, "A").as_deref(), Some("v1"));
}

/// A label the repository's list doesn't have can't be sent: the change is refused,
/// not shown locally and silently left out of the remote ops.
#[test]
fn unknown_label_is_refused_not_dropped() {
    let (mut a, _rt) = app(&["A"]);
    let p = a.project.as_mut().unwrap();
    p.repos[0].labels = vec![LabelDef { id: "L1".into(), name: "ui".into(), color: "fff".into() }];
    p.items[0].content_id = Some("I_A".into());
    let ok = apply_change(p, Change::Labels { item: "A".into(), to: vec!["ui".into()] }).unwrap().unwrap();
    assert!(matches!(&ok.1[..], [RemoteOp::AddLabels { label_ids, .. }] if label_ids == &["L1".to_string()]));
    let err = apply_change(p, Change::Labels { item: "A".into(), to: vec!["ui".into(), "beyond-page".into()] }).err().unwrap();
    assert!(err.contains("beyond-page") && err.contains("o/r"), "{err}");
    assert_eq!(p.items[0].labels.len(), 1, "nothing changed locally");
}

/// Each question is answered on its own: "y" to "many issues" doesn't skip the rate
/// limit. "No" to a question raised by undo keeps the undo.
#[test]
fn questions_one_at_a_time_and_undo_survives_no() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E"]);
    let keys = ["SHOP-1", "SHOP-2", "SHOP-3", "SHOP-4", "SHOP-5"];
    let cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = SHOP".into(),
        fields: Default::default(),
        create: Default::default(),
        board: None,
        writes: crate::config::JiraWrites {
            enabled: true,
            issues: vec!["*".into()],
            fields: vec!["rank".into()],
            per_minute: 1,
            ..Default::default()
        },
    };
    let backend = crate::jira::Jira::new(cfg, "t".into());
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    for (it, key) in a.project.as_mut().unwrap().items.iter_mut().zip(keys) {
        it.content_id = Some(key.into());
        it.key = Some(key.into());
    }
    a.focus = Focus::List;
    sent_ops();
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    let question = |a: &App| a.confirm.as_ref().map(|c| c.question.clone()).unwrap_or_default();
    // one write: the minute's limit is reached
    focus(&mut a, "A");
    a.on_key(k('J'));
    assert_eq!(sent_ops().len(), 1);
    // four issues: first "many issues", then, separately, the rate limit
    a.undo.clear();
    for id in ["A", "B", "C", "D"] {
        a.selected.insert(id.into());
    }
    focus(&mut a, "E");
    a.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    assert!(question(&a).contains("4 issues"), "{}", question(&a));
    a.on_key(k('y'));
    assert!(question(&a).contains("writes in the last minute"), "the rate limit still asks: {}", question(&a));
    assert!(sent_ops().is_empty());
    a.on_key(k('y'));
    assert_eq!(sent_ops().len(), 4);
    let moved = layout(&a);
    assert_eq!(a.undo.len(), 1);
    // undo asks; "no" keeps it on the stack and changes nothing
    a.selected.clear();
    a.on_key(k('u'));
    assert!(question(&a).contains("4 issues"), "{}", question(&a));
    a.on_key(k('n'));
    assert_eq!(layout(&a), moved);
    assert_eq!(a.undo.len(), 1, "the undo is still there");
    assert!(sent_ops().is_empty());
    // ... and works when answered
    a.on_key(k('u'));
    a.on_key(k('y'));
    if a.confirm.is_some() {
        a.on_key(k('y')); // the rate limit
    }
    assert_ne!(layout(&a), moved);
    assert!(a.undo.is_empty());
    assert_eq!(sent_ops().len(), 4);
    assert!(a.message.as_ref().unwrap().0.starts_with("Undone"), "{:?}", a.message);
}

/// Jira with milestone and label writes: the milestone replaces the release version
/// and its paired version (other versions stay), undo restores the exact list, and
/// issues off the allowlist are refused before anything changes.
#[test]
fn milestone_and_label_writes() {
    let (mut a, _rt) = app(&["A", "B", "C", "D"]);
    let keys = ["PROJ-1", "PROJ-2", "PROJ-3", "PROJ-4"];
    let mut fields = crate::config::JiraFields::default();
    fields.milestone_pattern = Some(r"^\d{4}\.REL\d{2}\.\d+$".into());
    fields.companion = Some(crate::config::Companion { pattern: r"^\d{2}(\d{2})\.REL(\d{2})\.\d+$".into(), set: "R$1.$2".into() });
    let cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = PROJ".into(),
        fields,
        create: Default::default(),
        board: None,
        writes: crate::config::JiraWrites {
            enabled: true,
            issues: keys[..3].iter().map(|k| k.to_string()).collect(), // not PROJ-4
            fields: vec!["milestone".into(), "labels".into()],
            per_minute: 100,
            ..Default::default()
        },
    };
    let backend = crate::jira::Jira::new(cfg, "t".into()).with_versions(&["2026.REL07.1", "2026.REL08.1", "R26.07", "R26.08", "Legacy"]);
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    let p = a.project.as_mut().unwrap();
    p.repos[0].milestones = ["2026.REL07.1", "2026.REL08.1"]
        .iter()
        .map(|t| crate::model::Milestone { id: t.to_string(), title: t.to_string(), open: true, number: 0 })
        .collect();
    p.repos[0].labels = vec![crate::model::LabelDef { id: "Design".into(), name: "Design".into(), color: String::new() }];
    for (it, key) in p.items.iter_mut().zip(keys) {
        it.content_id = Some(key.into());
        it.key = Some(key.into());
        it.milestone = Some("2026.REL07.1".into());
        it.versions = vec!["2026.REL07.1".into(), "R26.07".into(), "Legacy".into()];
    }
    a.focus = Focus::List;
    sent_ops();
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    let versions = |a: &App, id: &str| {
        let it = a.project.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap();
        (it.milestone.clone().unwrap_or_default(), it.versions.join(" "))
    };
    // next milestone: release and paired version replaced, "Legacy" stays
    focus(&mut a, "A");
    a.on_key(k('M'));
    assert_eq!(versions(&a, "A"), ("2026.REL08.1".into(), "Legacy 2026.REL08.1 R26.08".into()));
    let ops = sent_ops();
    assert_eq!(ops.len(), 1);
    assert!(ops[0].contains("SetVersions") && ops[0].contains(r#"add: ["2026.REL08.1", "R26.08"]"#), "{ops:?}");
    assert!(ops[0].contains(r#"remove: ["2026.REL07.1", "R26.07"]"#), "{ops:?}");
    // undo: the exact list again
    a.on_key(k('u'));
    assert_eq!(versions(&a, "A"), ("2026.REL07.1".into(), "2026.REL07.1 R26.07 Legacy".into()));
    assert_eq!(sent_ops().len(), 1);
    // labels
    assert!(a.apply_group(vec![Change::Labels { item: "B".into(), to: vec!["Design".into()] }], true) > 0);
    let ops = sent_ops();
    assert!(ops.len() == 1 && ops[0].contains("AddLabels"), "{ops:?}");
    // not allowlisted: refused before anything changes
    focus(&mut a, "D");
    for c in ['M', 'm', 't'] {
        a.on_key(k(c));
        assert!(a.popup.is_none());
        assert!(a.message.as_ref().unwrap().0.contains("PROJ-4"));
    }
    assert_eq!(versions(&a, "D"), ("2026.REL07.1".into(), "2026.REL07.1 R26.07 Legacy".into()));
    // title is not on the field allowlist
    focus(&mut a, "A");
    a.on_key(k('r'));
    assert!(a.input.is_none());
    assert!(sent_ops().is_empty());
}

/// Jira labels through the popup: t, Space, Enter sends one AddLabels; the dry-run
/// answer is shown and a reload follows.
#[test]
fn label_popup_on_jira() {
    let (mut a, _rt) = app(&["A", "B"]);
    let mut cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = PROJ".into(),
        fields: Default::default(),
        create: Default::default(),
        board: None,
        writes: Default::default(),
    };
    cfg.writes = crate::config::JiraWrites { enabled: true, issues: vec!["*".into()], fields: vec!["labels".into()], per_minute: 100, ..Default::default() };
    let backend = crate::jira::Jira::new(cfg, "t".into());
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    let p = a.project.as_mut().unwrap();
    p.repos[0].name = "PROJ".into();
    p.repos[0].labels = ["Design", "WP3"].iter().map(|n| crate::model::LabelDef { id: n.to_string(), name: n.to_string(), color: "x".into() }).collect();
    for (it, key) in p.items.iter_mut().zip(["PROJ-1", "PROJ-2"]) {
        it.content_id = Some(key.into());
        it.key = Some(key.into());
        it.repo = Some("PROJ".into());
    }
    a.focus = Focus::List;
    focus(&mut a, "A");
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
    for c in [KeyCode::Char('t'), KeyCode::Char(' '), KeyCode::Enter] {
        a.on_key(KeyEvent::from(c));
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    }
    let ops = sent_ops();
    assert!(ops.len() == 1 && ops[0].contains(r#"AddLabels { content_id: "PROJ-1", label_ids: ["Design"] }"#), "{ops:?}");
    a.on_msg(Msg::OpDone(Err("Dry run: would set labels of PROJ-1 to Design (not sent)".into())));
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    assert!(a.message.as_ref().unwrap().0.contains("Dry run"));
}

/// A selected row under the cursor is brighter than a selected row and than the
/// cursor row alone.
#[test]
fn selected_cursor_row_is_brightest() {
    let (mut a, _rt) = app(&["A", "B", "C"]);
    a.selected.extend(["A".to_string(), "B".to_string()]);
    a.focus = Focus::List;
    let bg_of = |a: &mut App, title: &str| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        // the list row (the detail panel on the right shows the title, too)
        let y = (0..30u16).find(|&y| (0..70u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().contains(title)).unwrap();
        match buf[(60, y)].bg {
            ratatui::style::Color::Rgb(r, g, b) => r as u32 + g as u32 + b as u32,
            c => panic!("{c:?}"),
        }
    };
    for (it, t) in a.project.as_mut().unwrap().items.iter_mut().zip(["Alpha row", "Beta row", "Gamma row"]) {
        it.title = t.into();
    }
    let titles: Vec<String> = a.project.as_ref().unwrap().items.iter().map(|i| i.title.clone()).collect();
    focus(&mut a, "A");
    let sel_cursor = bg_of(&mut a, &titles[0]);
    let sel = bg_of(&mut a, &titles[1]);
    focus(&mut a, "C");
    let cursor = bg_of(&mut a, &titles[2]);
    assert!(sel_cursor > sel && sel_cursor > cursor, "{sel_cursor} {sel} {cursor}");
}

/// `O` lists the focused issue's attachments and linked images; without any it
/// says so. (Enter would start the system opener, so the test stops before it.)
#[test]
fn attachments_popup() {
    let (mut a, _rt) = app(&["A", "B"]);
    let p = a.project.as_mut().unwrap();
    p.items[0].body = "Steps\n![dialog](https://example.com/u/1/dialog.png)\nlog: https://example.com/u/2/run.log".into();
    p.items[0].attachments = vec![Attachment { name: "trace.zip".into(), url: "https://tracker.example.com/att/3/trace.zip".into(), size: Some(5 << 20), image: false }];
    a.focus = Focus::List;
    focus(&mut a, "B");
    a.on_key(KeyEvent::from(KeyCode::Char('O')));
    assert!(a.popup.is_none());
    assert!(a.message.as_ref().unwrap().0.contains("No attachments"), "{:?}", a.message);
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('O')));
    let pp = a.popup.as_ref().unwrap();
    assert_eq!(pp.kind, PopupKind::Attachments);
    let names: Vec<&str> = pp.options.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["▤ trace.zip  5.0 MB", "▣ dialog", "▤ run.log"]);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 40)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let screen: String = (0..40u16).map(|y| (0..120u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect();
    assert!(screen.contains("Attachments") && screen.contains("trace.zip"), "{screen}");
    for c in "run".chars() {
        a.on_key(KeyEvent::from(KeyCode::Char(c)));
    }
    let pp = a.popup.as_ref().unwrap();
    assert_eq!(pp.options[pp.visible()[0]].value.as_deref(), Some("https://example.com/u/2/run.log"));
    a.on_key(KeyEvent::from(KeyCode::Esc));
    assert!(a.popup.is_none());
}

/// A shortened label list with many labels on the issue: every row fits, the
/// "show all" line included.
#[test]
fn label_popup_fits_its_rows() {
    let (mut a, _rt) = app(&["A", "B"]);
    let names: Vec<String> = (0..40).map(|k| format!("L{k:02}")).collect();
    let p = a.project.as_mut().unwrap();
    p.repos[0].labels = names.iter().map(|n| crate::model::LabelDef { id: n.clone(), name: n.clone(), color: String::new() }).collect();
    let lab = |n: &String| Label { name: n.clone(), color: String::new() };
    p.items[0].labels = names[30..36].iter().map(lab).collect(); // 6 on the issue
    p.items[1].labels = names[..15].iter().map(lab).collect(); // the 15 most used
    a.focus = Focus::List;
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('t')));
    assert_eq!(a.popup.as_ref().unwrap().visible().len(), 22);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 50)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let screen: String = (0..50u16).map(|y| (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect();
    assert!(screen.contains("show all 40…") && screen.contains("L00"), "{screen}");
}

/// Removing and adding labels in one go: the message lists both, sorted by name
/// (the "−" sign is several bytes; slicing after it used to crash).
#[test]
fn label_popup_add_and_remove() {
    let (mut a, _rt) = app(&["A"]);
    let p = a.project.as_mut().unwrap();
    p.repos[0].labels = ["X", "Y", "Z"].iter().map(|n| crate::model::LabelDef { id: n.to_string(), name: n.to_string(), color: String::new() }).collect();
    p.items[0].labels = vec![Label { name: "Y".into(), color: String::new() }];
    a.focus = Focus::List;
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('t')));
    for name in ["Y", "Z"] {
        let pp = a.popup.as_mut().unwrap();
        pp.cursor = pp.visible().iter().position(|&i| pp.options[i].name == name).unwrap();
        a.on_key(KeyEvent::from(KeyCode::Char(' ')));
    }
    a.on_key(KeyEvent::from(KeyCode::Enter));
    assert!(a.message.as_ref().unwrap().0.ends_with("−Y +Z"), "{:?}", a.message);
}

/// Removing the last label leaves the issue without labels.
#[test]
fn label_popup_remove_the_last_label() {
    let (mut a, _rt) = app(&["A"]);
    let p = a.project.as_mut().unwrap();
    p.repos[0].labels = ["X", "Y"].iter().map(|n| crate::model::LabelDef { id: n.to_string(), name: n.to_string(), color: String::new() }).collect();
    p.items[0].labels = vec![Label { name: "Y".into(), color: String::new() }];
    a.focus = Focus::List;
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('t')));
    let pp = a.popup.as_mut().unwrap();
    pp.cursor = pp.visible().iter().position(|&i| pp.options[i].name == "Y").unwrap();
    a.on_key(KeyEvent::from(KeyCode::Char(' ')));
    a.on_key(KeyEvent::from(KeyCode::Enter));
    assert!(a.popup.is_none());
    assert!(a.project.as_ref().unwrap().items[0].labels.is_empty(), "{:?}", a.message);
}

/// Labels some selected issues have are partly checked; untouched they stay as they
/// are; Space cycles all → none → partly.
#[test]
fn label_popup_partly_checked() {
    let names = |a: &App, id: &str| {
        let it = a.project.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap();
        it.labels.iter().map(|l| l.name.clone()).collect::<Vec<_>>().join(" ")
    };
    let lab = |n: &str| Label { name: n.into(), color: String::new() };
    // presses of Space on "Y" → labels of A and B afterwards
    for (presses, a_after, b_after) in [(0, "X Y", "X"), (1, "X Y", "X Y"), (2, "X", "X"), (3, "X Y", "X")] {
        let (mut a, _rt) = app(&["A", "B"]);
        let p = a.project.as_mut().unwrap();
        p.repos[0].labels = ["X", "Y"].iter().map(|n| crate::model::LabelDef { id: n.to_string(), name: n.to_string(), color: String::new() }).collect();
        p.items[0].labels = vec![lab("X"), lab("Y")];
        p.items[1].labels = vec![lab("X")];
        a.selected.extend(["A".to_string(), "B".to_string()]);
        a.focus = Focus::List;
        a.on_key(KeyEvent::from(KeyCode::Char('t')));
        let pp = a.popup.as_mut().unwrap();
        let y = pp.options.iter().position(|o| o.name == "Y").unwrap();
        assert!(pp.mixed.contains(&y) && !pp.options[y].checked);
        pp.cursor = pp.visible().iter().position(|&i| i == y).unwrap();
        for _ in 0..presses {
            a.on_key(KeyEvent::from(KeyCode::Char(' ')));
        }
        a.on_key(KeyEvent::from(KeyCode::Enter));
        assert_eq!((names(&a, "A"), names(&a, "B")), (a_after.to_string(), b_after.to_string()), "{presses} presses");
        if presses == 2 {
            // removed and added together: the message names both (a crash before)
            assert!(a.message.as_ref().unwrap().0.contains("−Y"), "{:?}", a.message);
        }
    }
}

/// The issue under the cursor fills its values' marks, selected or not; values only
/// other selected issues have are outlined.
#[test]
fn focused_issue_marked_besides_the_selection() {
    let (mut a, _rt) = app(&["A", "B"]);
    let p = a.project.as_mut().unwrap();
    p.issue_types = ["Bug", "Task"].iter().map(|t| crate::model::IssueTypeDef { id: t.to_string(), name: t.to_string(), color: "GRAY".into() }).collect();
    p.items[0].issue_type = Some("Task".into());
    p.items[1].issue_type = Some("Bug".into());
    a.selected.insert("A".into());
    a.focus = Focus::List;
    focus(&mut a, "B");
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 60)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let line = |word: &str| {
        (0..60u16)
            .map(|y| (0..40u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
            .find(|l| l.trim_start().trim_start_matches(['•', '◦']).starts_with(word))
            .unwrap_or_default()
    };
    assert!(line("Task").contains('◦'), "only the selected A: {}", line("Task"));
    assert!(line("Bug").contains('•'), "the cursor issue: {}", line("Bug"));
    // the cursor on a selected issue: its values filled, the others' outlined
    a.selected.insert("B".into());
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let line = |word: &str| {
        (0..60u16)
            .map(|y| (0..40u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
            .find(|l| l.trim_start().trim_start_matches(['•', '◦']).starts_with(word))
            .unwrap_or_default()
    };
    assert!(line("Bug").contains('•') && line("Task").contains('◦'));
}

/// Jira with assignee writes: A assigns to me (again: unassigns), a offers me first
/// and the people of the project, undo restores; others are refused.
#[test]
fn assign_on_jira() {
    let (mut a, _rt) = app(&["A", "B"]);
    let cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = PROJ".into(),
        fields: Default::default(),
        create: Default::default(),
        board: None,
        writes: crate::config::JiraWrites {
            enabled: true,
            issues: vec!["PROJ-1".into()],
            fields: vec!["assignee".into()],
            per_minute: 100,
            ..Default::default()
        },
    };
    let backend = crate::jira::Jira::new(cfg, "t".into());
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    let p = a.project.as_mut().unwrap();
    p.viewer = "Doe, Jane".into();
    for (it, key) in p.items.iter_mut().zip(["PROJ-1", "PROJ-2"]) {
        it.content_id = Some(key.into());
        it.key = Some(key.into());
    }
    p.items[1].assignees = vec!["Roe, Rick".into()];
    a.focus = Focus::List;
    sent_ops();
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    let who = |a: &App| a.project.as_ref().unwrap().items[0].assignees.join(",");
    focus(&mut a, "A");
    a.on_key(k('A'));
    assert_eq!(who(&a), "Doe, Jane");
    let ops = sent_ops();
    assert!(ops.len() == 1 && ops[0].contains(r#"SetAssignee { content_id: "PROJ-1", to: Some("Doe, Jane") }"#), "{ops:?}");
    a.on_key(k('A'));
    assert_eq!(who(&a), "", "mine already: unassigned");
    a.on_key(k('u'));
    assert_eq!(who(&a), "Doe, Jane", "undo");
    assert_eq!(sent_ops().len(), 2);
    // the popup: nobody, me first, then the others
    a.on_key(k('a'));
    let pp = a.popup.as_ref().unwrap();
    let names: Vec<&str> = pp.options.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["(nobody)", "Doe, Jane (me)", "Roe, Rick"]);
    let checked: Vec<bool> = pp.options.iter().map(|o| o.checked).collect();
    assert_eq!(checked, [false, true, false], "the current assignee is marked");
    let sc = {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..40u16).map(|y| (0..160u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect::<String>()
    };
    assert!(sc.lines().any(|l| l.contains("● JD") && l.contains("Doe, Jane (me)")), "{sc}");
    assert!(sc.lines().any(|l| l.contains("○ RR") && l.contains("Roe, Rick")), "{sc}");
    let pp = a.popup.as_ref().unwrap();
    let rick = pp.visible().iter().position(|&i| pp.options[i].name == "Roe, Rick").unwrap();
    a.popup.as_mut().unwrap().cursor = rick;
    a.on_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(who(&a), "Roe, Rick");
    assert_eq!(sent_ops().len(), 1);
    // not allowlisted
    focus(&mut a, "B");
    a.on_key(k('A'));
    assert!(a.message.as_ref().unwrap().0.contains("PROJ-2"));
    a.on_key(k('a'));
    assert!(a.popup.is_none());
    assert!(sent_ops().is_empty());
}

/// Jira with create writes: n opens the box only with `create` allowed; up to three
/// issues at once, more are refused and the text stays.
#[test]
fn create_on_jira() {
    let jira = |fields: &[&str]| {
        let cfg = crate::config::JiraConfig {
            url: "https://jira.example.com".into(),
            scope: "project = PROJ".into(),
            fields: Default::default(),
            create: Default::default(),
            board: None,
            writes: crate::config::JiraWrites {
                enabled: true,
                issues: vec!["PROJ-1".into()],
                fields: fields.iter().map(|f| f.to_string()).collect(),
                per_minute: 100,
                ..Default::default()
            },
        };
        crate::jira::Jira::new(cfg, "t".into())
    };
    let (mut a, _rt) = app(&["A", "B"]);
    let b = jira(&["title"]);
    a.read_only = b.read_only();
    a.backend = Arc::new(b);
    a.focus = Focus::List;
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    assert!(a.input.is_none());
    assert!(a.message.as_ref().unwrap().0.contains("create"), "{:?}", a.message);
    a.backend = Arc::new(jira(&["create"]));
    sent_ops();
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    assert!(a.input.is_some(), "{:?}", a.message);
    a.on_paste("- one\n- two\n- three\n- four");
    a.submit_input();
    assert!(a.input.is_some(), "four at once: refused, the text stays");
    assert!(a.message.as_ref().unwrap().0.contains("at most 3"), "{:?}", a.message);
    assert!(sent_ops().is_empty());
    a.input = None;
    // created in A's section (Doing): the placeholder shows there, the op asks for it
    let p = a.project.as_mut().unwrap();
    p.status_field = None;
    p.items[0].status = Some("Doing".into());
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste("A new one");
    a.submit_input();
    let ops = sent_ops();
    assert!(ops.len() == 1 && ops[0].contains("CreateIssue") && ops[0].contains("A new one"), "{ops:?}");
    assert!(ops[0].contains(r#"section: Some("Doing")"#), "{ops:?}");
    let temp = a.project.as_ref().unwrap().items.iter().find(|i| i.id.starts_with("tmp:")).unwrap().clone();
    assert_eq!(temp.status.as_deref(), Some("Doing"));
    // Jira's answer: the issue in its starting status, elsewhere
    let real = Item { id: "PROJ-9".into(), content_id: Some("PROJ-9".into()), key: Some("PROJ-9".into()), title: "A new one".into(), status: Some("Ideas".into()), ..Default::default() };
    a.on_msg(Msg::Created(
        temp.id.clone(),
        Ok(crate::backend::Created { item_id: "PROJ-9".into(), content_id: "PROJ-9".into(), number: 9, url: "u".into(), key: Some("PROJ-9".into()), item: Some(real) }),
    ));
    let it = a.project.as_ref().unwrap().items.iter().find(|i| i.id == "PROJ-9").unwrap();
    assert_eq!(it.status.as_deref(), Some("Ideas"));
    let msg = &a.message.as_ref().unwrap().0;
    assert!(msg.contains("Created PROJ-9 in Ideas") && msg.contains("\"status\""), "{msg}");
}

/// Jira with comment writes: c on an allowlisted issue opens the box and sends the
/// comment; on others it is refused before the box opens.
#[test]
fn comment_writes_on_jira() {
    let (mut a, _rt) = app(&["A", "B"]);
    let cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = PROJ".into(),
        fields: Default::default(),
        create: Default::default(),
        board: None,
        writes: crate::config::JiraWrites {
            enabled: true,
            issues: vec!["PROJ-1".into()],
            fields: vec!["comments".into()],
            per_minute: 100,
            ..Default::default()
        },
    };
    let backend = crate::jira::Jira::new(cfg, "t".into());
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    for (it, key) in a.project.as_mut().unwrap().items.iter_mut().zip(["PROJ-1", "PROJ-2"]) {
        it.content_id = Some(key.into());
        it.key = Some(key.into());
    }
    a.focus = Focus::List;
    // the footer: whole hints only, left of the write mode (never under it)
    let mut wide = String::new();
    for width in [240u16, 80, 120] {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(width, 20)).unwrap();
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer().clone();
        let footer: String = (0..width).map(|x| buf[(x, 19)].symbol().to_string()).collect();
        let footer = footer.trim_end();
        assert!(footer.ends_with("writes · dry run"), "{footer}");
        let hints = footer.trim_end_matches("writes · dry run").trim_end();
        // narrower: the first hints of the wide footer, cut between two of them
        if wide.is_empty() {
            wide = hints.to_string();
        } else {
            assert!(wide == hints || (wide.starts_with(hints) && wide[hints.len()..].starts_with("  ")), "{width}: {hints:?} vs {wide:?}");
        }
        assert!(!footer.contains("title, rank"), "{footer}");
    }
    sent_ops();
    focus(&mut a, "B");
    a.on_key(KeyEvent::from(KeyCode::Char('c')));
    assert!(a.input.is_none());
    assert!(a.message.as_ref().unwrap().0.contains("PROJ-2"));
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('c')));
    assert!(a.input.is_some(), "{:?}", a.message);
    a.on_paste("**Done**, see PR");
    a.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    let ops = sent_ops();
    assert!(ops.len() == 1 && ops[0].contains("AddComment") && ops[0].contains("**Done**, see PR"), "{ops:?}");
}

/// Compact detail panel: a long description is shortened so the last comments stay
/// visible; of more than three comments only the last three show. Focusing the panel
/// shows everything.
#[test]
fn detail_keeps_the_latest_comments_visible() {
    let (mut a, _rt) = app(&["A"]);
    a.project.as_mut().unwrap().items[0].body = (1..=80).map(|n| format!("Description line {n}")).collect::<Vec<_>>().join("\n\n");
    let cs: Vec<Comment> = (1..=6).map(|n| Comment { author: format!("user{n}"), body: format!("Comment number {n}"), created_at: "2026-01-01".into() }).collect();
    a.comments.insert("A".into(), CommentState::Loaded(cs));
    a.focus = Focus::List;
    let screen = |a: &mut App| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(160, 40)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..40u16).map(|y| (0..160u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect::<String>()
    };
    let s = screen(&mut a);
    assert!(s.contains("Comment number 6") && s.contains("Comment number 4"), "{s}");
    assert!(!s.contains("Comment number 3"), "{s}");
    assert!(s.contains("3 earlier comments") && s.contains("more lines"), "{s}");
    assert!(s.contains("Description line 1 "), "the description starts as usual");
    // focused: everything, from the top
    a.focus = Focus::Detail;
    let s = screen(&mut a);
    assert!(!s.contains("earlier comments") && !s.contains("more lines"), "{s}");
}

/// Many labels: the popup shows the most used ones (sorted by name) and those of the
/// issue, then "show all N…"; typing searches all; the extra row is never a label.
#[test]
fn label_popup_shortened() {
    let (mut a, _rt) = app(&["A", "B", "C"]);
    let names: Vec<String> = (0..30).map(|k| format!("L{k:02}")).collect();
    let p = a.project.as_mut().unwrap();
    p.repos[0].labels = names.iter().map(|n| crate::model::LabelDef { id: n.clone(), name: n.clone(), color: String::new() }).collect();
    let lab = |n: &str| Label { name: n.into(), color: String::new() };
    // L20..L29 on B and C (used twice), L00..L09 on C (once), L15 on A (the target)
    p.items[0].labels = vec![lab("L15")];
    p.items[1].labels = names[20..].iter().map(|n| lab(n)).collect();
    p.items[2].labels = names[20..].iter().chain(&names[..10]).map(|n| lab(n)).collect();
    a.focus = Focus::List;
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('t')));
    let shown = |a: &App| {
        let pp = a.popup.as_ref().unwrap();
        pp.visible().iter().map(|&i| pp.options[i].name.clone()).collect::<Vec<_>>()
    };
    let v = shown(&a);
    assert_eq!(v.len(), 15 + 1 + 1, "{v:?}"); // top 15, the target's label, "show all"
    assert!(v.contains(&"L15".to_string()) && v.contains(&"L29".to_string()) && !v.contains(&"L12".to_string()));
    assert_eq!(v.last().unwrap(), "show all 30…");
    // the popup is high enough for every row, "show all" included
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 50)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let screen: String = (0..50u16).map(|y| (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect();
    assert!(screen.contains("show all 30…"), "{screen}");
    let mut sorted = v[..16].to_vec();
    sorted.sort();
    assert_eq!(sorted, v[..16].to_vec(), "sorted by name");
    // typing searches all labels (never the "show all" row)
    a.on_key(KeyEvent::from(KeyCode::Char('1')));
    assert!(shown(&a).contains(&"L12".to_string()));
    assert!(!shown(&a).iter().any(|n| n.starts_with("show all")));
    a.on_key(KeyEvent::from(KeyCode::Backspace));
    // Enter on "show all": everything, cursor on the first label that was hidden
    let pp = a.popup.as_mut().unwrap();
    pp.cursor = pp.visible().len() - 1;
    a.on_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(shown(&a).len(), 30);
    let pp = a.popup.as_ref().unwrap();
    assert_eq!(pp.options[pp.visible()[pp.cursor]].name, "L05");
    // toggling and applying works on labels only
    a.on_key(KeyEvent::from(KeyCode::Char(' ')));
    a.on_key(KeyEvent::from(KeyCode::Enter));
    let it = &a.project.as_ref().unwrap().items[0];
    assert_eq!(it.labels.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(), ["L15", "L05"]);
}

/// A long title in the rename box is shown whole (the box grows), not just its end.
#[test]
fn rename_box_shows_a_long_title_whole() {
    let (mut a, _rt) = app(&["A"]);
    let long = "Browser back or leaving a configuration while it loads lets it keep loading in the background, duplicates configurations, and leaves sessions open";
    a.project.as_mut().unwrap().items[0].title = long.into();
    a.focus = Focus::List;
    a.on_key(KeyEvent::from(KeyCode::Char('r')));
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let screen: String = (0..30u16).map(|y| (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>().join("\n");
    assert!(screen.contains(" Browser back or"), "the start is visible");
    assert!(screen.contains("sessions open"), "the end is visible");
}

/// Jira with title writes enabled: `r` works on allowlisted issues only, every other
/// edit stays refused, the description can't change, and the rate limit asks.
#[test]
fn titles_only_writes() {
    let (mut a, _rt) = app(&["A", "B", "C"]);
    let cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = PROJ".into(),
        fields: Default::default(),
        create: Default::default(),
        board: None,
        writes: crate::config::JiraWrites {
            enabled: true,
            issues: vec!["PROJ-1".into(), "PROJ-2".into()],
            fields: vec!["title".into()],
            per_minute: 1,
            ..Default::default()
        },
    };
    let backend = crate::jira::Jira::new(cfg, "t".into());
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    for (it, key) in a.project.as_mut().unwrap().items.iter_mut().zip(["PROJ-1", "PROJ-2", "PROJ-3"]) {
        it.content_id = Some(key.into());
    }
    sent_ops();
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    let rename = |a: &mut App, id: &str, to: &str| {
        focus(a, id);
        a.on_key(k('r'));
        if a.input.is_none() {
            return false;
        }
        a.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL)); // clear
        for c in to.chars() {
            a.on_key(k(c));
        }
        a.on_key(KeyEvent::from(KeyCode::Enter));
        true
    };
    let title = |a: &App, id: &str| a.project.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap().title.clone();
    // not on the allowlist: no input box, nothing changes
    assert!(!rename(&mut a, "C", "New"));
    assert!(a.message.as_ref().unwrap().0.contains("allowlist"));
    // allowlisted: renamed locally, one UpdateText op
    assert!(rename(&mut a, "A", "First"));
    assert_eq!(title(&a, "A"), "First");
    let ops = sent_ops();
    assert_eq!(ops.len(), 1);
    assert!(ops[0].starts_with("UpdateText") && ops[0].contains("PROJ-1"), "{ops:?}");
    // the rate limit (1 per minute) asks; any other key cancels
    assert!(rename(&mut a, "B", "Second"));
    assert!(a.confirm.is_some());
    a.on_key(k('n'));
    assert_eq!(title(&a, "B"), "B");
    assert!(sent_ops().is_empty());
    // ... "y" sends it
    assert!(rename(&mut a, "B", "Second"));
    a.on_key(k('y'));
    assert_eq!(title(&a, "B"), "Second");
    assert_eq!(sent_ops().len(), 1);
    // the description of an allowlisted issue can't change
    assert_eq!(a.apply_group(vec![Change::Text { item: "A".into(), title: "First".into(), body: "new body".into() }], true), 0);
    // every other edit key is still refused
    focus(&mut a, "A");
    for c in ['d', 'x', 'm', 't', 's', 'e', 'E', 'c', 'n', 'J'] {
        a.on_key(k(c));
        a.popup = None;
        a.input = None;
    }
    assert!(sent_ops().is_empty());
    assert_eq!(layout(&a), "A B C");
}

/// Jira with description writes: `e` only on allowlisted issues; the title stays
/// refused; a description with markup lazyissue can't show asks first and shows
/// what else would change; cancelling keeps the edited text in the editor.
#[test]
fn description_writes() {
    let (mut a, _rt) = app(&["A", "B", "C"]);
    let cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = PROJ".into(),
        fields: Default::default(),
        create: Default::default(),
        board: None,
        writes: crate::config::JiraWrites {
            enabled: true,
            issues: vec!["PROJ-1".into(), "PROJ-2".into()],
            fields: vec!["description".into()],
            per_minute: 10,
            ..Default::default()
        },
    };
    let backend = crate::jira::Jira::new(cfg, "t".into());
    let wikis = ["h2. Goal\n* one", "Intro\n{color:red}careful{color}", "Other"];
    for ((it, key), w) in a.project.as_mut().unwrap().items.iter_mut().zip(["PROJ-1", "PROJ-2", "PROJ-3"]).zip(wikis) {
        it.content_id = Some(key.into());
        it.key = Some(key.into());
        it.body_source = Some(w.into());
        it.body = crate::wiki::to_markdown(w);
    }
    // as loaded (in Jira the item id is the issue key)
    let loaded: Vec<Item> = a.project.as_ref().unwrap().items.iter().map(|it| Item { id: it.content_id.clone().unwrap(), ..it.clone() }).collect();
    backend.merged(&loaded);
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    sent_ops();
    let k = |c: char| KeyEvent::from(KeyCode::Char(c));
    let save = KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL);
    let body = |a: &App, id: &str| a.project.as_ref().unwrap().items.iter().find(|i| i.id == id).unwrap().body.clone();
    // not on the allowlist: no editor
    focus(&mut a, "C");
    a.on_key(k('e'));
    assert!(a.input.is_none());
    assert!(a.message.as_ref().unwrap().0.contains("allowlist"));
    // the title isn't allowed
    focus(&mut a, "A");
    a.on_key(k('r'));
    assert!(a.input.is_none());
    // allowlisted, nothing lossy: saved at once, one UpdateText with the markdown
    a.on_key(k('e'));
    assert!(a.input.is_some());
    a.on_key(k('X'));
    a.on_key(save);
    assert!(a.confirm.is_none());
    assert_eq!(body(&a, "A"), "X## Goal\n- one");
    let ops = sent_ops();
    assert_eq!(ops.len(), 1);
    assert!(ops[0].starts_with("UpdateText") && ops[0].contains("PROJ-1") && ops[0].contains("X## Goal"), "{ops:?}");
    // a title change through the same change is refused
    assert_eq!(a.apply_group(vec![Change::Text { item: "A".into(), title: "New".into(), body: body(&a, "A") }], true), 0);
    // lossy: asks first and shows the lines lazyissue can't keep
    focus(&mut a, "B");
    a.on_key(k('e'));
    assert!(a.message.as_ref().unwrap().0.contains("can't show"), "warned when opening: {:?}", a.message);
    a.on_key(k('Y'));
    a.on_key(save);
    let q = a.confirm.as_ref().expect("asks first").question.clone();
    assert!(q.starts_with("PROJ-2: saving also changes"), "{q}");
    assert!(q.contains("\n- {color:red}careful{color}\n+ careful"), "{q}");
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let screen: String = (0..30u16).map(|y| (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n").collect();
    assert!(screen.contains("- {color:red}careful{color}") && screen.contains("What saving would change"), "{screen}");
    // any other key: not sent, the edited text is back in the editor
    a.on_key(k('n'));
    assert!(sent_ops().is_empty());
    assert_eq!(body(&a, "B"), "Intro\ncareful");
    assert_eq!(a.input.as_ref().map(|ip| ip.input.text()).as_deref(), Some("YIntro\ncareful"));
    // save again, y: sent
    a.on_key(save);
    a.on_key(k('y'));
    assert_eq!(body(&a, "B"), "YIntro\ncareful");
    assert_eq!(sent_ops().len(), 1);
    // undo sends the old text back (after a real write the backend restores the
    // exact wiki markup; see jira::tests::description_undo_restores_exact_wiki)
    a.focus = Focus::List;
    a.on_key(k('u'));
    // nothing was really sent here (no network), so Jira still has the lossy text: asks again
    assert!(a.confirm.is_some());
    a.on_key(k('y'));
    assert_eq!(body(&a, "B"), "Intro\ncareful");
    let ops = sent_ops();
    assert!(ops.len() == 1 && ops[0].contains("Intro\\ncareful"), "{ops:?}");
}

/// Read-only: a separator line can still be moved (it is local), its group can't.
#[test]
fn read_only_moves_separator_lines_locally() {
    let (mut a, _rt) = app(&["A", "B", "C", "D"]);
    sep(&mut a, 1, Some("C"), "later");
    a.read_only = Some(crate::jira::READ_ONLY);
    let issues_before: Vec<String> = a.project.as_ref().unwrap().items.iter().map(|i| i.id.clone()).collect();
    assert_eq!(layout(&a), "A B [later] C D");
    a.list_cursor = a.rows().iter().position(|r| matches!(r, RowRef::Sep(1))).unwrap();
    a.on_key(KeyEvent::new(KeyCode::Char('K'), KeyModifiers::SHIFT));
    assert_eq!(layout(&a), "A [later] B C D");
    a.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    assert_eq!(layout(&a), "A B [later] C D");
    // Ctrl+J on the separator would move the whole group: refused
    a.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::CONTROL));
    assert_eq!(layout(&a), "A B [later] C D");
    let issues_after: Vec<String> = a.project.as_ref().unwrap().items.iter().map(|i| i.id.clone()).collect();
    assert_eq!(issues_after, issues_before);
    assert!(sent_ops().is_empty());
}

/// More than MILESTONES_SHOWN milestones: the panel ends in "show N more…", which
/// opens the rest when reached; leaving the panel closes it again, unless a hidden
/// milestone is the filter.
#[test]
fn long_milestone_list_is_shortened() {
    let (mut a, _rt) = app(&["A"]);
    let ms: Vec<crate::model::Milestone> = (1..=7)
        .map(|k| crate::model::Milestone { id: format!("M{k}"), title: format!("v{k}"), open: true, number: k })
        .collect();
    a.project.as_mut().unwrap().repos[0].milestones = ms;
    let labels = |a: &App| a.entries(Focus::Milestones).iter().map(|e| e.label.clone()).collect::<Vec<_>>();
    assert_eq!(labels(&a), vec!["All", "No milestone", "v7", "v6", "v5", "v4", "show 3 more…"]);
    a.on_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    for _ in 0..6 {
        a.on_key(KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE));
    }
    // reaching "show 3 more…" opened the list; the cursor is on v3
    assert_eq!(labels(&a).len(), 9);
    assert_eq!(a.filter_of(Focus::Milestones), Filt::Is("v3".into()));
    // leaving the panel keeps it open, because v3 is hidden otherwise
    a.on_key(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE));
    assert_eq!(labels(&a).len(), 9);
    // back up to v5 and leave: shortened again
    a.on_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    a.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
    a.on_key(KeyEvent::new(KeyCode::Char('k'), KeyModifiers::NONE));
    a.on_key(KeyEvent::new(KeyCode::Char('0'), KeyModifiers::NONE));
    assert_eq!(labels(&a).last().map(String::as_str), Some("show 3 more…"));
    assert_eq!(a.filter_of(Focus::Milestones), Filt::Is("v5".into()));
}

/// Board columns + Status "All": the list is split into sections in column order,
/// rank order inside; separators stay with their issue; muted sections start folded;
/// Space / Enter fold and unfold; a search opens every section.
#[test]
fn status_sections_fold_and_keep_rank_order() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E"]);
    {
        let p = a.project.as_mut().unwrap();
        p.jira = true;
        p.columns = vec![
            Column { name: "Doing".into(), role: Role::Active },
            Column { name: "Todo".into(), role: Role::Active },
            Column { name: "Parked".into(), role: Role::Muted },
        ];
        for (id, st) in [("A", "Todo"), ("B", "Doing"), ("C", "Todo"), ("D", "Parked"), ("E", "Doing")] {
            p.items.iter_mut().find(|i| i.id == id).unwrap().status = Some(st.into());
        }
    }
    sep(&mut a, 1, Some("C"), "later");
    a.cursors.clear();
    assert!(a.sections_active(&a.active_filters()));
    assert_eq!(layout(&a), "<Doing 2> B E <Todo 2> A [later] C <Parked 1>");
    // unfold "Parked" with Space, fold "Doing" with Enter
    a.list_cursor = a.rows().iter().position(|r| matches!(r, RowRef::Section(2, _))).unwrap();
    a.on_key(KeyEvent::new(KeyCode::Char(' '), KeyModifiers::NONE));
    assert_eq!(layout(&a), "<Doing 2> B E <Todo 2> A [later] C <Parked 1> D");
    a.list_cursor = 0;
    a.on_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(layout(&a), "<Doing 2> <Todo 2> A [later] C <Parked 1> D");
    assert!(a.selected.is_empty(), "space on a header doesn't select");
    // the status panel shows which sections are open: bold
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let bold_of = |label: &str| {
        (0..30u16).find_map(|y| {
            let line: String = (0..24u16).map(|x| buf[(x, y)].symbol().to_string()).collect();
            let x = line.find(&format!(" {label} "))?;
            let col = line[..x + 1].chars().count() as u16;
            Some(buf[(col, y)].modifier.contains(ratatui::style::Modifier::BOLD))
        })
    };
    assert_eq!(bold_of("Doing"), Some(false), "folded");
    assert_eq!(bold_of("Parked"), Some(true), "open");
    // a search opens every section
    a.search = "E".into();
    assert!(layout(&a).starts_with("<Doing 1> E"));
    a.search.clear();
    // the folding is remembered
    a.save_state();
    let st = crate::cache::load_state(&a.cache_key).unwrap();
    assert_eq!(st.folded, Some(vec!["Doing".to_string()]));
    // a single status: no sections
    let idx = a.entries(Focus::Status).iter().position(|e| e.label == "Todo").unwrap();
    a.cursors.insert(Focus::Status, idx);
    assert_eq!(layout(&a), "A [later] C");
}

/// The search row: "Search" when idle, no count until something is typed, then the
/// number of all matching issues.
#[test]
fn search_row_counts_only_with_a_term() {
    let (mut a, _rt) = app(&["Apple", "Banana", "Cherry"]);
    let screen = |a: &mut App| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 20)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..20u16).map(|y| (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>().join("\n")
    };
    assert!(screen(&mut a).contains("Search"));
    a.on_key(KeyEvent::from(KeyCode::Char('/')));
    let s = screen(&mut a);
    assert!(!s.contains("match"), "no count before typing");
    a.on_key(KeyEvent::from(KeyCode::Char('a')));
    assert!(screen(&mut a).contains("2 matches"));
}

/// Labels: most frequent first; beyond LABELS_SHOWN only the focused issue's labels
/// and the active filter, then "show N more…". The filter is kept by name while the
/// list reorders.
#[test]
fn labels_by_count_shortened_and_stable() {
    let names: Vec<String> = (0..12).map(|i| format!("I{i}")).collect();
    let ids: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut a, _rt) = app(&ids);
    {
        let p = a.project.as_mut().unwrap();
        // label Lk is on k+1 issues (L0 on 1 … L10 on 11), "rare" only on the last issue
        let mut defs = vec![];
        for k in 0..11 {
            defs.push(crate::model::LabelDef { id: format!("l{k}"), name: format!("L{k}"), color: "888888".into() });
            for it in p.items.iter_mut().take(k + 1) {
                it.labels.push(Label { name: format!("L{k}"), color: "888888".into() });
            }
        }
        defs.push(crate::model::LabelDef { id: "r".into(), name: "rare".into(), color: "888888".into() });
        p.items[11].labels.push(Label { name: "rare".into(), color: "888888".into() });
        p.repos[0].labels = defs;
    }
    let shown = |a: &App| a.entries(Focus::Labels).iter().map(|e| e.label.clone()).collect::<Vec<_>>().join(",");
    a.focus = Focus::List;
    a.list_cursor = 0; // I0 has every L label but not "rare"
    assert_eq!(shown(&a), "All,No labels,L10,L9,L8,L7,L6,L5,L4,L3,L2,L1,L0,show 1 more…");
    a.list_cursor = 11; // I11: only "rare" → pinned, the rest shortened
    assert_eq!(shown(&a), "All,No labels,L10,L9,L8,L7,L6,L5,L4,L3,rare,show 3 more…");
    // pick L3 in the panel, then focus another issue: the filter stays L3
    a.focus = Focus::Labels;
    let l3 = a.entries(Focus::Labels).iter().position(|e| e.label == "L3").unwrap();
    a.set_cursor(Focus::Labels, l3);
    assert_eq!(a.filter_of(Focus::Labels), Filt::Is("L3".into()));
    a.focus = Focus::List;
    a.list_cursor = 2;
    assert_eq!(a.filter_of(Focus::Labels), Filt::Is("L3".into()));
    assert_eq!(a.entries(Focus::Labels)[a.cursor(Focus::Labels)].label, "L3");
    // moving onto "show N more…" opens the full list
    a.set_cursor(Focus::Labels, 0);
    a.focus = Focus::Labels;
    let more = a.entries(Focus::Labels).iter().position(|e| e.more).unwrap();
    a.set_cursor(Focus::Labels, more);
    assert!(!a.entries(Focus::Labels).iter().any(|e| e.more));
    assert_eq!(a.entries(Focus::Labels).len(), 2 + 12);
    assert_eq!(a.filter_of(Focus::Labels), Filt::Any, "opening keeps the filter");
    // the whole list is alphabetical (case ignored, numbers by value), after All / No labels
    assert_eq!(shown(&a), "All,No labels,L0,L1,L2,L3,L4,L5,L6,L7,L8,L9,L10,rare");
}

/// Labels no issue uses (a new repository's defaults) are named as unused in the
/// "show …" line, not counted as more of the same.
#[test]
fn unused_labels_named_in_the_more_line() {
    let (mut a, _rt) = app(&["A"]);
    let def = |n: &str| crate::model::LabelDef { id: n.into(), name: n.into(), color: "888888".into() };
    {
        let p = a.project.as_mut().unwrap();
        p.repos[0].labels = vec![def("Design"), def("bug"), def("wontfix")];
        p.items[0].labels.push(Label { name: "Design".into(), color: "888888".into() });
    }
    a.focus = Focus::List;
    let shown = |a: &App| a.entries(Focus::Labels).iter().map(|e| e.label.clone()).collect::<Vec<_>>().join(",");
    // the focused issue's labels are always shown; move off it
    a.project.as_mut().unwrap().items[0].labels.clear();
    assert_eq!(shown(&a), "All,No labels,show 3 unused…");
    a.project.as_mut().unwrap().items[0].labels.push(Label { name: "Design".into(), color: "888888".into() });
    assert_eq!(shown(&a), "All,No labels,Design,show 2 unused…");
}

/// On a group header the detail panel has nothing to show: a cat washes itself.
#[test]
fn idle_cat_on_a_group_header() {
    let (mut a, _rt) = app(&["A", "B"]);
    sep(&mut a, 1, Some("A"), "Group");
    a.focus = Focus::List;
    let screen = |a: &mut App| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..30u16).map(|y| (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>()).collect::<Vec<_>>().join("\n")
    };
    a.list_cursor = a.rows().iter().position(|r| matches!(r, RowRef::Sep(_))).unwrap();
    assert!(screen(&mut a).contains("*lick*"));
    focus(&mut a, "A");
    assert!(!screen(&mut a).contains("*lick*"));
}

/// The sidebar header: the project title starts under the name, whatever the icon's
/// width (the cat emoji takes two columns).
#[test]
fn header_title_under_the_name() {
    let (mut a, _rt) = app(&["A"]);
    a.project.as_mut().unwrap().title = "Roadmap".into();
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 20)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    // columns, counted by cells (a wide icon fills two)
    let col = |y: u16, word: &str| -> Option<u16> {
        let first = word.chars().next().unwrap().to_string();
        (0..120u16).find(|&x| {
            buf[(x, y)].symbol() == first
                && word.chars().enumerate().all(|(k, c)| x + (k as u16) < 120 && buf[(x + k as u16, y)].symbol() == c.to_string())
        })
    };
    let y = (0..20u16).find(|&y| col(y, "lazyissue").is_some()).expect("name");
    assert_eq!(col(y + 1, "Roadmap"), col(y, "lazyissue"));
}

/// The viewer's own initials are bold in the assignee column.
#[test]
fn own_assignee_is_bold() {
    let (mut a, _rt) = app(&["A", "B"]);
    {
        let p = a.project.as_mut().unwrap();
        p.viewer = "Doe, Jane".into();
        p.items[0].assignees = vec!["Doe, Jane".into()];
        p.items[1].assignees = vec!["Roe, Rick".into()];
    }
    a.display.list.columns = Some(vec![crate::config::ListColumn::Title, crate::config::ListColumn::Assignee]);
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 20)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let bold_at = |text: &str| {
        (0..20u16).find_map(|y| {
            let line: Vec<String> = (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect();
            let s: String = line.concat();
            let byte = s.find(&format!(" {text}│"))?;
            let x = s[..byte + 1].chars().count() as u16;
            Some(buf[(x, y)].modifier.contains(ratatui::style::Modifier::BOLD))
        })
    };
    assert_eq!(bold_at("JD"), Some(true));
    assert_eq!(bold_at("RR"), Some(false));
}

/// The mouse wheel scrolls a sidebar panel without changing its filter; moving the
/// cursor brings the view back to it.
#[test]
fn wheel_scrolls_a_panel_without_changing_the_filter() {
    let names: Vec<String> = (0..30).map(|i| format!("I{i}")).collect();
    let ids: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut a, _rt) = app(&ids);
    {
        let p = a.project.as_mut().unwrap();
        p.repos[0].labels = (0..30)
            .map(|k| crate::model::LabelDef { id: format!("l{k}"), name: format!("L{k:02}"), color: "888888".into() })
            .collect();
        for (k, it) in p.items.iter_mut().enumerate() {
            it.labels.push(Label { name: format!("L{k:02}"), color: "888888".into() });
        }
    }
    a.focus = Focus::Labels;
    a.labels_more = true; // all 30 labels: more than the panel shows
    let draw = |a: &mut App| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
    };
    draw(&mut a);
    let (_, section, list, _) = *a.hits.sidebar.iter().find(|h| h.0 == Focus::Labels).unwrap();
    assert!((list.height as usize) < a.entries(Focus::Labels).len());
    let wheel = |a: &mut App, kind| {
        a.on_mouse(MouseEvent { kind, column: section.x + 2, row: list.y + 1, modifiers: KeyModifiers::NONE })
    };
    for _ in 0..3 {
        wheel(&mut a, MouseEventKind::ScrollDown);
        draw(&mut a);
    }
    assert_eq!(a.filter_of(Focus::Labels), Filt::Any, "the filter stays");
    assert_eq!(a.sidebar_offsets[&Focus::Labels], 9);
    // a key moves the cursor and the view follows it again
    a.on_key(KeyEvent::from(KeyCode::Char('j')));
    draw(&mut a);
    assert_eq!(a.filter_of(Focus::Labels), Filt::Missing);
    assert!(a.sidebar_offsets[&Focus::Labels] <= a.cursor(Focus::Labels), "the cursor is in view");
}

/// The wheel over the issue list scrolls the view; the focused issue stays. A key
/// moves the cursor and the view follows it again.
#[test]
fn wheel_scrolls_the_list_without_moving_the_focus() {
    let names: Vec<String> = (0..60).map(|i| format!("I{i}")).collect();
    let ids: Vec<&str> = names.iter().map(String::as_str).collect();
    let (mut a, _rt) = app(&ids);
    a.focus = Focus::List;
    a.list_cursor = 0;
    let draw = |a: &mut App| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 25)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
    };
    draw(&mut a);
    let t = a.hits.table;
    for _ in 0..4 {
        a.on_mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: t.x + 5, row: t.y + 2, modifiers: KeyModifiers::NONE });
        a.tick();
        draw(&mut a);
    }
    assert_eq!(a.focused_id().as_deref(), Some("I0"), "the focus stays");
    assert_eq!(a.list_offset, 12);
    a.on_mouse(MouseEvent { kind: MouseEventKind::ScrollUp, column: t.x + 5, row: t.y + 2, modifiers: KeyModifiers::NONE });
    draw(&mut a);
    assert_eq!(a.list_offset, 9);
    // a key moves the cursor; the view follows it again
    a.on_key(KeyEvent::from(KeyCode::Char('j')));
    draw(&mut a);
    assert_eq!(a.focused_id().as_deref(), Some("I1"));
    assert!(a.list_offset <= 1);
}

/// The focused row stands out: a bar at the left, the title in bold.
#[test]
fn focused_row_is_emphasized() {
    let (mut a, _rt) = app(&["Apple", "Banana"]);
    a.focus = Focus::List;
    focus(&mut a, "Banana");
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 20)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let t = a.hits.table;
    let row_of = |name: &str| (t.y..t.y + t.height).find(|&y| (t.x..t.x + t.width).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>().contains(name)).unwrap();
    let title_bold = |name: &str| {
        let y = row_of(name);
        let line: String = (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect();
        let x = line[..line.find(name).unwrap()].chars().count() as u16;
        (buf[(t.x, y)].symbol().to_string(), buf[(x, y)].modifier.contains(ratatui::style::Modifier::BOLD))
    };
    assert_eq!(title_bold("Banana"), ("▍".to_string(), true));
    assert_eq!(title_bold("Apple"), (" ".to_string(), false));
}

/// Milestones are listed latest first; M still steps to the next (later) one.
#[test]
fn milestones_latest_first_and_step_forward() {
    let (mut a, _rt) = app(&["A", "B"]);
    let labels: Vec<String> = a.entries(Focus::Milestones).iter().map(|e| e.label.clone()).collect();
    assert_eq!(labels, vec!["All", "No milestone", "v2", "v1"]);
    a.project.as_mut().unwrap().items[0].milestone = Some("v1".into());
    focus(&mut a, "A");
    a.on_key(KeyEvent::new(KeyCode::Char('M'), KeyModifiers::SHIFT));
    assert_eq!(a.project.as_ref().unwrap().items[0].milestone.as_deref(), Some("v2"));
}

/// Jira: the status panel lists the board columns (with roles), and there is
/// no "Mismatch" entry.
#[test]
fn board_columns_make_the_status_panel() {
    let (mut a, _rt) = app(&["A", "B"]);
    {
        let p = a.project.as_mut().unwrap();
        p.jira = true;
        p.columns = vec![
            Column { name: "Ideas".into(), role: Role::Muted },
            Column { name: "Doing".into(), role: Role::Active },
            Column { name: "Shipped".into(), role: Role::Closed },
        ];
        p.items[0].status = Some("Doing".into());
        p.items[1].status = Some("Shipped".into());
    }
    let st: Vec<(String, bool)> = a.entries(Focus::Status).iter().map(|e| (e.label.clone(), e.dim)).collect();
    assert_eq!(
        st,
        vec![("All".into(), false), ("Ideas".into(), false), ("Doing".into(), false), ("Shipped".into(), true)]
    );
    let state: Vec<String> = a.entries(Focus::State).iter().map(|e| e.label.clone()).collect();
    assert_eq!(state, vec!["Open", "Closed", "All"]);
}

/// App on a Jira backend whose write allowlist has these fields (all issues).
fn jira_links_app(fields: &[&str]) -> (App, tokio::runtime::Runtime) {
    let (mut a, rt) = app(&["A", "B", "C", "D", "E"]);
    let mut cfg = crate::config::JiraConfig {
        url: "https://jira.example.com".into(),
        scope: "project = OPS".into(),
        fields: Default::default(),
        create: Default::default(),
        board: None,
        writes: Default::default(),
    };
    cfg.writes = crate::config::JiraWrites {
        enabled: true,
        issues: vec!["*".into()],
        fields: fields.iter().map(|f| f.to_string()).collect(),
        per_minute: 100,
        ..Default::default()
    };
    let backend = crate::jira::Jira::new(cfg, "t".into());
    a.read_only = backend.read_only();
    a.backend = Arc::new(backend);
    let p = a.project.as_mut().unwrap();
    p.jira = true;
    p.link_types = vec![
        LinkType { name: "Blocks".into(), inward: "is blocked by".into(), outward: "blocks".into() },
        LinkType { name: "Relates".into(), inward: "relates to".into(), outward: "relates to".into() },
    ];
    for (n, it) in p.items.iter_mut().enumerate() {
        let key = format!("OPS-{}", n + 1);
        it.content_id = Some(key.clone());
        it.key = Some(key);
        it.number = Some(n as u64 + 1);
        it.title = format!("Task {}", ["alpha", "beta", "gamma", "delta", "epsilon"][n]);
    }
    a.focus = Focus::List;
    (a, rt)
}

/// L on Jira: pick the issue (searched like the # completion), then the type and
/// direction from Jira's own types; one AddLink, no undo entry.
#[test]
fn links_on_jira() {
    let (mut a, _rt) = jira_links_app(&["links"]);
    let press = |a: &mut App, c: KeyCode| a.on_key(KeyEvent::from(c));
    focus(&mut a, "A");
    press(&mut a, KeyCode::Char('L'));
    assert_eq!(a.popup.as_ref().unwrap().kind, PopupKind::LinkTarget);
    assert_eq!(a.popup.as_ref().unwrap().options.len(), 4, "not the issue itself");
    for c in "gam".chars() {
        press(&mut a, KeyCode::Char(c));
    }
    let pp = a.popup.as_ref().unwrap();
    assert_eq!(pp.options[pp.visible()[0]].name, "OPS-3  Task gamma");
    press(&mut a, KeyCode::Enter);
    let pp = a.popup.as_ref().unwrap();
    assert_eq!(pp.kind, PopupKind::LinkType);
    let names: Vec<&str> = pp.options.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(names, ["blocks OPS-3", "is blocked by OPS-3", "relates to OPS-3"]);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    let ops = sent_ops();
    assert_eq!(ops.len(), 1, "{ops:?}");
    assert!(ops[0].contains(r#"AddLink { content_id: "OPS-1", other: "OPS-3", link_type: "Blocks", outward: false }"#), "{ops:?}");
    assert!(a.message.as_ref().unwrap().0.contains("can't be undone"));
    assert!(a.undo.is_empty(), "a link is never undone");
}

/// Linking many issues asks first and names them; without "links" on the field
/// list nothing opens; on GitHub, L explains the alternative.
#[test]
fn links_ask_for_many_and_are_refused_otherwise() {
    let (mut a, _rt) = jira_links_app(&["links"]);
    a.selected.extend(["A", "B", "C", "D"].map(String::from));
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('L')));
    a.popup.as_mut().unwrap().filter = "OPS-5".into();
    a.on_key(KeyEvent::from(KeyCode::Enter));
    a.on_key(KeyEvent::from(KeyCode::Enter)); // "blocks OPS-5"
    assert!(sent_ops().is_empty());
    let q = &a.confirm.as_ref().expect("asks first").question;
    assert!(q.contains("5 issues") && q.contains("OPS-5"), "{q}");
    a.on_key(KeyEvent::from(KeyCode::Char('y')));
    assert_eq!(sent_ops().len(), 4);

    let (mut a, _rt) = jira_links_app(&["comments"]);
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('L')));
    assert!(a.popup.is_none());
    assert!(a.message.as_ref().unwrap().0.contains("links is not on the write allowlist"));

    let (mut a, _rt) = app(&["A", "B"]);
    a.focus = Focus::List;
    focus(&mut a, "A");
    a.on_key(KeyEvent::from(KeyCode::Char('L')));
    assert!(a.popup.is_none());
    assert!(a.message.as_ref().unwrap().0.contains("Jira feature"));
}

/// Remote operations queued so far (drains the queue).
fn sent_ops() -> Vec<String> {
    OPS.with(|o| {
        let mut v = vec![];
        if let Some(rx) = o.borrow_mut().as_mut() {
            while let Ok(op) = rx.try_recv() {
                v.push(format!("{op:?}"));
            }
        }
        v
    })
}

#[test]
fn done_in_milestone_sets_milestone_and_closes() {
    let (mut a, _rt) = ms_app();
    focus(&mut a, "A");
    a.open_popup(PopupKind::MilestoneDone);
    let pp = a.popup.as_mut().unwrap();
    println!("options: {:?} cursor={}", pp.options.iter().map(|o| (&o.name, &o.value)).collect::<Vec<_>>(), pp.cursor);
    pp.cursor = pp.visible().iter().position(|&i| pp.options[i].name == "v2").unwrap();
    a.popup_key(KeyEvent::from(KeyCode::Enter));
    let it = a.project.as_ref().unwrap().items.iter().find(|i| i.id == "A").unwrap();
    println!("msg={:?} milestone={:?} closed={} ops={:#?}", a.message, it.milestone, it.closed, sent_ops());
    assert_eq!(it.milestone.as_deref(), Some("v2"));
    assert!(it.closed);
}

/// Replays D → v4.3 on #663 with a copy of the real project (GP_REAL=path). No network.
#[test]
fn real_done_in_milestone_663() {
    let Ok(path) = std::env::var("GP_REAL") else { return };
    let (mut a, _rt) = app(&["A"]);
    a.project = Some(serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap());
    a.cursors.clear();
    let k = a.rows().iter().position(|&r| matches!(r, RowRef::Item(i) if a.item(i).number == Some(663))).unwrap();
    a.list_cursor = k;
    a.open_popup(PopupKind::MilestoneDone);
    let pp = a.popup.as_mut().unwrap();
    println!("options: {:?}", pp.options.iter().map(|o| &o.name).collect::<Vec<_>>());
    pp.cursor = pp.visible().iter().position(|&i| pp.options[i].name == "v4.3").unwrap();
    a.popup_key(KeyEvent::from(KeyCode::Enter));
    let it = a.project.as_ref().unwrap().items.iter().find(|i| i.number == Some(663)).unwrap();
    println!("msg={:?}\nmilestone={:?} closed={} status={:?}\nops={:#?}", a.message.as_ref().map(|m| &m.0), it.milestone, it.closed, it.status, sent_ops());
}

#[test]
fn real_sidebar_preview() {
    let Ok(path) = std::env::var("GP_REAL") else { return };
    let (mut a, _rt) = app(&["A"]);
    a.project = Some(serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap());
    a.cursors.clear();
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 50)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    for y in 0..18u16 {
        println!("{}", (0..27u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>());
    }
}

#[test]
fn esc_after_search_keeps_focused_issue() {
    let (mut a, _rt) = app(&["Alpha", "Beta", "Gamma", "Delta", "Epsilon"]);
    a.focus = Focus::List;
    for k in [KeyCode::Char('/'), KeyCode::Char('m')] {
        a.on_key(KeyEvent::from(k));
    }
    assert_eq!(layout(&a), "Gamma"); // only match
    a.on_key(KeyEvent::from(KeyCode::Down)); // leave search box
    a.on_key(KeyEvent::from(KeyCode::Esc)); // clear search
    assert_eq!(a.search, "");
    assert_eq!(layout(&a), "Alpha Beta Gamma Delta Epsilon");
    assert_eq!(a.focused().unwrap().id, "Gamma");
    // Esc while still typing keeps the (first) match too
    for k in [KeyCode::Char('/'), KeyCode::Char('e'), KeyCode::Char('p'), KeyCode::Esc] {
        a.on_key(KeyEvent::from(k));
    }
    assert_eq!(a.focused().unwrap().id, "Epsilon");
}

#[test]
fn sidebar_markers_follow_selection() {
    let (mut a, _rt) = app(&["A", "B", "C"]);
    a.project.as_mut().unwrap().items[1].closed = true;
    a.selected.extend(["A".to_string(), "B".to_string()]);
    focus(&mut a, "C");
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 50)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let side: Vec<String> = (0..50u16).map(|y| (0..25u16).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
    let line = |name: &str| side.iter().find(|l| l.contains(name)).cloned().unwrap_or_default();
    // the cursor issue C (open, v1) fills; only selected B is closed: outlined
    assert!(line("Open").contains('•'), "{}", line("Open"));
    assert!(line("Closed").contains('◦'), "{}", line("Closed"));
    assert!(line("v1").contains('•'), "{}", line("v1"));
    a.selected.clear();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let side: Vec<String> = (0..50u16).map(|y| (0..25u16).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
    let line = |name: &str| side.iter().find(|l| l.contains(name)).cloned().unwrap_or_default();
    assert!(line("Open").contains('•') && !line("Closed").contains('◦'), "focused C is open");
    // cursor on a separator: its group (B closed, C open) → both ◦
    let all = a.entries(Focus::State).iter().position(|e| e.label == "All").unwrap();
    a.cursors.insert(Focus::State, all);
    sep(&mut a, 1, Some("B"), "g");
    a.list_cursor = a.rows().iter().position(|r| matches!(r, RowRef::Sep(_))).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let side: Vec<String> = (0..50u16).map(|y| (0..25u16).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
    let line = |name: &str| side.iter().find(|l| l.contains(name)).cloned().unwrap_or_default();
    assert!(line("Open").contains('◦') && line("Closed").contains('◦'), "group B+C: {} / {}", line("Open"), line("Closed"));
    // space on the separator toggles the whole group
    a.focus = Focus::List;
    a.on_key(KeyEvent::from(KeyCode::Char(' ')));
    assert_eq!(a.selected, HashSet::from(["B".to_string(), "C".to_string()]));
    a.on_key(KeyEvent::from(KeyCode::Char(' ')));
    assert!(a.selected.is_empty());
}

#[test]
fn help_lines_are_not_cut_off() {
    let (mut a, _rt) = app(&["A"]);
    a.help = true;
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(200, 70)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let text: String = (0..70u16)
        .map(|y| (0..200u16).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>() + "\n")
        .collect();
    for full in ["on a separator: its group", "then mark as done", "ctrl-e $EDITOR)"] {
        assert!(text.contains(full), "cut off: {full}");
    }
}

#[test]
fn new_issue_is_inserted_below_cursor_with_filter_fields() {
    let (mut a, _rt) = ms_app();
    a.project.as_mut().unwrap().repos[0].labels =
        vec![crate::model::LabelDef { id: "L_ui".into(), name: "UI".into(), color: "ff0000".into() }];
    let ms = a.entries(Focus::Milestones).iter().position(|e| e.label == "v2").unwrap();
    a.cursors.insert(Focus::Milestones, ms);
    // the label filter hides D E F (no labels) → give E the label so the list isn't empty
    a.project.as_mut().unwrap().items[4].labels = vec![Label { name: "UI".into(), color: "ff0000".into() }];
    let lab = a.entries(Focus::Labels).iter().position(|e| e.label == "UI").unwrap();
    a.set_cursor(Focus::Labels, lab);
    assert_eq!(layout(&a), "E");
    sent_ops();
    a.focus = Focus::List;
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    for c in "Fix it".chars() {
        a.on_key(KeyEvent::from(KeyCode::Char(c)));
    }
    a.on_key(KeyEvent::from(KeyCode::Enter));
    assert_eq!(layout(&a), "E tmp:item:1");
    assert_eq!(a.focused().unwrap().title, "Fix it");
    let it = a.focused().unwrap();
    assert_eq!((it.milestone.as_deref(), it.labels.len()), (Some("v2"), 1));
    let ops = sent_ops();
    assert_eq!(ops.len(), 1);
    assert!(ops[0].contains("CreateIssue") && ops[0].contains("after_id: Some(\"E\")") && ops[0].contains("L_ui") && ops[0].contains("\"M1\""), "{}", ops[0]);
    // edits before GitHub answered use placeholder ids…
    a.on_key(KeyEvent::from(KeyCode::Char('d')));
    let ops = sent_ops();
    assert!(ops.iter().any(|o| o.contains("tmp:content:1")), "{ops:?}");
    // …which the worker translates, and the app renames when created
    let ids = std::collections::HashMap::from([("tmp:content:1".to_string(), "I_real".to_string())]);
    let op = RemoteOp::SetClosed { content_id: "tmp:content:1".into(), is_pr: false, closed: true, not_planned: false };
    assert!(format!("{:?}", op.translate(&ids)).contains("I_real"));
    a.on_msg(Msg::Created(
        "tmp:item:1".into(),
        Ok(crate::backend::Created { item_id: "PVTI_new".into(), content_id: "I_real".into(), number: 1200, url: "u".into(), key: None, item: None }),
    ));
    let it = a.project.as_ref().unwrap().items.iter().find(|i| i.id == "PVTI_new").expect("renamed");
    assert_eq!((it.number, it.content_id.as_deref(), it.closed), (Some(1200), Some("I_real"), true));
    assert!(a.project.as_ref().unwrap().items.iter().all(|i| !i.id.starts_with("tmp:")));
    assert!(a.undo.iter().flat_map(|g| &g.changes).all(|c| !format!("{c:?}").contains("tmp:")));
}

#[test]
fn new_issue_on_separator_goes_to_top_of_group() {
    let (mut a, _rt) = app(&["A", "B", "C"]);
    sep(&mut a, 1, Some("B"), "g");
    a.list_cursor = a.rows().iter().position(|r| matches!(r, RowRef::Sep(_))).unwrap();
    a.create_issue("New", "");
    assert_eq!(layout(&a), "A [g] tmp:item:1 B C");
}

fn typed_app() -> (App, tokio::runtime::Runtime) {
    let (mut a, rt) = app(&["A", "B", "C"]);
    a.project.as_mut().unwrap().issue_types = vec![
        crate::model::IssueTypeDef { id: "IT_bug".into(), name: "Bug".into(), color: "RED".into() },
        crate::model::IssueTypeDef { id: "IT_feat".into(), name: "Feature".into(), color: "BLUE".into() },
    ];
    (a, rt)
}

#[test]
fn set_type_filter_and_undo() {
    let (mut a, _rt) = typed_app();
    a.focus = Focus::List;
    focus(&mut a, "B");
    sent_ops();
    a.on_key(KeyEvent::from(KeyCode::Char('T')));
    for c in "bug".chars() {
        a.on_key(KeyEvent::from(KeyCode::Char(c)));
    }
    a.on_key(KeyEvent::from(KeyCode::Enter));
    let b = |a: &App| a.project.as_ref().unwrap().items[1].issue_type.clone();
    assert_eq!(b(&a).as_deref(), Some("Bug"));
    let ops = sent_ops();
    assert!(ops.len() == 1 && ops[0].contains("SetIssueType") && ops[0].contains("IT_bug"), "{ops:?}");
    assert!(a.flash.contains(&(Focus::Type, "Bug".to_string())), "{:?}", a.flash);
    // filters
    let bug = a.entries(Focus::Type).iter().position(|e| e.label == "Bug").unwrap();
    a.cursors.insert(Focus::Type, bug);
    assert_eq!(layout(&a), "B");
    let none = a.entries(Focus::Type).iter().position(|e| e.label == "No type").unwrap();
    a.cursors.insert(Focus::Type, none);
    assert_eq!(layout(&a), "A C");
    // undo clears it again
    a.cursors.insert(Focus::Type, 0);
    a.on_key(KeyEvent::from(KeyCode::Char('u')));
    assert_eq!(b(&a), None);
    assert!(sent_ops()[0].contains("type_id: None"));
}

#[test]
fn new_issue_takes_type_from_filter() {
    let (mut a, _rt) = typed_app();
    a.project.as_mut().unwrap().items[0].issue_type = Some("Feature".into());
    let feat = a.entries(Focus::Type).iter().position(|e| e.label == "Feature").unwrap();
    a.cursors.insert(Focus::Type, feat);
    focus(&mut a, "A");
    sent_ops();
    a.create_issue("Idea", "");
    assert_eq!(a.focused().unwrap().issue_type.as_deref(), Some("Feature"));
    assert!(sent_ops()[0].contains("issue_type_id: Some(\"IT_feat\")"));
}

/// Loads a real project from GitHub (read-only) and renders it. Touches the network,
/// so never part of `cargo test`: `GP_LIVE=owner/number cargo test -- --ignored live_load`.
#[test]
#[ignore = "network: needs GP_LIVE=owner/number"]
fn live_load_and_render_types() {
    let Ok(target) = std::env::var("GP_LIVE") else { return };
    let (owner, number) = target.split_once('/').expect("GP_LIVE=owner/number");
    let (mut a, rt) = app(&["A"]);
    let client = crate::github::Client::new(crate::github::get_token().unwrap());
    let backend = crate::github::GitHub::new(client, owner.into(), number.parse().unwrap(), Default::default());
    let p = rt.block_on(backend.load()).unwrap();
    println!("types: {:?}", p.issue_types.iter().map(|t| (&t.name, &t.color)).collect::<Vec<_>>());
    println!("typed items: {}", p.items.iter().filter(|i| i.issue_type.is_some()).count());
    a.project = Some(p);
    a.cursors.clear();
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(150, 60)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    for y in 0..60u16 {
        let l: String = (0..150u16).map(|x| buf[(x, y)].symbol().to_string()).collect();
        println!("{}", l.trim_end());
    }
}

#[test]
fn pasted_bullets_create_one_issue_per_line_in_order() {
    let (mut a, _rt) = app(&["A", "B"]);
    a.focus = Focus::List;
    focus(&mut a, "A");
    sent_ops();
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste("- First\r\n- Second\n\n* Third\n");
    let titles: Vec<String> = App::new_issue_plan(&a.input_text().unwrap(), "").unwrap().into_iter().map(|(t, _)| t).collect();
    assert_eq!(titles, ["First", "Second", "Third"]);
    a.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    let titles: Vec<String> = a.rows().iter().map(|&r| match r {
        RowRef::Item(i) => a.item(i).title.clone(),
        RowRef::Sep(_) => "|".into(),
        _ => "?".into(),
    }).collect();
    assert_eq!(titles, vec!["A", "First", "Second", "Third", "B"]);
    let ops = sent_ops();
    assert_eq!(ops.len(), 3);
    // the 2nd is placed after the 1st placeholder (translated by the worker later)
    assert!(ops[1].contains("after_id: Some(\"tmp:item:1\")"), "{}", ops[1]);
}

/// The new-issue box: Tab goes to the description; there Enter is a new line and
/// Ctrl+S creates. A pasted text of several lines: 1st line title, rest description.
#[test]
fn new_issue_title_and_description() {
    let (mut a, _rt) = app(&["A"]);
    a.focus = Focus::List;
    sent_ops();
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    for c in "Crash".chars() {
        a.on_key(KeyEvent::from(KeyCode::Char(c)));
    }
    a.on_key(KeyEvent::from(KeyCode::Tab));
    for c in "one".chars() {
        a.on_key(KeyEvent::from(KeyCode::Char(c)));
    }
    a.on_key(KeyEvent::from(KeyCode::Enter));
    a.on_paste("two");
    let ip = a.input.as_ref().expect("Enter in the description doesn't create");
    assert_eq!((ip.input.text(), ip.body.text()), ("Crash".into(), "one\ntwo".into()));
    a.on_key(KeyEvent::from(KeyCode::BackTab));
    a.on_key(KeyEvent::from(KeyCode::Char('!')));
    assert_eq!(a.input.as_ref().unwrap().input.text(), "Crash!");
    a.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert!(a.input.is_none());
    let ops = sent_ops();
    assert_eq!(ops.len(), 1);
    assert!(ops[0].contains("Crash!") && ops[0].contains("one\\ntwo"), "{}", ops[0]);

    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste("Crash on load\nSteps:\n1. open");
    let ip = a.input.as_ref().unwrap();
    assert_eq!((ip.input.text(), ip.body.text()), ("Crash on load".into(), "Steps:\n1. open".into()));
    assert!(ip.in_body);
}

/// A title starting with "- " is a list: Enter adds the next item (not on an empty
/// one), the description is set aside, Ctrl+S creates one issue per item.
#[test]
fn new_issue_list_by_dash() {
    let (mut a, _rt) = app(&["A"]);
    a.focus = Focus::List;
    sent_ops();
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    for c in "- one".chars() {
        a.on_key(KeyEvent::from(KeyCode::Char(c)));
    }
    a.on_key(KeyEvent::from(KeyCode::Enter));
    a.on_key(KeyEvent::from(KeyCode::Enter)); // empty item: nothing
    for c in "two".chars() {
        a.on_key(KeyEvent::from(KeyCode::Char(c)));
    }
    let ip = a.input.as_ref().unwrap();
    assert_eq!(ip.input.text(), "- one\n- two");
    assert!(!ip.in_body);
    assert_eq!(App::new_issue_plan(&ip.input.text(), "ignored"), Ok(vec![("one".into(), String::new()), ("two".into(), String::new())]));
    a.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    assert_eq!(sent_ops().len(), 2);
    assert_eq!(App::new_issue_plan("Crash", " Steps "), Err(("Crash".into(), "Steps".into())));
    assert_eq!(App::new_issue_plan("- just one", ""), Ok(vec![("just one".into(), String::new())]));
}

/// A pasted list: indented lines under an item are its description (markdown,
/// sub-items and blank lines inside kept); unindented lines are items.
#[test]
fn new_issue_list_with_descriptions() {
    let text = "- My issue title\n  This starts the description.\n\n  Steps:\n  - first\n    - nested\n- Another title\n\n- Third\n\tTabbed text\n";
    let plan = App::new_issue_plan(text, "").unwrap();
    assert_eq!(
        plan,
        vec![
            ("My issue title".to_string(), "This starts the description.\n\nSteps:\n- first\n  - nested".to_string()),
            ("Another title".to_string(), String::new()),
            ("Third".to_string(), "Tabbed text".to_string()),
        ]
    );
    // each issue gets its own description
    let (mut a, _rt) = app(&["A"]);
    a.focus = Focus::List;
    sent_ops();
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste(text);
    a.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
    let ops = sent_ops();
    assert_eq!(ops.len(), 3);
    assert!(ops[0].contains("body: \"This starts the description.\\n\\nSteps:"), "{}", ops[0]);
    assert!(ops[1].contains("body: \"\""), "{}", ops[1]);
}

/// The hint under the new-issue box drops its least important parts in a narrow
/// box instead of running over the corner; the count stays.
#[test]
fn new_issue_hint_fits_the_box() {
    let (mut a, _rt) = app(&["A"]);
    a.focus = Focus::List;
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste("- one\n  about one\n- two");
    for w in [70u16, 120] {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer().clone();
        let line = (0..30u16)
            .map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect::<String>())
            .find(|l| l.contains("create 2 issues, 1 with description"))
            .unwrap_or_else(|| panic!("hint at width {w}"));
        assert!(line.contains('╰') && line.contains('╯'), "corners kept at width {w}: {line}");
    }
}

/// A list in the new-issue box: wrapped rows hang under their text (a real line
/// break looks different), and a long list may use the screen's height.
#[test]
fn new_issue_list_wraps_with_hanging_indent_and_grows() {
    let screen = |a: &mut App, w: u16, h: u16| -> Vec<String> {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(w, h)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        (0..h).map(|y| (0..w).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect()
    };
    let (mut a, _rt) = app(&["A"]);
    a.focus = Focus::List;
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste("- A title that is long enough to wrap in a narrow box here\n  alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu");
    a.on_key(KeyEvent::from(KeyCode::Home));
    let rows = screen(&mut a, 50, 30);
    let inner = |r: &String| r.split('│').nth(1).map(str::to_string);
    let body: Vec<String> = rows.iter().filter_map(inner).collect();
    let at = |w: &str| body.iter().position(|r| r.contains(w)).unwrap_or_else(|| panic!("{w}: {body:#?}"));
    // the title's 2nd row starts under its text (pad 1 + "- " 2); the description's
    // 2nd row 2 deeper than the description (pad 1 + indent 2 + 2), unlike a line break
    let t2 = &body[at("A title") + 1];
    assert!(t2.starts_with("   ") && !t2.starts_with("    "), "{body:#?}");
    let d1 = at("alpha");
    let d2 = &body[d1 + 1];
    assert!(body[d1].starts_with("   alpha"), "{body:#?}");
    assert!(d2.starts_with("     ") && !d2.starts_with("      "), "{body:#?}");
    // a long list: more than 12 rows on a tall screen
    a.input = None;
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste(&(1..=20).map(|i| format!("- item {i}")).collect::<Vec<_>>().join("\n"));
    let rows = screen(&mut a, 100, 40);
    assert!(rows.iter().any(|r| r.contains("item 1 ")) && rows.iter().any(|r| r.contains("item 20")), "all 20 shown: {rows:#?}");
}

/// Typing a list: Enter adds items; Tab turns a fresh item into a description line;
/// Enter continues the description, Enter on an empty description line goes back to
/// an item; Shift+Tab turns a description line into an item.
#[test]
fn new_issue_list_typing_descriptions() {
    let (mut a, _rt) = app(&["A"]);
    a.focus = Focus::List;
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    let typ = |a: &mut App, s: &str| s.chars().for_each(|c| a.on_key(KeyEvent::from(KeyCode::Char(c))));
    let key = |a: &mut App, k: KeyCode| a.on_key(KeyEvent::from(k));
    typ(&mut a, "- One");
    key(&mut a, KeyCode::Tab); // first line: stays an item
    key(&mut a, KeyCode::Enter);
    key(&mut a, KeyCode::Tab);
    typ(&mut a, "desc a");
    key(&mut a, KeyCode::Enter);
    typ(&mut a, "desc b");
    key(&mut a, KeyCode::Enter);
    key(&mut a, KeyCode::Enter); // empty description line → item
    typ(&mut a, "Two");
    key(&mut a, KeyCode::Enter);
    typ(&mut a, "x");
    key(&mut a, KeyCode::Tab);
    key(&mut a, KeyCode::BackTab); // and back
    let text = a.input_text().unwrap();
    assert_eq!(text, "- One\n  desc a\n  desc b\n- Two\n- x");
    let plan = App::new_issue_plan(&text, "").unwrap();
    assert_eq!(plan[0], ("One".to_string(), "desc a\ndesc b".to_string()));
    assert_eq!(plan.len(), 3);
    // Shift+Enter (extended keyboard) on an item: a description line right away
    a.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::SHIFT));
    assert!(a.input_text().unwrap().ends_with("- x\n  "));
}

#[test]
fn paste_into_single_line_input_is_flattened() {
    let (mut a, _rt) = app(&["A"]);
    a.focus = Focus::List;
    a.on_key(KeyEvent::from(KeyCode::Char('r')));
    a.on_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    a.on_paste("New\ntitle");
    assert!(a.input_text().unwrap().ends_with("New title"), "{:?}", a.input_text());
}

#[test]
fn jk_with_selection_gathers_then_moves_block() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E", "F"]);
    sep(&mut a, 1, Some("E"), "g");
    a.focus = Focus::List;
    a.selected.extend(["B".to_string(), "D".to_string(), "F".to_string()]);
    focus(&mut a, "D");
    a.on_key(KeyEvent::from(KeyCode::Char('J'))); // gather around D
    assert_eq!(layout(&a), "A C B D F [g] E");
    assert_eq!(a.focused().unwrap().id, "D");
    a.on_key(KeyEvent::from(KeyCode::Char('K'))); // block up one
    assert_eq!(layout(&a), "A B D F C [g] E");
    a.on_key(KeyEvent::from(KeyCode::Char('K')));
    assert_eq!(layout(&a), "B D F A C [g] E");
    a.on_key(KeyEvent::from(KeyCode::Char('K'))); // at the top: nothing
    assert_eq!(layout(&a), "B D F A C [g] E");
    assert_eq!(a.focused().unwrap().id, "D");
    for _ in 0..3 {
        a.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::SHIFT));
    }
    assert_eq!(layout(&a), "A C [g] B D F E", "block crosses the separator into the group");
}

#[test]
fn jk_gathers_at_cursor_when_cursor_not_on_selection() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E"]);
    a.focus = Focus::List;
    a.selected.extend(["A".to_string(), "E".to_string()]);
    focus(&mut a, "C");
    a.on_key(KeyEvent::from(KeyCode::Char('K')));
    assert_eq!(layout(&a), "B A E C D");
    assert_eq!(a.focused().unwrap().id, "C");
}

#[test]
fn new_issue_box_shades_description() {
    use crate::theme::{OVERLAY0, SURFACE1, TEXT};
    let style_of = |a: &mut App, needle: &str| {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, a)).unwrap();
        let buf = term.backend().buffer().clone();
        for y in 0..30u16 {
            let line: String = (0..120u16).map(|x| buf[(x, y)].symbol().to_string()).collect();
            if let Some(bx) = line.find(needle) {
                let x = line[..bx].chars().count() as u16;
                let c = &buf[(x, y)];
                return (c.fg, c.modifier.contains(ratatui::style::Modifier::BOLD));
            }
        }
        panic!("{needle} not on screen");
    };
    let (mut a, _rt) = app(&["A"]);
    a.focus = Focus::List;
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    assert_eq!(style_of(&mut a, "start with - for"), (OVERLAY0, false), "title placeholder");
    assert_eq!(style_of(&mut a, "Description  (markdown"), (OVERLAY0, false), "description placeholder");
    a.on_paste("Crash on load\nSteps to reproduce");
    a.on_key(KeyEvent::from(KeyCode::Home)); // keep the cursor off the checked text
    assert_eq!(style_of(&mut a, "rash on load"), (TEXT, true), "title bold");
    assert_eq!(style_of(&mut a, "teps to"), (TEXT, false), "description");
    {
        let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
        term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
        let buf = term.backend().buffer().clone();
        let rule = (0..30u16)
            .find_map(|y| {
                let line: Vec<String> = (0..120u16).map(|x| buf[(x, y)].symbol().to_string()).collect();
                let x = line.windows(3).position(|w| w[0] == "│" && w[1] == " " && w[2] == "─")?;
                Some(buf[(x as u16 + 2, y)].fg)
            })
            .expect("a rule between title and description");
        assert_eq!(rule, SURFACE1);
    }
    // a list: every line is a title, no description
    a.input = None;
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste("- one\n- two");
    assert_eq!(style_of(&mut a, "- two"), (TEXT, true));
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(120, 30)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let screen: String = term.backend().buffer().content().iter().map(|c| c.symbol()).collect();
    assert!(!screen.contains("Description  (markdown") && screen.contains("create 2 issues"), "list mode");
    assert!(screen.contains(" New issues "), "plural title");
    // description lines are dimmed
    a.input = None;
    a.on_key(KeyEvent::from(KeyCode::Char('n')));
    a.on_paste("- one\n  more about one\n- two");
    a.on_key(KeyEvent::from(KeyCode::Home));
    let (desc, _) = style_of(&mut a, "more about");
    assert_ne!(desc, TEXT, "description lines dimmed");
    assert_eq!(style_of(&mut a, "- one"), (TEXT, true), "titles bold");
}

#[test]
fn search_shows_matches_outside_filters_below_divider() {
    let (mut a, _rt) = app(&["Apple", "Banana", "Cherry", "Avocado"]);
    a.project.as_mut().unwrap().items[3].closed = true; // hidden by State = Open
    a.focus = Focus::List;
    for c in ['/', 'a'] {
        a.on_key(KeyEvent::from(KeyCode::Char(c)));
    }
    a.on_key(KeyEvent::from(KeyCode::Enter)); // leave the search box
    let view: Vec<String> = a.view_rows().iter().map(|&r| match r {
        RowRef::Item(i) => a.item(i).id.clone(),
        RowRef::Extra(i) => format!("+{}", a.item(i).id),
        RowRef::Divider => "|".into(),
        RowRef::Sep(_) => "[sep]".into(),
        RowRef::Section(..) => "<section>".into(),
    }).collect();
    assert_eq!(view, vec!["Apple", "Banana", "|", "+Avocado"]);
    // j from Banana skips the divider line
    a.on_key(KeyEvent::from(KeyCode::Char('j')));
    a.on_key(KeyEvent::from(KeyCode::Char('j')));
    assert_eq!(a.focused().unwrap().id, "Avocado");
    assert!(a.cursor_in_extras());
    // can't reorder it, but can act on it
    sent_ops();
    a.on_key(KeyEvent::from(KeyCode::Char('K')));
    assert!(sent_ops().is_empty(), "reorder blocked outside the filters");
    assert_eq!(a.focused().unwrap().id, "Avocado");
    a.on_key(KeyEvent::from(KeyCode::Char('k'))); // back up skips the divider too
    assert_eq!(a.focused().unwrap().id, "Banana");
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(140, 30)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let screen: Vec<String> = (0..30u16).map(|y| (0..140u16).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
    let at = |t: &str| screen.iter().position(|l| l.contains(t));
    assert!(at("1 more match outside the filters").is_some(), "divider label");
    assert!(at("Banana") < at("outside the filters") && at("outside the filters") < at("Avocado"));
    // no extra section without a search
    a.on_key(KeyEvent::from(KeyCode::Esc));
    assert_eq!(a.view_rows().len(), a.rows().len());
}

fn ms_app() -> (App, tokio::runtime::Runtime) {
    let (mut a, rt) = app(&["A", "B", "C", "D", "E", "F"]);
    for it in a.project.as_mut().unwrap().items.iter_mut() {
        if ["D", "E", "F"].contains(&it.id.as_str()) {
            it.milestone = Some("v2".into());
        }
    }
    (a, rt)
}

fn layout_in(a: &App, ms: &str) -> String {
    a.rows_for(&a.filters_for_milestone(&Some(ms.into())), &[])
        .iter()
        .map(|&r| match r {
            RowRef::Item(i) => a.item(i).id.clone(),
            RowRef::Sep(s) => format!("[{}]", a.sep(s).unwrap().name),
            RowRef::Section(c, n) => format!("<{} {n}>", a.project.as_ref().unwrap().columns[c].name),
            _ => "?".into(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn milestone_popup_moves_into_group_of_other_milestone() {
    let (mut a, _rt) = ms_app();
    sep(&mut a, 1, Some("E"), "g");
    assert_eq!(a.milestone_groups(&Some("v2".into()), &[]).iter().map(|g| g.2).collect::<Vec<_>>(), vec![1, 2]);
    a.move_to_milestone_group(&["A".into()], Some("v2".into()), 1);
    assert_eq!(layout_in(&a, "v2"), "D [g] A E F");
    assert_eq!(layout_in(&a, "v1"), "B C");
}

#[test]
fn milestone_popup_moves_to_no_group_top() {
    let (mut a, _rt) = ms_app();
    sep(&mut a, 1, Some("D"), "g");
    a.move_to_milestone_group(&["A".into(), "B".into()], Some("v2".into()), 0);
    assert_eq!(layout_in(&a, "v2"), "A B [g] D E F");
}

#[test]
fn milestone_popup_moves_into_empty_last_group() {
    let (mut a, _rt) = ms_app();
    sep(&mut a, 1, None, "end");
    a.move_to_milestone_group(&["B".into()], Some("v2".into()), 1);
    assert_eq!(layout_in(&a, "v2"), "D E F [end] B");
    assert_eq!(layout_in(&a, "v1"), "A C");
}

#[test]
fn render_milestone_popup_preview() {
    let (mut a, _rt) = ms_app();
    sep(&mut a, 1, Some("E"), "quick fixes");
    focus(&mut a, "A");
    a.open_popup(PopupKind::Milestone);
    // move to v2, then into the group column
    let pp = a.popup.as_mut().unwrap();
    pp.cursor = pp.visible().iter().position(|&i| pp.options[i].name == "v2").unwrap();
    a.popup_key(KeyEvent::from(KeyCode::Right));
    a.popup_key(KeyEvent::from(KeyCode::Down));
    let mut term = ratatui::Terminal::new(ratatui::backend::TestBackend::new(110, 16)).unwrap();
    term.draw(|f| crate::ui::draw(f, &mut a)).unwrap();
    let buf = term.backend().buffer().clone();
    let text: Vec<String> = (0..16u16).map(|y| (0..110u16).map(|x| buf[(x, y)].symbol().to_string()).collect()).collect();
    if std::env::var("SHOW").is_ok() {
        println!("{}", text.join("\n"));
    }
    assert!(text.iter().any(|l| l.contains("quick fixes")), "group column missing");
    assert_eq!(a.popup.as_ref().unwrap().gcursor, 2);
}

#[test]
fn move_up_to_group_lands_at_end() {
    let (mut a, _rt) = app(&["A", "B", "C", "D", "E", "F", "G"]);
    sep(&mut a, 1, Some("C"), "g1");
    sep(&mut a, 2, Some("F"), "maybe");
    focus(&mut a, "G");
    a.move_to_group(1);
    assert_eq!(layout(&a), "A B [g1] C D E G [maybe] F");
}

/// The comment box: `@` completes people (logins seen in the project), `#` issues;
/// Tab / Enter insert, Esc closes the list for this token, the box stays open.
#[test]
fn completion_in_the_comment_box() {
    let (mut a, _rt) = app(&["A", "B"]);
    {
        let p = a.project.as_mut().unwrap();
        p.items[1].assignees = vec!["octo-cat".into()];
        p.items[0].author = Some("hubot".into());
    }
    let b = a.project.as_ref().unwrap().items[1].number.unwrap();
    let press = |a: &mut App, code: KeyCode| a.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    let typ = |a: &mut App, s: &str| s.chars().for_each(|c| a.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE)));
    let text = |a: &App| a.input.as_ref().unwrap().input.text();
    focus(&mut a, "A");
    press(&mut a, KeyCode::Char('c'));
    typ(&mut a, "hi @oc");
    let c = a.completion.as_ref().expect("list open");
    assert_eq!(c.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["octo-cat"]);
    press(&mut a, KeyCode::Tab);
    assert_eq!(text(&a), "hi @octo-cat ");
    assert!(a.completion.is_none());
    // an issue by number; Enter inserts instead of sending
    typ(&mut a, &format!("see #{b}"));
    assert_eq!(a.completion.as_ref().unwrap().items[0].label, format!("#{b}"));
    press(&mut a, KeyCode::Enter);
    assert_eq!(text(&a), format!("hi @octo-cat see #{b} "));
    // Esc closes the list only, and it stays closed while typing that token
    typ(&mut a, "@h");
    assert!(a.completion.is_some());
    press(&mut a, KeyCode::Esc);
    assert!(a.completion.is_none() && a.input.is_some());
    typ(&mut a, "u");
    assert!(a.completion.is_none());
    // nobody known: no list
    typ(&mut a, " @zzz");
    assert!(a.completion.is_none());
}
