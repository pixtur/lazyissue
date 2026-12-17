mod app;
mod attach;
mod backend;
mod cache;
mod complete;
mod config;
mod github;
mod jira;
mod model;
mod people;
mod setup;
mod spell;
mod theme;
mod wiki;
mod ui;

use anyhow::{Context, Result};
use app::{App, Msg};
use backend::{Backend, RemoteOp};
use github::{Client, GitHub};
/// The terminal: crossterm, through the writer that draws spelling marks curly.
type DefaultTerminal = ratatui::Terminal<ratatui::backend::CrosstermBackend<spell::UndercurlWriter<std::io::Stdout>>>;
use ratatui::crossterm::event::{self, DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture, Event, KeyEventKind};
use ratatui::crossterm::event::{KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags};
use ratatui::crossterm::execute;
use std::sync::atomic::{AtomicBool, Ordering};

/// Terminal accepted the Kitty keyboard protocol (Ctrl+Enter distinguishable).
pub static KITTY_KEYS: AtomicBool = AtomicBool::new(false);
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

/// From Cargo.toml — the single source of the version number.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "-V" || a == "--version") {
        println!("lazyissue {VERSION}");
        return Ok(());
    }
    if args.iter().any(|a| a == "-h" || a == "--help") {
        println!("lazyissue {VERSION}");
        println!("usage: lazyissue                         (config file; without one: pick or create a project)");
        println!("       lazyissue OWNER PROJECT_NUMBER     (a GitHub user or organization and project)");
        println!("       lazyissue OWNER                    (pick or create one of OWNER's projects)");
        println!("       lazyissue --init                   (pick or create a project, save it in a config file)");
        println!("       lazyissue --show-config            (print the config file in use and exit)");
        println!("config: {} and {} in this folder or above", config::SHARED_FILE, config::LOCAL_FILE);
        println!("token: $GITHUB_TOKEN / $GH_TOKEN or `gh auth token` (needs read:project, project scopes)");
        println!("       Jira: $JIRA_TOKEN or ~/.config/lazyissue/jira-token (personal access token)");
        println!("GP_NO_ICONS=1 disables Nerd Font icons");
        return Ok(());
    }
    let positional: Vec<&String> = args.iter().skip(1).filter(|a| !a.starts_with('-')).collect();
    let loaded = config::find(&std::env::current_dir()?)?;
    if args.iter().any(|a| a == "--show-config") {
        show_config(loaded.as_ref());
        return Ok(());
    }
    // Former names (lazysift, git-projector): move their folders once. Only on a real
    // start: --help, --version and --show-config change nothing. Before the token is read.
    cache::migrate();
    let init = args.iter().any(|a| a == "--init");
    let old_names = loaded.as_ref().map(|l| config::old_names(&l.files)).unwrap_or_default();
    let number = match positional.get(1) {
        Some(n) => Some(n.parse::<i64>().map_err(|_| anyhow::anyhow!("not a project number: {n}"))?),
        None => None,
    };
    // Arguments win over a config file; without either (or with --init, or an owner
    // alone) a short dialog picks or creates a project.
    let (target, display) = match (positional.first(), number, loaded) {
        (Some(org), Some(number), l) if !init => {
            (config::Target::GitHub { org: org.to_string(), number, fields: Default::default() }, l.map(|l| l.display).unwrap_or_default())
        }
        (None, _, Some(l)) if !init => (l.target, l.display),
        (owner, _, _) => {
            let dir = std::env::current_dir()?;
            let Some(target) = setup::run(&dir, owner.map(|o| o.to_string()))? else { return Ok(()) };
            // the display settings of a config file (also one just written)
            let display = config::find(&dir).ok().flatten().map(|l| l.display).unwrap_or_default();
            (target, display)
        }
    };

    let backend: Arc<dyn Backend> = match target {
        config::Target::GitHub { org, number, fields } => Arc::new(GitHub::new(Client::new(github::get_token()?), org, number, fields)),
        config::Target::Jira(cfg) => {
            // the url may come from a committed config: the token goes only to hosts the
            // user allowed (asked once per host)
            let hosts = jira::hosts_path().ok_or_else(|| anyhow::anyhow!("no config folder"))?;
            let (stdin, mut stdout) = (std::io::stdin(), std::io::stdout());
            let interactive = std::io::IsTerminal::is_terminal(&stdin) && std::io::IsTerminal::is_terminal(&stdout);
            let mut input = stdin.lock();
            let ask: Option<(&mut dyn std::io::BufRead, &mut dyn std::io::Write)> =
                if interactive { Some((&mut input, &mut stdout)) } else { None };
            jira::confirm_host(&cfg.url, &hosts, ask)?;
            Arc::new(jira::Jira::new(cfg, jira::get_token()?))
        }
    };
    let rt = tokio::runtime::Runtime::new()?;
    let (msg_tx, mut msg_rx) = unbounded_channel::<Msg>();
    let (op_tx, op_rx) = unbounded_channel::<RemoteOp>();

    // Sync worker: executes mutations strictly in order.
    let sync_stopped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    {
        let stopped = sync_stopped.clone();
        let backend = backend.clone();
        let tx = msg_tx.clone();
        rt.spawn(app::sync_worker(backend, op_rx, tx, stopped));
    }

    let cache_key = backend.cache_key();
    let (speller, spell_warnings) = spell::start(&display.spell);
    let mut app = App::new(backend, display, rt.handle().clone(), msg_tx, op_tx);
    app.spell = speller;
    app.sync_stopped = sync_stopped;
    if !old_names.is_empty() {
        app.info(format!(
            "lazysift is now lazyissue: rename {} (the old names still work)",
            old_names.iter().map(|n| format!("{n} → {}", n.replace(".lazysift", ".lazyissue"))).collect::<Vec<_>>().join(", ")
        ));
    }
    if !spell_warnings.is_empty() {
        app.error(spell_warnings.join(" · "));
    }
    app.reload();

    let mut terminal = init_terminal();
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // the UI thread ends: back to the normal screen first, so the message stays
        // readable (a background task's panic doesn't end the app: only logged)
        let ui = std::thread::current().name() == Some("main");
        if ui {
            restore_terminal();
        }
        let bt = std::backtrace::Backtrace::force_capture();
        let path = cache::crash_log_path();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .and_then(|mut f| std::io::Write::write_fmt(&mut f, format_args!("--- lazyissue {} crashed (unix time {secs})\n{info}\n{bt}\n", env!("CARGO_PKG_VERSION"))));
        if ui {
            prev_hook(info);
            eprintln!("\nlazyissue crashed. Details: {}", path.display());
        }
    }));
    let res = run(&mut terminal, &mut app, &mut msg_rx);
    restore_terminal();
    app.save_state();
    if let Some(p) = &app.project {
        cache::save(&cache_key, p);
    }
    res
}

