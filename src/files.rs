//! Files and folders in ~: an index like the rune launcher's `fd -t f -t d -H` (hidden files in,
//! .gitignored ones out, caches and toolchains skipped), rebuilt in the background on each open,
//! and searched with nucleo (fzf's matching and scoring, in-process).

use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher};
use std::path::Path;

/// What not to index: caches, toolchains and build trees, which are most of ~ by count.
const SKIP_NAMES: &[&str] = &[".git", "node_modules", "target", "__pycache__", ".venv", ".direnv"];
const SKIP_PATHS: &[&str] = &[
    ".cache", ".rustup", ".cargo", ".npm", ".mozilla", ".steam", ".var",
    ".local/share/Trash", ".local/share/Steam", ".local/state", ".nix-defexpr", ".nix-profile",
    // browser profiles and app data: thousands of cache files with URL names
    ".config/mozilla", ".config/BraveSoftware", ".config/chromium", ".config/google-chrome",
    ".local/share/flatpak", ".local/share/containers", ".claude/plugins", ".claude/projects",
];

#[derive(Clone)]
pub struct Entry {
    /// relative to ~; a folder's ends in /
    pub rel: String,
}

impl AsRef<str> for Entry {
    fn as_ref(&self) -> &str {
        &self.rel
    }
}

#[derive(Clone)]
pub struct Hit {
    pub rel: String,
    pub dir: bool,
    /// last modified, unix seconds
    pub modified: Option<i64>,
}

pub fn index(home: &Path) -> Vec<Entry> {
    let home_owned = home.to_path_buf();
    ignore::WalkBuilder::new(home)
        .hidden(false)
        .require_git(false)
        .follow_links(false)
        .filter_entry(move |e| {
            let name = e.file_name().to_str().unwrap_or("");
            if SKIP_NAMES.contains(&name) {
                return false;
            }
            let rel = e.path().strip_prefix(&home_owned).ok().and_then(|p| p.to_str()).unwrap_or("");
            !SKIP_PATHS.contains(&rel)
        })
        .build()
        .flatten()
        .filter(|e| e.depth() > 0)
        .filter_map(|e| {
            let mut rel = e.path().strip_prefix(home).ok()?.to_str()?.to_string();
            if e.file_type().is_some_and(|t| t.is_dir()) {
                rel.push('/');
            }
            Some(Entry { rel })
        })
        .collect()
}

pub fn matcher() -> Matcher {
    Matcher::new(Config::DEFAULT.match_paths())
}

/// The best 50 for `term`, each with its modified time; a file gone since the index was built
/// isn't listed. Each word has to match within one name of the path, not be spread over it.
pub fn search(index: &[Entry], term: &str, home: &Path, matcher: &mut Matcher) -> Vec<Hit> {
    let pattern = Pattern::parse(term, CaseMatching::Smart, Normalization::Smart);
    let mut hits = pattern.match_list(index.iter(), matcher);
    hits.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.rel.len().cmp(&b.0.rel.len())));
    let words: Vec<String> = term.split_whitespace().map(str::to_lowercase).collect();
    hits.into_iter()
        .map(|(e, _)| e)
        .filter(|e| {
            let parts: Vec<String> = e.rel.trim_end_matches('/').split('/').map(str::to_lowercase).collect();
            words.iter().all(|w| parts.iter().any(|p| in_order(w, p)))
        })
        .filter_map(|e| {
            let meta = std::fs::symlink_metadata(home.join(e.rel.trim_end_matches('/'))).ok()?;
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            Some(Hit { rel: e.rel.trim_end_matches('/').to_string(), dir: e.rel.ends_with('/'), modified })
        })
        .take(50)
        .collect()
}

/// `word`'s letters appear in `text` in order
fn in_order(word: &str, text: &str) -> bool {
    let mut want = word.chars().peekable();
    for c in text.chars() {
        if want.peek() == Some(&c) {
            want.next();
        }
    }
    want.peek().is_none()
}
