//! Completion in the text boxes (comment, description, new issue): `@` completes
//! people, `#` completes issues of the loaded project. Pure functions, no app state.

use crate::model::Item;

/// What a completion is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// `@`: a person, inserted as a mention.
    Person,
    /// `#`: an issue, inserted as its full key.
    Issue,
}

/// The word being completed: its trigger, where the trigger character is, and what
/// was typed after it (up to the cursor).
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub trigger: Trigger,
    pub start: usize,
    pub query: String,
}

/// A person lazyissue knows: the name shown and the login a mention needs. `login` is
/// None when two people share that name (a mention would have to guess).
#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub name: String,
    pub login: Option<String>,
}

/// One entry of the completion list. `insert` is the text that replaces the token, or
/// why it can't be inserted.
#[derive(Clone, Debug, PartialEq)]
pub struct Candidate {
    pub label: String,
    pub detail: String,
    pub insert: Result<String, String>,
}

/// Entries shown at most.
pub const LIMIT: usize = 8;

fn word_char(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '.' | '_' | '-')
}

/// The token before the cursor: `@` or `#` at the start of the text or after a space or
/// an opening bracket, followed by word characters only (letters, digits, `.`, `_`,
/// `-`). `##` (a heading), `a@b` (mail) and `x#1` don't count.
pub fn token_at(chars: &[char], cursor: usize) -> Option<Token> {
    let cursor = cursor.min(chars.len());
    let mut i = cursor;
    while i > 0 && word_char(chars[i - 1]) {
        i -= 1;
    }
    let at = i.checked_sub(1)?;
    let trigger = match chars[at] {
        '@' => Trigger::Person,
        '#' => Trigger::Issue,
        _ => return None,
    };
    if at > 0 && !(chars[at - 1].is_whitespace() || matches!(chars[at - 1], '(' | '[')) {
        return None;
    }
    Some(Token { trigger, start: at, query: chars[i..cursor].iter().collect() })
}

/// Lowercase, umlauts spelled out (as in `people.rs`): "mü" finds "Müller" and "Mueller".
fn canonical(s: &str) -> String {
    s.to_lowercase().replace('ä', "ae").replace('ö', "oe").replace('ü', "ue").replace('ß', "ss")
}

/// How well `query` matches `text` (lower is better): 0 the start, 1 the start of a
/// word, 2 anywhere, 3 its letters in order; None: not at all.
fn score(query: &str, text: &str) -> Option<u8> {
    let (q, t) = (canonical(query), canonical(text));
    if q.is_empty() || t.starts_with(&q) {
        return Some(0);
    }
    if t.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
        return Some(1);
    }
    if t.contains(&q) {
        return Some(2);
    }
    let mut it = t.chars();
    q.chars().all(|c| it.any(|x| x == c)).then_some(3)
}

/// A mention of `login` as typed in the markdown boxes. GitHub: `@login`. Jira: `@login`
/// when lazyissue's markdown → wiki conversion turns it into `[~login]`, else `[~login]`
/// itself (a login with characters `@` doesn't take, e.g. an e-mail address).
pub fn mention(login: &str, jira: bool) -> String {
    let at = format!("@{login}");
    if !jira || crate::wiki::to_wiki(&at) == format!("[~{login}]") { at } else { format!("[~{login}]") }
}

/// People matching `query` (by name or login), best first, at most `LIMIT`. Two people
/// with one name stay in the list, but can't be inserted: a guess could notify the wrong one.
pub fn people(list: &[Person], query: &str, jira: bool) -> Vec<Candidate> {
    let mut found: Vec<(u8, &Person)> = list
        .iter()
        .filter_map(|p| {
            let s = [Some(p.name.as_str()), p.login.as_deref()].into_iter().flatten().filter_map(|t| score(query, t)).min()?;
            Some((s, p))
        })
        .collect();
    found.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.name.to_lowercase().cmp(&b.1.name.to_lowercase())));
    found
        .into_iter()
        .take(LIMIT)
        .map(|(_, p)| match &p.login {
            Some(l) => Candidate {
                label: p.name.clone(),
                detail: if *l == p.name { String::new() } else { l.clone() },
                insert: Ok(mention(l, jira)),
            },
            None => Candidate {
                label: p.name.clone(),
                detail: "two people".into(),
                insert: Err(format!("Two people are called \"{}\": not inserted, mention them in the tracker", p.name)),
            },
        })
        .collect()
}