/// `--show-config`: what lazyissue would open, without connecting anywhere.
fn show_config(loaded: Option<&config::Loaded>) {
    let Some(l) = loaded else {
        println!(
            "No {} or {} found in this folder or above. Using the command line (OWNER NUMBER), else the setup dialog.",
            config::SHARED_FILE,
            config::LOCAL_FILE
        );
        return;
    };
    for f in &l.files {
        println!("file:      {}", f.display());
    }
    if let Some(c) = &l.display.list.columns {
        println!("columns:   {c:?}");
    }
    for (name, short) in &l.display.people {
        println!("person:    {name} = {short}");
    }
    let s = &l.display.spell;
    match (s.enabled, &s.languages) {
        (Some(false), _) => println!("spelling:  off"),
        (_, Some(langs)) => println!("spelling:  {} ({:?} underline)", langs.join(", "), s.underline),
        (_, None) => println!("spelling:  the system's preferred languages ({:?} underline)", s.underline),
    }
    match &l.target {
        config::Target::GitHub { org, number, .. } => {
            println!("backend:   github");
            // offline: whether the owner is a user or an organization (URL) is unknown here
            println!("project:   {org}, number {number}");
        }
        config::Target::Jira(j) => {
            let opt = |v: &Option<String>| v.clone().unwrap_or_else(|| "-".into());
            let w = &j.writes;
            if w.enabled {
                let which = if w.issues.iter().any(|k| k == "*") { "all issues in the scope".to_string() } else { w.issues.join(", ") };
                println!("backend:   jira (writes: {} of {which} · {})", w.fields.join(", "), if w.dry_run { "dry run" } else { "LIVE" });
                println!("limits:    {} writes per session, ask after {} per minute", w.session_limit, w.per_minute);
                println!("journal:   {}", jira::journal_path().display());
            } else {
                println!("backend:   jira (read-only)");
            }
            println!("url:       {}", j.url);
            println!("scope:     {}", j.scope);
            println!("milestone: {}", j.fields.milestone.clone().unwrap_or_else(|| "fixVersions".into()));
            println!("size:      {}", opt(&j.fields.size));
            println!("create:    type {}, component {}", opt(&j.create.issue_type), opt(&j.create.component));
            if let Some(p) = &j.fields.milestone_pattern {
                println!("versions:  matching {p}");
            }
            match &j.board {
                Some(b) => {
                    println!("board:     {} (off board: {:?})", b.id, b.off_board.unwrap_or(model::Role::Closed));
                    for (c, r) in &b.columns {
                        println!("           {c} = {r:?}");
                    }
                }
                None => println!("board:     - (status panel from Jira statuses)"),
            }
        }
    }
}

