//! spotlight: a launcher for Wayland. Apps and a calculator; Tab switches to files and folders.
//!
//! One resident process: the first `spotlight` starts it and shows the panel, every later
//! `spotlight` (a COSMIC shortcut) toggles it. `spotlight --background` starts it hidden, for
//! login, so the first press is instant. Port of glass's Quickshell spotlight (2026-12-04).

mod calc;
mod search;
mod theme;

use gtk::prelude::*;
use gtk::{cairo, gdk, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use nucleo_matcher::Matcher;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

const APP_ID: &str = "dev.adishourya.Spotlight";
const MAX_APPS: usize = 8;
const MAX_FILES: usize = 14;
/// the file list is rebuilt on open when it is older than this
const FILES_FRESH: Duration = Duration::from_secs(60);

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Apps,
    Files,
}

enum Item {
    Calc { value: f64, text: String, expr: String },
    App(usize),
    File(search::Entry),
}

impl Item {
    fn section(&self) -> &'static str {
        match self {
            Item::Calc { .. } => "Calculator",
            Item::App(_) => "Applications",
            Item::File(_) => "Files and folders",
        }
    }
}

struct State {
    mode: Mode,
    home: PathBuf,
    apps: Vec<search::App>,
    apps_stale: bool,
    files: Arc<Vec<search::Entry>>,
    files_at: Option<Instant>,
    indexing: bool,
    calc: calc::Calc,
    usage: HashMap<String, u32>,
    results: Vec<Item>,
    selected: usize,
    app_matcher: Matcher,
    path_matcher: Matcher,
}

struct Ui {
    window: gtk::ApplicationWindow,
    backdrop: gtk::Box,
    panel: gtk::Box,
    mode_icon: gtk::Image,
    text: gtk::Text,
    chip: gtk::Label,
    divider: gtk::Separator,
    scroller: gtk::ScrolledWindow,
    list: gtk::ListBox,
    /// the list row of each result, and its key hint
    rows: RefCell<Vec<(gtk::ListBoxRow, gtk::Label)>>,
    css: gtk::CssProvider,
    fitted: Cell<(i32, i32)>,
    state: RefCell<State>,
    _app_monitor: gio::AppInfoMonitor,
}

type Shared = Rc<Ui>;

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    // `spotlight --print [--files] <query>`: the results as text, no window (for testing)
    if args.get(1).is_some_and(|a| a == "--print") {
        let files = args.get(2).is_some_and(|a| a == "--files");
        let query = args[if files { 3 } else { 2 }..].join(" ");
        print_results(&query, files);
        return glib::ExitCode::SUCCESS;
    }
    let background = args.iter().any(|a| a == "--background");
    let app = gtk::Application::builder().application_id(APP_ID).build();
    let ui: Rc<OnceCell<Shared>> = Rc::default();
    let start_hidden = Rc::new(Cell::new(background));

    app.connect_startup({
        let ui = ui.clone();
        move |app| {
            // stay alive with the panel hidden
            std::mem::forget(app.hold());
            let _ = ui.set(build(app));
        }
    });
    app.connect_activate(move |_| {
        let ui = ui.get().expect("built in startup");
        if start_hidden.replace(false) {
            return;
        }
        if ui.window.is_visible() {
            hide(ui);
        } else {
            show(ui);
        }
    });

    if background {
        // at login: if one is already running, leave it alone rather than toggling it
        if app.register(None::<&gio::Cancellable>).is_ok() && app.is_remote() {
            return glib::ExitCode::SUCCESS;
        }
    }
    // GApplication would reject our own flags
    app.run_with_args(&["spotlight"])
}

