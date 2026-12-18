//! Offline spell checking for the text boxes: which words are prose (pure, tested),
//! the checkers (Windows' Spell Checking API, Hunspell dictionaries through `spellbook`),
//! a per-word cache, and the writer that turns the marked underline into an undercurl.
//! Nothing here touches the network.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

/// Decides whether a word is spelled right in one language.
pub trait Checker: Send + Sync {
    fn check(&self, word: &str) -> bool;
}

/// Detection needs at least this many checkable words…
pub const DETECT_MIN_WORDS: usize = 8;
/// …and the winner at most 1/DETECT_LEAD of the runner-up's errors (a clear lead).
pub const DETECT_LEAD: usize = 2;
/// Detection looks at no more words than this (the start of a long text is enough).
pub const DETECT_MAX_WORDS: usize = 400;
/// Most languages taken from the system's list.
pub const MAX_LANGUAGES: usize = 4;

/// The language of a text, from the errors each language finds in its `words`
/// checkable words: the one with the fewest, if there are enough words and its lead is
/// clear. None: undecided (the caller uses the first language of the list).
pub fn pick_language(errors: &[usize], words: usize) -> Option<usize> {
    if words < DETECT_MIN_WORDS || errors.is_empty() {
        return None;
    }
    // the first of equals wins the minimum; the lead check then refuses a tie
    let best = (0..errors.len()).min_by_key(|&i| errors[i])?;
    let runner = (0..errors.len()).filter(|&i| i != best).map(|i| errors[i]).min();
    match runner {
        None => Some(best),
        Some(r) => (errors[best] < r && errors[best] * DETECT_LEAD <= r).then_some(best),
    }
}

/// Which language checks a text box: detected (Auto), one picked with Ctrl+T, or none.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Choice {
    Auto,
    Lang(String),
    Off,
}

impl Choice {
    /// Ctrl+T: Auto → each language in list order → Off → Auto. A language no longer in
    /// the list continues with the first one.
    pub fn next(&self, langs: &[String]) -> Choice {
        match self {
            Choice::Auto => langs.first().map_or(Choice::Off, |l| Choice::Lang(l.clone())),
            Choice::Lang(l) => match langs.iter().position(|x| x == l) {
                Some(i) if i + 1 < langs.len() => Choice::Lang(langs[i + 1].clone()),
                Some(_) => Choice::Off,
                None => Choice::Auto.next(langs),
            },
            Choice::Off => Choice::Auto,
        }
    }
    /// As saved per issue (Auto is not saved).
    pub fn saved(&self) -> Option<String> {
        match self {
            Choice::Auto => None,
            Choice::Lang(l) => Some(l.clone()),
            Choice::Off => Some("off".into()),
        }
    }
    pub fn from_saved(s: &str) -> Choice {
        if s == "off" { Choice::Off } else { Choice::Lang(s.to_string()) }
    }
}

/// Short names for the languages of a list: `de`, `en`; the full tag where two share
/// a language (`en-GB`, `en-US`).
pub fn short_name(lang: &str, langs: &[String]) -> String {
    let base = |l: &str| l.split(['-', '_']).next().unwrap_or(l).to_lowercase();
    let b = base(lang);
    if langs.iter().filter(|l| base(l) == b).count() > 1 { lang.to_string() } else { b }
}

/// The underline color that marks a misspelled word. The terminal writer recognizes it
/// and makes the underline curly (see `UndercurlWriter`).
pub const MARK: ratatui::style::Color = ratatui::style::Color::Rgb(0xf3, 0x8b, 0xa8);

/// Draw marks curly (`ESC[4:3m`) instead of straight; set from the config at startup.
pub static UNDERCURL: AtomicBool = AtomicBool::new(true);

/// Most cached words; the cache starts over beyond that.
const CACHE_MAX: usize = 20_000;

type Checkers = Arc<OnceLock<Vec<Box<dyn Checker>>>>;

/// The languages in order, one checker each (loaded in the background), and a cache of
/// the words already asked, per language.
pub struct Speller {
    langs: Vec<String>,
    checkers: Checkers,
    cache: RefCell<HashMap<(usize, String), bool>>,
    /// The personal word list: right in every language (`Alt+A` adds the word at the
    /// cursor). Kept in `words_path`, one word per line.
    own: RefCell<std::collections::HashSet<String>>,
    words_path: Option<PathBuf>,
}

/// The personal word list: `<config folder>/lazyissue/words.txt` (None in tests).
pub fn words_path() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    Some(dirs::config_dir()?.join(crate::cache::APP_DIR).join("words.txt"))
}

/// The words of a word list file: one per line; blank lines and `#` comments skipped.
pub fn read_words(text: &str) -> std::collections::HashSet<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(String::from).collect()
}