/// Without input, messages or animation, the screen is still redrawn this often (clocks
/// like "synced 3m ago", toasts that expire, groups changed by another instance).
const IDLE_REDRAW: Duration = Duration::from_secs(1);

fn run(terminal: &mut DefaultTerminal, app: &mut App, rx: &mut UnboundedReceiver<Msg>) -> Result<()> {
    let mut dirty = true;
    let mut last_draw = std::time::Instant::now();
    let mut was_animating = false;
    loop {
        // one more frame when an animation ends, so its last state isn't left on screen
        let animating = app.animating();
        if dirty || animating || was_animating || last_draw.elapsed() >= IDLE_REDRAW {
            terminal.draw(|f| ui::draw(f, app))?;
            last_draw = std::time::Instant::now();
            dirty = false;
        }
        was_animating = animating;
        let frame = if app.animating() { 16 } else { 100 };
        if event::poll(Duration::from_millis(frame))? {
            dirty = true; // a key, the mouse, a paste or a resize
            loop {
                match event::read()? {
                    Event::Key(k) if k.kind == KeyEventKind::Press => app.on_key(k),
                    Event::Mouse(m) => app.on_mouse(m),
                    Event::Paste(t) => app.on_paste(&t),
                    _ => {}
                }
                if !event::poll(Duration::ZERO)? {
                    break;
                }
            }
        }
        while let Ok(m) = rx.try_recv() {
            dirty = true;
            app.on_msg(m);
        }
        app.tick();
        if let Some(id) = app.editor_for.take() {
            dirty = true;
            edit_external(terminal, app, &id)?;
        }
        if std::mem::take(&mut app.compose_external) {
            dirty = true;
            let text = app.input_text().unwrap_or_default();
            match run_editor(terminal, "lazyissue-text.md", &text)? {
                Ok(t) => app.set_input_text(&t),
                Err(e) => app.error(e),
            }
        }
        if app.quit {
            return Ok(());
        }
    }
}