fn build(app: &gtk::Application) -> Shared {
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("spotlight")
        .decorated(false)
        .css_classes(["spotlight"])
        .build();
    // a transparent overlay over the whole output: the panel sits in it, a click beside it closes
    window.init_layer_shell();
    window.set_layer(Layer::Overlay);
    window.set_namespace(Some("spotlight"));
    for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
        window.set_anchor(edge, true);
    }
    window.set_exclusive_zone(-1);
    window.set_keyboard_mode(KeyboardMode::Exclusive);

    let mode_icon = gtk::Image::from_icon_name("system-search-symbolic");
    mode_icon.add_css_class("mode-icon");
    let text = gtk::Text::builder().hexpand(true).valign(gtk::Align::Center).build();
    let chip = gtk::Label::builder().valign(gtk::Align::Center).css_classes(["chip"]).build();
    let search_row = gtk::Box::builder().spacing(14).css_classes(["search"]).build();
    search_row.append(&mode_icon);
    search_row.append(&text);
    search_row.append(&chip);

    let divider = gtk::Separator::builder().css_classes(["divider"]).build();
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .max_content_height(420)
        .child(&list)
        .build();

    let panel = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Start)
        .width_request(640)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["panel"])
        .build();
    panel.append(&search_row);
    panel.append(&divider);
    panel.append(&scroller);

    let backdrop = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).vexpand(true).build();
    backdrop.append(&panel);
    window.set_child(Some(&backdrop));

    let css = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(
        &gtk::prelude::WidgetExt::display(&window),
        &css,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    let home = glib::home_dir();
    let app_monitor = gio::AppInfoMonitor::get();
    let ui: Shared = Rc::new(Ui {
        window,
        backdrop,
        panel,
        mode_icon,
        text,
        chip,
        divider,
        scroller,
        list,
        rows: RefCell::default(),
        css,
        fitted: Cell::new((0, 0)),
        state: RefCell::new(State {
            mode: Mode::Apps,
            usage: load_usage(&home),
            home,
            apps: search::load_apps(),
            apps_stale: false,
            files: Arc::default(),
            files_at: None,
            indexing: false,
            calc: calc::Calc::default(),
            results: Vec::new(),
            selected: 0,
            app_matcher: search::app_matcher(),
            path_matcher: search::path_matcher(),
        }),
        _app_monitor: app_monitor.clone(),
    });

    // newly installed or removed apps are picked up the next time the panel opens
    app_monitor.connect_changed({
        let ui = ui.clone();
        move |_| ui.state.borrow_mut().apps_stale = true
    });

    ui.text.connect_changed({
        let ui = ui.clone();
        move |_| {
            ui.state.borrow_mut().selected = 0;
            refresh(&ui);
        }
    });

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed({
        let ui = ui.clone();
        move |_, key, _, mods| on_key(&ui, key, mods)
    });
    ui.window.add_controller(keys);

    // a click outside the panel closes it
    let outside = gtk::GestureClick::new();
    outside.connect_released({
        let ui = ui.clone();
        move |_, _, x, y| {
            let inside = ui
                .panel
                .compute_bounds(&ui.backdrop)
                .is_some_and(|b| b.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)));
            if !inside {
                hide(&ui);
            }
        }
    });
    ui.backdrop.add_controller(outside);

    let chip_click = gtk::GestureClick::new();
    chip_click.connect_released({
        let ui = ui.clone();
        move |g, _, _, _| {
            g.set_state(gtk::EventSequenceState::Claimed);
            toggle_mode(&ui);
        }
    });
    ui.chip.add_controller(chip_click);

    // size the panel from the output: 45% wide (at least 640px), 22% down
    ui.window.connect_realize({
        let ui = ui.clone();
        move |w| {
            if let Some(surface) = w.surface() {
                let ui = ui.clone();
                surface.connect_layout(move |_, width, height| fit(&ui, width, height));
            }
        }
    });

    ensure_files(&ui, true);
    ui
}