impl Speller {
    /// A speller with checkers that are ready now (tests).
    #[cfg(test)]
    pub fn ready(langs: &[&str], checkers: Vec<Box<dyn Checker>>) -> Self {
        let cell = OnceLock::new();
        let _ = cell.set(checkers);
        Self {
            langs: langs.iter().map(|l| l.to_string()).collect(),
            checkers: Arc::new(cell),
            cache: RefCell::default(),
            own: RefCell::default(),
            words_path: None,
        }
    }
    /// The personal word list: read from `path` (missing: empty); added words go there.
    pub fn with_words(mut self, path: Option<PathBuf>) -> Self {
        let text = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        self.own = RefCell::new(read_words(&text));
        self.words_path = path;
        self
    }
    /// Is the word on the personal list? A word listed in lowercase also counts with
    /// a capital first letter (at the start of a sentence).
    fn listed(&self, word: &str) -> bool {
        let own = self.own.borrow();
        own.contains(word) || {
            let mut c = word.chars();
            c.next().is_some_and(char::is_uppercase) && c.all(|c| !c.is_uppercase()) && own.contains(&word.to_lowercase())
        }
    }
    /// Put a word on the personal list (and into its file). Returns where it went.
    pub fn add_word(&self, word: &str) -> Result<Option<PathBuf>, String> {
        let word = word.trim();
        if word.is_empty() || word.contains(char::is_whitespace) {
            return Err(format!("not a single word: '{word}'"));
        }
        if let Some(p) = &self.words_path {
            if let Some(dir) = p.parent() {
                std::fs::create_dir_all(dir).map_err(|e| format!("can't create {}: {e}", dir.display()))?;
            }
            // appended: a file the user edited keeps its order and comments
            let mut f = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(p)
                .map_err(|e| format!("can't write {}: {e}", p.display()))?;
            let starts_new_line = std::fs::read(p).map_or(true, |b| b.is_empty() || b.ends_with(b"\n"));
            let line = if starts_new_line { format!("{word}\n") } else { format!("\n{word}\n") };
            f.write_all(line.as_bytes()).map_err(|e| format!("can't write {}: {e}", p.display()))?;
        }
        self.own.borrow_mut().insert(word.to_string());
        Ok(self.words_path.clone())
    }
    /// A speller whose checkers (one per language, in order) are built in a background
    /// thread: until they are there, nothing is marked or detected.
    fn loading(langs: Vec<String>, build: impl FnOnce() -> Vec<Box<dyn Checker>> + Send + 'static) -> Self {
        let checkers: Checkers = Arc::default();
        let c = checkers.clone();
        let _ = std::thread::Builder::new().name("spell-load".into()).spawn(move || {
            let _ = c.set(build());
        });
        Self { langs, checkers, cache: RefCell::default(), own: RefCell::default(), words_path: None }
    }
    /// The languages, in the order of the list.
    pub fn languages(&self) -> &[String] {
        &self.langs
    }
    pub fn ready_now(&self) -> bool {
        self.checkers.get().is_some()
    }
    /// Is the word right in language `lang`? None while the checkers load.
    pub fn correct(&self, lang: usize, word: &str) -> Option<bool> {
        let checker = self.checkers.get()?.get(lang)?;
        if self.listed(word) {
            return Some(true);
        }
        let key = (lang, word.to_string());
        if let Some(&ok) = self.cache.borrow().get(&key) {
            return Some(ok);
        }
        let ok = checker.check(word);
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= CACHE_MAX {
            cache.clear();
        }
        cache.insert(key, ok);
        Some(ok)
    }
    /// The words of `chars` misspelled in `lang` that touch `visible` (char positions).
    /// The word that ends at the cursor is being typed: not marked yet.
    pub fn misspelled(&self, lang: usize, chars: &[char], visible: Range<usize>, cursor: Option<usize>) -> Vec<Range<usize>> {
        if !self.ready_now() {
            return Vec::new();
        }
        words(chars)
            .into_iter()
            .filter(|w| w.start < visible.end && w.end > visible.start)
            .filter(|w| Some(w.end) != cursor)
            .filter(|w| self.correct(lang, &chars[w.clone()].iter().collect::<String>()) == Some(false))
            .collect()
    }
    /// The language of a text (index into `languages`), if it is clear: see `pick_language`.
    pub fn detect(&self, chars: &[char]) -> Option<usize> {
        if !self.ready_now() {
            return None;
        }
        let ws: Vec<String> = words(chars).into_iter().take(DETECT_MAX_WORDS).map(|w| chars[w].iter().collect()).collect();
        let errors: Vec<usize> =
            (0..self.langs.len()).map(|l| ws.iter().filter(|w| self.correct(l, w) == Some(false)).count()).collect();
        pick_language(&errors, ws.len())
    }
}

// ---------------------------------------------------------------------------------------
// Which words are prose

/// The words of a text that are worth checking, as char ranges. Skipped: code (inline
/// and fenced), HTML comments and tags, URLs, `@mentions`, `#123`, issue keys, words
/// with digits, `_` or inner capitals, all-caps words, file names and paths, link targets,
/// single letters. Hyphenated words come as their parts.
pub fn words(chars: &[char]) -> Vec<Range<usize>> {
    let mut out = Vec::new();
    let mut fence = false;
    let mut comment = false;
    let mut start = 0;
    while start <= chars.len() {
        let end = (start..chars.len()).find(|&i| chars[i] == '\n').unwrap_or(chars.len());
        let line = &chars[start..end];
        let trimmed: String = line.iter().skip_while(|c| c.is_whitespace()).take(3).collect();
        if trimmed == "```" || trimmed == "~~~" {
            fence = !fence;
        } else if !fence {
            line_words(chars, start, end, &mut comment, &mut out);
        }
        start = end + 1;
    }
    out
}

/// The words of one line (`chars[start..end]`); `comment`: inside `<!-- … -->`.
fn line_words(chars: &[char], start: usize, end: usize, comment: &mut bool, out: &mut Vec<Range<usize>>) {
    let at = |i: usize, s: &str| s.chars().enumerate().all(|(k, c)| chars.get(i + k) == Some(&c)) && i + s.chars().count() <= end;
    let mut i = start;
    let mut tok = None::<usize>;
    let mut code = false;
    while i <= end {
        if *comment {
            if at(i, "-->") {
                *comment = false;
                i += 3;
            } else {
                i += 1;
            }
            continue;
        }
        let c = if i < end { Some(chars[i]) } else { None };
        // a token ends at whitespace, the line end, a backtick or a comment / tag start
        let tag = c == Some('<') && chars.get(i + 1).is_some_and(|n| n.is_alphabetic() || *n == '/' || *n == '!');
        let stop = c.is_none_or(|c| c.is_whitespace() || c == '`') || tag;
        if stop
            && let Some(s) = tok.take()
            && !code
        {
            token_words(chars, s, i, out);
        }
        match c {
            None => break,
            Some('`') => {
                // a run of backticks opens or closes code (unclosed: to the line's end)
                while i < end && chars[i] == '`' {
                    i += 1;
                }
                code = !code;
                continue;
            }
            Some(_) if tag && !code => {
                if at(i, "<!--") {
                    *comment = true;
                    i += 4;
                } else {
                    // a tag: up to its `>` (or the line's end)
                    i = (i..end).find(|&k| chars[k] == '>').map_or(end, |k| k + 1);
                }
                continue;
            }
            Some(c) if !c.is_whitespace() && tok.is_none() => tok = Some(i),
            _ => {}
        }
        i += 1;
    }
}

