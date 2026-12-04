//! Installed apps (desktop entries), ranked as the rune launcher did: its own fuzzy score on the
//! name, then on the generic name, keywords and id (worth less), plus how often each was launched.

use gio_unix::DesktopAppInfo;
use gtk::gio::{self, prelude::*};
use std::collections::{HashMap, HashSet};

pub struct App {
    pub id: String,
    pub name: String,
    pub subtitle: String,
    pub icon: Option<gio::Icon>,
    pub info: gio::AppInfo,
    /// Terminal=true: run inside the configured terminal
    pub terminal: bool,
    name_lower: String,
    generic: String,
    keywords: String,
    id_lower: String,
}

pub fn load() -> Vec<App> {
    let mut seen = HashSet::new();
    gio::AppInfo::all()
        .into_iter()
        .filter(|a| a.should_show())
        .filter_map(|info| {
            let id = info.id()?.trim_end_matches(".desktop").to_string();
            if !seen.insert(id.clone()) {
                return None;
            }
            let desktop = info.downcast_ref::<DesktopAppInfo>();
            let generic = desktop.and_then(|d| d.generic_name()).map(|s| s.to_string()).unwrap_or_default();
            let keywords = desktop.map(|d| d.keywords().iter().map(|k| k.to_string()).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            let terminal = desktop.is_some_and(|d| d.boolean("Terminal"));
            let comment = info.description().map(|s| s.to_string()).unwrap_or_default();
            let name = info.display_name().to_string();
            Some(App {
                subtitle: if generic.is_empty() { comment } else { generic.clone() },
                icon: info.icon(),
                name_lower: name.to_lowercase(),
                generic: generic.to_lowercase(),
                keywords: keywords.to_lowercase(),
                id_lower: id.to_lowercase(),
                id,
                name,
                terminal,
                info,
            })
        })
        .collect()
}

fn separator(c: char) -> bool {
    c.is_whitespace() || matches!(c, '-' | '_' | '.' | '/')
}

/// Fuzzy score of `needle` in `hay` (both lower case): -1 if the letters aren't all there in
/// order; more for a prefix, for letters at word starts and for runs of letters.
pub fn fuzzy(needle: &str, hay: &str) -> i64 {
    if needle.is_empty() {
        return 0;
    }
    let len = hay.chars().count() as i64;
    if let Some(at) = hay.find(needle) {
        if at == 0 {
            return 1000 - len;
        }
        let word_start = hay[..at].chars().last().is_some_and(separator);
        return if word_start { 800 } else { 600 } - len;
    }
    let hay: Vec<char> = hay.chars().collect();
    let (mut score, mut h, mut run) = (0i64, 0usize, 0i64);
    for c in needle.chars() {
        if c == ' ' {
            continue;
        }
        let Some(found) = hay[h..].iter().position(|&x| x == c).map(|i| i + h) else {
            return -1;
        };
        run = if found == h { run + 1 } else { 0 };
        score += 10 + run * 8 + if found == 0 || separator(hay[found - 1]) { 20 } else { 0 };
        h = found + 1;
    }
    score - len
}

/// Indices into `apps`, best first, at most 40. No query: the most launched.
pub fn rank(apps: &[App], query: &str, usage: &HashMap<String, u32>) -> Vec<usize> {
    let q = query.to_lowercase();
    let mut scored: Vec<(usize, i64)> = apps
        .iter()
        .enumerate()
        .filter_map(|(i, a)| {
            let n = *usage.get(&a.id).unwrap_or(&0) as i64;
            if q.is_empty() {
                return Some((i, n * 100));
            }
            let name = fuzzy(&q, &a.name_lower);
            let more = fuzzy(&q, &a.generic).max(fuzzy(&q, &a.keywords)).max(fuzzy(&q, &a.id_lower));
            let s = name.max(if more >= 0 { more - 200 } else { -1 });
            (s >= 0).then(|| (i, s + n.min(20) * 15))
        })
        .collect();
    scored.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| apps[a.0].name.to_lowercase().cmp(&apps[b.0].name.to_lowercase())));
    scored.into_iter().take(40).map(|(i, _)| i).collect()
}

/// The command line without the desktop-entry field codes (%U, %f, ...), for terminal apps.
pub fn command_line(app: &App) -> Option<String> {
    let cmd = app.info.commandline()?.to_string_lossy().to_string();
    let words: Vec<&str> = cmd.split_whitespace().filter(|w| !(w.len() == 2 && w.starts_with('%'))).collect();
    Some(words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::fuzzy;

    #[test]
    fn scores() {
        assert_eq!(fuzzy("fire", "firefox"), 1000 - 7);
        assert_eq!(fuzzy("fox", "fire fox"), 800 - 8);
        assert_eq!(fuzzy("efo", "firefox"), 600 - 7);
        assert!(fuzzy("ff", "firefox") > 0);
        assert_eq!(fuzzy("xyz", "firefox"), -1);
        // letters at word starts count more
        assert!(fuzzy("vsc", "visual studio code") > fuzzy("vsc", "vxsxxc"));
    }
}