fn fit(ui: &Ui, w: i32, h: i32) {
    if ui.fitted.replace((w, h)) == (w, h) || w <= 0 || h <= 0 {
        return;
    }
    let width = (w as f64 * 0.45).max(640.0).min(w as f64 - 80.0) as i32;
    ui.panel.set_width_request(width);
    ui.panel.set_margin_top((h as f64 * 0.22) as i32);
    ui.scroller.set_max_content_height((h as f64 * 0.5) as i32);
}

fn show(ui: &Shared) {
    {
        let mut st = ui.state.borrow_mut();
        let colors = theme::current(&st.home);
        ui.css.load_from_string(&theme::css(&colors));
        if let Some(settings) = gtk::Settings::default() {
            settings.set_gtk_application_prefer_dark_theme(colors.dark);
        }
        if st.apps_stale {
            st.apps = search::load_apps();
            st.apps_stale = false;
        }
    }
    ensure_files(ui, false);
    ui.text.set_text("");
    set_mode(ui, Mode::Apps);
    ui.window.present();
    ui.text.grab_focus();
}

fn hide(ui: &Ui) {
    ui.window.set_visible(false);
    set_dragging(ui, false);
}

fn on_key(ui: &Shared, key: gdk::Key, mods: gdk::ModifierType) -> glib::Propagation {
    use gdk::Key;
    let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
    match key {
        Key::Escape => hide(ui),
        Key::Tab | Key::ISO_Left_Tab => toggle_mode(ui),
        Key::Down => step(ui, 1),
        Key::Up => step(ui, -1),
        Key::n | Key::j if ctrl => step(ui, 1),
        Key::p | Key::k if ctrl => step(ui, -1),
        Key::Return | Key::KP_Enter => {
            let selected = ui.state.borrow().selected;
            activate(ui, selected, ctrl);
        }
        Key::BackSpace if ui.text.text().is_empty() && ui.state.borrow().mode == Mode::Files => {
            set_mode(ui, Mode::Apps)
        }
        _ => return glib::Propagation::Proceed,
    }
    glib::Propagation::Stop
}

fn toggle_mode(ui: &Shared) {
    let mode = ui.state.borrow().mode;
    set_mode(ui, if mode == Mode::Files { Mode::Apps } else { Mode::Files });
}

fn set_mode(ui: &Shared, mode: Mode) {
    {
        let mut st = ui.state.borrow_mut();
        st.mode = mode;
        st.selected = 0;
    }
    let files = mode == Mode::Files;
    ui.mode_icon.set_icon_name(Some(if files { "folder-open-symbolic" } else { "system-search-symbolic" }));
    ui.text.set_placeholder_text(Some(if files { "Search files and folders" } else { "Search apps or calculate" }));
    ui.chip.set_label(if files { "files  ⇥" } else { "⇥  files" });
    if files {
        ui.chip.add_css_class("active");
        ensure_files(ui, false);
    } else {
        ui.chip.remove_css_class("active");
    }
    refresh(ui);
}

/// Rebuild the file list in the background if it is missing, stale, or `force`d.
fn ensure_files(ui: &Shared, force: bool) {
    let home = {
        let mut st = ui.state.borrow_mut();
        let fresh = st.files_at.is_some_and(|t| t.elapsed() < FILES_FRESH);
        if st.indexing || (fresh && !force) {
            return;
        }
        st.indexing = true;
        st.home.clone()
    };
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let files = gio::spawn_blocking(move || search::index_files(&home)).await.unwrap_or_default();
        let files_mode = {
            let mut st = ui.state.borrow_mut();
            st.files = Arc::new(files);
            st.files_at = Some(Instant::now());
            st.indexing = false;
            st.mode == Mode::Files
        };
        if files_mode && ui.window.is_visible() {
            refresh(&ui);
        }
    });
}

