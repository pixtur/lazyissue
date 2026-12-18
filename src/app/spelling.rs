//! Spell checking of the open text box: which language checks it (detected, picked
//! with Ctrl+T / F7 and saved per issue, or off) and the label in its border.
use super::*;
use crate::spell::{Choice, short_name};

/// The language state of the open text box.
pub struct SpellBox {
    /// The box it belongs to (issue id, kind): another box starts over.
    key: (String, InputKind),
    pub choice: Choice,
    /// Detected from the issue's title, description and loaded comments. None: not
    /// tried yet (the dictionaries were still loading, comments still coming).
    context: Option<Option<usize>>,
    /// Detected from the typed text, and a hash of that text.
    typed: Option<(u64, Option<usize>)>,
}

/// The language that checks the open text box: its index (None: off) and the label for
/// the box's border.
pub struct SpellActive {
    pub lang: Option<usize>,
    pub label: String,
}

/// Boxes with prose; names of milestones and groups and dates are not checked.
fn prose(kind: InputKind) -> bool {
    matches!(kind, InputKind::Comment | InputKind::Rename | InputKind::Body | InputKind::NewIssue)
}

impl App {
    /// The issue a text box belongs to (not for a new issue).
    fn spell_issue(&self) -> Option<&Item> {
        let ip = self.input.as_ref()?;
        if ip.kind == InputKind::NewIssue || ip.item_id.is_empty() {
            return None;
        }
        self.project.as_ref()?.items.iter().find(|i| i.id == ip.item_id)
    }

    /// Keep `spell_box` in step with the open text box.
    fn spell_sync(&mut self) {
        let key = match (&self.input, &self.spell) {
            (Some(ip), Some(_)) if prose(ip.kind) => (ip.item_id.clone(), ip.kind),
            _ => {
                self.spell_box = None;
                return;
            }
        };
        if self.spell_box.as_ref().is_some_and(|b| b.key == key) {
            return;
        }
        let saved = (key.1 != InputKind::NewIssue).then(|| self.spell_saved.get(&key.0)).flatten();
        let choice = saved.map_or(Choice::Auto, |s| Choice::from_saved(s));
        self.spell_box = Some(SpellBox { key, choice, context: None, typed: None });
    }

    /// The language for the open text box, and its label; None without a speller or for
    /// a box that isn't checked. Auto: the language of the typed text, else of the
    /// issue's text, else the first of the list.
    pub fn spell_active(&mut self) -> Option<SpellActive> {
        self.spell_sync();
        let sp = self.spell.as_ref()?;
        let langs = sp.languages().to_vec();
        let ip = self.input.as_ref()?;
        // the typed text (a new issue: title and description)
        let mut typed: Vec<char> = ip.input.chars.clone();
        if ip.kind == InputKind::NewIssue {
            typed.push('\n');
            typed.extend(&ip.body.chars);
        }
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            typed.hash(&mut h);
            sp.ready_now().hash(&mut h);
            h.finish()
        };
        let need_context = self.spell_box.as_ref()?.context.is_none() && sp.ready_now();
        let context = if need_context {
            let loading = self.spell_issue().is_some_and(|it| matches!(self.comments.get(&it.id), Some(CommentState::Loading)));
            let text = self.spell_issue().map(|it| {
                let mut t = format!("{}\n{}", it.title, it.body);
                if let Some(CommentState::Loaded(cs)) = self.comments.get(&it.id) {
                    for c in cs {
                        t.push('\n');
                        t.push_str(&c.body);
                    }
                }
                t.chars().collect::<Vec<char>>()
            });
            // comments on their way: ask again once they are here
            (!loading).then(|| text.and_then(|t| sp.detect(&t)))
        } else {
            None
        };
        let b = self.spell_box.as_mut()?;
        if need_context {
            b.context = context;
        }
        if b.typed.is_none_or(|(h, _)| h != hash) {
            b.typed = Some((hash, sp.detect(&typed)));
        }
        let detected = b.typed.and_then(|(_, d)| d).or(b.context.flatten());
        let (lang, how) = match &b.choice {
            Choice::Off => (None, ""),
            Choice::Lang(l) => match langs.iter().position(|x| x == l) {
                Some(i) => (Some(i), ""),
                None => (detected.or(Some(0)), " (auto)"),
            },
            Choice::Auto => match detected {
                Some(i) => (Some(i), " (detected)"),
                None => (Some(0), " (auto)"),
            },
        };
        let label = match lang {
            Some(i) => format!("{}{how} · ctrl-t", short_name(&langs[i], &langs)),
            None => "spelling off · ctrl-t".into(),
        };
        Some(SpellActive { lang, label })
    }

    /// Ctrl+T / F7 in a text box: the next language (Auto → each language → Off). The
    /// choice is saved for the issue (locally, never sent); Auto removes it.
    pub(super) fn spell_cycle(&mut self) {
        self.spell_sync();
        let Some(sp) = self.spell.as_ref() else {
            return self.info("Spell checking is off (no dictionary, or [spell] enabled = false)");
        };
        let langs = sp.languages().to_vec();
        let Some(b) = self.spell_box.as_mut() else { return };
        b.choice = b.choice.next(&langs);
        let (id, kind) = b.key.clone();
        let choice = b.choice.clone();
        if kind == InputKind::NewIssue || id.is_empty() {
            return;
        }
        // merged with the file as it is now (another instance may have written it)
        let mut saved = crate::cache::load_spell(&self.cache_key);
        match choice.saved() {
            Some(s) => saved.insert(id, s),
            None => saved.remove(&id),
        };
        if let Err(e) = crate::cache::save_spell(&self.cache_key, &saved) {
            self.error(format!("Can't save the spelling language: {e}"));
        }
        self.spell_saved = saved;
    }

    /// Alt+A in a text box: the word at the cursor (or just before it) goes on the
    /// personal word list (`spell::words_path`), right in every language from now on.
    pub(super) fn add_spell_word(&mut self) {
        let Some(active) = self.spell_active() else {
            return self.info("Spell checking is off here");
        };
        let (Some(sp), Some(ip)) = (self.spell.as_ref(), self.input.as_ref()) else { return };
        let t = if ip.kind == InputKind::NewIssue && ip.in_body { &ip.body } else { &ip.input };
        let Some(w) = crate::spell::words(&t.chars).into_iter().find(|w| w.start <= t.cursor && t.cursor <= w.end) else {
            return self.info("No word at the cursor to add");
        };
        let word: String = t.chars[w].iter().collect();
        if active.lang.is_some_and(|l| sp.correct(l, &word) == Some(true)) {
            return self.info(format!("'{word}' is already spelled right"));
        }
        match sp.add_word(&word) {
            Ok(Some(p)) => self.info(format!("Added '{word}' to your words ({})", p.display())),
            Ok(None) => self.info(format!("Added '{word}' to your words (this session)")),
            Err(e) => self.error(format!("Can't add the word: {e}")),
        }
    }
}
