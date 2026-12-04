//! The clipboard history: cliphist's database, fed by two `wl-paste --watch cliphist store`
//! watchers that spotlight runs itself while it's alive (text, and images).

use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct Clip {
    pub id: String,
    /// cliphist's one-line preview; for binary data "Image · 12 KiB png 200x100"
    pub text: String,
    /// a copied image, decoded for its thumbnail and preview
    pub image: Option<PathBuf>,
    pub binary: bool,
}

/// Why the history can't fill, if it can't (cliphist missing, or the compositor has no
/// data-control protocol for wl-paste --watch).
pub type Problem = Arc<Mutex<Option<String>>>;

/// Start the watchers; they die with this process (PR_SET_PDEATHSIG).
pub fn watch(problem: Problem) {
    if which("cliphist").is_none() || which("wl-paste").is_none() {
        *problem.lock().unwrap() = Some("Install cliphist and wl-clipboard for a clipboard history".into());
        return;
    }
    for args in [&["--watch", "cliphist", "store"][..], &["--type", "image", "--watch", "cliphist", "store"][..]] {
        let mut cmd = Command::new("wl-paste");
        cmd.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        let Ok(mut child) = cmd.spawn() else { continue };
        let problem = problem.clone();
        std::thread::spawn(move || {
            let mut err = String::new();
            if let Some(mut e) = child.stderr.take() {
                let _ = e.read_to_string(&mut err);
            }
            let status = child.wait();
            if status.is_ok_and(|s| !s.success()) {
                let why = err.lines().next().unwrap_or("wl-paste --watch stopped").to_string();
                *problem.lock().unwrap() = Some(format!("No clipboard history: {why}"));
            }
        });
    }
}

pub fn which(cmd: &str) -> Option<PathBuf> {
    std::env::var_os("PATH")?.to_str()?.split(':').map(|d| Path::new(d).join(cmd)).find(|p| p.is_file())
}

/// The history, newest first, its images decoded into `dir/<id>` (those no longer in it removed).
pub fn list(dir: &Path) -> Vec<Clip> {
    let Ok(out) = Command::new("cliphist").arg("list").output() else { return Vec::new() };
    let text = String::from_utf8_lossy(&out.stdout);
    let _ = std::fs::create_dir_all(dir);
    let clips: Vec<Clip> = text
        .lines()
        .filter_map(|line| {
            let (id, body) = line.split_once('\t')?;
            let bin = body.strip_prefix("[[ binary data ").and_then(|b| b.strip_suffix(" ]]"));
            let image = bin.is_some_and(|b| {
                b.split_whitespace().any(|w| matches!(w, "png" | "jpeg" | "jpg" | "bmp" | "webp" | "gif"))
            });
            let thumb = image.then(|| dir.join(id));
            if let Some(t) = &thumb {
                if !t.exists() {
                    if let Ok(bytes) = decode(id) {
                        let _ = std::fs::write(t, bytes);
                    }
                }
            }
            Some(Clip {
                id: id.to_string(),
                text: match bin {
                    Some(b) => format!("{} · {b}", if image { "Image" } else { "Data" }),
                    None => body.to_string(),
                },
                image: thumb,
                binary: bin.is_some(),
            })
        })
        .collect();
    if let Ok(entries) = std::fs::read_dir(dir) {
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !clips.iter().any(|c| c.id == name) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
    clips
}

fn cliphist(sub: &str, id: &str) -> std::io::Result<Vec<u8>> {
    let mut child = Command::new("cliphist").arg(sub).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    child.stdin.take().unwrap().write_all(format!("{id}\t\n").as_bytes())?;
    Ok(child.wait_with_output()?.stdout)
}

pub fn decode(id: &str) -> std::io::Result<Vec<u8>> {
    cliphist("decode", id)
}

/// A text entry in full (its first 20 KB), for the preview.
pub fn show(id: &str) -> String {
    let mut bytes = decode(id).unwrap_or_default();
    bytes.truncate(20_000);
    String::from_utf8_lossy(&bytes).to_string()
}

/// Put an entry back on the clipboard; wl-copy works out an image's type.
pub fn copy(id: &str) {
    if let Ok(bytes) = decode(id) {
        if let Ok(mut child) = Command::new("wl-copy").stdin(Stdio::piped()).spawn() {
            let _ = child.stdin.take().unwrap().write_all(&bytes);
            std::thread::spawn(move || child.wait());
        }
    }
}

pub fn delete(id: &str) {
    let _ = cliphist("delete", id);
}
