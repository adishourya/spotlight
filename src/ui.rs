//! The launcher window: a card (60% of the screen, movable) on a dimmed layer-shell overlay, with
//! the query and the tabs on top, the results, a preview beside them for files, clipboard
//! entries and words, and the keys for what's selected at the bottom.

use crate::{apps, clip, config, dict, files, look, preview};
use gtk::prelude::*;
use gtk::{cairo, gdk, gdk_pixbuf, gio, glib};
use gtk4_layer_shell::{Edge, KeyboardMode, Layer, LayerShell};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Apps,
    Clip,
    Files,
    Calc,
    Dict,
}

const MODES: [Mode; 5] = [Mode::Apps, Mode::Clip, Mode::Files, Mode::Calc, Mode::Dict];

impl Mode {
    fn name(self) -> &'static str {
        match self {
            Mode::Apps => "apps",
            Mode::Clip => "clip",
            Mode::Files => "files",
            Mode::Calc => "calc",
            Mode::Dict => "dict",
        }
    }

    pub fn parse(s: &str) -> Option<Mode> {
        MODES.into_iter().find(|m| m.name() == s)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum WordKind {
    Word,
    Synonym,
    Suggestion,
}

#[derive(Clone)]
enum Row {
    Hint { title: String, subtitle: String, icon: &'static str },
    App(usize),
    Calc { answer: String, expr: String },
    Clip(clip::Clip),
    File(files::Hit),
    Word { kind: WordKind, title: String, subtitle: String },
}

#[derive(Clone, Copy, PartialEq)]
enum How {
    Open,
    Copy,
    Folder,
    Lookup,
    Delete,
}

struct State {
    home: PathBuf,
    cache: PathBuf,
    config: config::Config,
    /// the chosen tab; `=`, `/` and `?` in front of a query switch apps to another for it
    mode: Mode,
    query: String,
    selected: usize,
    results: Vec<Row>,
    apps: Vec<apps::App>,
    apps_stale: bool,
    usage: HashMap<String, u32>,
    /// qalc's answer, and the term it answers
    calc: Option<(String, String)>,
    index: Arc<Vec<files::Entry>>,
    indexing: bool,
    /// the files found, and for which term
    found: Option<(String, Vec<files::Hit>)>,
    clips: Vec<clip::Clip>,
    clip_problem: clip::Problem,
    /// the query's word, and the selected row's word (for the pane)
    word: Option<dict::Word>,
    defined: Option<dict::Word>,
    peeked: Option<preview::Peek>,
    clip_text: Option<(String, String)>,
    now: i64,
    renaming: Option<files::Hit>,
    deleting: Option<files::Hit>,
    /// card position: offset from centred, the output's size, the card's size, the type scale
    offset: (f64, f64),
    screen: (i32, i32),
    card: (i32, i32),
    u: f64,
}

impl State {
    fn active(&self) -> Mode {
        if self.mode != Mode::Apps {
            return self.mode;
        }
        match self.query.chars().next() {
            Some('=') => Mode::Calc,
            Some('/') => Mode::Files,
            Some('?') => Mode::Dict,
            _ => Mode::Apps,
        }
    }

    fn term(&self) -> String {
        let q = if self.mode == Mode::Apps && self.query.starts_with(['=', '/', '?']) { &self.query[1..] } else { &self.query[..] };
        q.trim().to_string()
    }

    /// worth asking qalc: in calc, or in apps when it starts like a sum ("5 km to mi",
    /// "sqrt(2)", not "firefox 2")
    fn asks_calc(&self) -> bool {
        let term = self.term();
        if term.is_empty() {
            return false;
        }
        match self.active() {
            Mode::Calc => true,
            Mode::Apps => {
                let first = term.chars().next().unwrap();
                let letters: String = term.chars().take_while(|c| c.is_ascii_alphabetic()).collect();
                "-+(.".contains(first)
                    || first.is_ascii_digit()
                    || (!letters.is_empty() && term[letters.len()..].starts_with('('))
            }
            _ => false,
        }
    }

    fn previewing(&self) -> bool {
        matches!(self.active(), Mode::Files | Mode::Clip | Mode::Dict)
    }

    fn current(&self) -> Option<&Row> {
        if !self.previewing() {
            return None;
        }
        self.results.get(self.selected).filter(|r| matches!(r, Row::File(_) | Row::Clip(_) | Row::Word { .. }))
    }

    fn path(&self, hit: &files::Hit) -> PathBuf {
        self.home.join(&hit.rel)
    }
}

pub struct Ui {
    window: gtk::ApplicationWindow,
    layer: bool,
    fixed: gtk::Fixed,
    card: gtk::Overlay,
    chip: gtk::Label,
    text: gtk::Text,
    tabs: Vec<(Mode, gtk::Label)>,
    scroller: gtk::ScrolledWindow,
    list: gtk::ListBox,
    pane: gtk::Box,
    stack: gtk::Stack,
    empty: gtk::Label,
    picture: gtk::Picture,
    dir_count: gtk::Label,
    dir_list: gtk::Box,
    code: gtk::Label,
    cliptext: gtk::Label,
    dict_box: gtk::Box,
    dict_scroller: gtk::ScrolledWindow,
    other_icon: gtk::Image,
    other_tile: gtk::Box,
    other_tile_label: gtk::Label,
    info: gtk::Box,
    info_title: gtk::Label,
    info_meta: gtk::Label,
    keys: gtk::Label,
    rename_shade: gtk::Box,
    rename_where: gtk::Label,
    rename_entry: gtk::Entry,
    rename_msg: gtk::Label,
    trash_shade: gtk::Box,
    trash_name: gtk::Label,
    trash_where: gtk::Label,
    trash_msg: gtk::Label,
    rows: RefCell<Vec<gtk::ListBoxRow>>,
    css: gtk::CssProvider,
    css_key: RefCell<(String, i64)>,
    thumbs: RefCell<HashMap<PathBuf, gdk::Texture>>,
    pane_image: RefCell<Option<PathBuf>>,
    ask_timer: RefCell<Option<glib::SourceId>>,
    peek_timer: RefCell<Option<glib::SourceId>>,
    calc_gen: Arc<AtomicU64>,
    files_gen: Arc<AtomicU64>,
    dict_gen: Arc<AtomicU64>,
    drag_cancelled: Cell<bool>,
    state: RefCell<State>,
    _monitor: gio::AppInfoMonitor,
}

pub type Shared = Rc<Ui>;

fn label(text: &str, class: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes([class]).build()
}

pub fn build(app: &gtk::Application, clip_problem: clip::Problem) -> Shared {
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title("spotlight")
        .decorated(false)
        .css_classes(["spotlight"])
        .build();
    // Over everything on the output, dimming it; a compositor without layer-shell gets a plain window.
    let layer = gtk4_layer_shell::is_supported();
    if layer {
        window.init_layer_shell();
        window.set_layer(Layer::Overlay);
        window.set_namespace(Some("spotlight"));
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            window.set_anchor(edge, true);
        }
        window.set_exclusive_zone(-1);
        window.set_keyboard_mode(KeyboardMode::Exclusive);
    } else {
        window.add_css_class("plain");
        window.set_default_size(1200, 760);
    }

    // header: the active tab, the query, the tabs
    let chip = gtk::Label::builder().css_classes(["chip"]).valign(gtk::Align::Center).build();
    let text = gtk::Text::builder().hexpand(true).valign(gtk::Align::Center).css_classes(["query"]).build();
    let tabs_box = gtk::Box::builder().spacing(14).valign(gtk::Align::Center).build();
    let tabs: Vec<(Mode, gtk::Label)> = MODES
        .iter()
        .map(|&m| {
            let l = gtk::Label::builder().label(m.name().to_uppercase()).css_classes(["tab"]).build();
            tabs_box.append(&l);
            (m, l)
        })
        .collect();
    let header = gtk::Box::builder().spacing(14).css_classes(["header"]).build();
    header.append(&chip);
    header.append(&text);
    header.append(&tabs_box);

    // results
    let list = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).build();
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .hexpand(true)
        .vexpand(true)
        .child(&list)
        .build();

    // preview
    let empty = gtk::Label::builder().css_classes(["empty"]).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
    let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).build();
    let dir_count = label("", "count");
    let dir_list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
    let dir_page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    dir_page.append(&dir_count);
    dir_page.append(&dir_list);
    let code = gtk::Label::builder().xalign(0.0).yalign(0.0).css_classes(["code"]).selectable(false).build();
    let code_page = gtk::ScrolledWindow::builder().child(&code).build();
    let cliptext = gtk::Label::builder().xalign(0.0).yalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["cliptext"]).build();
    let clip_page = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&cliptext).build();
    let dict_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).build();
    let dict_scroller = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).child(&dict_box).build();
    let other_icon = gtk::Image::builder().pixel_size(80).build();
    let other_tile_label = gtk::Label::new(None);
    let other_tile = gtk::Box::builder().css_classes(["bigtile"]).halign(gtk::Align::Center).build();
    other_tile_label.set_hexpand(true);
    other_tile.append(&other_tile_label);
    let other_page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).halign(gtk::Align::Center).valign(gtk::Align::Center).build();
    other_page.append(&other_icon);
    other_page.append(&other_tile);

    let stack = gtk::Stack::builder().vexpand(true).hhomogeneous(false).vhomogeneous(false).css_classes(["stage"]).build();
    stack.add_named(&empty, Some("none"));
    stack.add_named(&picture, Some("image"));
    stack.add_named(&dir_page, Some("dir"));
    stack.add_named(&code_page, Some("text"));
    stack.add_named(&clip_page, Some("cliptext"));
    stack.add_named(&dict_scroller, Some("dict"));
    stack.add_named(&other_page, Some("other"));

    let info_title = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["info-title"]).build();
    let info_meta = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["info-meta"]).build();
    let info = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).css_classes(["info"]).build();
    info.append(&info_title);
    info.append(&info_meta);
    let pane = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).css_classes(["pane"]).build();
    pane.append(&stack);
    pane.append(&info);

    let body = gtk::Box::builder().vexpand(true).build();
    body.append(&scroller);
    body.append(&pane);

    // footer: the keys for what's selected
    let keys = gtk::Label::builder().xalign(0.0).hexpand(true).build();
    let footer = gtk::Box::builder().css_classes(["footer"]).build();
    footer.append(&keys);
    footer.append(&gtk::Label::builder().label("drag here to move").css_classes(["move"]).build());

    let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
    column.append(&header);
    column.append(&body);
    column.append(&footer);

    let card = gtk::Overlay::builder().css_classes(["card"]).overflow(gtk::Overflow::Hidden).child(&column).build();

    // rename: the name with the part before the extension selected
    let rename_where = label("", "where");
    rename_where.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    let rename_entry = gtk::Entry::new();
    let rename_msg = label("", "message");
    rename_msg.set_wrap(true);
    let rename_shade = dialog("RENAME", false, &[rename_where.upcast_ref(), rename_entry.upcast_ref(), rename_msg.upcast_ref()]);
    card.add_overlay(&rename_shade);

    // move to the trash, after a ↵
    let trash_name = label("", "name");
    trash_name.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    let trash_where = label("", "where");
    trash_where.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
    let trash_msg = label("", "message");
    trash_msg.set_wrap(true);
    let trash_shade = dialog("MOVE TO TRASH", true, &[trash_name.upcast_ref(), trash_where.upcast_ref(), trash_msg.upcast_ref()]);
    card.add_overlay(&trash_shade);

    let fixed = gtk::Fixed::builder().hexpand(true).vexpand(true).build();
    fixed.put(&card, 0.0, 0.0);
    window.set_child(Some(&fixed));

    let css = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(&WidgetExt::display(&window), &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);

    let home = glib::home_dir();
    let cache = glib::user_cache_dir().join("spotlight");
    let monitor = gio::AppInfoMonitor::get();
    let ui: Shared = Rc::new(Ui {
        window,
        layer,
        fixed,
        card,
        chip,
        text,
        tabs,
        scroller,
        list,
        pane,
        stack,
        empty,
        picture,
        dir_count,
        dir_list,
        code,
        cliptext,
        dict_box,
        dict_scroller,
        other_icon,
        other_tile,
        other_tile_label,
        info,
        info_title,
        info_meta,
        keys,
        rename_shade,
        rename_where,
        rename_entry,
        rename_msg,
        trash_shade,
        trash_name,
        trash_where,
        trash_msg,
        rows: RefCell::default(),
        css,
        css_key: RefCell::new((String::new(), 0)),
        thumbs: RefCell::default(),
        pane_image: RefCell::default(),
        ask_timer: RefCell::default(),
        peek_timer: RefCell::default(),
        calc_gen: Arc::default(),
        files_gen: Arc::default(),
        dict_gen: Arc::default(),
        drag_cancelled: Cell::new(false),
        state: RefCell::new(State {
            config: config::load(&home),
            usage: load_usage(),
            apps: apps::load(),
            apps_stale: false,
            cache,
            home,
            mode: Mode::Apps,
            query: String::new(),
            selected: 0,
            results: Vec::new(),
            calc: None,
            index: Arc::default(),
            indexing: false,
            found: None,
            clips: Vec::new(),
            clip_problem,
            word: None,
            defined: None,
            peeked: None,
            clip_text: None,
            now: 0,
            renaming: None,
            deleting: None,
            offset: (0.0, 0.0),
            screen: (0, 0),
            card: (0, 0),
            u: 1.0,
        }),
        _monitor: monitor.clone(),
    });

    monitor.connect_changed({
        let ui = ui.clone();
        move |_| ui.state.borrow_mut().apps_stale = true
    });
    connect(&ui, &header, &footer, &tabs_box);
    load_css(&ui);
    reindex(&ui);
    ui
}

