//! ~/.config/spotlight/config, read each time the launcher opens. `key = value` lines, `#` comments:
//!
//!     accent = #8ab5f7        # the highlight colour
//!     terminal = kitty -e     # runs apps that want a terminal (Terminal=true); the command follows
//!
//! Without a terminal set, the first of ghostty, kitty, foot, alacritty, wezterm and cosmic-term
//! that's installed is used.

use std::path::Path;

pub struct Config {
    pub accent: String,
    pub terminal: Option<String>,
}

impl Default for Config {
    fn default() -> Self {
        Config { accent: "#8ab5f7".into(), terminal: None }
    }
}

pub fn load(home: &Path) -> Config {
    let dir = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from).unwrap_or_else(|| home.join(".config"));
    let mut c = Config::default();
    let Ok(text) = std::fs::read_to_string(dir.join("spotlight/config")) else { return c };
    for line in text.lines() {
        let line = line.split(" #").next().unwrap_or("").trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim().trim_matches('"').to_string();
        match k.trim() {
            "accent" if is_hex(&v) => c.accent = v,
            "terminal" if !v.is_empty() => c.terminal = Some(v),
            _ => {}
        }
    }
    c
}

fn is_hex(v: &str) -> bool {
    v.len() == 7 && v.starts_with('#') && v[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// The command that runs `cmd` in a terminal window: `<terminal> -e sh -c <cmd>`.
pub fn terminal_argv(c: &Config, home: &Path, cmd: &str) -> Option<Vec<String>> {
    let mut argv: Vec<String> = match &c.terminal {
        Some(t) => t.split_whitespace().map(String::from).collect(),
        None => {
            let found = ["ghostty", "kitty", "foot", "alacritty", "wezterm", "cosmic-term"].into_iter().find_map(|t| {
                crate::clip::which(t).or_else(|| Some(home.join(".local/bin").join(t)).filter(|p| p.is_file()))
            })?;
            let name = found.file_name()?.to_str()?.to_string();
            let mut v = vec![found.to_string_lossy().to_string()];
            match name.as_str() {
                "foot" => {}
                "wezterm" => v.extend(["start".into(), "--".into()]),
                _ => v.push("-e".into()),
            }
            v
        }
    };
    argv.extend(["sh".into(), "-c".into(), cmd.to_string()]);
    Some(argv)
}
