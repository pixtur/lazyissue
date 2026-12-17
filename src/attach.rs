//! Attachments and images of an issue: the tracker's attachment list (Jira) plus the
//! images and file links in the description (GitHub uploads, any link to a file).
//! Pure functions; opening one is the app's job (system browser / viewer).

use crate::model::{Attachment, Item};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

/// File types recognized by the extension at the end of a link's path.
const FILE_EXT: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico", "heic", "pdf", "zip", "gz", "tgz", "7z", "rar", "tar", "txt", "log",
    "csv", "json", "xml", "yaml", "yml", "toml", "md", "mp4", "mov", "webm", "mkv", "avi", "mp3", "wav", "doc", "docx", "xls", "xlsx", "ppt",
    "pptx", "odt", "ods", "patch", "diff", "har", "dmp",
];
const IMAGE_EXT: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "svg", "bmp", "tif", "tiff", "ico", "heic"];

/// Jira's `attachment` field: `[{filename, content, size, mimeType}, …]`.
pub fn from_jira(field: &Value) -> Vec<Attachment> {
    field
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let url = a["content"].as_str()?.to_string();
            let name = a["filename"].as_str().map(String::from).unwrap_or_else(|| file_name(&url));
            let image = a["mimeType"].as_str().map_or_else(|| is_image_name(&name), |m| m.starts_with("image/"));
            Some(Attachment { name, url, size: a["size"].as_u64(), image })
        })
        .collect()
}

static MD_LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(!?)\[([^\]]*)\]\(\s*<?([^)\s>]+)>?(?:\s+"[^"]*")?\s*\)"#).unwrap());
static IMG_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<img\b[^>]*>"#).unwrap());
static ATTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\b(src|alt)\s*=\s*["']([^"']*)["']"#).unwrap());
static LINKED_IMG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\[(!\[[^\]]*\]\([^)]*\))\]\("#).unwrap());
static BARE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[^\s<>()\[\]"'`]+"#).unwrap());

/// Images and file links in a markdown body, in order of appearance, each URL once.
/// Images: `![alt](url)` and `<img src>`; files: links and bare URLs that point to an
/// upload or end in a known file extension. Fenced code blocks are skipped.
pub fn from_markdown(body: &str) -> Vec<Attachment> {
    let mut text = String::new();
    let mut fenced = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") || line.trim_start().starts_with("~~~") {
            fenced = !fenced;
            continue;
        }
        if !fenced {
            text.push_str(line);
            text.push('\n');
        }
    }
    // (position, attachment), sorted by position at the end
    let mut found: Vec<(usize, Attachment)> = Vec::new();
    let mut covered: Vec<(usize, usize)> = Vec::new();
    for c in MD_LINK.captures_iter(&text) {
        let m = c.get(0).unwrap();
        covered.push((m.start(), m.end()));
        let (bang, label, url) = (&c[1] == "!", c[2].trim(), &c[3]);
        if !is_web(url) || !(bang || is_file_url(url)) {
            continue;
        }
        // a linked image `[![alt](img)](target)`: the inner image is found on its own
        if label.starts_with("![") {
            continue;
        }
        found.push((m.start(), make(label, url, bang)));
    }
    // a linked image's inner `![alt](img)` sits inside the outer link's brackets
    for c in LINKED_IMG.captures_iter(&text) {
        let inner = c.get(1).unwrap();
        if let Some(ic) = MD_LINK.captures(inner.as_str()) {
            if is_web(&ic[3]) {
                found.push((inner.start(), make(ic[2].trim(), &ic[3], true)));
            }
        }
    }
    for m in IMG_TAG.find_iter(&text) {
        covered.push((m.start(), m.end()));
        let (mut src, mut alt) = (None, "");
        for a in ATTR.captures_iter(m.as_str()) {
            match a[1].to_lowercase().as_str() {
                "src" => src = Some(a.get(2).unwrap().as_str()),
                _ => alt = a.get(2).unwrap().as_str(),
            }
        }
        if let Some(src) = src.filter(|s| is_web(s)) {
            found.push((m.start(), make(alt.trim(), src, true)));
        }
    }
    for m in BARE.find_iter(&text) {
        if covered.iter().any(|&(s, e)| m.start() >= s && m.start() < e) {
            continue;
        }
        let url = m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?']);
        if is_file_url(url) {
            found.push((m.start(), make("", url, is_image_name(&file_name(url)))));
        }
    }
    found.sort_by_key(|(p, _)| *p);
    let mut out: Vec<Attachment> = Vec::new();
    for (_, a) in found {
        if !out.iter().any(|x| x.url == a.url) {
            out.push(a);
        }
    }
    out
}