fn dialog(heading: &str, danger: bool, parts: &[&gtk::Widget]) -> gtk::Box {
    let b = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .css_classes(["dialog"])
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .width_request(520)
        .build();
    if danger {
        b.add_css_class("danger");
    }
    b.append(&label(heading, "heading"));
    for p in parts {
        b.append(*p);
    }
    let shade = gtk::Box::builder().css_classes(["dialog-shade"]).visible(false).build();
    b.set_hexpand(true);
    shade.append(&b);
    shade
}

fn connect(ui: &Shared, header: &gtk::Box, footer: &gtk::Box, _tabs: &gtk::Box) {
    ui.text.connect_changed({
        let ui = ui.clone();
        move |t| {
            let q = t.text().to_string();
            {
                let mut st = ui.state.borrow_mut();
                if st.query == q {
                    return;
                }
                st.query = q;
            }
            changed(&ui);
        }
    });

    for (mode, tab) in &ui.tabs {
        let click = gtk::GestureClick::new();
        let (ui2, mode) = (ui.clone(), *mode);
        click.connect_released(move |g, _, _, _| {
            g.set_state(gtk::EventSequenceState::Claimed);
            let term = ui2.state.borrow().term();
            ui2.state.borrow_mut().mode = mode;
            set_query(&ui2, &term);
            changed(&ui2);
            ui2.text.grab_focus();
        });
        tab.add_controller(click);
    }

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed({
        let ui = ui.clone();
        move |_, key, _, mods| on_key(&ui, key, mods)
    });
    ui.window.add_controller(keys);

    // a click outside the card closes it
    let outside = gtk::GestureClick::new();
    outside.connect_released({
        let ui = ui.clone();
        move |_, _, x, y| {
            let inside = ui.card.compute_bounds(&ui.fixed).is_some_and(|b| b.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)));
            if !inside && ui.layer {
                hide(&ui);
            }
        }
    });
    ui.fixed.add_controller(outside);

    // drag the card by its header or footer
    for part in [header.upcast_ref::<gtk::Widget>(), footer.upcast_ref()] {
        let drag = gtk::GestureDrag::new();
        let start = Rc::new(Cell::new((0.0, 0.0)));
        drag.connect_drag_begin({
            let (ui, start) = (ui.clone(), start.clone());
            move |_, _, _| start.set(ui.state.borrow().offset)
        });
        drag.connect_drag_update({
            let ui = ui.clone();
            move |_, dx, dy| {
                let (x, y) = start.get();
                ui.state.borrow_mut().offset = (x + dx, y + dy);
                place(&ui);
            }
        });
        part.add_controller(drag);
    }

    // dialogs: a click beside the box cancels
    for shade in [&ui.rename_shade, &ui.trash_shade] {
        let click = gtk::GestureClick::new();
        let ui2 = ui.clone();
        let s = shade.clone();
        click.connect_released(move |g, _, x, y| {
            let Some(dialog) = s.first_child() else { return };
            let inside = dialog.compute_bounds(&s).is_some_and(|b| b.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)));
            if !inside {
                g.set_state(gtk::EventSequenceState::Claimed);
                stop_rename(&ui2);
                stop_delete(&ui2);
            }
        });
        shade.add_controller(click);
    }
    ui.rename_entry.connect_activate({
        let ui = ui.clone();
        move |_| do_rename(&ui)
    });
    ui.rename_entry.connect_changed({
        let ui = ui.clone();
        move |_| {
            ui.rename_msg.set_label("↵ rename    esc cancel");
            ui.rename_msg.remove_css_class("error");
            ui.rename_entry.remove_css_class("error");
        }
    });

    // the preview drags out like the file's row
    ui.pane.add_controller(file_drag(ui, ui.pane.upcast_ref(), None));
    let double = gtk::GestureClick::new();
    double.connect_pressed({
        let ui = ui.clone();
        move |_, n, _, _| {
            if n == 2 {
                let i = ui.state.borrow().selected;
                activate(&ui, i, How::Open);
            }
        }
    });
    ui.pane.add_controller(double);

    ui.window.connect_realize({
        let ui = ui.clone();
        move |w| {
            if let Some(surface) = w.surface() {
                let ui = ui.clone();
                surface.connect_layout(move |_, width, height| fit(&ui, width, height));
            }
        }
    });
}