/// The text that refers to `it` from a comment on an issue in `context_repo`: the
/// tracker's key (Jira `PROJ-123`), `#123` in the same repository, else `owner/repo#123`.
pub fn issue_ref(it: &Item, context_repo: Option<&str>) -> Option<String> {
    if let Some(k) = &it.key {
        return Some(k.clone());
    }
    let n = it.number?;
    Some(match it.repo.as_deref() {
        Some(r) if context_repo.is_some_and(|c| c != r) => format!("{r}#{n}"),
        _ => format!("#{n}"),
    })
}

/// How well `query` matches an issue (lower is better; None: not at all): digits match
/// the number from its start (the exact number first), other text the key from its
/// start, then the title. An empty query matches everything.
pub fn issue_score(query: &str, number: u64, key: Option<&str>, title: &str) -> Option<u8> {
    let q = query.trim();
    let num = number.to_string();
    if q.is_empty() {
        return Some(0);
    }
    if q.chars().all(|c| c.is_ascii_digit()) {
        return if num == q {
            Some(0)
        } else if num.starts_with(q) {
            Some(1)
        } else {
            None
        };
    }
    let key = key.unwrap_or(&num);
    if key.to_lowercase().starts_with(&q.to_lowercase()) {
        return Some(if key.eq_ignore_ascii_case(q) { 0 } else { 1 });
    }
    score(q, title).map(|s| s + 2)
}

/// Issues matching `query`, best first, at most `limit`: a number or key matches from
/// its start (an exact number first), otherwise the title. An empty query lists the
/// issues in the project's order. Issues not created yet (no number) are left out.
pub fn issues(items: &[Item], query: &str, context_repo: Option<&str>, limit: usize) -> Vec<Candidate> {
    let mut found: Vec<(u8, usize, &Item)> = Vec::new();
    for (pos, it) in items.iter().enumerate() {
        let Some(number) = it.number.filter(|&n| n > 0) else { continue };
        if let Some(s) = issue_score(query, number, it.key.as_deref(), &it.title) {
            found.push((s, pos, it));
        }
    }
    found.sort_by_key(|&(s, pos, _)| (s, pos));
    found
        .into_iter()
        .filter_map(|(_, _, it)| {
            let r = issue_ref(it, context_repo)?;
            Some(Candidate { label: r.clone(), detail: it.title.clone(), insert: Ok(r) })
        })
        .take(limit)
        .collect()
}