/// Everything an issue has: the tracker's attachments first, then what the body links to.
pub fn of_item(it: &Item) -> Vec<Attachment> {
    let mut out = it.attachments.clone();
    for a in from_markdown(&it.body) {
        if !out.iter().any(|x| x.url == a.url) {
            out.push(a);
        }
    }
    out
}

/// `1.2 MB`, `340 KB`, `12 B`.
pub fn human_size(n: u64) -> String {
    match n {
        n if n >= 1 << 30 => format!("{:.1} GB", n as f64 / (1u64 << 30) as f64),
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / (1u64 << 20) as f64),
        n if n >= 1 << 10 => format!("{} KB", (n + 512) >> 10),
        n => format!("{n} B"),
    }
}

fn make(label: &str, url: &str, image: bool) -> Attachment {
    let name = if label.is_empty() || label.eq_ignore_ascii_case("image") { file_name(url) } else { label.to_string() };
    Attachment { name, url: url.to_string(), size: None, image: image || is_image_name(&file_name(url)) }
}

fn is_web(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}

/// Whether a link from issue text may be handed to the system opener: web pages and mail
/// addresses only. Anything else (`file:`, UNC paths, custom handlers) could run or open a
/// local or network file chosen by whoever wrote the issue.
pub fn openable(url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once(':') else { return false };
    let ok = match scheme.to_ascii_lowercase().as_str() {
        "http" | "https" => rest.len() > 2 && rest.starts_with("//") && !rest.starts_with("///"),
        "mailto" => !rest.is_empty(),
        _ => false,
    };
    ok && !url.chars().any(|c| c.is_control() || c.is_whitespace())
}

/// The URL's path, without query and fragment.
fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split(['?', '#']).next().unwrap_or(rest);
    rest.split_once('/').map_or("", |(_, p)| p)
}

/// Last path segment (percent-decoded spaces), or the host for a bare domain.
fn file_name(url: &str) -> String {
    let p = path_of(url).trim_end_matches('/');
    let last = p.rsplit('/').next().unwrap_or(p);
    if last.is_empty() { url.to_string() } else { last.replace("%20", " ") }
}

fn ext(name: &str) -> Option<String> {
    let (stem, e) = name.rsplit_once('.')?;
    (!stem.is_empty() && !e.is_empty() && e.len() <= 5).then(|| e.to_ascii_lowercase())
}

fn is_image_name(name: &str) -> bool {
    ext(name).is_some_and(|e| IMAGE_EXT.contains(&e.as_str()))
}