// ---- showing ------------------------------------------------------------------------------

pub fn is_open(ui: &Ui) -> bool {
    ui.window.is_visible()
}

/// `spotlight toggle <tab>`: closed, it opens on the tab; open on another tab, it moves there
/// with the same words typed; already on that tab, it closes.
pub fn toggle(ui: &Shared, mode: Mode) {
    if !is_open(ui) {
        show(ui, mode);
        return;
    }
    let (active, term) = {
        let st = ui.state.borrow();
        (st.active(), st.term())
    };
    if active == mode {
        hide(ui);
        return;
    }
    ui.state.borrow_mut().mode = mode;
    set_query(ui, &term);
    changed(ui);
    ui.text.grab_focus();
    ui.text.set_position(-1);
}

pub fn show(ui: &Shared, mode: Mode) {
    {
        let mut st = ui.state.borrow_mut();
        st.config = config::load(&st.home);
        st.mode = mode;
        st.query.clear();
        st.selected = 0;
        st.offset = (0.0, 0.0);
        st.calc = None;
        st.found = None;
        st.word = None;
        st.defined = None;
        st.peeked = None;
        st.clip_text = None;
        st.renaming = None;
        st.deleting = None;
        st.now = glib::real_time() / 1_000_000;
        if st.apps_stale {
            st.apps = apps::load();
            st.apps_stale = false;
        }
    }
    ui.rename_shade.set_visible(false);
    ui.trash_shade.set_visible(false);
    load_css(ui);
    ui.text.set_text("");
    reindex(ui);
    list_clips(ui);
    changed(ui);
    place(ui);
    ui.window.present();
    ui.text.grab_focus();
}

pub fn hide(ui: &Ui) {
    ui.window.set_visible(false);
    if let Some(s) = ui.window.surface() {
        s.set_input_region(None);
    }
    ui.window.remove_css_class("dragging");
}

fn load_css(ui: &Ui) {
    let (accent, u) = {
        let st = ui.state.borrow();
        (st.config.accent.clone(), st.u)
    };
    let key = (accent.clone(), (u * 100.0) as i64);
    if *ui.css_key.borrow() != key {
        ui.css.load_from_string(&look::css(&accent, u));
        *ui.css_key.borrow_mut() = key;
    }
}

/// the output's size is known: size the card (60% each way) and the type (×1 at 1100px tall)
fn fit(ui: &Shared, w: i32, h: i32) {
    if w <= 0 || h <= 0 {
        return;
    }
    {
        let mut st = ui.state.borrow_mut();
        if st.screen == (w, h) {
            return;
        }
        st.screen = (w, h);
        st.u = (h as f64 / 1100.0).clamp(1.0, 1.6);
        st.card = if ui.layer { ((w as f64 * 0.6) as i32, (h as f64 * 0.6) as i32) } else { (w, h) };
    }
    load_css(ui);
    let (cw, ch) = ui.state.borrow().card;
    ui.card.set_size_request(cw, ch);
    place(ui);
    layout_body(ui);
}

/// centred, moved by the drag offset, kept on the output
fn place(ui: &Ui) {
    let st = ui.state.borrow();
    let ((w, h), (cw, ch)) = (st.screen, st.card);
    if !ui.layer {
        ui.fixed.move_(&ui.card, 0.0, 0.0);
        return;
    }
    let x = (((w - cw) as f64) / 2.0 + st.offset.0).clamp(0.0, (w - cw).max(0) as f64);
    let y = (((h - ch) as f64) / 2.0 + st.offset.1).clamp(0.0, (h - ch).max(0) as f64);
    ui.fixed.move_(&ui.card, x.round(), y.round());
}

/// the list beside a preview takes 42% of the card, else all of it
fn layout_body(ui: &Ui) {
    let st = ui.state.borrow();
    let previewing = st.previewing();
    ui.pane.set_visible(previewing);
    ui.scroller.set_hexpand(!previewing);
    ui.scroller.set_size_request(if previewing { (st.card.0 as f64 * 0.42) as i32 } else { -1 }, -1);
}

// ---- queries ------------------------------------------------------------------------------

fn set_query(ui: &Shared, q: &str) {
    ui.state.borrow_mut().query = q.to_string();
    ui.text.set_text(q);
    ui.text.set_position(-1);
}

/// the query or the tab changed: results now from what's known, the slow sources shortly
fn changed(ui: &Shared) {
    ui.state.borrow_mut().selected = 0;
    update_header(ui);
    layout_body(ui);
    if let Some(id) = ui.ask_timer.borrow_mut().take() {
        id.remove();
    }
    let ui2 = ui.clone();
    *ui.ask_timer.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(40), move || {
        ui2.ask_timer.borrow_mut().take();
        ask(&ui2);
    }));
    refresh(ui);
}

fn update_header(ui: &Ui) {
    let st = ui.state.borrow();
    let active = st.active();
    ui.chip.set_label(&active.name().to_uppercase());
    for (m, tab) in &ui.tabs {
        if *m == active {
            tab.add_css_class("active");
        } else {
            tab.remove_css_class("active");
        }
    }
    ui.text.set_placeholder_text(Some(match st.mode {
        Mode::Files => "Find a file in ~",
        Mode::Calc => "Calculate",
        Mode::Clip => "Search what you've copied",
        Mode::Dict => "Define, spell, find synonyms",
        Mode::Apps => "Search apps, = to calculate, / for files, ? for a word",
    }));
    ui.keys.set_label(match active {
        Mode::Files => "↵ open    ⇧↵ copy path    ^↵ open folder    ^R rename    ⇧del trash    drag out to copy    ⇥ mode    esc",
        Mode::Calc => "↵ copy    ⇥ mode    esc",
        Mode::Clip => "↵ copy    ⇧del forget    ⇥ mode    esc",
        Mode::Dict => "↵ copy word    ^↵ or → look it up    ⇥ mode    esc",
        Mode::Apps => "↵ launch    = calc    / files    ? words    ⇥ mode    esc",
    });
}

