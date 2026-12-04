//! The words tab: is a word spelt right (hunspell, en_GB), what it means and what else says the
//! same (WordNet 3.0's database files, read directly). A port of the rune launcher's dict.py.
//!
//! WordNet is found in $SPOTLIGHT_WORDNET (the Nix package sets it), ~/.local/share/wordnet or
//! /usr/share/wordnet; hunspell's dictionary through $DICPATH as usual.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const DICT: &str = "en_GB";

#[derive(Clone, Default)]
pub struct Word {
    pub word: String,
    pub correct: bool,
    pub suggestions: Vec<String>,
    pub senses: Vec<Sense>,
    /// what isn't installed
    pub missing: Vec<String>,
}

#[derive(Clone)]
pub struct Sense {
    pub pos: &'static str,
    pub lemma: String,
    pub words: Vec<String>,
    pub similar: Vec<String>,
    pub broader: Vec<String>,
    pub gloss: String,
    pub examples: Vec<String>,
}

pub fn lookup(text: &str) -> Word {
    let text = text.trim();
    let wordnet = wordnet_dir();
    let (spelling, correct, suggestions) = match spell(text) {
        Some((c, s)) => (true, c, s),
        None => (false, true, Vec::new()),
    };
    let mut missing = Vec::new();
    if !spelling {
        missing.push(format!("hunspell with an {DICT} dictionary"));
    }
    let senses = match &wordnet {
        Some(dir) => senses(dir, text),
        None => {
            missing.push("WordNet".into());
            Vec::new()
        }
    };
    Word { word: text.to_string(), correct, suggestions: suggestions.into_iter().take(12).collect(), senses, missing }
}

fn wordnet_dir() -> Option<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("SPOTLIGHT_WORDNET").map(PathBuf::from).into_iter().collect();
    let data = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share"));
    dirs.push(data.join("wordnet"));
    dirs.push("/usr/share/wordnet".into());
    dirs.into_iter().find(|d| d.join("data.noun").exists())
}

/// (correct, suggestions); a phrase is right when each word in it is. None: no hunspell.
fn spell(text: &str) -> Option<(bool, Vec<String>)> {
    let words: Vec<&str> = text
        .split(|c: char| !(c.is_alphabetic() || c == '\'' || c == '’' || c == '-'))
        .filter(|w| w.chars().next().is_some_and(char::is_alphabetic))
        .collect();
    if words.is_empty() {
        return Some((true, Vec::new()));
    }
    let mut child = Command::new("hunspell")
        .args(["-d", DICT, "-a"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let input: String = words.iter().map(|w| format!("^{w}\n")).collect();
    child.stdin.take()?.write_all(input.as_bytes()).ok()?;
    let out = child.wait_with_output().ok()?;
    if !out.status.success() {
        return None; // no such dictionary
    }
    let (mut correct, mut suggestions) = (true, Vec::new());
    for line in String::from_utf8_lossy(&out.stdout).lines().skip(1) {
        if line.starts_with('&') {
            correct = false;
            if words.len() == 1 {
                if let Some((_, s)) = line.split_once(':') {
                    suggestions = s.split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()).collect();
                }
            }
        } else if line.starts_with('#') {
            correct = false;
        }
    }
    Some((correct, suggestions))
}

const FILES: [(&str, &str); 4] = [("noun", "noun"), ("verb", "verb"), ("adjective", "adj"), ("adverb", "adv")];

/// Inflections back to the base form, tried in order (WordNet's morphy rules).
fn rules(pos: &str) -> &'static [(&'static str, &'static str)] {
    match pos {
        "noun" => &[("s", ""), ("ses", "s"), ("xes", "x"), ("zes", "z"), ("ches", "ch"), ("shes", "sh"), ("men", "man"), ("ies", "y")],
        "verb" => &[("s", ""), ("ies", "y"), ("es", "e"), ("es", ""), ("ed", "e"), ("ed", ""), ("ing", "e"), ("ing", "")],
        "adjective" => &[("er", ""), ("est", ""), ("er", "e"), ("est", "e")],
        _ => &[],
    }
}

