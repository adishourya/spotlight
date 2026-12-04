//! What can be found: installed apps (desktop entries) and files and folders under $HOME,
//! ranked with nucleo (the matcher behind helix's pickers; fzf's scoring).

use gio_unix::DesktopAppInfo;
use gtk::gio::{self, prelude::*};
use nucleo_matcher::pattern::{Atom, AtomKind, CaseMatching, Normalization, Pattern};
use nucleo_matcher::{Config, Matcher, Utf32Str};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub struct App {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub icon: Option<gio::Icon>,
    pub info: gio::AppInfo,
    /// lowercase name, generic name, id and keywords: every query word must match inside one
    fields: Vec<String>,
}

pub fn load_apps() -> Vec<App> {
    gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .map(|info| {
            let desktop = info.downcast_ref::<DesktopAppInfo>();
            let generic = desktop.and_then(|d| d.generic_name()).map(|s| s.to_string()).unwrap_or_default();
            let id = info.id().map(|s| s.trim_end_matches(".desktop").to_string()).unwrap_or_default();
            let name = info.display_name().to_string();
            let mut fields = vec![name.to_lowercase(), generic.to_lowercase(), id.to_lowercase()];
            if let Some(d) = desktop {
                fields.extend(d.keywords().iter().map(|k| k.to_lowercase()));
            }
            let comment = info.description().map(|s| s.to_string()).unwrap_or_default();
            App {
                subtitle: if comment.is_empty() { generic } else { comment },
                icon: info.icon(),
                id,
                name,
                fields,
                info,
            }
        })
        .collect()
}

/// Indices into `apps`, best first. A launch count nudges an app up, as in glass:
/// each launch is worth a little, capped at 20 launches.
pub fn rank_apps(apps: &[App], query: &str, usage: &HashMap<String, u32>, matcher: &mut Matcher) -> Vec<usize> {
    let words: Vec<Atom> = query
        .split_whitespace()
        .map(|w| Atom::new(w, CaseMatching::Ignore, Normalization::Smart, AtomKind::Fuzzy, false))
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let lower = query.trim().to_lowercase();
    let mut buf = Vec::new();
    let mut scored: Vec<(usize, i64)> = apps
        .iter()
        .enumerate()
        .filter_map(|(i, app)| {
            let mut total = 0i64;
            for word in &words {
                // best field for this word; the name counts most
                let best = app
                    .fields
                    .iter()
                    .enumerate()
                    .filter_map(|(f, text)| {
                        let s = word.score(Utf32Str::new(text, &mut buf), matcher)? as i64;
                        Some(if f == 0 { s + s / 2 } else { s })
                    })
                    .max()?;
                total += best;
            }
            if app.fields[0].starts_with(&lower) {
                total += 60;
            }
            total += *usage.get(&app.id).unwrap_or(&0).min(&20) as i64 * 6;
            Some((i, total))
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then(apps[a.0].name.len().cmp(&apps[b.0].name.len())));
    // drop scattered matches ("rune" in "gnumeRic spreadsheet") once there is a good one
    let cutoff = scored.first().map_or(0, |best| best.1 * 2 / 5);
    scored.retain(|s| s.1 >= cutoff);
    scored.into_iter().map(|(i, _)| i).collect()
}

#[derive(Clone)]
pub struct Entry {
    /// relative to $HOME, which is what gets matched: `code/spotlight/src`
    pub rel: String,
    pub is_dir: bool,
}

impl AsRef<str> for Entry {
    fn as_ref(&self) -> &str {
        &self.rel
    }
}

impl Entry {
    pub fn path(&self, home: &Path) -> PathBuf {
        home.join(&self.rel)
    }
}

/// Every file and folder under `home`, like `fd --max-depth 6`: hidden files and
/// .gitignored ones are skipped, and so are node_modules and Rust build folders.
pub fn index_files(home: &Path) -> Vec<Entry> {
    let walker = ignore::WalkBuilder::new(home)
        .max_depth(Some(6))
        .hidden(true)
        .require_git(false)
        .filter_entry(|e| !matches!(e.file_name().to_str(), Some("node_modules" | ".git")))
        .build();
    walker
        .flatten()
        .filter(|e| e.depth() > 0)
        .filter_map(|e| {
            let rel = e.path().strip_prefix(home).ok()?.to_str()?.to_string();
            Some(Entry { is_dir: e.file_type().is_some_and(|t| t.is_dir()), rel })
        })
        .collect()
}

/// Best `limit` matches, fzf's path scheme; ties go to the shorter path.
pub fn rank_files<'a>(files: &'a [Entry], query: &str, matcher: &mut Matcher, limit: usize) -> Vec<&'a Entry> {
    let pattern = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
    let mut hits = pattern.match_list(files.iter().map(|e| e as &Entry), matcher);
    hits.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.rel.len().cmp(&b.0.rel.len())));
    // each word must match inside one folder or file name, not spread over the path
    // ("cuda" in "Clap_stUDio/keymAps")
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    hits.into_iter()
        .map(|(e, _)| e)
        .filter(|e| {
            let parts: Vec<String> = e.rel.split('/').map(str::to_lowercase).collect();
            words.iter().all(|w| parts.iter().any(|p| in_order(w, p)))
        })
        .take(limit)
        .collect()
}

pub fn app_matcher() -> Matcher {
    Matcher::new(Config::DEFAULT)
}

pub fn path_matcher() -> Matcher {
    Matcher::new(Config::DEFAULT.match_paths())
}

/// `word`'s letters appear in `text` in order (a fuzzy match without the scoring)
fn in_order(word: &str, text: &str) -> bool {
    let mut want = word.chars().peekable();
    for c in text.chars() {
        if want.peek() == Some(&c) {
            want.next();
        }
    }
    want.peek().is_none()
}