/// ask qalc, the dictionary and the file index about the term
fn ask(ui: &Shared) {
    let (active, term, asks_calc) = {
        let st = ui.state.borrow();
        (st.active(), st.term(), st.asks_calc())
    };
    if asks_calc {
        let gen = ui.calc_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let latest = ui.calc_gen.clone();
        let (ui, t) = (ui.clone(), term.clone());
        glib::spawn_future_local(async move {
            let t2 = t.clone();
            let answer = gio::spawn_blocking(move || (latest.load(Ordering::SeqCst) == gen).then(|| qalc(&t2)).flatten())
                .await
                .ok()
                .flatten();
            if ui.state.borrow().term() == t {
                ui.state.borrow_mut().calc = Some((t, answer.unwrap_or_default()));
                refresh(&ui);
            }
        });
    }
    if active == Mode::Dict && !term.is_empty() {
        let (ui, t) = (ui.clone(), term.clone());
        look_up(&ui.clone(), t.clone(), move |w| {
            let still = {
                let st = ui.state.borrow();
                st.active() == Mode::Dict && st.term() == t
            };
            if still {
                let mut st = ui.state.borrow_mut();
                st.word = Some(w.clone());
                st.defined = Some(w);
                drop(st);
                refresh(&ui);
            }
        });
    }
    if active == Mode::Files && !term.is_empty() {
        // 100k+ paths take tens of ms: off the main thread, the latest term only
        let (index, home) = {
            let st = ui.state.borrow();
            (st.index.clone(), st.home.clone())
        };
        let gen = ui.files_gen.fetch_add(1, Ordering::SeqCst) + 1;
        let latest = ui.files_gen.clone();
        let (ui, t) = (ui.clone(), term);
        glib::spawn_future_local(async move {
            let t2 = t.clone();
            let hits = gio::spawn_blocking(move || {
                (latest.load(Ordering::SeqCst) == gen).then(|| files::search(&index, &t2, &home, &mut files::matcher()))
            })
            .await;
            let Ok(Some(hits)) = hits else { return };
            let still = {
                let st = ui.state.borrow();
                st.active() == Mode::Files && st.term() == t
            };
            if still {
                ui.state.borrow_mut().found = Some((t, hits));
                refresh(&ui);
            }
        });
    }
}

fn qalc(term: &str) -> Option<String> {
    let out = std::process::Command::new("qalc")
        .args(["-t", term])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    let last = text.lines().map(str::trim).rfind(|l| !l.is_empty())?.to_string();
    let lower = last.to_lowercase();
    (!lower.starts_with("error") && !lower.starts_with("warning")).then_some(last)
}

fn look_up(ui: &Shared, word: String, done: impl FnOnce(dict::Word) + 'static) {
    let gen = ui.dict_gen.fetch_add(1, Ordering::SeqCst) + 1;
    let latest = ui.dict_gen.clone();
    glib::spawn_future_local(async move {
        let w = gio::spawn_blocking(move || (latest.load(Ordering::SeqCst) == gen).then(|| dict::lookup(&word))).await;
        if let Ok(Some(w)) = w {
            done(w);
        }
    });
}

/// rebuild the file index in the background (on each open, and after a rename or a trash)
fn reindex(ui: &Shared) {
    let home = {
        let mut st = ui.state.borrow_mut();
        if st.indexing {
            return;
        }
        st.indexing = true;
        st.home.clone()
    };
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let index = gio::spawn_blocking(move || files::index(&home)).await.unwrap_or_default();
        let redo = {
            let mut st = ui.state.borrow_mut();
            let first = st.index.is_empty();
            st.index = Arc::new(index);
            st.indexing = false;
            // a search made before there was an index found nothing: ask again
            first && st.active() == Mode::Files && !st.term().is_empty()
        };
        if redo && is_open(&ui) {
            ask(&ui);
        }
    });
}

fn list_clips(ui: &Shared) {
    let dir = ui.state.borrow().cache.join("clip");
    let ui = ui.clone();
    glib::spawn_future_local(async move {
        let clips = gio::spawn_blocking(move || clip::list(&dir)).await.unwrap_or_default();
        ui.state.borrow_mut().clips = clips;
        if is_open(&ui) {
            refresh(&ui);
        }
    });
}

// ---- results ------------------------------------------------------------------------------

fn refresh(ui: &Shared) {
    {
        let mut st = ui.state.borrow_mut();
        let term = st.term();
        let calc_row = match &st.calc {
            Some((t, a)) if st.asks_calc() && *t == term && !a.is_empty() => Some(Row::Calc { answer: a.clone(), expr: term.clone() }),
            _ => None,
        };
        let hint = |title: &str, subtitle: &str, icon: &'static str| Row::Hint { title: title.into(), subtitle: subtitle.into(), icon };
        let rows: Vec<Row> = match st.active() {
            Mode::Apps => calc_row.into_iter().chain(apps::rank(&st.apps, &term, &st.usage).into_iter().map(Row::App)).collect(),
            Mode::Calc => vec![calc_row.unwrap_or_else(|| {
                hint(if term.is_empty() { "Type a sum, a conversion, a unit…" } else { "…" }, "qalc", "accessories-calculator")
            })],
            Mode::Dict => {
                if term.is_empty() {
                    vec![hint("Type a word to define it, spell it or find others like it", "hunspell (en_GB) + WordNet 3.0", "accessories-dictionary")]
                } else if let Some(w) = st.word.as_ref().filter(|w| w.word == term) {
                    word_rows(w)
                } else if st.results.iter().any(|r| matches!(r, Row::Word { .. })) {
                    st.results.clone()
                } else {
                    vec![hint("…", "", "accessories-dictionary")]
                }
            }
            Mode::Clip => {
                let rows = clip_rows(&st.clips, &term);
                if rows.is_empty() {
                    let problem = st.clip_problem.lock().unwrap().clone();
                    match problem {
                        Some(p) if st.clips.is_empty() => vec![hint(&p, "cliphist", "edit-paste")],
                        _ => vec![hint(if st.clips.is_empty() { "Nothing copied yet" } else { "Nothing copied matches" }, "cliphist", "edit-paste")],
                    }
                } else {
                    rows
                }
            }
            Mode::Files => {
                if term.is_empty() {
                    vec![hint("Type to find a file in ~", "fuzzy, like fzf", "system-search")]
                } else {
                    match &st.found {
                        Some((t, hits)) if *t == term => {
                            if hits.is_empty() {
                                let why = if st.index.is_empty() { "Reading ~ …" } else { "Nothing in ~ matches" };
                                vec![hint(why, "", "system-search")]
                            } else {
                                hits.iter().cloned().map(Row::File).collect()
                            }
                        }
                        // keep the last results while the new ones come
                        _ => st.results.iter().filter(|r| matches!(r, Row::File(_))).cloned().collect(),
                    }
                }
            }
        };
        st.selected = st.selected.min(rows.len().saturating_sub(1));
        st.results = rows;
    }
    render(ui);
}

/// the query's word first (its parts of speech under it), then each of its synonyms once, under
/// the meaning they share; or, misspelt, hunspell's guesses
fn word_rows(w: &dict::Word) -> Vec<Row> {
    let row = |kind, title: &str, subtitle: String| Row::Word { kind, title: title.to_string(), subtitle };
    if !w.missing.is_empty() && w.senses.is_empty() && w.suggestions.is_empty() {
        return vec![Row::Hint { title: format!("Install {}", w.missing.join(" and ")), subtitle: String::new(), icon: "accessories-dictionary" }];
    }
    if !w.correct && !w.suggestions.is_empty() {
        return w.suggestions.iter().map(|s| row(WordKind::Suggestion, s, format!("did you mean, for “{}”", w.word))).collect();
    }
    if w.senses.is_empty() {
        return vec![if w.correct {
            row(WordKind::Word, &w.word, "spelt right · no definition".into())
        } else {
            Row::Hint { title: w.word.clone(), subtitle: "not a word hunspell knows, and nothing like it".into(), icon: "accessories-dictionary" }
        }];
    }
    let lemma = w.senses[0].lemma.clone();
    let mut pos: Vec<&str> = Vec::new();
    for s in &w.senses {
        if !pos.contains(&s.pos) {
            pos.push(s.pos);
        }
    }
    let n = w.senses.len();
    let mut out = vec![row(WordKind::Word, &lemma, format!("{}  ·  {n} meaning{}", pos.join(" · "), if n == 1 { "" } else { "s" }))];
    let mut seen = vec![lemma.to_lowercase(), w.word.to_lowercase()];
    let mut add = |x: &str, s: &dict::Sense, how: &str, out: &mut Vec<Row>| {
        if seen.contains(&x.to_lowercase()) {
            return;
        }
        seen.push(x.to_lowercase());
        out.push(row(WordKind::Synonym, x, format!("{how}{}  ·  {}", s.pos, s.gloss)));
    };
    // same meaning first, then near ones, then the wider words, each in the meanings' order
    for s in &w.senses {
        for x in &s.words {
            add(x, s, "", &mut out);
        }
    }
    for s in &w.senses {
        for x in &s.similar {
            add(x, s, "similar  ·  ", &mut out);
        }
    }
    for s in &w.senses {
        for x in &s.broader {
            add(x, s, "a kind of  ·  ", &mut out);
        }
    }
    out
}

