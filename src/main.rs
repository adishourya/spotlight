//! spotlight: a launcher for Wayland. Apps, the clipboard history, files in ~, maths (qalc) and
//! words (hunspell + WordNet), in one card over the screen. A port of the rune shell's
//! Quickshell launcher (hyprland-rune, Launcher.qml) to Rust and GTK4, standalone.
//!
//! One resident process; every later `spotlight` talks to it:
//!     spotlight                  toggle apps
//!     spotlight toggle <tab>     open on a tab, switch to it, or close it if it is showing
//!     spotlight open <tab>       open on apps | clip | files | calc | dict
//!     spotlight close
//!     spotlight daemon           start hidden (at login), so the first open is instant
//!     spotlight print <tab> <query>   what a query finds, as text, no window (for testing)

mod apps;
mod clip;
mod config;
mod dict;
mod files;
mod look;
mod preview;
mod ui;

use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::OnceCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

const APP_ID: &str = "dev.adishourya.Spotlight";

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("print") {
        print(&args[1..]);
        return glib::ExitCode::SUCCESS;
    }

    let app = gtk::Application::builder().application_id(APP_ID).flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE).build();
    let ui: Rc<OnceCell<ui::Shared>> = Rc::default();

    app.connect_startup({
        let ui = ui.clone();
        move |app| {
            // stay alive with the card hidden, and keep the clipboard history while alive
            std::mem::forget(app.hold());
            let problem: clip::Problem = Arc::new(Mutex::new(None));
            clip::watch(problem.clone());
            let _ = ui.set(ui::build(app, problem));
        }
    });
    // the first instance gets its own arguments here too, then every later one's
    app.connect_command_line(move |_, line| {
        let args: Vec<String> = line.arguments().iter().skip(1).map(|a| a.to_string_lossy().to_string()).collect();
        let ui = ui.get().expect("built in startup");
        match args.first().map(String::as_str) {
            None => ui::toggle(ui, ui::Mode::Apps),
            Some("toggle") => ui::toggle(ui, args.get(1).and_then(|m| ui::Mode::parse(m)).unwrap_or(ui::Mode::Apps)),
            Some("open") => ui::show(ui, args.get(1).and_then(|m| ui::Mode::parse(m)).unwrap_or(ui::Mode::Apps)),
            Some("close") => ui::hide(ui),
            Some("daemon") => {}
            Some(other) => {
                eprintln!("spotlight: unknown command {other:?}; try toggle, open <tab>, close, daemon");
                return glib::ExitCode::FAILURE;
            }
        }
        glib::ExitCode::SUCCESS
    });
    app.run()
}

/// `spotlight print apps|files|clip|dict <query>`
fn print(args: &[String]) {
    let tab = args.first().map(String::as_str).unwrap_or("apps");
    let query = args.get(1..).unwrap_or(&[]).join(" ");
    let home = glib::home_dir();
    match tab {
        "files" => {
            let t = std::time::Instant::now();
            let index = files::index(&home);
            let indexed = t.elapsed();
            let t = std::time::Instant::now();
            let hits = files::search(&index, &query, &home, &mut files::matcher());
            println!("{} in the index ({indexed:.0?}), searched in {:.1?}", index.len(), t.elapsed());
            let now = glib::real_time() / 1_000_000;
            for h in hits.iter().take(15) {
                let when = h.modified.map(|m| preview::ago(m, now)).unwrap_or_default();
                println!("~/{}{}    {when}", h.rel, if h.dir { "/" } else { "" });
            }
        }
        "dict" => {
            let w = dict::lookup(&query);
            println!("{}: {}, suggestions {:?}, missing {:?}", w.word, if w.correct { "spelt right" } else { "misspelt" }, w.suggestions, w.missing);
            for s in w.senses.iter().take(6) {
                println!("  {} {}: {}  ≈ {:?}  similar {:?}  a kind of {:?}  {:?}", s.pos, s.lemma, s.gloss, s.words, s.similar, s.broader, s.examples);
            }
        }
        "clip" => {
            for c in clip::list(&glib::user_cache_dir().join("spotlight/clip")).iter().take(10) {
                println!("{}  {}{}", c.id, c.text, if c.image.is_some() { "  [thumbnail]" } else { "" });
            }
        }
        _ => {
            let apps = apps::load();
            for i in apps::rank(&apps, &query, &ui::load_usage()).into_iter().take(10) {
                println!("{}  ({}){}", apps[i].name, apps[i].id, if apps[i].terminal { "  [terminal]" } else { "" });
            }
        }
    }
}