/// The words of one whitespace-free token `chars[s..e]`.
fn token_words(chars: &[char], s: usize, e: usize, out: &mut Vec<Range<usize>>) {
    let mut tok: String = chars[s..e].iter().collect();
    // a markdown link: its text is prose, its target (from `](`) is not
    let e = match tok.find("](") {
        Some(b) => {
            tok.truncate(b);
            s + tok.chars().count()
        }
        None => e,
    };
    let lower = tok.to_lowercase();
    if lower.contains("://") || lower.contains("www.") || lower.starts_with("mailto:") {
        return;
    }
    // leading markdown and punctuation (`[`, `(`, `*`, `"` …), but not `@` / `#`
    let mut a = s;
    while a < e && !chars[a].is_alphanumeric() && !matches!(chars[a], '@' | '#') {
        a += 1;
    }
    if a < e && matches!(chars[a], '@' | '#') {
        return;
    }
    let mut b = e;
    while b > a && !chars[b - 1].is_alphanumeric() {
        b -= 1;
    }
    if a >= b {
        return;
    }
    let core = &chars[a..b];
    // code-ish: digits, paths, file names, identifiers
    if core.iter().any(|c| c.is_numeric() || "_./\\=<>{}[]()|:;@#$%^&*+~!?,\"".contains(*c)) {
        return;
    }
    // hyphenated words: part by part
    let mut p = a;
    for (k, c) in core.iter().copied().enumerate().chain(std::iter::once((core.len(), '-'))) {
        if c == '-' {
            word(chars, p, a + k, out);
            p = a + k + 1;
        }
    }
}

/// One word `chars[s..e]` (apostrophes at its ends dropped), if it is worth checking.
fn word(chars: &[char], mut s: usize, mut e: usize, out: &mut Vec<Range<usize>>) {
    let apos = |c: char| c == '\'' || c == '’';
    while s < e && apos(chars[s]) {
        s += 1;
    }
    while e > s && apos(chars[e - 1]) {
        e -= 1;
    }
    let w = &chars[s..e];
    if w.iter().filter(|c| c.is_alphabetic()).count() < 2 || !w.iter().all(|&c| c.is_alphabetic() || apos(c)) {
        return;
    }
    // inner capitals (GitHub, iPhone) and all caps (API): names and acronyms
    if w.iter().skip(1).any(|c| c.is_uppercase()) {
        return;
    }
    out.push(s..e);
}

// ---------------------------------------------------------------------------------------
// Languages and dictionaries

/// `de_DE.UTF-8`, `de-de` → `de-DE`; `C` / `POSIX` / empty → None.
pub fn normalize(lang: &str) -> Option<String> {
    let l = lang.split(['.', '@']).next()?.trim();
    if l.is_empty() || l == "C" || l == "POSIX" {
        return None;
    }
    let mut parts = l.split(['_', '-']);
    let base = parts.next()?.to_lowercase();
    if base.is_empty() || !base.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let rest: Vec<String> = parts.map(|p| if p.len() == 2 { p.to_uppercase() } else { p.to_string() }).collect();
    Some(std::iter::once(base).chain(rest).collect::<Vec<_>>().join("-"))
}

/// The tags to try for `lang`, best first: itself, the user's other variants of the
/// language (`wanted`, in order: `en-DE` → `en-GB` when that is on the list too), the
/// bare language (`de`), its main variant (`de-DE`), the United States one (`en-US`).
pub fn variants(lang: &str, wanted: &[String]) -> Vec<String> {
    let base = |l: &str| l.split(['-', '_']).next().unwrap_or(l).to_lowercase();
    let b = base(lang);
    let mut v = vec![lang.to_string()];
    v.extend(wanted.iter().filter(|w| base(w) == b).cloned());
    v.extend([b.clone(), format!("{b}-{}", b.to_uppercase()), format!("{b}-US")]);
    let mut out: Vec<String> = Vec::new();
    for t in v {
        if !out.iter().any(|o| o.eq_ignore_ascii_case(&t)) {
            out.push(t);
        }
    }
    out
}

/// The language among `available` that checks `lang`: the first of its `variants`
/// that is there (any case), else any variant of the same language.
#[cfg_attr(not(any(windows, test)), allow(dead_code))]
pub fn same_language(lang: &str, wanted: &[String], available: &[String]) -> Option<String> {
    let base = |l: &str| l.split(['-', '_']).next().unwrap_or(l).to_lowercase();
    variants(lang, wanted)
        .iter()
        .find_map(|v| available.iter().find(|a| a.eq_ignore_ascii_case(v)))
        .or_else(|| available.iter().find(|a| base(a) == base(lang)))
        .cloned()
}

/// The system's preferred languages, in order, without repeats. Windows: the list in
/// Settings → Language, else the user locale. Elsewhere: `LANGUAGE` (`de:en`), then
/// `LC_ALL`, `LC_MESSAGES`, `LANG`. Nothing usable: `en-US`.
pub fn system_languages() -> Vec<String> {
    #[cfg(windows)]
    let raw: Vec<String> = {
        let p = win::preferred();
        if p.is_empty() { system_language().into_iter().collect() } else { p }
    };
    #[cfg(not(windows))]
    let raw: Vec<String> = {
        let env = |v: &str| std::env::var(v).ok().filter(|s| !s.is_empty());
        let mut r: Vec<String> = env("LANGUAGE").map(|l| l.split(':').map(str::to_string).collect()).unwrap_or_default();
        r.extend(["LC_ALL", "LC_MESSAGES", "LANG"].iter().filter_map(|v| env(v)));
        r
    };
    ordered_languages(&raw)
}

/// Language names from the system, normalized, in order, without repeats; `en-US` if
/// none is usable.
pub fn ordered_languages(raw: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for l in raw.iter().filter_map(|l| normalize(l)) {
        if !out.contains(&l) {
            out.push(l);
        }
    }
    if out.is_empty() {
        out.push("en-US".into());
    }
    out
}

/// The user's Windows locale (`de-DE`).
#[cfg(windows)]
fn system_language() -> Option<String> {
    let mut buf = [0u16; 85];
    // SAFETY: the buffer is LOCALE_NAME_MAX_LENGTH long, the call writes at most that.
    let n = unsafe { windows::Win32::Globalization::GetUserDefaultLocaleName(&mut buf) };
    if n <= 1 {
        return None;
    }
    normalize(&String::from_utf16_lossy(&buf[..n as usize - 1]))
}

/// The configured folders, then those that usually hold Hunspell dictionaries.
pub fn hunspell_dirs(extra: &[PathBuf]) -> Vec<PathBuf> {
    // `~/…` from the config: in the home folder
    let home = dirs::home_dir();
    let mut v: Vec<PathBuf> = extra
        .iter()
        .map(|p| match (p.strip_prefix("~"), &home) {
            (Ok(rest), Some(h)) => h.join(rest),
            _ => p.clone(),
        })
        .collect();
    v.extend(
        ["/usr/share/hunspell", "/usr/share/myspell", "/usr/share/myspell/dicts", "/usr/local/share/hunspell", "/Library/Spelling"]
            .iter()
            .map(PathBuf::from),
    );
    if let Some(h) = &home {
        v.push(h.join("Library/Spelling"));
    }
    if let Some(d) = dirs::data_dir() {
        v.push(d.join("hunspell"));
    }
    v
}

