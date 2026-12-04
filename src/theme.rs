//! Colours follow COSMIC: dark or light mode and the accent come from its theme files
//! (~/.config/cosmic/com.system76.CosmicTheme.*), re-read every time the panel opens.

use std::path::Path;

pub struct Colors {
    pub dark: bool,
    pub accent: String,
}

pub fn current(home: &Path) -> Colors {
    let cosmic = home.join(".config/cosmic");
    let dark = std::fs::read_to_string(cosmic.join("com.system76.CosmicTheme.Mode/v1/is_dark"))
        .map(|s| s.trim() != "false")
        .unwrap_or(true);
    let theme = if dark { "com.system76.CosmicTheme.Dark" } else { "com.system76.CosmicTheme.Light" };
    let accent = std::fs::read_to_string(cosmic.join(theme).join("v2/accent"))
        .ok()
        .and_then(|s| first_color(&s))
        .unwrap_or_else(|| if dark { "#63d0df".into() } else { "#00525a".into() });
    Colors { dark, accent }
}

/// `base: "#63D0DFFF",` → `#63D0DF` (the first colour in the file is the base)
fn first_color(ron: &str) -> Option<String> {
    let start = ron.find("\"#")? + 1;
    let hex = ron.get(start..start + 7)?;
    hex[1..].chars().all(|c| c.is_ascii_hexdigit()).then(|| hex.to_string())
}

pub fn css(c: &Colors) -> String {
    let (bg, fg) = if c.dark { ("#1b1b1d", "#f2f2f4") } else { ("#f7f7f9", "#18181b") };
    format!(
        r#"
@define-color accent {accent};
@define-color sbg {bg};
@define-color sfg {fg};
{CSS}"#,
        accent = c.accent,
    )
}

const CSS: &str = r#"
window.spotlight { background: transparent; }

.panel {
  background-color: alpha(@sbg, 0.96);
  border: 1px solid alpha(@sfg, 0.10);
  border-radius: 22px;
  box-shadow: 0 24px 60px rgba(0, 0, 0, 0.45), 0 2px 8px rgba(0, 0, 0, 0.25);
  font-family: "Inter", sans-serif;
  color: @sfg;
  transition: opacity 120ms ease-out;
}
.panel.dragging { opacity: 0; }
.panel label, .panel text { color: @sfg; }

.search { min-height: 64px; padding: 0 16px 0 20px; }
.search image.mode-icon { color: @accent; -gtk-icon-size: 22px; }
.search text { font-size: 21px; background: transparent; caret-color: @accent; }
.search text selection { background-color: alpha(@accent, 0.3); }
.search text placeholder { color: alpha(@sfg, 0.38); }

.chip {
  font-size: 11px; color: alpha(@sfg, 0.42);
  padding: 3px 10px; border-radius: 999px;
}
.chip.active { background-color: alpha(@accent, 0.18); color: @accent; }

.divider { background-color: alpha(@sfg, 0.08); min-height: 1px; }

.panel list { background: transparent; padding: 6px 0; }
.panel row { outline: none; }
row.section { padding: 10px 22px 4px; background: transparent; }
row.section label {
  font-size: 10.5px; font-weight: 600; letter-spacing: 1.2px; color: alpha(@sfg, 0.42);
}

row.result {
  margin: 0 8px; padding: 0 14px; min-height: 50px;
  border-radius: 12px; background: transparent;
}
row.result.calc { min-height: 64px; }
row.result:hover { background-color: alpha(@sfg, 0.05); }
row.result:selected {
  background-color: alpha(@accent, 0.15);
  box-shadow: inset 3px 0 0 @accent;
}

.title { font-size: 14.5px; font-weight: 500; }
.calc .title { font-family: "Martian Mono", monospace; font-size: 22px; }
.subtitle { font-size: 11.5px; color: alpha(@sfg, 0.58); }
.hint { font-size: 11px; color: alpha(@sfg, 0.55); }

.badge {
  min-width: 32px; min-height: 32px; border-radius: 9px;
  background-color: alpha(@sfg, 0.07); color: @sfg;
}
.badge.accent { background-color: alpha(@accent, 0.18); color: @accent; }
.badge image { -gtk-icon-size: 18px; }

.empty { color: alpha(@sfg, 0.5); padding: 22px; }
"#;
