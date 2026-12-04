//! The look, after the rune shell's Look.qml: near-black surfaces, light ink, one accent.
//! Sizes written U(n) grow with the screen: ×1 at 1100px tall, at most ×1.6.

pub fn css(accent: &str, u: f64) -> String {
    let css = format!("@define-color accent {accent};\n{CSS}");
    scale(&css, u)
}

fn scale(css: &str, u: f64) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("U(") {
        out.push_str(&rest[..i]);
        let after = &rest[i + 2..];
        let end = after.find(')').unwrap_or(0);
        let n: f64 = after[..end].parse().unwrap_or(0.0);
        out.push_str(&format!("{}px", (n * u).round()));
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    out
}

const CSS: &str = r#"
@define-color text #eef0f3;
@define-color dim #8b919b;
@define-color faint #565c66;
@define-color attention #ff9a3c;
@define-color surface0 #0b0b0d;
@define-color surface1 #121317;
@define-color surface3 #16171a;

window.spotlight { background-color: rgba(0, 0, 0, 0.35); transition: background-color 120ms; }
window.spotlight.dragging, window.spotlight.plain { background-color: transparent; }

.card, .card label, .card text, .card entry { font-family: "Inter", sans-serif; color: @text; }
.card {
  background-color: @surface0;
  border: 1px solid alpha(white, 0.08);
  border-radius: 22px;
  box-shadow: 0 24px 70px rgba(0, 0, 0, 0.55);
}
window.plain .card { border-radius: 0; border: none; box-shadow: none; }

.header { min-height: U(64); padding: 0 U(20) 0 U(18); border-bottom: 1px solid alpha(white, 0.06); }
.chip {
  font-size: U(11); font-weight: 650; letter-spacing: 0.8px; color: @accent;
  background-color: alpha(@accent, 0.12); border: 1px solid alpha(@accent, 0.30);
  border-radius: U(7); padding: U(4) U(9);
}
.query { font-size: U(21); background: transparent; caret-color: @accent; }
.query selection { background-color: alpha(@accent, 0.35); }
.query placeholder { color: @faint; }
.tab { font-size: U(11); font-weight: 650; letter-spacing: 0.8px; color: @faint; }
.tab:hover { color: @dim; }
.tab.active { color: @text; }

.footer { min-height: U(34); padding: 0 U(20); border-top: 1px solid alpha(white, 0.06); }
.footer label { font-size: U(11); letter-spacing: 0.3px; color: @faint; }
.footer .move { opacity: 0.6; }

.card list { background: transparent; padding: U(8) 0; }
.card row { outline: none; }
.card row.item {
  margin: 1px U(8); padding: 0 U(14) 0 U(16); min-height: U(56);
  border-radius: U(10); background: transparent;
}
.card row.item.picture { min-height: U(96); }
.card row.item:hover { background-color: alpha(white, 0.025); }
.card row.item:selected { background-color: @surface3; box-shadow: inset 3px 0 0 @accent; }
.title { font-size: U(15); font-weight: 500; }
.calc .title { font-size: U(20); font-weight: 600; color: @accent; font-feature-settings: "tnum"; }
.hint .title { color: @dim; }
.subtitle { font-size: U(12); color: @faint; }
.when { font-size: U(12); color: @faint; font-feature-settings: "tnum"; }
.tile {
  min-width: U(30); min-height: U(30); border-radius: U(8);
  background-color: alpha(@accent, 0.10); border: 1px solid alpha(@accent, 0.22);
}
.tile label { font-size: U(14); font-weight: 650; color: @accent; }
.thumb { border-radius: U(6); background-color: @surface1; border: 1px solid alpha(white, 0.08); }
.hint image { opacity: 0.5; }

.pane {
  margin: U(12) U(12) U(12) 0; border-radius: U(10);
  background-color: @surface1; border: 1px solid alpha(white, 0.06);
}
.pane .stage { margin: U(16); }
.pane .empty { font-size: U(13); color: @faint; }
.pane .count { font-size: U(11); font-weight: 650; letter-spacing: 0.6px; color: @faint; margin-bottom: U(6); }
.pane .entry { font-size: U(14); color: @dim; }
.pane .entry.folder { color: @accent; }
.pane .code { font-family: "Martian Mono", monospace; font-size: U(12); color: @dim; }
.pane .cliptext { font-size: U(15); }
.pane .bigtile {
  min-width: U(80); min-height: U(80); border-radius: U(16);
  background-color: alpha(@accent, 0.10); border: 1px solid alpha(@accent, 0.22);
}
.pane .bigtile label { font-size: U(16); font-weight: 650; letter-spacing: 0.6px; color: @accent; }
.pane .info { margin: 0 U(16) U(14); padding-top: U(10); border-top: 1px solid alpha(white, 0.06); }
.pane .info-title { font-size: U(15); font-weight: 600; }
.pane .info-meta { font-size: U(12); color: @faint; font-feature-settings: "tnum"; }

.lemma { font-size: U(26); font-weight: 650; color: @accent; }
.pos { font-size: U(11); font-weight: 650; letter-spacing: 0.8px; color: @faint; margin-top: U(8); }
.num { font-size: U(15); color: @faint; font-feature-settings: "tnum"; }
.gloss { font-size: U(15); }
.example { font-size: U(13); font-style: italic; color: @faint; }
.synonyms { font-size: U(13); color: @dim; }
.broader { font-size: U(13); color: @faint; }
.note { font-size: U(14); color: @dim; }

.dialog-shade { background-color: rgba(0, 0, 0, 0.55); border-radius: 22px; }
.dialog {
  padding: U(20); border-radius: U(12); background-color: @surface1;
  border: 1px solid alpha(white, 0.10);
}
.dialog.danger { border-color: alpha(@attention, 0.45); }
.dialog .heading { font-size: U(11); font-weight: 650; letter-spacing: 0.8px; color: @accent; }
.dialog.danger .heading { color: @attention; }
.dialog .where { font-size: U(12); color: @faint; }
.dialog .name { font-size: U(19); font-weight: 600; }
.dialog entry {
  font-size: U(17); min-height: U(44); border-radius: U(8); background-color: @surface0;
  border: 1px solid alpha(@accent, 0.45); box-shadow: none; outline: none; padding: 0 U(12);
}
.dialog entry.error { border-color: @attention; }
.dialog .message { font-size: U(11); color: @faint; }
.dialog .message.error { color: @attention; }
"#;