fn clip_rows(clips: &[clip::Clip], term: &str) -> Vec<Row> {
    let q = term.to_lowercase();
    let mut scored: Vec<(i64, usize, &clip::Clip)> = clips
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let s = if q.is_empty() { 0 } else { apps::fuzzy(&q, &c.text.to_lowercase()) };
            (s >= 0).then_some((s, i, c))
        })
        .collect();
    if !q.is_empty() {
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    }
    scored.into_iter().take(200).map(|(_, _, c)| Row::Clip(c.clone())).collect()
}

fn render(ui: &Shared) {
    while let Some(child) = ui.list.first_child() {
        ui.list.remove(&child);
    }
    let mut rows = ui.rows.borrow_mut();
    rows.clear();
    {
        let st = ui.state.borrow();
        for (i, r) in st.results.iter().enumerate() {
            let row = row_widget(ui, &st, r, i);
            ui.list.append(&row);
            rows.push(row);
        }
    }
    drop(rows);
    ui.scroller.vadjustment().set_value(0.0);
    let selected = ui.state.borrow().selected;
    select(ui, selected);
}

fn icon_theme(ui: &Ui) -> gtk::IconTheme {
    gtk::IconTheme::for_display(&WidgetExt::display(&ui.window))
}

/// the theme's icon, else the title's first letter on a tile
fn icon_or_tile(ui: &Ui, gicon: Option<&gio::Icon>, name: &str, letter: &str, size: i32) -> gtk::Widget {
    let theme = icon_theme(ui);
    let image = |g: &gio::Icon| gtk::Image::builder().gicon(g).pixel_size(size).valign(gtk::Align::Center).build().upcast::<gtk::Widget>();
    if let Some(g) = gicon.filter(|g| theme.has_gicon(*g)) {
        return image(g);
    }
    if !name.is_empty() && theme.has_icon(name) {
        return image(&gio::ThemedIcon::new(name).upcast());
    }
    let tile = gtk::Box::builder().css_classes(["tile"]).valign(gtk::Align::Center).width_request(size).height_request(size).build();
    let l = gtk::Label::builder().label(letter).hexpand(true).build();
    tile.append(&l);
    tile.upcast()
}

fn first_letter(s: &str) -> String {
    s.trim().chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into())
}

fn row_widget(ui: &Shared, st: &State, row: &Row, index: usize) -> gtk::ListBoxRow {
    let u = st.u;
    let size = (30.0 * u).round() as i32;
    let lbr = gtk::ListBoxRow::builder().focusable(false).css_classes(["item"]).build();
    let content = gtk::Box::builder().spacing((16.0 * u) as i32).build();

    let (leading, title, subtitle): (gtk::Widget, String, String) = match row {
        Row::Hint { title, subtitle, icon } => {
            lbr.add_css_class("hint");
            (icon_or_tile(ui, None, icon, &first_letter(title), size), title.clone(), subtitle.clone())
        }
        Row::App(i) => {
            let a = &st.apps[*i];
            (icon_or_tile(ui, a.icon.as_ref(), "", &first_letter(&a.name), size), a.name.clone(), a.subtitle.clone())
        }
        Row::Calc { answer, expr } => {
            lbr.add_css_class("calc");
            (icon_or_tile(ui, None, "accessories-calculator", "=", size), answer.clone(), format!("= {expr}   ↵ copy"))
        }
        Row::Clip(c) => {
            let lead = match &c.image {
                Some(path) => {
                    lbr.add_css_class("picture");
                    thumbnail(ui, path, (128.0 * u) as i32, (76.0 * u) as i32)
                }
                None => icon_or_tile(ui, None, if c.binary { "image-x-generic" } else { "edit-paste" }, "“", size),
            };
            (lead, c.text.split_whitespace().collect::<Vec<_>>().join(" "), String::new())
        }
        Row::File(h) => {
            let path = st.path(h);
            let gicon = if h.dir {
                gio::ThemedIcon::from_names(&["folder"]).upcast::<gio::Icon>()
            } else {
                let (ctype, _) = gio::content_type_guess(Some(&path), None);
                gio::content_type_get_icon(&ctype)
            };
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let parent = Path::new(&h.rel).parent().map(|p| p.to_string_lossy().to_string()).unwrap_or_default();
            let sub = if parent.is_empty() { "~/".to_string() } else { format!("~/{parent}/") };
            (icon_or_tile(ui, Some(&gicon), "text-x-generic", &first_letter(&name), size), if h.dir { format!("{name}/") } else { name }, sub)
        }
        Row::Word { title, subtitle, .. } => (icon_or_tile(ui, None, "accessories-dictionary", &first_letter(title), size), title.clone(), subtitle.clone()),
    };
    content.append(&leading);

    let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing((3.0 * u) as i32).hexpand(true).valign(gtk::Align::Center).build();
    let t = label(&title, "title");
    t.set_ellipsize(gtk::pango::EllipsizeMode::End);
    texts.append(&t);
    if !subtitle.is_empty() {
        let s = label(&subtitle, "subtitle");
        s.set_ellipsize(if matches!(row, Row::File(_)) { gtk::pango::EllipsizeMode::Middle } else { gtk::pango::EllipsizeMode::End });
        texts.append(&s);
    }
    content.append(&texts);

    // when a file was last changed
    if let Row::File(h) = row {
        if let Some(m) = h.modified {
            content.append(&gtk::Label::builder().label(preview::ago(m, st.now)).css_classes(["when"]).valign(gtk::Align::Center).build());
        }
    }
    lbr.set_child(Some(&content));

    let click = gtk::GestureClick::new();
    click.connect_released({
        let ui = ui.clone();
        move |_, _, _, _| activate(&ui, index, How::Open)
    });
    lbr.add_controller(click);
    if let Row::File(h) = row {
        lbr.add_controller(file_drag(ui, lbr.upcast_ref(), Some(st.path(h))));
    }
    lbr
}

/// a copied image as a thumbnail, decoded small off the main thread
fn thumbnail(ui: &Shared, path: &Path, w: i32, h: i32) -> gtk::Widget {
    let picture = gtk::Picture::builder()
        .content_fit(gtk::ContentFit::Cover)
        .can_shrink(true)
        .width_request(w)
        .height_request(h)
        .css_classes(["thumb"])
        .overflow(gtk::Overflow::Hidden)
        .valign(gtk::Align::Center)
        .build();
    if let Some(t) = ui.thumbs.borrow().get(path) {
        picture.set_paintable(Some(t));
        return picture.upcast();
    }
    let (ui, path, weak) = (ui.clone(), path.to_path_buf(), picture.downgrade());
    glib::spawn_future_local(async move {
        let p = path.clone();
        if let Ok(Some(t)) = gio::spawn_blocking(move || load_scaled(&p, 320, 200)).await {
            let tex = texture(t);
            ui.thumbs.borrow_mut().insert(path, tex.clone());
            if let Some(pic) = weak.upgrade() {
                pic.set_paintable(Some(&tex));
            }
        }
    });
    picture.upcast()
}

type Pixels = (glib::Bytes, i32, i32, usize, bool);

fn load_scaled(path: &Path, w: i32, h: i32) -> Option<Pixels> {
    let pb = gdk_pixbuf::Pixbuf::from_file_at_scale(path, w, h, true).ok()?;
    Some((pb.read_pixel_bytes(), pb.width(), pb.height(), pb.rowstride() as usize, pb.has_alpha()))
}