/// The line of a sorted WNDB file that starts with `key `, by bisecting the file's bytes. The
/// licence lines at the top start with spaces, so they sort before every word.
fn find_line(path: &Path, key: &str) -> Option<String> {
    let mut f = BufReader::new(File::open(path).ok()?);
    let key = format!("{key} ");
    let key = key.as_bytes();
    let size = f.get_ref().metadata().ok()?.len();
    let mut line_after = |at: u64| -> Vec<u8> {
        let mut buf = Vec::new();
        if f.seek(SeekFrom::Start(at)).is_err() {
            return buf;
        }
        if at > 0 {
            let _ = f.read_until(b'\n', &mut buf);
            buf.clear();
        }
        let _ = f.read_until(b'\n', &mut buf);
        buf
    };
    let (mut lo, mut hi) = (0u64, size);
    while lo < hi {
        let mid = (lo + hi) / 2;
        let line = line_after(mid);
        if line.is_empty() || line.as_slice() >= key {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    let line = line_after(lo);
    line.starts_with(key).then(|| String::from_utf8_lossy(&line).trim_end().to_string())
}

/// "glad(p)" → "glad"; WordNet marks where an adjective may go.
fn clean(w: &str) -> String {
    let w = w.trim();
    let w = match (w.rfind('('), w.ends_with(')')) {
        (Some(i), true) if w[i + 1..w.len() - 1].chars().all(|c| c.is_ascii_lowercase()) => &w[..i],
        _ => w,
    };
    w.replace('_', " ")
}

fn ptr_file(pos: &str) -> &'static str {
    match pos {
        "n" => "noun",
        "v" => "verb",
        "r" => "adv",
        _ => "adj",
    }
}

struct Synset {
    words: Vec<String>,
    /// (symbol, file, offset, target word number or 0)
    pointers: Vec<(String, &'static str, String, usize)>,
    gloss: String,
}

fn synset(dir: &Path, file: &str, offset: &str) -> Option<Synset> {
    let mut f = File::open(dir.join(format!("data.{file}"))).ok()?;
    f.seek(SeekFrom::Start(offset.parse().ok()?)).ok()?;
    let mut buf = Vec::new();
    let mut reader = BufReader::new(f.take(64 * 1024));
    reader.read_until(b'\n', &mut buf).ok()?;
    let record = String::from_utf8_lossy(&buf).to_string();
    let (head, gloss) = record.split_once(" | ").unwrap_or((&record, ""));
    let fields: Vec<&str> = head.split_whitespace().collect();
    let count = usize::from_str_radix(fields.get(3)?, 16).ok()?;
    let words = (0..count).filter_map(|i| fields.get(4 + 2 * i).map(|w| clean(w))).collect();
    let at = 4 + 2 * count;
    let n: usize = fields.get(at)?.parse().ok()?;
    let mut pointers = Vec::new();
    for i in 0..n {
        let p = fields.get(at + 1 + 4 * i..at + 5 + 4 * i)?;
        let target = usize::from_str_radix(p[3].get(2..).unwrap_or("0"), 16).unwrap_or(0);
        pointers.push((p[0].to_string(), ptr_file(p[2]), p[1].to_string(), target));
    }
    Some(Synset { words, pointers, gloss: gloss.trim().to_string() })
}

/// The words of the synsets `pointers` lead to by any of `symbols` (just the one word a
/// word-to-word pointer names).
fn linked(dir: &Path, s: &Synset, symbols: &[&str], limit: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (sym, file, off, target) in &s.pointers {
        if !symbols.contains(&sym.as_str()) {
            continue;
        }
        let Some(other) = synset(dir, file, off) else { continue };
        let words = if *target > 0 { other.words.get(target - 1).cloned().into_iter().collect() } else { other.words };
        for w in words {
            if !out.contains(&w) {
                out.push(w);
            }
        }
    }
    out.truncate(limit);
    out
}

fn senses(dir: &Path, text: &str) -> Vec<Sense> {
    let word = text.to_lowercase().replace(' ', "_");
    let mut found = Vec::new();
    for (pos, file) in FILES {
        let index = dir.join(format!("index.{file}"));
        let exc = dir.join(format!("{file}.exc"));
        let mut tries = vec![word.clone()];
        if let Some(line) = find_line(&exc, &word) {
            tries.extend(line.split_whitespace().skip(1).map(String::from));
        }
        for (suffix, base) in rules(pos) {
            if word.len() > suffix.len() && word.ends_with(suffix) {
                tries.push(format!("{}{base}", &word[..word.len() - suffix.len()]));
            }
        }
        let Some(line) = tries.iter().find_map(|t| find_line(&index, t)) else { continue };
        let parts: Vec<&str> = line.split_whitespace().collect();
        let mut lemma = clean(parts[0]);
        let n_ptrs: usize = parts.get(3).and_then(|n| n.parse().ok()).unwrap_or(0);
        for off in parts.iter().skip(4 + n_ptrs + 2) {
            let Some(s) = synset(dir, file, off) else { continue };
            let (mut gloss, mut examples) = (Vec::new(), Vec::new());
            for part in split_gloss(&s.gloss) {
                if part.starts_with('"') {
                    examples.push(part.trim_matches('"').to_string());
                } else if !part.is_empty() {
                    gloss.push(part);
                }
            }
            // the index is lower case; the synset has the word as it's written ("Paris")
            if let Some(w) = s.words.iter().find(|w| w.to_lowercase() == lemma.to_lowercase()) {
                lemma = w.clone();
            }
            // often the synset is the word alone ("happy"); its near-synonyms are the ones it's
            // "similar to" or says "see also" of, and the wider word it's a kind of
            let similar = linked(dir, &s, &["&", "^"], 14).into_iter().filter(|w| !s.words.contains(w)).collect();
            let broader = linked(dir, &s, &["@", "@i"], 6);
            found.push(Sense {
                pos,
                lemma: lemma.clone(),
                words: s.words.clone(),
                similar,
                broader,
                gloss: gloss.join("; "),
                examples,
            });
        }
    }
    found
}

/// A gloss is "definition; \"example\"; \"example\"": split at the semicolons.
fn split_gloss(gloss: &str) -> Vec<String> {
    gloss.split(';').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect()
}