fn refresh(ui: &Shared) {
    let query = ui.text.text().trim().to_string();
    let waiting;
    {
        let mut st = ui.state.borrow_mut();
        let st = &mut *st;
        let mut out = Vec::new();
        if !query.is_empty() {
            match st.mode {
                Mode::Apps => {
                    if let Some(a) = st.calc.evaluate(&query) {
                        let expr = query.trim_start_matches('=').trim().to_string();
                        out.push(Item::Calc { value: a.value, text: a.text, expr });
                    }
                    let ranked = search::rank_apps(&st.apps, &query, &st.usage, &mut st.app_matcher);
                    out.extend(ranked.into_iter().take(MAX_APPS).map(Item::App));
                }
                Mode::Files => {
                    let files = st.files.clone();
                    let hits = search::rank_files(&files, &query, &mut st.path_matcher, MAX_FILES);
                    out.extend(hits.into_iter().cloned().map(Item::File));
                }
            }
        }
        waiting = st.mode == Mode::Files && !query.is_empty() && out.is_empty() && st.files_at.is_none();
        st.selected = st.selected.min(out.len().saturating_sub(1));
        st.results = out;
    }
    render(ui, waiting);
}

fn render(ui: &Shared, waiting: bool) {
    while let Some(child) = ui.list.first_child() {
        ui.list.remove(&child);
    }
    let mut rows = ui.rows.borrow_mut();
    rows.clear();
    let st = ui.state.borrow();
    let mut section = "";
    for (i, item) in st.results.iter().enumerate() {
        if item.section() != section {
            section = item.section();
            ui.list.append(&header(&section.to_uppercase()));
        }
        let (row, hint) = result_row(ui, &st, item, i);
        ui.list.append(&row);
        rows.push((row, hint));
    }
    if waiting {
        ui.list.append(&header("INDEXING YOUR FILES…"));
    }
    let any = !st.results.is_empty() || waiting;
    ui.divider.set_visible(any);
    ui.scroller.set_visible(any);
    ui.scroller.vadjustment().set_value(0.0);
    let selected = st.selected;
    drop(st);
    drop(rows);
    select(ui, selected);
}

fn header(label: &str) -> gtk::ListBoxRow {
    gtk::ListBoxRow::builder()
        .selectable(false)
        .activatable(false)
        .focusable(false)
        .css_classes(["section"])
        .child(&gtk::Label::builder().label(label).xalign(0.0).build())
        .build()
}

fn result_row(ui: &Shared, st: &State, item: &Item, index: usize) -> (gtk::ListBoxRow, gtk::Label) {
    let (icon, title, subtitle, hint): (gtk::Widget, String, String, &str) = match item {
        Item::Calc { text, expr, .. } => {
            (badge("accessories-calculator-symbolic", true), text.clone(), format!("{expr} ="), "↵ copy")
        }
        Item::App(i) => {
            let app = &st.apps[*i];
            let gicon = app.icon.clone().unwrap_or_else(|| themed(&["application-x-executable"]));
            let image = gtk::Image::builder().gicon(&gicon).pixel_size(32).build();
            (image.upcast(), app.name.clone(), app.subtitle.clone(), "↵ open")
        }
        Item::File(e) => {
            let path = e.path(&st.home);
            let gicon = if e.is_dir {
                themed(&["folder"])
            } else {
                let (ctype, _) = gio::content_type_guess(Some(&path), None);
                gio::content_type_get_icon(&ctype)
            };
            let image = gtk::Image::builder().gicon(&gicon).pixel_size(32).build();
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let dir = Path::new(&e.rel).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            let dir = if dir.is_empty() { "~".to_string() } else { format!("~/{dir}") };
            (image.upcast(), name, dir, "↵ open   ⌃↵ show   drag to copy")
        }
    };

    let titles = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(1)
        .hexpand(true)
        .valign(gtk::Align::Center)
        .build();
    let ellipsize = if matches!(item, Item::File(_)) { gtk::pango::EllipsizeMode::Middle } else { gtk::pango::EllipsizeMode::End };
    titles.append(&gtk::Label::builder().label(&title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["title"]).build());
    if !subtitle.is_empty() {
        titles.append(&gtk::Label::builder().label(&subtitle).xalign(0.0).ellipsize(ellipsize).css_classes(["subtitle"]).build());
    }
    let hint = gtk::Label::builder().label(hint).visible(false).valign(gtk::Align::Center).css_classes(["hint"]).build();

    let content = gtk::Box::builder().spacing(14).build();
    icon.set_valign(gtk::Align::Center);
    content.append(&icon);
    content.append(&titles);
    content.append(&hint);

    let row = gtk::ListBoxRow::builder().child(&content).focusable(false).css_classes(["result"]).build();
    if matches!(item, Item::Calc { .. }) {
        row.add_css_class("calc");
    }

    // click opens; middle or ctrl+click shows a file in its folder
    let click = gtk::GestureClick::builder().button(0).build();
    click.connect_released({
        let ui = ui.clone();
        move |g, _, _, _| {
            let alt = g.current_button() == 2 || g.current_event_state().contains(gdk::ModifierType::CONTROL_MASK);
            activate(&ui, index, alt);
        }
    });
    row.add_controller(click);

    if let Item::File(e) = item {
        row.add_controller(file_drag(ui, &row, e.path(&st.home)));
    }
    (row, hint)
}