/// The `.aff` and `.dic` file of a language (`de-DE` → `de_DE.aff`; `de` → `de.aff`,
/// else the first `de_*.aff`) in the first folder that has it.
pub fn find_hunspell(lang: &str, dirs: &[PathBuf]) -> Option<(PathBuf, PathBuf)> {
    let name = lang.replace('-', "_");
    let pair = |dir: &Path, stem: &str| {
        let (a, d) = (dir.join(format!("{stem}.aff")), dir.join(format!("{stem}.dic")));
        (a.is_file() && d.is_file()).then_some((a, d))
    };
    for dir in dirs {
        if let Some(p) = pair(dir, &name).or_else(|| pair(dir, lang)) {
            return Some(p);
        }
        if !name.contains('_') {
            let Ok(rd) = std::fs::read_dir(dir) else { continue };
            let mut stems: Vec<String> = rd
                .filter_map(|e| e.ok()?.file_name().into_string().ok())
                .filter_map(|f| f.strip_suffix(".aff").map(str::to_string))
                .filter(|s| s.split(['_', '-']).next() == Some(name.as_str()))
                .collect();
            stems.sort();
            if let Some(p) = stems.iter().find_map(|s| pair(dir, s)) {
                return Some(p);
            }
        }
    }
    None
}

/// A Hunspell dictionary.
struct Hunspell(spellbook::Dictionary);

impl Checker for Hunspell {
    fn check(&self, word: &str) -> bool {
        self.0.check(word)
    }
}

fn load_hunspell(aff: &Path, dic: &Path) -> Result<Hunspell, String> {
    let read = |p: &Path| std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("{}: {e}", p.display()));
    let d = spellbook::Dictionary::new(&read(aff)?, &read(dic)?).map_err(|e| format!("{}: {e}", aff.display()))?;
    Ok(Hunspell(d))
}

// ---------------------------------------------------------------------------------------
// Windows: the Spell Checking API, in a thread of its own

#[cfg(windows)]
mod win {
    use super::Checker;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};
    use windows::Win32::Globalization::{ISpellChecker, ISpellCheckerFactory, ISpellingError, SpellCheckerFactory};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx};
    use windows::core::HSTRING;

    /// The channel to the spell checker thread: (checker, word) → right?
    type Channel = Arc<Mutex<(Sender<(usize, String)>, Receiver<bool>)>>;

    /// One language of the spell checker thread, asked one word at a time.
    pub struct WinChecker {
        ch: Channel,
        index: usize,
    }

    impl Checker for WinChecker {
        fn check(&self, word: &str) -> bool {
            let Ok(ch) = self.ch.lock() else { return true };
            // a thread that died: everything counts as right
            ch.0.send((self.index, word.to_string())).is_ok() && ch.1.recv().unwrap_or(true)
        }
    }

    /// The thread's checkers, for the languages asked for.
    pub struct WinThread {
        ch: Channel,
        /// Per language asked for: the checker's index and its language tag.
        picks: Vec<Option<(usize, String)>>,
    }

    impl WinThread {
        /// The checker for the `i`th language asked for, with the tag it checks.
        pub fn checker(&self, i: usize) -> Option<(String, WinChecker)> {
            let (index, tag) = self.picks.get(i)?.clone()?;
            Some((tag, WinChecker { ch: self.ch.clone(), index }))
        }
    }

    /// Start the thread with checkers for the languages Windows has (also another
    /// variant of a language). None: the thread didn't start or knows none of them.
    pub fn start(langs: &[String]) -> Option<WinThread> {
        let langs = langs.to_vec();
        let (ready_tx, ready_rx) = channel::<Vec<Option<(usize, String)>>>();
        let (word_tx, word_rx) = channel::<(usize, String)>();
        let (ok_tx, ok_rx) = channel::<bool>();
        std::thread::Builder::new()
            .name("spell-win".into())
            .spawn(move || {
                let (picks, checkers) = create(&langs);
                let _ = ready_tx.send(picks);
                if checkers.is_empty() {
                    return;
                }
                while let Ok((i, w)) = word_rx.recv() {
                    let ok = checkers.get(i).is_none_or(|c| right(c, &w));
                    if ok_tx.send(ok).is_err() {
                        break;
                    }
                }
            })
            .ok()?;
        let picks = ready_rx.recv().ok()?;
        picks.iter().any(Option::is_some).then(|| WinThread { ch: Arc::new(Mutex::new((word_tx, ok_rx))), picks })
    }

    /// Checkers for the languages, one per tag Windows has; per language its checker.
    #[allow(clippy::type_complexity)]
    fn create(langs: &[String]) -> (Vec<Option<(usize, String)>>, Vec<ISpellChecker>) {
        let mut checkers: Vec<(String, ISpellChecker)> = Vec::new();
        // SAFETY: plain COM calls on this thread; it initializes COM for itself.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let Ok(factory) = CoCreateInstance::<_, ISpellCheckerFactory>(&SpellCheckerFactory, None, CLSCTX_INPROC_SERVER) else {
                return (vec![None; langs.len()], Vec::new());
            };
            let supported = supported(&factory);
            let picks = langs
                .iter()
                .map(|l| {
                    // the language itself, else another variant of it (en-DE → en-GB)
                    let pick = super::same_language(l, langs, &supported)?;
                    if let Some(i) = checkers.iter().position(|(t, _)| *t == pick) {
                        return Some((i, pick));
                    }
                    let tag = HSTRING::from(pick.as_str());
                    if !factory.IsSupported(&tag).is_ok_and(|b| b.as_bool()) {
                        return None;
                    }
                    let c = factory.CreateSpellChecker(&tag).ok()?;
                    checkers.push((pick.clone(), c));
                    Some((checkers.len() - 1, pick))
                })
                .collect();
            (picks, checkers.into_iter().map(|(_, c)| c).collect())
        }
    }

    /// The languages Windows can check.
    fn supported(factory: &ISpellCheckerFactory) -> Vec<String> {
        let mut out = Vec::new();
        // SAFETY: each string the enumerator hands out is ours to free.
        unsafe {
            let Ok(e) = factory.SupportedLanguages() else { return out };
            loop {
                let mut s = [windows::core::PWSTR::null()];
                let mut n = 0u32;
                if e.Next(&mut s, Some(&mut n)) != windows::core::HRESULT(0) || n == 0 || s[0].is_null() {
                    break;
                }
                if let Ok(t) = s[0].to_string() {
                    out.push(t);
                }
                windows::Win32::System::Com::CoTaskMemFree(Some(s[0].0 as *const _));
            }
        }
        out
    }

    /// No spelling error reported for the word.
    fn right(c: &ISpellChecker, word: &str) -> bool {
        // SAFETY: COM calls on the thread that created the checker.
        unsafe {
            let Ok(errors) = c.Check(&HSTRING::from(word)) else { return true };
            let mut e: Option<ISpellingError> = None;
            let _ = errors.Next(&mut e);
            e.is_none()
        }
    }

    /// The user's preferred languages in the order of Settings → Language (works
    /// without an app package).
    pub fn preferred() -> Vec<String> {
        windows::System::UserProfile::GlobalizationPreferences::Languages()
            .map(|v| v.into_iter().map(|s| s.to_string_lossy()).collect())
            .unwrap_or_default()
    }
}