/// A link to an upload or to a file (by its extension), not to a page.
fn is_file_url(url: &str) -> bool {
    if !is_web(url) {
        return false;
    }
    let p = path_of(url);
    let host = url.split_once("://").map_or("", |(_, r)| r.split(['/', '?', '#']).next().unwrap_or(""));
    // GitHub uploads: user-attachments/assets/<id>, user-attachments/files/<id>/<name>,
    // <owner>/<repo>/assets/…, <owner>/<repo>/files/…, and the image hosts
    if host.ends_with("githubusercontent.com") && host.contains("user-images") {
        return true;
    }
    if host == "github.com" && (p.starts_with("user-attachments/") || p.split('/').nth(2).is_some_and(|s| s == "assets" || s == "files")) {
        return true;
    }
    ext(&file_name(url)).is_some_and(|e| FILE_EXT.contains(&e.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn urls(v: &[Attachment]) -> Vec<&str> {
        v.iter().map(|a| a.url.as_str()).collect()
    }

    #[test]
    fn only_web_and_mail_links_are_openable() {
        for ok in ["https://example.com/a?b=1&c=2", "HTTP://example.com", "mailto:someone@example.com"] {
            assert!(openable(ok), "{ok}");
        }
        for bad in [
            "file:///C:/Users/Public/x.exe",
            "\\\\host\\share\\spec.exe",
            "//host/share/x",
            "C:\\Windows\\notepad.exe",
            "search-ms:query=x",
            "ms-settings:",
            "javascript:alert(1)",
            "https:",
            "https:///etc/passwd",
            "https://example.com/a b",
            "https://example.com/\u{7}",
            "mailto:",
            "",
        ] {
            assert!(!openable(bad), "{bad}");
        }
    }

    #[test]
    fn markdown_images_files_and_pages() {
        let body = "Broken after the update.\n\n\
            ![screenshot of the dialog](https://github.com/user-attachments/assets/1111-aaaa)\n\
            <img width=\"400\" alt=\"Crash\" src=\"https://github.com/user-attachments/assets/2222-bbbb\" />\n\
            Log: [crash.log](https://github.com/user-attachments/files/33/crash.log)\n\
            See [the docs](https://example.com/docs/setup) and https://example.com/report.pdf.\n\
            Video: https://github.com/user-attachments/assets/4444-dddd\n\
            Again ![](https://github.com/user-attachments/assets/1111-aaaa)\n";
        let a = from_markdown(body);
        assert_eq!(
            urls(&a),
            [
                "https://github.com/user-attachments/assets/1111-aaaa",
                "https://github.com/user-attachments/assets/2222-bbbb",
                "https://github.com/user-attachments/files/33/crash.log",
                "https://example.com/report.pdf",
                "https://github.com/user-attachments/assets/4444-dddd",
            ]
        );
        assert_eq!(a[0].name, "screenshot of the dialog");
        assert!(a[0].image);
        assert_eq!(a[1].name, "Crash");
        assert!(a[1].image);
        assert_eq!(a[2].name, "crash.log");
        assert!(!a[2].image);
        assert_eq!(a[3].name, "report.pdf");
        assert_eq!(a[4].name, "4444-dddd");
    }

    #[test]
    fn markdown_skips_code_relative_and_pages() {
        let body = "```\n![x](https://example.com/in-code.png)\n```\n\
            ![local](docs/shot.png) [home](https://example.org/) `x`\n\
            [![badge](https://img.example.net/badge.svg)](https://example.org/ci)\n\
            ![Image](https://example.org/u/7/diagram%20v2.png \"Diagram\")";
        let a = from_markdown(body);
        assert_eq!(urls(&a), ["https://img.example.net/badge.svg", "https://example.org/u/7/diagram%20v2.png"]);
        assert_eq!(a[0].name, "badge");
        assert_eq!(a[1].name, "diagram v2.png");
    }

    #[test]
    fn repo_uploads_count_as_files() {
        let a = from_markdown("old upload https://github.com/example-org/tool/assets/12/abcd and https://github.com/example-org/tool/issues/5");
        assert_eq!(urls(&a), ["https://github.com/example-org/tool/assets/12/abcd"]);
    }

    #[test]
    fn jira_attachment_field() {
        let field = serde_json::json!([
            {"filename": "trace.txt", "content": "https://jira.example.com/secure/attachment/10/trace.txt", "size": 2048, "mimeType": "text/plain"},
            {"filename": "board.PNG", "content": "https://jira.example.com/secure/attachment/11/board.PNG", "size": 3145728},
            {"filename": "no url"}
        ]);
        let a = from_jira(&field);
        assert_eq!(a.len(), 2);
        assert_eq!((a[0].name.as_str(), a[0].size, a[0].image), ("trace.txt", Some(2048), false));
        assert!(a[1].image);
        assert_eq!(human_size(a[1].size.unwrap()), "3.0 MB");
        assert_eq!(human_size(2048), "2 KB");
        assert!(from_jira(&Value::Null).is_empty());
    }

    #[test]
    fn item_lists_tracker_attachments_first_without_repeats() {
        let shot = "https://jira.example.com/secure/attachment/12/shot.png";
        let it = Item {
            body: format!("See ![shot]({shot}) and https://example.com/other.zip"),
            attachments: vec![Attachment { name: "shot.png".into(), url: shot.into(), size: Some(10), image: true }],
            ..Default::default()
        };
        let a = of_item(&it);
        assert_eq!(urls(&a), [shot, "https://example.com/other.zip"]);
        assert_eq!(a[0].size, Some(10));
    }
}