/// Drag a file out of the panel: a file list (text/uri-list), which file managers copy and
/// upload fields accept. While dragging, the overlay lets the pointer through to the windows below.
fn file_drag(ui: &Shared, row: &gtk::ListBoxRow, path: PathBuf) -> gtk::DragSource {
    let drag = gtk::DragSource::builder().actions(gdk::DragAction::COPY).build();
    drag.connect_prepare(move |_, _, _| {
        let files = gdk::FileList::from_array(&[gio::File::for_path(&path)]);
        Some(gdk::ContentProvider::for_value(&files.to_value()))
    });
    drag.connect_drag_begin({
        let ui = ui.clone();
        let row = row.downgrade();
        move |src, _| {
            if let Some(row) = row.upgrade() {
                src.set_icon(Some(&gtk::WidgetPaintable::new(Some(&row))), 24, 24);
            }
            set_dragging(&ui, true);
        }
    });
    drag.connect_drag_end({
        let ui = ui.clone();
        move |_, _, _| hide(&ui)
    });
    drag
}

fn set_dragging(ui: &Ui, on: bool) {
    if let Some(surface) = ui.window.surface() {
        // an empty input region lets the pointer through; None restores the whole surface
        let empty = cairo::Region::create();
        surface.set_input_region(if on { Some(&empty) } else { None });
    }
    if on {
        ui.panel.add_css_class("dragging");
    } else {
        ui.panel.remove_css_class("dragging");
    }
}

fn badge(icon: &str, accent: bool) -> gtk::Widget {
    let b = gtk::Box::builder().halign(gtk::Align::Center).valign(gtk::Align::Center).css_classes(["badge"]).build();
    if accent {
        b.add_css_class("accent");
    }
    let image = gtk::Image::builder().gicon(&themed(&[icon, "accessories-calculator"])).hexpand(true).halign(gtk::Align::Center).build();
    b.append(&image);
    b.upcast()
}

fn themed(names: &[&str]) -> gio::Icon {
    gio::ThemedIcon::from_names(names).upcast()
}

fn step(ui: &Shared, delta: i32) {
    let selected = {
        let mut st = ui.state.borrow_mut();
        let n = st.results.len() as i32;
        if n == 0 {
            return;
        }
        st.selected = (st.selected as i32 + delta).rem_euclid(n) as usize;
        st.selected
    };
    select(ui, selected);
}

