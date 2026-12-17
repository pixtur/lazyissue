use crate::model::{Project, SeparatorFile, UiState};
use std::path::{Path, PathBuf};

/// The folder name under the cache, data and config folders.
pub const APP_DIR: &str = "lazyissue";
/// Folders of the tool's former names: lazysift (cache, data, config), git-projector (cache).
const OLD_APP_DIR: &str = "lazysift";
const OLDER_APP_DIR: &str = "git-projector";

#[cfg(not(test))]
fn dir() -> Option<PathBuf> {
    Some(dirs::cache_dir()?.join(APP_DIR))
}

/// Tests never touch the user's cache (on Windows and macOS `dirs` ignores
/// `XDG_CACHE_HOME`, so setting that wasn't enough).
#[cfg(test)]
fn dir() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("lazyissue-test-{}", std::process::id())))
}

/// Write `data` to `path` so that readers see either the old or the new file, never a
/// half-written one: a temp file next to it, then a rename over it. Creates the folder.
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().ok_or_else(|| std::io::Error::other("no parent folder"))?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.subsec_nanos());
    let tmp = dir.join(format!(".{name}.{}-{nanos}.tmp", std::process::id()));
    let res = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .and_then(|mut f| {
            f.write_all(data)?;
            f.sync_all()
        })
        .and_then(|()| std::fs::rename(&tmp, path));
    if res.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    res
}

/// Move a file that can't be read aside (`<name>.broken-<unix time>`), so the next save
/// doesn't overwrite what may still be recovered by hand. Returns the new path.
fn keep_aside(path: &Path) -> Option<PathBuf> {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let name = path.file_name()?.to_str()?;
    let aside = path.with_file_name(format!("{name}.broken-{secs}"));
    std::fs::rename(path, &aside).ok()?;
    Some(aside)
}

/// Move files from the folders of the former names to the new ones: cache, data (journal,
/// crash log) and config (Jira token and other personal files; moved, never read).
/// Renames a folder if the new one doesn't exist yet; otherwise copies files that are
/// missing there (never overwrites). Returns how many files were moved/copied.
pub fn migrate() -> usize {
    let mut n = 0;
    for base in [dirs::cache_dir(), dirs::data_dir(), dirs::config_dir()].into_iter().flatten() {
        n += migrate_in(&base.join(OLD_APP_DIR), &base.join(APP_DIR));
    }
    if let Some(base) = dirs::cache_dir() {
        n += migrate_in(&base.join(OLDER_APP_DIR), &base.join(APP_DIR));
    }
    n
}

fn migrate_in(old: &Path, new: &Path) -> usize {
    let Ok(entries) = std::fs::read_dir(old) else { return 0 };
    let files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_file()).collect();
    if !new.exists() {
        return if std::fs::rename(old, new).is_ok() { files.len() } else { 0 };
    }
    let mut n = 0;
    for f in files {
        let Some(name) = f.file_name() else { continue };
        let target = new.join(name);
        if !target.exists() && std::fs::copy(&f, &target).is_ok() {
            n += 1;
        }
    }
    n
}

fn path(key: &str) -> Option<PathBuf> {
    Some(dir()?.join(format!("{key}.json")))
}

pub fn load(key: &str) -> Option<Project> {
    let data = std::fs::read(path(key)?).ok()?;
    let mut p: Project = serde_json::from_slice(&data).ok()?;
    crate::model::dedup_items(&mut p.items);
    Some(p)
}

/// The project cache is only a copy of the tracker: a failed write costs a slower start.
pub fn save(key: &str, p: &Project) {
    let Some(path) = path(key) else { return };
    if let Ok(data) = serde_json::to_vec(p) {
        let _ = write_atomic(&path, &data);
    }
}

fn sep_path(key: &str) -> Option<PathBuf> {
    Some(dir()?.join(format!("{key}-separators.json")))
}

/// Modification time of the separators file (to pick up changes from other instances).
pub fn separators_mtime(key: &str) -> Option<std::time::SystemTime> {
    std::fs::metadata(sep_path(key)?).ok()?.modified().ok()
}

/// The groups (separators) of a project. They exist only here, so a file that can't be
/// read is an error, not an empty list: it is moved aside and the error says where.
/// No file yet is an empty list.
pub fn load_separators(key: &str) -> Result<SeparatorFile, String> {
    let Some(path) = sep_path(key) else { return Ok(SeparatorFile::default()) };
    let data = match std::fs::read(&path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(SeparatorFile::default()),
        Err(e) => return Err(format!("Can't read the groups ({}): {e}", path.display())),
    };
    serde_json::from_slice(&data).map_err(|e| match keep_aside(&path) {
        Some(aside) => format!("Groups file is damaged ({e}); kept as {}", aside.display()),
        None => format!("Groups file is damaged ({e}): {}", path.display()),
    })
}