// ---------------------------------------------------------------------------------------
// Setting up

/// `[spell]` from the config files.
#[derive(Debug, Clone, Default, PartialEq, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SpellConfig {
    /// On unless set to false (then no warnings either).
    pub enabled: Option<bool>,
    /// Language tags (`en-US`, `de-DE`), in order. Default: the system's preferred languages.
    pub languages: Option<Vec<String>>,
    /// More folders with Hunspell dictionaries (`xx_YY.aff` + `xx_YY.dic`).
    #[serde(default)]
    pub dictionaries: Vec<PathBuf>,
    /// `curly` (default) or `straight`.
    #[serde(default)]
    pub underline: Underline,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Underline {
    #[default]
    Curly,
    Straight,
}

/// What checks a language.
enum Source {
    #[cfg(windows)]
    Win(win::WinChecker),
    Hunspell(PathBuf, PathBuf),
}

/// The speller the config asks for, and warnings for the start. Languages: the config's
/// list, else the system's preferred languages (at most `MAX_LANGUAGES`), each only if
/// a dictionary checks it (Windows' checker or a Hunspell file, also another variant of
/// the language); two that one dictionary checks count once. None found: no speller.
pub fn start(cfg: &SpellConfig) -> (Option<Speller>, Vec<String>) {
    if cfg.enabled == Some(false) {
        return (None, Vec::new());
    }
    UNDERCURL.store(cfg.underline == Underline::Curly, Ordering::Relaxed);
    let from_config = cfg.languages.is_some();
    let wanted: Vec<String> = match &cfg.languages {
        Some(l) => l.iter().map(|l| normalize(l).unwrap_or_else(|| l.clone())).collect(),
        None => system_languages(),
    };
    #[cfg(windows)]
    let win = win::start(&wanted);
    let dirs = hunspell_dirs(&cfg.dictionaries);
    let mut warnings = Vec::new();
    let mut langs: Vec<String> = Vec::new();
    let mut sources: Vec<Source> = Vec::new();
    #[allow(clippy::unused_enumerate_index)] // the index is used on Windows only
    for (_i, l) in wanted.iter().enumerate() {
        if !from_config && langs.len() >= MAX_LANGUAGES {
            break;
        }
        #[cfg(windows)]
        let found = win.as_ref().and_then(|w| w.checker(_i)).map(|(tag, c)| (tag, Source::Win(c)));
        #[cfg(not(windows))]
        let found: Option<(String, Source)> = None;
        // the language itself, else another variant of it (see `variants`)
        let base = l.split('-').next().unwrap_or(l);
        let found = found.or_else(|| {
            // a bare language (`de`) last: it takes any variant
            let exact = variants(l, &wanted).into_iter().filter(|v| v.contains(['-', '_']));
            let (aff, dic) = exact.chain([base.to_string()]).find_map(|v| find_hunspell(&v, &dirs))?;
            let stem = aff.file_stem()?.to_string_lossy().to_string();
            Some((normalize(&stem).unwrap_or(stem), Source::Hunspell(aff, dic)))
        });
        match found {
            Some((tag, _)) if langs.contains(&tag) => {}
            Some((tag, src)) => {
                langs.push(tag);
                sources.push(src);
            }
            None if from_config => warnings.push(format!("spell check: no dictionary for {l}")),
            None => {}
        }
    }
    if langs.is_empty() {
        let hint = if from_config { "" } else { " ([spell] languages in .lazyissue.local.toml)" };
        return (None, vec![format!("spell check off: no dictionary for {}{hint}", wanted.join(", "))]);
    }
    let speller = Speller::loading(langs, move || {
        sources
            .into_iter()
            .map(|s| -> Box<dyn Checker> {
                match s {
                    #[cfg(windows)]
                    Source::Win(c) => Box::new(c),
                    // a broken file: that language marks nothing (the start is long past)
                    Source::Hunspell(aff, dic) => match load_hunspell(&aff, &dic) {
                        Ok(h) => Box::new(h),
                        Err(_) => Box::new(AllRight),
                    },
                }
            })
            .collect()
    })
    .with_words(words_path());
    (Some(speller), warnings)
}

/// A checker that accepts every word (a dictionary that didn't load).
struct AllRight;

impl Checker for AllRight {
    fn check(&self, _: &str) -> bool {
        true
    }
}

// ---------------------------------------------------------------------------------------
// Curly underlines

/// Passes everything to the terminal; after an SGR sequence that sets the `MARK`
/// underline color it adds `ESC[4:3m` (undercurl). Another underline color while the
/// underline is on makes it straight again (`ESC[4m`).
pub struct UndercurlWriter<W: Write> {
    inner: W,
    /// 0: text, 1: after ESC, 2: inside `ESC[`.
    state: u8,
    params: Vec<u8>,
    underline: bool,
    curly: bool,
}

impl<W: Write> UndercurlWriter<W> {
    pub fn new(inner: W) -> Self {
        Self { inner, state: 0, params: Vec::new(), underline: false, curly: false }
    }
    /// What to add after a finished SGR sequence with these parameters.
    fn after_sgr(&mut self) -> Option<&'static [u8]> {
        let p = std::str::from_utf8(&self.params).unwrap_or("");
        match p {
            "" | "0" | "24" => {
                (self.underline, self.curly) = (false, false);
                None
            }
            "4" => {
                (self.underline, self.curly) = (true, false);
                None
            }
            _ if p.starts_with("4:") => {
                self.underline = p != "4:0";
                self.curly = p == "4:3";
                None
            }
            _ if p.starts_with("58;") || p == "59" => {
                let mark = match MARK {
                    ratatui::style::Color::Rgb(r, g, b) => format!("58;2;{r};{g};{b}"),
                    _ => String::new(),
                };
                if p == mark && self.underline && UNDERCURL.load(Ordering::Relaxed) {
                    self.curly = true;
                    Some(b"\x1b[4:3m")
                } else if p != mark && self.curly {
                    self.curly = false;
                    Some(b"\x1b[4m")
                } else {
                    None
                }
            }
            _ => None,
        }
    }
}