fn texture((bytes, w, h, stride, alpha): Pixels) -> gdk::Texture {
    let format = if alpha { gdk::MemoryFormat::R8g8b8a8 } else { gdk::MemoryFormat::R8g8b8 };
    gdk::MemoryTexture::new(w, h, format, &bytes, stride).upcast()
}

fn select(ui: &Shared, index: usize) {
    {
        let rows = ui.rows.borrow();
        match rows.get(index) {
            Some(row) => {
                ui.list.select_row(Some(row));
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
            None => ui.list.unselect_all(),
        }
    }
    render_pane(ui);
    if let Some(id) = ui.peek_timer.borrow_mut().take() {
        id.remove();
    }
    let ui2 = ui.clone();
    *ui.peek_timer.borrow_mut() = Some(glib::timeout_add_local_once(Duration::from_millis(60), move || {
        ui2.peek_timer.borrow_mut().take();
        peek(&ui2);
    }));
}

fn step(ui: &Shared, n: i64) {
    let i = {
        let mut st = ui.state.borrow_mut();
        let last = st.results.len().saturating_sub(1) as i64;
        st.selected = (st.selected as i64 + n).clamp(0, last) as usize;
        st.selected
    };
    select(ui, i);
}

// ---- preview ------------------------------------------------------------------------------

const IMAGE_TYPES: [&str; 11] = ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg", "avif", "ico", "tif", "tiff"];

/// read what the selected row needs for its preview, if it isn't read yet
fn peek(ui: &Shared) {
    let current = ui.state.borrow().current().cloned();
    match current {
        Some(Row::File(h)) => {
            let (path, cache, known) = {
                let st = ui.state.borrow();
                let path = st.path(&h);
                let known = st.peeked.as_ref().is_some_and(|p| p.path == path);
                (path, st.cache.join("preview"), known)
            };
            if known {
                return;
            }
            let ui = ui.clone();
            glib::spawn_future_local(async move {
                let p = path.clone();
                let Ok(peeked) = gio::spawn_blocking(move || preview::peek(&p, &cache)).await else { return };
                let still = matches!(ui.state.borrow().current(), Some(Row::File(h)) if ui.state.borrow().path(h) == path);
                if still {
                    ui.state.borrow_mut().peeked = Some(peeked);
                    render_pane(&ui);
                }
            });
        }
        Some(Row::Clip(c)) if c.image.is_none() && !c.binary => {
            if ui.state.borrow().clip_text.as_ref().is_some_and(|(id, _)| *id == c.id) {
                return;
            }
            let ui = ui.clone();
            glib::spawn_future_local(async move {
                let id = c.id.clone();
                let Ok(text) = gio::spawn_blocking(move || clip::show(&id)).await else { return };
                ui.state.borrow_mut().clip_text = Some((c.id, text));
                render_pane(&ui);
            });
        }
        Some(Row::Word { title, .. }) => {
            if ui.state.borrow().defined.as_ref().is_some_and(|d| d.word == title) {
                return;
            }
            let ui2 = ui.clone();
            look_up(ui, title, move |w| {
                ui2.state.borrow_mut().defined = Some(w);
                render_pane(&ui2);
            });
        }
        _ => {}
    }
}

fn render_pane(ui: &Shared) {
    let st = ui.state.borrow();
    if !st.previewing() {
        return;
    }
    let Some(row) = st.current().cloned() else {
        ui.stack.set_visible_child_name("none");
        ui.empty.set_label(match st.active() {
            Mode::Clip => "Nothing to show",
            Mode::Dict => "A word's meanings show here",
            _ => "Pick a file to see it here",
        });
        ui.info.set_visible(false);
        return;
    };
    ui.info.set_visible(true);
    let page = |name: &str| ui.stack.set_visible_child_name(name);
    let wait = || {
        ui.empty.set_label("");
        ui.stack.set_visible_child_name("none");
    };
    match &row {
        Row::Clip(c) => {
            ui.info_title.set_label(if c.image.is_some() { "Copied image" } else if c.binary { "Copied data" } else { "Copied text" });
            if let Some(img) = &c.image {
                show_image(ui, img);
                page("image");
                ui.info_meta.set_label(c.text.trim_start_matches("Image · "));
            } else if c.binary {
                other(ui, None, "DATA");
                page("other");
                ui.info_meta.set_label(c.text.trim_start_matches("Data · "));
            } else {
                let full = st.clip_text.as_ref().filter(|(id, _)| *id == c.id).map(|(_, t)| t.clone());
                ui.cliptext.set_label(full.as_deref().unwrap_or(&c.text));
                page("cliptext");
                ui.info_meta.set_label(&match &full {
                    Some(t) => {
                        let n = t.lines().count().max(1);
                        let chars = t.chars().count();
                        format!(
                            "{} characters  ·  {n} line{}",
                            if chars >= 20_000 { "20,000+".to_string() } else { chars.to_string() },
                            if n == 1 { "" } else { "s" }
                        )
                    }
                    None => String::new(),
                });
            }
        }
        Row::File(h) => {
            let path = st.path(h);
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            ui.info_title.set_label(&if h.dir { format!("{name}/") } else { name.clone() });
            let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            let peeked = st.peeked.as_ref().filter(|p| p.path == path);
            let parent = Path::new(&h.rel).parent().map(|p| format!("~/{}/", p.to_string_lossy())).unwrap_or_else(|| "~/".into());
            ui.info_meta.set_label(&match peeked {
                Some(p) => [
                    p.size.map(preview::human_size).unwrap_or_default(),
                    p.modified.map(|m| format!("Modified {} ({})", preview::date_time(m), preview::ago(m, st.now))).unwrap_or_default(),
                    p.mime.clone(),
                    parent.clone(),
                ]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("  ·  "),
                None => parent.clone(),
            });
            if !h.dir && IMAGE_TYPES.contains(&ext.as_str()) {
                show_image(ui, &path);
                page("image");
            } else if let Some(p) = peeked {
                if p.dir {
                    ui.dir_count.set_label(&if p.count == 0 { "EMPTY".to_string() } else { format!("{} ITEMS", p.count) });
                    while let Some(c) = ui.dir_list.first_child() {
                        ui.dir_list.remove(&c);
                    }
                    for line in p.lines.iter().take(60) {
                        let l = label(line, "entry");
                        l.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                        if line.ends_with('/') {
                            l.add_css_class("folder");
                        }
                        ui.dir_list.append(&l);
                    }
                    page("dir");
                } else if let Some(thumb) = &p.thumb {
                    show_image(ui, thumb);
                    page("image");
                } else if p.mime.starts_with("image/") {
                    show_image(ui, &path);
                    page("image");
                } else if !p.lines.is_empty() {
                    ui.code.set_label(&p.lines.join("\n"));
                    page("text");
                } else {
                    other(ui, Some(&p.mime), &ext);
                    page("other");
                }
            } else {
                wait();
            }
        }
        Row::Word { kind, title, .. } => {
            let entry = st
                .defined
                .as_ref()
                .filter(|d| d.word == *title)
                .or_else(|| st.word.as_ref().filter(|w| *kind == WordKind::Word && w.word == *title));
            ui.info_title.set_label(title);
            match entry {
                Some(e) => {
                    fill_dict(ui, e, title);
                    page("dict");
                    let n = e.senses.len();
                    let mut pos: Vec<&str> = Vec::new();
                    for s in &e.senses {
                        if !pos.contains(&s.pos) {
                            pos.push(s.pos);
                        }
                    }
                    let parts = [
                        (if e.correct { "spelt right" } else { "misspelt" }).to_string(),
                        if n > 0 { format!("{n} meaning{}", if n == 1 { "" } else { "s" }) } else { String::new() },
                        pos.join(", "),
                    ];
                    ui.info_meta.set_label(&parts.into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("  ·  "));
                }
                None => {
                    wait();
                    let guess = st.word.as_ref().map(|w| format!("a guess at “{}”", w.word)).unwrap_or_default();
                    ui.info_meta.set_label(if *kind == WordKind::Suggestion { &guess } else { "" });
                }
            }
        }
        _ => {}
    }
}

/// anything else: its type's icon, or a tile with its extension
fn other(ui: &Ui, mime: Option<&str>, ext: &str) {
    let theme = icon_theme(ui);
    let icon = mime.map(|m| gio::content_type_get_icon(&gio::content_type_from_mime_type(m).unwrap_or_else(|| m.into())));
    match icon.filter(|i| theme.has_gicon(i)) {
        Some(i) => {
            ui.other_icon.set_from_gicon(&i);
            ui.other_icon.set_visible(true);
            ui.other_tile.set_visible(false);
        }
        None => {
            ui.other_tile_label.set_label(&if ext.is_empty() { "?".to_string() } else { ext.chars().take(4).collect::<String>().to_uppercase() });
            ui.other_icon.set_visible(false);
            ui.other_tile.set_visible(true);
        }
    }
}

fn show_image(ui: &Shared, path: &Path) {
    if ui.pane_image.borrow().as_deref() == Some(path) {
        return;
    }
    *ui.pane_image.borrow_mut() = Some(path.to_path_buf());
    ui.picture.set_paintable(None::<&gdk::Paintable>);
    let (ui, path) = (ui.clone(), path.to_path_buf());
    glib::spawn_future_local(async move {
        let p = path.clone();
        let Ok(Some(px)) = gio::spawn_blocking(move || load_scaled(&p, 1600, 1600)).await else { return };
        if ui.pane_image.borrow().as_deref() == Some(path.as_path()) {
            ui.picture.set_paintable(Some(&texture(px)));
        }
    });
}

/// a word: its meanings, numbered under each part of speech, each with examples and the other
/// words for it
fn fill_dict(ui: &Ui, e: &dict::Word, title: &str) {
    while let Some(c) = ui.dict_box.first_child() {
        ui.dict_box.remove(&c);
    }
    ui.dict_scroller.vadjustment().set_value(0.0);
    let wrap = |text: &str, class: &str| {
        let l = label(text, class);
        l.set_wrap(true);
        l.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        l
    };
    let lemma = e.senses.first().map(|s| s.lemma.clone()).unwrap_or_else(|| title.to_string());
    ui.dict_box.append(&label(&lemma, "lemma"));
    if e.senses.is_empty() {
        let note = if !e.correct {
            if e.suggestions.is_empty() { "Not a word hunspell knows." } else { "Misspelt. ↵ on a guess copies it, → looks it up." }
        } else if !e.missing.is_empty() {
            "Install WordNet for meanings."
        } else {
            "Spelt right, but WordNet has no entry for it (a name, a plural or an inflection it doesn't know)."
        };
        ui.dict_box.append(&wrap(note, "note"));
        return;
    }
    let mut last_pos = "";
    let mut n = 0;
    for s in &e.senses {
        if s.pos != last_pos {
            ui.dict_box.append(&label(&s.pos.to_uppercase(), "pos"));
            last_pos = s.pos;
            n = 0;
        }
        n += 1;
        let line = gtk::Box::builder().spacing(8).build();
        line.append(&gtk::Label::builder().label(format!("{n}.")).valign(gtk::Align::Start).css_classes(["num"]).build());
        let col = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(3).hexpand(true).build();
        col.append(&wrap(&s.gloss, "gloss"));
        if !s.examples.is_empty() {
            let ex: Vec<String> = s.examples.iter().take(2).map(|x| format!("“{x}”")).collect();
            col.append(&wrap(&ex.join("   "), "example"));
        }
        let others: Vec<String> = s
            .words
            .iter()
            .filter(|w| w.to_lowercase() != title.to_lowercase() && w.to_lowercase() != s.lemma.to_lowercase())
            .chain(s.similar.iter())
            .cloned()
            .collect();
        if !others.is_empty() {
            col.append(&wrap(&format!("≈ {}", others.join(", ")), "synonyms"));
        }
        if !s.broader.is_empty() {
            col.append(&wrap(&format!("a kind of {}", s.broader.join(", ")), "broader"));
        }
        line.append(&col);
        ui.dict_box.append(&line);
    }
}

// ---- doing --------------------------------------------------------------------------------

fn on_key(ui: &Shared, key: gdk::Key, mods: gdk::ModifierType) -> glib::Propagation {
    use gdk::Key;
    let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
    let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
    let (renaming, deleting, active) = {
        let st = ui.state.borrow();
        (st.renaming.is_some(), st.deleting.is_some(), st.active())
    };
    if renaming {
        if key == Key::Escape {
            stop_rename(ui);
            return glib::Propagation::Stop;
        }
        return glib::Propagation::Proceed; // the name box has the keys
    }
    if deleting {
        match key {
            Key::Escape => stop_delete(ui),
            Key::Return | Key::KP_Enter => trash(ui),
            _ => {}
        }
        return glib::Propagation::Stop;
    }
    let selected = ui.state.borrow().selected;
    match key {
        Key::Escape => hide(ui),
        Key::Down => step(ui, 1),
        Key::Up => step(ui, -1),
        Key::j | Key::n if ctrl => step(ui, 1),
        Key::k | Key::p if ctrl => step(ui, -1),
        Key::Page_Down => step(ui, 7),
        Key::Page_Up => step(ui, -7),
        Key::Tab => cycle(ui, 1),
        Key::ISO_Left_Tab => cycle(ui, -1),
        Key::F2 if active == Mode::Files => start_rename(ui),
        Key::r | Key::R if ctrl && active == Mode::Files => start_rename(ui),
        Key::Delete if shift && active == Mode::Clip => activate(ui, selected, How::Delete),
        Key::Delete if shift && active == Mode::Files => start_delete(ui),
        Key::Return | Key::KP_Enter if ctrl && active == Mode::Dict => activate(ui, selected, How::Lookup),
        Key::Right if active == Mode::Dict && ui.text.position() as usize == ui.text.text().chars().count() => {
            activate(ui, selected, How::Lookup)
        }
        Key::Return | Key::KP_Enter => activate(ui, selected, if shift { How::Copy } else if ctrl { How::Folder } else { How::Open }),
        _ => return glib::Propagation::Proceed,
    }
    glib::Propagation::Stop
}

fn cycle(ui: &Shared, step: i64) {
    let term = {
        let mut st = ui.state.borrow_mut();
        let at = MODES.iter().position(|m| *m == st.active()).unwrap() as i64;
        let term = st.term();
        st.mode = MODES[(at + step).rem_euclid(MODES.len() as i64) as usize];
        term
    };
    set_query(ui, &term);
    changed(ui);
}

fn activate(ui: &Shared, index: usize, how: How) {
    let Some(row) = ui.state.borrow().results.get(index).cloned() else { return };
    let ctx = WidgetExt::display(&ui.window).app_launch_context();
    match row {
        Row::Hint { .. } => return,
        Row::App(i) => launch(ui, i, &ctx),
        Row::Calc { answer, .. } => copy_text(ui, &answer),
        Row::Word { title, .. } => {
            if how == How::Lookup {
                // this one becomes the query, and the launcher stays
                let q = if ui.state.borrow().mode == Mode::Apps { format!("?{title}") } else { title };
                set_query(ui, &q);
                changed(ui);
                return;
            }
            copy_text(ui, &title);
        }
        Row::Clip(c) => {
            if how == How::Delete {
                // forget it, and stay on what's left
                ui.state.borrow_mut().clips.retain(|x| x.id != c.id);
                refresh(ui);
                let id = c.id.clone();
                std::thread::spawn(move || clip::delete(&id));
                return;
            }
            let id = c.id.clone();
            std::thread::spawn(move || clip::copy(&id));
        }
        Row::File(h) => {
            let path = ui.state.borrow().path(&h);
            match how {
                How::Copy => copy_text(ui, &path.to_string_lossy()),
                How::Folder => open(path.parent().unwrap_or(Path::new("/")), &ctx),
                _ => open(&path, &ctx),
            }
        }
    }
    hide(ui);
}

fn copy_text(ui: &Ui, text: &str) {
    ui.window.clipboard().set_text(text);
}

fn open(path: &Path, ctx: &gdk::AppLaunchContext) {
    let uri = gio::File::for_path(path).uri();
    if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, Some(ctx)) {
        eprintln!("spotlight: opening {uri}: {e}");
    }
}