fn select(ui: &Shared, index: usize) {
    let rows = ui.rows.borrow();
    for (i, (_, hint)) in rows.iter().enumerate() {
        hint.set_visible(i == index);
    }
    let Some((row, _)) = rows.get(index) else {
        ui.list.unselect_all();
        return;
    };
    ui.list.select_row(Some(row));
    // keep it in view
    if let Some(b) = row.compute_bounds(&ui.list) {
        let adj = ui.scroller.vadjustment();
        let (top, bottom) = (b.y() as f64, (b.y() + b.height()) as f64);
        if top < adj.value() {
            adj.set_value(top);
        } else if bottom > adj.value() + adj.page_size() {
            adj.set_value(bottom - adj.page_size());
        }
    }
}

fn activate(ui: &Shared, index: usize, alt: bool) {
    let ctx = gtk::prelude::WidgetExt::display(&ui.window).app_launch_context();
    {
        let mut st = ui.state.borrow_mut();
        let st = &mut *st;
        let Some(item) = st.results.get(index) else { return };
        match item {
            Item::Calc { value, text, .. } => {
                // the result is pasteable as long as this process runs, which it does
                ui.window.clipboard().set_text(text);
                st.calc.remember(*value);
            }
            Item::App(i) => {
                let app = &st.apps[*i];
                *st.usage.entry(app.id.clone()).or_default() += 1;
                save_usage(&st.home, &st.usage);
                if let Err(e) = app.info.launch(&[], Some(&ctx)) {
                    eprintln!("spotlight: launching {}: {e}", app.id);
                }
            }
            Item::File(e) => {
                let path = e.path(&st.home);
                if alt {
                    reveal(path);
                } else {
                    open_path(&path, &ctx);
                }
            }
        }
    }
    hide(ui);
}

fn open_path(path: &Path, ctx: &gdk::AppLaunchContext) {
    let uri = gio::File::for_path(path).uri();
    if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, Some(ctx)) {
        eprintln!("spotlight: opening {uri}: {e}");
    }
}

/// Show a file selected in the file manager (org.freedesktop.FileManager1), or open its folder.
fn reveal(path: PathBuf) {
    let ctx = gdk::Display::default().map(|d| d.app_launch_context());
    glib::spawn_future_local(async move {
        let uri = gio::File::for_path(&path).uri().to_string();
        let shown = match gio::bus_get_future(gio::BusType::Session).await {
            Ok(bus) => bus
                .call_future(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1",
                    "ShowItems",
                    Some(&(vec![uri], "").to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    3000,
                )
                .await
                .is_ok(),
            Err(_) => false,
        };
        if !shown {
            if let (Some(parent), Some(ctx)) = (path.parent(), ctx) {
                open_path(parent, &ctx);
            }
        }
    });
}

fn usage_path(home: &Path) -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/state"));
    state.join("spotlight/usage.json")
}

/// how often each app was launched from here, by desktop id
fn load_usage(home: &Path) -> HashMap<String, u32> {
    std::fs::read(usage_path(home)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_usage(home: &Path, usage: &HashMap<String, u32>) {
    let path = usage_path(home);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_vec_pretty(usage) {
        let _ = std::fs::write(path, json);
    }
}

fn print_results(query: &str, files: bool) {
    let home = glib::home_dir();
    if files {
        let started = Instant::now();
        let index = search::index_files(&home);
        let indexed = started.elapsed();
        let started = Instant::now();
        let hits = search::rank_files(&index, query, &mut search::path_matcher(), MAX_FILES);
        println!("{} entries indexed in {indexed:.0?}, ranked in {:.1?}", index.len(), started.elapsed());
        for e in hits {
            println!("{}~/{}", if e.is_dir { "[dir] " } else { "" }, e.rel);
        }
        return;
    }
    if let Some(a) = calc::Calc::default().evaluate(query) {
        println!("= {}", a.text);
    }
    let apps = search::load_apps();
    for i in search::rank_apps(&apps, query, &load_usage(&home), &mut search::app_matcher()).into_iter().take(MAX_APPS) {
        println!("{}  ({})", apps[i].name, apps[i].id);
    }
}