/// Replace the token (`start..cursor`) by `text` and a space; returns the new text and
/// cursor.
pub fn apply(chars: &[char], start: usize, cursor: usize, text: &str) -> (Vec<char>, usize) {
    let mut out: Vec<char> = chars[..start].to_vec();
    out.extend(text.chars());
    // after the space (an existing one is kept, not doubled)
    let at = out.len() + 1;
    if chars.get(cursor) != Some(&' ') {
        out.push(' ');
    }
    out.extend_from_slice(&chars[cursor..]);
    (out, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tok(s: &str) -> Option<(Trigger, usize, String)> {
        let c: Vec<char> = s.chars().collect();
        token_at(&c, c.len()).map(|t| (t.trigger, t.start, t.query))
    }

    #[test]
    fn tokens() {
        assert_eq!(tok("@"), Some((Trigger::Person, 0, String::new())));
        assert_eq!(tok("ask @jd"), Some((Trigger::Person, 4, "jd".into())));
        assert_eq!(tok("see #12"), Some((Trigger::Issue, 4, "12".into())));
        assert_eq!(tok("(#PROJ-1"), Some((Trigger::Issue, 1, "PROJ-1".into())));
        assert_eq!(tok("line\n#4"), Some((Trigger::Issue, 5, "4".into())));
        assert_eq!(tok("mail a@b"), None);
        assert_eq!(tok("## head"), None);
        assert_eq!(tok("##"), None);
        assert_eq!(tok("x#1"), None);
        assert_eq!(tok("@jane doe"), None, "a space ends the token");
        assert_eq!(tok("plain"), None);
        // cursor in the middle: the part before it
        let c: Vec<char> = "@jane rest".chars().collect();
        assert_eq!(token_at(&c, 3).map(|t| t.query), Some("ja".into()));
    }

    /// Two made-up teams: names, logins and an ambiguous name differ.
    fn team_a() -> Vec<Person> {
        vec![
            Person { name: "Doe, Jane (ACME)".into(), login: Some("jdoe".into()) },
            Person { name: "Karl Müller".into(), login: Some("kmueller".into()) },
            Person { name: "Max Zahl".into(), login: None },
        ]
    }
    fn team_b() -> Vec<Person> {
        vec![
            Person { name: "octo-cat".into(), login: Some("octo-cat".into()) },
            Person { name: "hubot".into(), login: Some("hubot".into()) },
        ]
    }

    #[test]
    fn people_by_name_and_login() {
        let a = team_a();
        let r = people(&a, "jane", true);
        assert_eq!(r[0].label, "Doe, Jane (ACME)");
        assert_eq!(r[0].insert, Ok("@jdoe".into()));
        // by login, and umlauts either way
        assert_eq!(people(&a, "kmu", true)[0].label, "Karl Müller");
        assert_eq!(people(&a, "muell", true)[0].label, "Karl Müller");
        assert_eq!(people(&a, "mül", true)[0].label, "Karl Müller");
        // all of them for an empty query, nobody for nonsense
        assert_eq!(people(&a, "", true).len(), 3);
        assert!(people(&a, "qqq", true).is_empty());
        let b = team_b();
        assert_eq!(people(&b, "oc", false)[0].insert, Ok("@octo-cat".into()));
        assert_eq!(people(&b, "oc", false)[0].detail, "");
        assert!(people(&b, "jane", false).is_empty());
    }

    #[test]
    fn ambiguous_names_are_refused() {
        let r = people(&team_a(), "zahl", true);
        assert_eq!(r.len(), 1);
        assert!(r[0].insert.as_ref().unwrap_err().contains("Two people"));
    }

    #[test]
    fn jira_mentions_become_wiki_mentions() {
        assert_eq!(mention("jdoe", true), "@jdoe");
        assert_eq!(crate::wiki::to_wiki(&mention("j.doe", true)), "[~j.doe]");
        // a login the @ form can't carry
        assert_eq!(mention("jane@example.com", true), "[~jane@example.com]");
        assert_eq!(mention("jane@example.com", false), "@jane@example.com");
    }

    fn item(number: u64, title: &str, key: Option<&str>, repo: Option<&str>) -> Item {
        Item {
            id: format!("I{number}"),
            number: Some(number),
            title: title.into(),
            key: key.map(String::from),
            repo: repo.map(String::from),
            ..Default::default()
        }
    }

    #[test]
    fn github_issues_by_number_and_title() {
        let items = vec![
            item(12, "Crash on start", None, Some("example-org/app")),
            item(120, "Dark theme", None, Some("example-org/app")),
            item(7, "Docs: start page", None, Some("example-org/docs")),
            Item { id: "draft".into(), title: "Draft start".into(), ..Default::default() },
        ];
        let ctx = Some("example-org/app");
        let r = issues(&items, "12", ctx, LIMIT);
        assert_eq!(r.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["#12", "#120"]);
        assert_eq!(r[0].insert, Ok("#12".into()));
        // title words; the other repository gets its full name; drafts never
        let r = issues(&items, "start", ctx, LIMIT);
        assert_eq!(r.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["#12", "example-org/docs#7"]);
        assert_eq!(issues(&items, "", ctx, 2).len(), 2);
    }

    #[test]
    fn jira_issues_by_key_number_and_title() {
        let items = vec![
            item(5, "Login fails", Some("PROJ-5"), None),
            item(51, "Export to CSV", Some("PROJ-51"), None),
            item(9, "Login page layout", Some("OPS-9"), None),
        ];
        let r = issues(&items, "5", None, LIMIT);
        assert_eq!(r.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["PROJ-5", "PROJ-51"]);
        assert_eq!(r[0].insert, Ok("PROJ-5".into()));
        assert_eq!(issues(&items, "ops", None, LIMIT)[0].label, "OPS-9");
        assert_eq!(issues(&items, "proj-51", None, LIMIT)[0].label, "PROJ-51");
        let r = issues(&items, "login", None, LIMIT);
        assert_eq!(r.iter().map(|c| c.label.as_str()).collect::<Vec<_>>(), ["PROJ-5", "OPS-9"]);
        assert_eq!(r[1].detail, "Login page layout");
    }

    #[test]
    fn apply_replaces_the_token() {
        let c: Vec<char> = "ask @ja now".chars().collect();
        let (out, cur) = apply(&c, 4, 7, "@jdoe");
        assert_eq!(out.iter().collect::<String>(), "ask @jdoe now");
        assert_eq!(cur, 10);
        let c: Vec<char> = "see #5".chars().collect();
        let (out, cur) = apply(&c, 4, 6, "PROJ-5");
        assert_eq!(out.iter().collect::<String>(), "see PROJ-5 ");
        assert_eq!(cur, 11);
    }
}