fn launch(ui: &Shared, i: usize, ctx: &gdk::AppLaunchContext) {
    let mut st = ui.state.borrow_mut();
    let st = &mut *st;
    let app = &st.apps[i];
    *st.usage.entry(app.id.clone()).or_default() += 1;
    save_usage(&st.usage);
    if app.terminal {
        let argv = apps::command_line(app).and_then(|cmd| config::terminal_argv(&st.config, &st.home, &cmd));
        match argv {
            Some(argv) => {
                let argv: Vec<&std::ffi::OsStr> = argv.iter().map(|s| std::ffi::OsStr::new(s.as_str())).collect();
                if let Err(e) = gio::Subprocess::newv(&argv, gio::SubprocessFlags::NONE) {
                    eprintln!("spotlight: {}: {e}", app.id);
                }
            }
            None => eprintln!("spotlight: no terminal for {} (set `terminal` in ~/.config/spotlight/config)", app.id),
        }
    } else if let Err(e) = app.info.launch(&[], Some(ctx)) {
        eprintln!("spotlight: launching {}: {e}", app.id);
    }
}

/// Drag a file out (a row, or the preview: `path` None means the selected file): a real Wayland
/// drag of its URI, so a folder in a file manager or an upload button takes it as a file. While
/// it lasts only the card takes input, so the drop lands on the window under the pointer. A drop
/// taken closes the launcher; a cancelled one doesn't.
fn file_drag(ui: &Shared, widget: &gtk::Widget, path: Option<PathBuf>) -> gtk::DragSource {
    let drag = gtk::DragSource::builder().actions(gdk::DragAction::COPY).build();
    drag.connect_prepare({
        let ui = ui.clone();
        move |_, _, _| {
            let path = path.clone().or_else(|| {
                let st = ui.state.borrow();
                match st.current() {
                    Some(Row::File(h)) => Some(st.path(h)),
                    _ => None,
                }
            })?;
            let files = gdk::FileList::from_array(&[gio::File::for_path(&path)]);
            Some(gdk::ContentProvider::for_value(&files.to_value()))
        }
    });
    drag.connect_drag_begin({
        let (ui, weak) = (ui.clone(), widget.downgrade());
        move |src, _| {
            if let Some(w) = weak.upgrade() {
                src.set_icon(Some(&gtk::WidgetPaintable::new(Some(&w))), 24, 24);
            }
            ui.drag_cancelled.set(false);
            ui.window.add_css_class("dragging");
            if let (Some(surface), Some(b)) = (ui.window.surface(), ui.card.compute_bounds(&ui.window)) {
                let rect = cairo::RectangleInt::new(b.x() as i32, b.y() as i32, b.width() as i32, b.height() as i32);
                surface.set_input_region(Some(&cairo::Region::create_rectangle(&rect)));
            }
        }
    });
    drag.connect_drag_cancel({
        let ui = ui.clone();
        move |_, _, _| {
            ui.drag_cancelled.set(true);
            false
        }
    });
    drag.connect_drag_end({
        let ui = ui.clone();
        move |_, _, _| {
            ui.window.remove_css_class("dragging");
            if let Some(s) = ui.window.surface() {
                s.set_input_region(None);
            }
            if !ui.drag_cancelled.get() {
                hide(&ui);
            }
        }
    });
    drag
}