pub fn save_separators(key: &str, f: &SeparatorFile) -> Result<(), String> {
    let Some(path) = sep_path(key) else { return Ok(()) };
    let data = serde_json::to_vec_pretty(f).map_err(|e| e.to_string())?;
    write_atomic(&path, &data).map_err(|e| format!("Can't save the groups ({}): {e}", path.display()))
}

fn state_path(key: &str) -> Option<PathBuf> {
    Some(dir()?.join(format!("{key}-state.json")))
}

pub fn load_state(key: &str) -> Option<UiState> {
    let d = std::fs::read(state_path(key)?).ok()?;
    serde_json::from_slice(&d).ok()
}

pub fn save_state(key: &str, s: &UiState) {
    let Some(path) = state_path(key) else { return };
    if let Ok(data) = serde_json::to_vec_pretty(s) {
        let _ = write_atomic(&path, &data);
    }
}

fn spell_path(key: &str) -> Option<PathBuf> {
    Some(dir()?.join(format!("{key}-spell.json")))
}

/// The spelling language picked per issue (issue id → language tag or `off`). Local
/// only, never sent to the tracker. A missing or damaged file: nothing picked.
pub fn load_spell(key: &str) -> std::collections::BTreeMap<String, String> {
    spell_path(key).and_then(|p| std::fs::read(p).ok()).and_then(|d| serde_json::from_slice(&d).ok()).unwrap_or_default()
}

pub fn save_spell(key: &str, m: &std::collections::BTreeMap<String, String>) -> Result<(), String> {
    let path = spell_path(key).ok_or("no cache folder")?;
    let data = serde_json::to_vec_pretty(m).map_err(|e| e.to_string())?;
    write_atomic(&path, &data).map_err(|e| format!("{}: {e}", path.display()))
}

/// Where a crash (panic) is logged, with a backtrace.
pub fn crash_log_path() -> std::path::PathBuf {
    dirs::data_dir().unwrap_or_else(std::env::temp_dir).join(APP_DIR).join("crash.log")
}

/// A name usable as a file name in the cache folder: letters, digits, `-` and `_` stay,
/// everything else (path separators, `..`, `:`) becomes `_`.
pub fn safe_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn migrates_old_cache_folder() {
        let base = std::env::temp_dir().join(format!("ls-migrate-{}", std::process::id()));
        let (old, new) = (base.join("old"), base.join("new"));
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("a.json"), "A").unwrap();
        std::fs::write(old.join("b.json"), "B").unwrap();
        // new folder missing → whole folder renamed
        assert_eq!(migrate_in(&old, &new), 2);
        assert!(!old.exists());
        assert_eq!(std::fs::read_to_string(new.join("a.json")).unwrap(), "A");
        // both exist → only missing files copied, nothing overwritten
        std::fs::create_dir_all(&old).unwrap();
        std::fs::write(old.join("a.json"), "OLD").unwrap();
        std::fs::write(old.join("c.json"), "C").unwrap();
        assert_eq!(migrate_in(&old, &new), 1);
        assert_eq!(std::fs::read_to_string(new.join("a.json")).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(new.join("c.json")).unwrap(), "C");
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_file() {
        let base = std::env::temp_dir().join(format!("ls-atomic-{}", std::process::id()));
        let f = base.join("sub").join("x.json");
        write_atomic(&f, b"one").unwrap();
        write_atomic(&f, b"two").unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "two");
        assert_eq!(std::fs::read_dir(f.parent().unwrap()).unwrap().count(), 1);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn damaged_groups_file_is_kept_aside_not_lost() {
        let key = "test-damaged-groups";
        let path = sep_path(key).unwrap();
        // missing: empty, no error
        let _ = std::fs::remove_file(&path);
        assert!(load_separators(key).unwrap().list.is_empty());
        write_atomic(&path, b"{\"list\": [ {\"id\": 1, \"na").unwrap();
        let err = load_separators(key).unwrap_err();
        assert!(err.contains("damaged") && err.contains("broken-"), "{err}");
        assert!(!path.exists(), "moved aside, so a save can't overwrite it");
        let aside: Vec<_> = std::fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(&format!("{key}-separators.json.broken-")))
            .collect();
        assert_eq!(aside.len(), 1);
        for e in aside {
            let _ = std::fs::remove_file(e.path());
        }
    }

    #[test]
    fn safe_names() {
        assert_eq!(safe_name("../../x"), "______x");
        assert_eq!(safe_name("example-org"), "example-org");
        assert_eq!(safe_name("C:\\a/b"), "C__a_b");
    }
}