/// An underline color in the colon form of the standard (`58:2::r:g:b`, `58:5:n`)
/// instead of crossterm's `58;2;r;g;b`. A terminal that doesn't know underline colors
/// skips the colon form as one parameter; the semicolon form it reads as `58`, then
/// `2` = faint, and everything drawn after it stays faint.
fn colon_underline_color(params: &str) -> Option<String> {
    let rest = params.strip_prefix("58;")?;
    let parts: Vec<&str> = rest.split(';').collect();
    match parts.as_slice() {
        ["2", r, g, b] => Some(format!("58:2::{r}:{g}:{b}")),
        ["5", n] => Some(format!("58:5:{n}")),
        _ => None,
    }
}

/// The longest CSI sequence held back; a longer one goes out unchanged.
const MAX_CSI: usize = 256;

impl<W: Write> Write for UndercurlWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        // Text goes through in runs; an escape sequence is held until it is complete,
        // so it can be rewritten (it may come split across writes).
        let mut from = 0;
        for (i, &b) in buf.iter().enumerate() {
            match self.state {
                0 if b == 0x1b => {
                    self.inner.write_all(&buf[from..i])?;
                    from = i + 1;
                    self.state = 1;
                }
                0 => {}
                1 if b == b'[' => {
                    from = i + 1;
                    self.state = 2;
                    self.params.clear();
                }
                1 => {
                    // another escape (not CSI): out unchanged
                    self.inner.write_all(b"\x1b")?;
                    if b == 0x1b {
                        from = i + 1;
                    } else {
                        from = i;
                        self.state = 0;
                    }
                }
                _ if (0x40..=0x7e).contains(&b) => {
                    from = i + 1;
                    self.state = 0;
                    let params = std::str::from_utf8(&self.params).unwrap_or("").to_string();
                    let rewritten = if b == b'm' { colon_underline_color(&params) } else { None };
                    self.inner.write_all(b"\x1b[")?;
                    self.inner.write_all(rewritten.as_deref().unwrap_or(&params).as_bytes())?;
                    self.inner.write_all(&[b])?;
                    if b == b'm'
                        && let Some(extra) = self.after_sgr()
                    {
                        self.inner.write_all(extra)?;
                    }
                }
                _ => {
                    self.params.push(b);
                    from = i + 1;
                    if self.params.len() > MAX_CSI {
                        self.inner.write_all(b"\x1b[")?;
                        self.inner.write_all(&self.params)?;
                        self.params.clear();
                        self.state = 0;
                    }
                }
            }
        }
        if self.state == 0 {
            self.inner.write_all(&buf[from..])?;
        }
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        words(&chars).into_iter().map(|r| chars[r].iter().collect()).collect()
    }

    #[test]
    fn prose_words_only() {
        assert_eq!(found("Hello, wrold! It's fine."), ["Hello", "wrold", "It's", "fine"]);
        assert_eq!(found("see `some_code here` and ```x``` done"), ["see", "and", "done"]);
        assert_eq!(found("unclosed `code runs to the end\nnext line"), ["unclosed", "next", "line"]);
        assert_eq!(found("text\n```rust\nlet speling = 1;\n```\nafter"), ["text", "after"]);
        assert_eq!(found("go to https://example.com/pathh or www.example.com now"), ["go", "to", "or", "now"]);
        assert_eq!(found("thanks @someuser for #123 and PROJ-123 and OTHER-7"), ["thanks", "for", "and", "and"]);
        assert_eq!(found("GitHub iPhone API v2 abc123 snake_case main.rs src/app"), Vec::<String>::new());
        assert_eq!(found("a well-known thing"), ["well", "known", "thing"]);
        assert_eq!(found("[the docs](https://example.com/x) say"), ["the", "docs", "say"]);
        assert_eq!(found("**bold** _it_ (paren) \"quoted\""), ["bold", "it", "paren", "quoted"]);
        assert_eq!(found("<!-- hidden\nstill hidden --> shown <br/> <b>tag</b>"), ["shown", "tag"]);
        assert_eq!(found("Übergröße straße"), ["Übergröße", "straße"]);
        assert_eq!(found("- [ ] item one\n# Heading"), ["item", "one", "Heading"]);
    }

    #[test]
    fn ranges_are_char_positions() {
        let chars: Vec<char> = "äö wrold".chars().collect();
        assert_eq!(words(&chars), vec![0..2, 3..8]);
    }

    /// A fake checker: knows a fixed list, counts the questions.
    struct Known(Vec<&'static str>, Arc<std::sync::atomic::AtomicUsize>);
    impl Checker for Known {
        fn check(&self, w: &str) -> bool {
            self.1.fetch_add(1, Ordering::Relaxed);
            self.0.contains(&w)
        }
    }

    #[test]
    fn misspelled_visible_words_cached_not_while_typing() {
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let s = Speller::ready(&["xx"], vec![Box::new(Known(vec!["the", "cat", "sat"], asked.clone()))]);
        let chars: Vec<char> = "the cat sta on teh mat".chars().collect();
        let all = s.misspelled(0, &chars, 0..chars.len(), None);
        let bad: Vec<String> = all.iter().map(|r| chars[r.clone()].iter().collect()).collect();
        assert_eq!(bad, ["sta", "on", "teh", "mat"]);
        // only the visible part
        assert_eq!(s.misspelled(0, &chars, 0..9, None), vec![8..11]);
        // the word at the cursor is being typed
        assert_eq!(s.misspelled(0, &chars, 0..11, Some(11)), Vec::<Range<usize>>::new());
        // every word asked once
        let n = asked.load(Ordering::Relaxed);
        s.misspelled(0, &chars, 0..chars.len(), None);
        assert_eq!(asked.load(Ordering::Relaxed), n);
        assert_eq!(n, 6);
    }

    /// Only the chosen language checks: a word of the other language is an error.
    #[test]
    fn one_language_checks() {
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let s = Speller::ready(&["aa-AA", "bb-BB"], vec![Box::new(Known(vec!["house"], n.clone())), Box::new(Known(vec!["haus"], n))]);
        assert_eq!((s.correct(0, "house"), s.correct(0, "haus")), (Some(true), Some(false)));
        assert_eq!((s.correct(1, "house"), s.correct(1, "haus")), (Some(false), Some(true)));
    }

    #[test]
    fn detection_rule() {
        let m = DETECT_MIN_WORDS;
        assert_eq!(pick_language(&[0, 9], m), Some(0));
        assert_eq!(pick_language(&[9, 0], m), Some(1));
        assert_eq!(pick_language(&[0, 9], m - 1), None, "too few words");
        assert_eq!(pick_language(&[3, 3], 20), None, "a tie");
        assert_eq!(pick_language(&[3, 5], 20), None, "no clear lead");
        assert_eq!(pick_language(&[3, 6], 20), Some(0), "half the errors");
        assert_eq!(pick_language(&[5, 2, 4], 20), Some(1), "runner-up 4");
        assert_eq!(pick_language(&[5, 2, 3], 20), None, "runner-up 3");
        assert_eq!(pick_language(&[0], m), Some(0));
        assert_eq!(pick_language(&[], 50), None);
    }

    /// Two made-up language sets: the text's language is found, short texts are not.
    #[test]
    fn detects_the_language_of_a_text() {
        let n = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let aa = Known(vec!["the", "cat", "sat", "on", "a", "mat", "and", "looked", "at", "dog", "house"], n.clone());
        let bb = Known(vec!["die", "katze", "sass", "auf", "der", "matte", "und", "sah", "den", "hund", "haus"], n.clone());
        let s = Speller::ready(&["aa-AA", "bb-BB"], vec![Box::new(aa), Box::new(bb)]);
        let text = |t: &str| t.chars().collect::<Vec<char>>();
        assert_eq!(s.detect(&text("the cat sat on the mat and looked at the dog")), Some(0));
        assert_eq!(s.detect(&text("die katze sass auf der matte und sah den hund an")), Some(1));
        assert_eq!(s.detect(&text("the cat sat")), None);
        // a mix: no clear lead
        assert_eq!(s.detect(&text("the cat sat on die matte und sah den dog")), None);
        let p = Speller::ready(&["pp"], vec![Box::new(Known(vec![], n))]);
        assert_eq!(p.languages(), ["pp"]);
    }

    /// Ctrl+T: Auto → languages in order → Off → Auto; saved form per issue.
    #[test]
    fn choice_cycle_and_saved_form() {
        let langs = vec!["aa-AA".to_string(), "bb-BB".to_string(), "cc".to_string()];
        let mut c = Choice::Auto;
        let mut seen = Vec::new();
        for _ in 0..6 {
            c = c.next(&langs);
            seen.push(c.clone());
        }
        let l = |s: &str| Choice::Lang(s.into());
        assert_eq!(seen, [l("aa-AA"), l("bb-BB"), l("cc"), Choice::Off, Choice::Auto, l("aa-AA")]);
        assert_eq!(l("gone").next(&langs), l("aa-AA"));
        assert_eq!(Choice::Auto.next(&[]), Choice::Off);
        assert_eq!(Choice::Auto.saved(), None);
        for c in [l("bb-BB"), Choice::Off] {
            assert_eq!(Choice::from_saved(&c.saved().unwrap()), c);
        }
        assert_eq!(short_name("bb-BB", &langs), "bb");
        let two = vec!["aa-AA".to_string(), "aa-ZZ".to_string()];
        assert_eq!(short_name("aa-ZZ", &two), "aa-ZZ");
    }
    #[test]
    fn language_names() {
        assert_eq!(normalize("de_DE.UTF-8").as_deref(), Some("de-DE"));
        assert_eq!(normalize("en-us").as_deref(), Some("en-US"));
        assert_eq!(normalize("fr").as_deref(), Some("fr"));
        assert_eq!(normalize("C.UTF-8"), None);
        assert_eq!(normalize("POSIX"), None);
        let raw = |v: &[&str]| ordered_languages(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(raw(&["xx_YY.UTF-8", "zz", "xx-yy", "C"]), ["xx-YY", "zz"]);
        assert_eq!(raw(&["C", "POSIX"]), ["en-US"]);
        let have = vec!["fr-FR".to_string(), "en-GB".to_string(), "en-US".to_string()];
        assert_eq!(same_language("en-us", &[], &have).as_deref(), Some("en-US"));
        assert_eq!(same_language("en-DE", &[], &have).as_deref(), Some("en-US"), "the US variant before others");
        let wanted = vec!["en-DE".to_string(), "en-GB".to_string()];
        assert_eq!(same_language("en-DE", &wanted, &have).as_deref(), Some("en-GB"), "a variant the user listed");
        let have2 = vec!["fr-CA".to_string(), "fr-FR".to_string(), "fr-BE".to_string()];
        assert_eq!(same_language("fr-CH", &[], &have2).as_deref(), Some("fr-FR"), "the main variant");
        assert_eq!(variants("xx-QQ", &["zz".into(), "xx-RR".into()]), ["xx-QQ", "xx-RR", "xx", "xx-XX", "xx-US"]);
        assert_eq!(same_language("de-DE", &[], &have), None);
    }

    /// A made-up Hunspell dictionary in a temp folder: found by language and checked.
    #[test]
    fn hunspell_dictionary_found_and_used() {
        let d = std::env::temp_dir().join(format!("ls-spell-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("xx_YY.aff"), "SET UTF-8\nSFX S Y 1\nSFX S 0 s .\n").unwrap();
        std::fs::write(d.join("xx_YY.dic"), "2\nissue/S\nboard\n").unwrap();
        let dirs = vec![d.clone()];
        let (aff, dic) = find_hunspell("xx-YY", &dirs).unwrap();
        assert_eq!(find_hunspell("xx", &dirs), Some((aff.clone(), dic.clone())));
        assert_eq!(find_hunspell("zz-ZZ", &dirs), None);
        let h = load_hunspell(&aff, &dic).unwrap();
        assert!(h.check("issue") && h.check("issues") && h.check("board"));
        assert!(!h.check("isue") && !h.check("boards"));
        // the config path: languages without a dictionary are named
        let cfg = SpellConfig { languages: Some(vec!["xx_YY".into(), "zz-ZZ".into()]), dictionaries: dirs, ..Default::default() };
        let (_, warnings) = start(&cfg);
        assert_eq!(warnings, ["spell check: no dictionary for zz-ZZ"]);
        let cfg = SpellConfig { languages: Some(vec!["zz-ZZ".into()]), ..Default::default() };
        let (s, warnings) = start(&cfg);
        assert!(s.is_none());
        assert_eq!(warnings, ["spell check off: no dictionary for zz-ZZ"]);
        let off = SpellConfig { enabled: Some(false), ..Default::default() };
        assert!(start(&off).0.is_none() && start(&off).1.is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn undercurl_after_the_mark_only() {
        let run = |chunks: &[&[u8]]| {
            let mut w = UndercurlWriter::new(Vec::new());
            for c in chunks {
                w.write_all(c).unwrap();
            }
            String::from_utf8(w.inner).unwrap()
        };
        // crossterm writes underline colors with semicolons; they go out with colons
        let mark = "\x1b[58;2;243;139;168m";
        let out = "\x1b[58:2::243:139:168m";
        // underline on, then the mark: curly, right after the sequence
        assert_eq!(run(&[b"\x1b[4m", mark.as_bytes(), b"ab"]), format!("\x1b[4m{out}\x1b[4:3mab"));
        // split across writes, anywhere
        for at in 1..mark.len() {
            let (a, b) = mark.as_bytes().split_at(at);
            assert_eq!(run(&[b"\x1b[4m", a, b, b"x"]), format!("\x1b[4m{out}\x1b[4:3mx"), "split at {at}");
        }
        // another underline color while curly: straight again
        assert_eq!(run(&[b"\x1b[4m", mark.as_bytes(), b"\x1b[59mx"]), format!("\x1b[4m{out}\x1b[4:3m\x1b[59m\x1b[4mx"));
        // the mark without an underline (and other colors) adds nothing
        assert_eq!(run(&[mark.as_bytes(), b"\x1b[58;2;0;0;5m"]), format!("{out}\x1b[58:2::0:0:5m"));
        // underline off, then the mark: nothing
        assert_eq!(run(&[b"\x1b[4m\x1b[24m", mark.as_bytes()]), format!("\x1b[4m\x1b[24m{out}"));
    }

    /// The personal word list: read from its file (blank lines and `#` comments
    /// skipped), right in every language, a lowercase entry also capitalized; an added
    /// word is appended to the file (also one without a last newline).
    #[test]
    fn personal_word_list() {
        struct Only(&'static str);
        impl Checker for Only {
            fn check(&self, w: &str) -> bool {
                w == self.0
            }
        }
        let d = std::env::temp_dir().join(format!("ls-words-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let path = d.join("sub").join("words.txt");
        // no file yet: empty list, the folder is made on the first add
        let sp = Speller::ready(&["xx-YY", "zz-ZZ"], vec![Box::new(Only("house")), Box::new(Only("haus"))]).with_words(Some(path.clone()));
        assert_eq!(sp.correct(0, "Sixel"), Some(false));
        assert_eq!(sp.add_word("Sixel").unwrap().as_deref(), Some(path.as_path()));
        assert_eq!((sp.correct(0, "Sixel"), sp.correct(1, "Sixel")), (Some(true), Some(true)), "every language");
        assert_eq!(sp.correct(0, "sixel"), Some(false), "a capitalized entry stays capitalized");
        // a file edited by hand: no last newline, comments, blank lines
        std::fs::write(&path, "# my words\n\nSixel\nkitty").unwrap();
        let sp = Speller::ready(&["xx-YY"], vec![Box::new(Only("house"))]).with_words(Some(path.clone()));
        assert_eq!(sp.correct(0, "kitty"), Some(true));
        assert_eq!(sp.correct(0, "Kitty"), Some(true), "at the start of a sentence");
        assert_eq!(sp.correct(0, "KITTY"), Some(false));
        assert_eq!(sp.correct(0, "my"), Some(false), "comments are no words");
        sp.add_word("ratatui").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "# my words\n\nSixel\nkitty\nratatui\n");
        assert!(sp.add_word("two words").is_err() && sp.add_word(" ").is_err());
        // without a file (tests, no config folder): this session only
        let sp = Speller::ready(&["xx-YY"], vec![Box::new(Only("house"))]);
        assert_eq!(sp.add_word("Sixel").unwrap(), None);
        assert_eq!(sp.correct(0, "Sixel"), Some(true));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Underline colors go out in the colon form: a terminal that doesn't know them
    /// skips them instead of reading `2` as faint. Everything else passes unchanged.
    #[test]
    fn underline_colors_in_colon_form_rest_unchanged() {
        let run = |chunks: &[&[u8]]| {
            let mut w = UndercurlWriter::new(Vec::new());
            for c in chunks {
                w.write_all(c).unwrap();
            }
            String::from_utf8(w.inner).unwrap()
        };
        assert_eq!(colon_underline_color("58;2;1;2;3").as_deref(), Some("58:2::1:2:3"));
        assert_eq!(colon_underline_color("58;5;9").as_deref(), Some("58:5:9"));
        assert_eq!(colon_underline_color("38;2;1;2;3"), None);
        assert_eq!(colon_underline_color("58;2;1"), None);
        // foreground colors, cursor moves, other escapes, plain text, UTF-8: unchanged
        let other = "\x1b[38;2;205;214;244mtext ä ✓\x1b[2;5H\x1b[?25l\x1b7\x1b8\x1b[0m";
        assert_eq!(run(&[other.as_bytes()]), other);
        for at in 1..other.len() {
            let (a, b) = other.as_bytes().split_at(at);
            assert_eq!(run(&[a, b]), other, "split at {at}");
        }
        // the underline color reset stays as it is
        assert_eq!(run(&[b"\x1b[59m"]), "\x1b[59m");
    }
}

/// The real Windows spell checker and language list (local, no network):
/// `cargo test -- --ignored win_live --nocapture`.
#[cfg(all(test, windows))]
mod live {
    #[test]
    #[ignore]
    fn win_live() {
        let w = super::win::start(&["en-DE".into(), "en-US".into(), "xx-YY".into()]).unwrap();
        let (tag, c) = w.checker(0).unwrap();
        assert!(tag.starts_with("en-"), "{tag}");
        assert!(w.checker(1).is_some() && w.checker(2).is_none());
        use super::Checker;
        assert!(c.check("house") && c.check("doesn't"));
        assert!(!c.check("hosue"));
        println!("preferred: {:?}", super::win::preferred());
        println!("languages: {:?}", super::system_languages());
        let (s, warnings) = super::start(&Default::default());
        println!("checked: {:?} {warnings:?}", s.map(|s| s.languages().to_vec()));
    }
}