// ---- rename and trash ---------------------------------------------------------------------

fn selected_file(ui: &Ui) -> Option<files::Hit> {
    let st = ui.state.borrow();
    match st.results.get(st.selected) {
        Some(Row::File(h)) => Some(h.clone()),
        _ => None,
    }
}

fn start_rename(ui: &Shared) {
    let Some(h) = selected_file(ui) else { return };
    let name = Path::new(&h.rel).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let parent = Path::new(&h.rel).parent().map(|p| format!("~/{}/", p.to_string_lossy())).unwrap_or_else(|| "~/".into());
    let dot = if h.dir { None } else { name.rfind('.').filter(|&d| d > 0) };
    ui.state.borrow_mut().renaming = Some(h);
    ui.rename_where.set_label(&parent);
    ui.rename_entry.set_text(&name);
    ui.rename_msg.set_label("↵ rename    esc cancel");
    ui.rename_shade.set_visible(true);
    ui.rename_entry.grab_focus();
    ui.rename_entry.select_region(0, dot.map(|d| name[..d].chars().count() as i32).unwrap_or(-1));
}

fn stop_rename(ui: &Shared) {
    if ui.state.borrow_mut().renaming.take().is_some() {
        ui.rename_shade.set_visible(false);
        ui.text.grab_focus();
        ui.text.set_position(-1);
    }
}

/// within its folder; an existing name is never overwritten
fn do_rename(ui: &Shared) {
    let Some(h) = ui.state.borrow().renaming.clone() else { return };
    let name = ui.rename_entry.text().trim().to_string();
    let from = ui.state.borrow().path(&h);
    let old = from.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let fail = |msg: &str| {
        ui.rename_msg.set_label(msg);
        ui.rename_msg.add_css_class("error");
        ui.rename_entry.add_css_class("error");
    };
    if name.is_empty() || name == old {
        stop_rename(ui);
        return;
    }
    if name.contains('/') || name == "." || name == ".." {
        fail("A name can't have a / in it");
        return;
    }
    let to = from.with_file_name(&name);
    if to.symlink_metadata().is_ok() {
        fail("Something by that name is already there");
        return;
    }
    if let Err(e) = std::fs::rename(&from, &to) {
        fail(&e.to_string());
        return;
    }
    {
        // the renamed row keeps its place; the index catches up in the background
        let mut st = ui.state.borrow_mut();
        let new_rel = Path::new(&h.rel).with_file_name(&name).to_string_lossy().to_string();
        if let Some((_, hits)) = &mut st.found {
            for x in hits.iter_mut().filter(|x| x.rel == h.rel) {
                x.rel = new_rel.clone();
            }
        }
        st.peeked = None;
    }
    stop_rename(ui);
    refresh(ui);
    reindex(ui);
}

fn start_delete(ui: &Shared) {
    let Some(h) = selected_file(ui) else { return };
    let name = Path::new(&h.rel).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let parent = Path::new(&h.rel).parent().map(|p| format!("~/{}/", p.to_string_lossy())).unwrap_or_else(|| "~/".into());
    ui.trash_name.set_label(&if h.dir { format!("{name}/") } else { name });
    ui.trash_where.set_label(&if h.dir { format!("{parent}    the folder and everything in it") } else { parent });
    ui.trash_msg.set_label("↵ move to trash    esc cancel    (restore it from the Trash)");
    ui.trash_msg.remove_css_class("error");
    ui.state.borrow_mut().deleting = Some(h);
    ui.trash_shade.set_visible(true);
}

fn stop_delete(ui: &Shared) {
    if ui.state.borrow_mut().deleting.take().is_some() {
        ui.trash_shade.set_visible(false);
        ui.text.grab_focus();
    }
}

/// to the trash (restorable), not gone
fn trash(ui: &Shared) {
    let Some(h) = ui.state.borrow().deleting.clone() else { return };
    let path = ui.state.borrow().path(&h);
    if let Err(e) = gio::File::for_path(&path).trash(None::<&gio::Cancellable>) {
        ui.trash_msg.set_label(e.message());
        ui.trash_msg.add_css_class("error");
        return;
    }
    {
        let mut st = ui.state.borrow_mut();
        if let Some((_, hits)) = &mut st.found {
            hits.retain(|x| x.rel != h.rel);
        }
        st.peeked = None;
    }
    stop_delete(ui);
    refresh(ui);
    reindex(ui);
}

// ---- launch counts ------------------------------------------------------------------------

fn usage_path() -> PathBuf {
    let state = std::env::var_os("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|| glib::home_dir().join(".local/state"));
    state.join("spotlight/usage.json")
}

/// how often each app was launched from here, by desktop id
pub fn load_usage() -> HashMap<String, u32> {
    std::fs::read(usage_path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_usage(usage: &HashMap<String, u32>) {
    let path = usage_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_vec_pretty(usage) {
        let _ = std::fs::write(path, json);
    }
}