/// Edit title (first line) and body in $VISUAL / $EDITOR.
fn edit_external(terminal: &mut DefaultTerminal, app: &mut App, id: &str) -> Result<()> {
    let Some(it) = app.project.as_ref().and_then(|p| p.items.iter().find(|i| i.id == id)) else {
        return Ok(());
    };
    let original = format!("{}\n\n{}\n", it.title, it.body.replace("\r\n", "\n"));
    let name = format!("lazyissue-{}.md", it.number.unwrap_or(0));
    match run_editor(terminal, &name, &original)? {
        Ok(edited) => app.finish_edit(id, &original, &edited),
        Err(e) => app.error(e),
    }
    Ok(())
}

/// Run $VISUAL / $EDITOR on a temp file with `initial`; returns the edited text.
fn run_editor(terminal: &mut DefaultTerminal, name: &str, initial: &str) -> Result<Result<String, String>> {
    let path = new_temp_file(name, initial)?;
    let res = edit_file(terminal, &path);
    let _ = std::fs::remove_file(&path);
    res
}

/// A new file in the temp folder with a name no one else can have taken: created
/// exclusively (never through an existing file or link), readable only by the user.
/// The name ends in `name`, so editors still pick the right mode (`….md`).
fn new_temp_file(name: &str, content: &str) -> Result<std::path::PathBuf> {
    use std::io::Write;
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let path = std::env::temp_dir().join(format!("{}-{nanos:x}-{name}", std::process::id()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut f = opts.open(&path).with_context(|| format!("can't create {}", path.display()))?;
    f.write_all(content.as_bytes())?;
    Ok(path)
}

fn edit_file(terminal: &mut DefaultTerminal, path: &std::path::Path) -> Result<Result<String, String>> {
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| if cfg!(windows) { "notepad".into() } else { "vi".into() });
    restore_terminal();
    let status = editor_command(&editor, path).status();
    *terminal = init_terminal();
    terminal.clear()?;
    let res = match status {
        Ok(s) if s.success() => Ok(std::fs::read_to_string(path)?),
        _ => Err(format!("Editor '{editor}' failed")),
    };
    Ok(res)
}

/// `$EDITOR file` through the shell, so editors with arguments (`code --wait`) work.
#[cfg(not(windows))]
fn editor_command(editor: &str, path: &std::path::Path) -> std::process::Command {
    let mut c = std::process::Command::new("sh");
    c.arg("-c").arg(format!("{editor} \"$1\"")).arg("sh").arg(path);
    c
}

#[cfg(windows)]
fn editor_command(editor: &str, path: &std::path::Path) -> std::process::Command {
    use std::os::windows::process::CommandExt;
    let mut c = std::process::Command::new("cmd");
    // raw_arg: cmd.exe does its own (non-standard) quote parsing
    c.raw_arg(format!("/C {editor} \"{}\"", path.display()));
    c
}

fn init_terminal() -> DefaultTerminal {
    // raw mode, alternate screen, restore on panic; then our own writer
    drop(ratatui::init());
    let backend = ratatui::backend::CrosstermBackend::new(spell::UndercurlWriter::new(std::io::stdout()));
    let t = ratatui::Terminal::new(backend).expect("terminal size");
    // Bracketed paste: a paste arrives as one event (line breaks don't act as Enter).
    let _ = execute!(std::io::stdout(), EnableMouseCapture);
    let _ = execute!(std::io::stdout(), EnableBracketedPaste); // not supported by the Windows console API
    let kitty = ratatui::crossterm::terminal::supports_keyboard_enhancement().unwrap_or(false);
    if kitty {
        let _ = execute!(
            std::io::stdout(),
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        );
    }
    // KITTY_KEYS = "Ctrl+Enter is distinguishable" (for hints); the Windows console
    // API reports modifiers on Enter natively.
    KITTY_KEYS.store(kitty || cfg!(windows), Ordering::Relaxed);
    t
}

fn restore_terminal() {
    if KITTY_KEYS.load(Ordering::Relaxed) {
        let _ = execute!(std::io::stdout(), PopKeyboardEnhancementFlags);
    }
    let _ = execute!(std::io::stdout(), DisableMouseCapture);
    let _ = execute!(std::io::stdout(), DisableBracketedPaste);
    ratatui::restore();
}
