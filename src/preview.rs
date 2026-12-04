//! What a file is, for the preview beside the list: its type, size and modified time, and what to
//! show of it: a PDF's first page or a video's frame (rendered once into the cache, with
//! pdftoppm / ffmpeg), a folder's listing, a text file's first lines. Port of preview.sh.

use gtk::gio;
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

#[derive(Clone)]
pub struct Peek {
    pub path: PathBuf,
    pub mime: String,
    pub size: Option<u64>,
    pub modified: Option<i64>,
    pub thumb: Option<PathBuf>,
    pub dir: bool,
    /// a folder: how many things are in it
    pub count: usize,
    /// a folder's listing (folders first, ending in /), or a text file's first lines
    pub lines: Vec<String>,
}

pub fn peek(path: &Path, cache: &Path) -> Peek {
    let meta = std::fs::metadata(path).ok();
    let dir = meta.as_ref().is_some_and(|m| m.is_dir());
    let modified = meta
        .as_ref()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64);
    let mut p = Peek {
        path: path.to_path_buf(),
        mime: String::new(),
        size: meta.as_ref().filter(|m| !m.is_dir()).map(|m| m.len()),
        modified,
        thumb: None,
        dir,
        count: 0,
        lines: Vec::new(),
    };
    if dir {
        p.mime = "inode/directory".into();
        let mut entries: Vec<(bool, String)> = std::fs::read_dir(path)
            .map(|rd| {
                rd.flatten()
                    .map(|e| (e.file_type().is_ok_and(|t| t.is_dir()), e.file_name().to_string_lossy().to_string()))
                    .collect()
            })
            .unwrap_or_default();
        p.count = entries.len();
        entries.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.to_lowercase().cmp(&b.1.to_lowercase())));
        p.lines = entries.into_iter().take(200).map(|(d, n)| if d { format!("{n}/") } else { n }).collect();
        return p;
    }

    let mut head = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(8192).read_to_end(&mut head);
    }
    let (ctype, _) = gio::content_type_guess(Some(path), Some(&head[..]));
    p.mime = gio::content_type_get_mime_type(&ctype).map(|m| m.to_string()).unwrap_or_else(|| ctype.to_string());

    let key = {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        path.hash(&mut h);
        format!("{:016x}", h.finish())
    };
    let thumb = cache.join(format!("{key}.png"));
    let fresh = |t: &Path| match (std::fs::metadata(t).and_then(|m| m.modified()), meta.as_ref().and_then(|m| m.modified().ok())) {
        (Ok(a), Some(b)) => a >= b,
        _ => false,
    };
    if p.mime == "application/pdf" {
        let _ = std::fs::create_dir_all(cache);
        let ok = fresh(&thumb)
            || run(Command::new("pdftoppm")
                .args(["-png", "-f", "1", "-l", "1", "-scale-to", "900", "-singlefile", "--"])
                .arg(path)
                .arg(cache.join(&key)));
        p.thumb = ok.then_some(thumb);
    } else if p.mime.starts_with("video/") {
        let _ = std::fs::create_dir_all(cache);
        // a frame a few seconds in (the first is often black), else the first
        let frame = |at: &[&str]| {
            run(Command::new("ffmpeg")
                .args(["-v", "error", "-y"])
                .args(at)
                .arg("-i")
                .arg(path)
                .args(["-frames:v", "1", "-vf", "scale=900:-2"])
                .arg(&thumb))
                && thumb.metadata().is_ok_and(|m| m.len() > 0)
        };
        let ok = fresh(&thumb) || frame(&["-ss", "3"]) || frame(&[]);
        p.thumb = ok.then_some(thumb);
    } else if is_text(&p.mime, &head) {
        p.lines = String::from_utf8_lossy(&head)
            .lines()
            .take(60)
            .map(|l| l.chars().take(200).collect::<String>().replace('\t', "    "))
            .collect();
    }
    p
}

fn is_text(mime: &str, head: &[u8]) -> bool {
    let texty = mime.starts_with("text/")
        || ["json", "xml", "javascript", "x-shellscript", "toml", "yaml", "x-yaml", "x-empty", "sql"]
            .iter()
            .any(|t| mime.ends_with(t));
    texty || (!head.is_empty() && !head.contains(&0) && std::str::from_utf8(&head[..head.len().min(4000)]).is_ok())
}

fn run(cmd: &mut Command) -> bool {
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub fn human_size(b: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut i = 0;
    while v >= 1024.0 && i < units.len() - 1 {
        v /= 1024.0;
        i += 1;
    }
    if i == 0 {
        format!("{b} B")
    } else if v < 10.0 {
        format!("{v:.1} {}", units[i])
    } else {
        format!("{v:.0} {}", units[i])
    }
}

/// "3 h ago", "yesterday", "4 Nov"
pub fn ago(t: i64, now: i64) -> String {
    let d = now - t;
    match d {
        _ if d < 60 => "just now".into(),
        _ if d < 3600 => format!("{} min ago", d / 60),
        _ if d < 86400 => format!("{} h ago", d / 3600),
        _ if d < 2 * 86400 => "yesterday".into(),
        _ if d < 7 * 86400 => format!("{} days ago", d / 86400),
        _ => {
            let Ok(dt) = gtk::glib::DateTime::from_unix_local(t) else { return String::new() };
            let this_year = gtk::glib::DateTime::from_unix_local(now).map(|n| n.year()).unwrap_or(0);
            let fmt = if dt.year() == this_year { "%e %b" } else { "%e %b %Y" };
            dt.format(fmt).map(|s| s.trim().to_string()).unwrap_or_default()
        }
    }
}

pub fn date_time(t: i64) -> String {
    gtk::glib::DateTime::from_unix_local(t)
        .and_then(|d| d.format("%e %b %Y, %H:%M"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}
