//! What an item's tile shows (UI.md "Icons"), first match wins: its built-in brand logo, its website's own icon
//! while Settings' "Website icons" is on, then the monogram. Icons are asked a few at a time, the open item's first,
//! then in the order rows are made (the top of the list first), and only while unlocked; the Rust side (`fetch_site_icon`) does the asking,
//! the decoding and the sealed copy on disk. Only the PNG it made is drawn here, never the site's own bytes.
//! Nothing here reads the sealed copies or decodes a PNG on the window's thread: the first look after an unlock opens
//! the whole sealed file, and a list of hundreds decodes as many PNGs. The copies kept are looked up in batches off
//! it (`look_up`), and each PNG becomes pixels there too (`Pixels`).

use crate::model::Model;
use crate::ui;
use adw::prelude::*;
use gtk::glib;
use plaintext_ffi::BrandTile;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

/// Fetches at once.
const AT_ONCE: u32 = 4;

#[derive(Default)]
struct State {
    /// By host: the icon, or None when the site had none (or couldn't be asked).
    icons: HashMap<String, Option<cairo::ImageSurface>>,
    /// Tiles to redraw when their host's icon comes.
    tiles: HashMap<String, Vec<glib::WeakRef<gtk::DrawingArea>>>,
    queue: VecDeque<(String, String)>,
    /// Hosts asked for since the last `clear`.
    asked: HashSet<String>,
    /// Hosts whose kept copy is to be looked up (`look_up`), and whether a batch is on its way.
    lookups: Vec<(String, String)>,
    looking: bool,
    running: u32,
    /// Fetched since the last save.
    unsaved: u32,
    /// Built-in logos' paths, by slug (and `slug#layer` for a logo in its own colors).
    paths: HashMap<String, Option<kurbo::BezPath>>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
    /// Moved by `clear`, so a fetch that finishes after a lock (or the setting turned off) changes nothing.
    static RUN: Cell<u64> = const { Cell::new(0) };
}

/// Forget every icon and stop asking: a lock, or the setting changed.
pub fn clear() {
    RUN.set(RUN.get() + 1);
    STATE.with_borrow_mut(|s| {
        let paths = std::mem::take(&mut s.paths);
        *s = State { paths, ..State::default() };
    });
}

/// Where the item at `r` with these websites gets its icon (`site_icon_host`), or "" in a vault a stranger shared
/// (`VaultInfo::trusted`): their item could name a host of theirs, to learn this computer's address.
pub fn host(model: &Model, r: &crate::model::ItemRef, urls: &[String]) -> String {
    if model.vault(&r.account, &r.vault).is_some_and(|v| v.trusted) { plaintext_ffi::site_icon_host(urls.to_vec()) } else { String::new() }
}

/// The tile for an item, `size` pixels on a side. `first`: the item on screen in full (its detail), asked before the
/// list's rows.
pub fn tile(model: &Rc<Model>, title: &str, brand: &str, account: &str, host: &str, size: i32, first: bool) -> gtk::DrawingArea {
    let d = gtk::DrawingArea::new();
    d.set_content_width(size);
    d.set_content_height(size);
    d.set_valign(gtk::Align::Center);
    let icons = brand.is_empty() && !host.is_empty() && model.settings.borrow().site_icons;
    if icons {
        want(model, account, host, &d, first);
    }
    let (title, brand, host) = (title.to_string(), brand.to_string(), if icons { host.to_string() } else { String::new() });
    d.set_draw_func(move |_, cr, w, h| {
        let s = w.min(h) as f64;
        let dark = adw::StyleManager::default().is_dark();
        if let Some(t) = plaintext_ffi::brand_tile(brand.clone(), dark) {
            draw_brand(cr, s, &t);
        } else if let Some(icon) = STATE.with_borrow(|st| st.icons.get(&host).cloned().flatten()) {
            draw_icon(cr, s, &icon, dark);
        } else {
            ui::draw_monogram(cr, s, &title);
        }
    });
    d
}

fn want(model: &Rc<Model>, account: &str, host: &str, d: &gtk::DrawingArea, first: bool) {
    if model.locked.get() {
        return;
    }
    let queued = STATE.with_borrow_mut(|s| {
        let tiles = s.tiles.entry(host.to_string()).or_default();
        tiles.retain(|t| t.upgrade().is_some());
        tiles.push(d.downgrade());
        let job = (account.to_string(), host.to_string());
        if s.asked.insert(host.to_string()) {
            // The copy kept here, however old, while the site is asked again (when it's due).
            s.lookups.push(job.clone());
            if first { s.queue.push_front(job) } else { s.queue.push_back(job) }
            return true;
        }
        // Still waiting behind the list's rows: the open item goes first.
        if first && let Some(i) = s.queue.iter().position(|(_, h)| h == host) {
            let job = s.queue.remove(i).expect("found");
            s.queue.push_front(job);
        }
        false
    });
    if queued {
        look_up(model);
        pump(model);
    }
}

/// The kept copies of the hosts waiting in `lookups`, in one call off the window's thread, once this redraw is over.
fn look_up(model: &Rc<Model>) {
    if STATE.with_borrow_mut(|s| std::mem::replace(&mut s.looking, true)) {
        return;
    }
    let (m, run) = (model.clone(), RUN.get());
    glib::spawn_future_local(async move {
        let jobs = STATE.with_borrow_mut(|s| std::mem::take(&mut s.lookups));
        let found = m.call(move |c| jobs.into_iter().filter_map(|(a, h)| Some((h.clone(), Pixels::of(&c.site_icon(a, h)?)?))).collect::<Vec<_>>()).await;
        if RUN.get() != run {
            return;
        }
        let tiles: Vec<_> = STATE.with_borrow_mut(|s| {
            s.looking = false;
            found
                .into_iter()
                .filter_map(|(h, p)| {
                    // Not over what the site sent meanwhile.
                    s.icons.entry(h.clone()).or_insert(p.surface());
                    s.tiles.get(&h).cloned()
                })
                .flatten()
                .collect()
        });
        for t in tiles.iter().filter_map(|t| t.upgrade()) {
            t.queue_draw();
        }
        // More asked for while that ran.
        if STATE.with_borrow(|s| !s.lookups.is_empty()) {
            look_up(&m);
        }
    });
}

/// A PNG the Rust side made (never a site's own bytes), decoded off the window's thread: cairo's surfaces can't move
/// between threads, their pixels can.
struct Pixels {
    data: Vec<u8>,
    format: cairo::Format,
    width: i32,
    height: i32,
    stride: i32,
}

impl Pixels {
    fn of(png: &[u8]) -> Option<Pixels> {
        let mut s = cairo::ImageSurface::create_from_png(&mut std::io::Cursor::new(png)).ok()?;
        s.flush();
        let (width, height, stride, format) = (s.width(), s.height(), s.stride(), s.format());
        let data = s.data().ok()?.to_vec();
        Some(Pixels { data, format, width, height, stride })
    }

    fn surface(self) -> Option<cairo::ImageSurface> {
        cairo::ImageSurface::create_for_data(self.data, self.format, self.width, self.height, self.stride).ok()
    }
}

fn pump(model: &Rc<Model>) {
    while let Some((account, host)) = STATE.with_borrow_mut(|s| (s.running < AT_ONCE).then(|| s.queue.pop_front()).flatten()) {
        STATE.with_borrow_mut(|s| s.running += 1);
        let (m, run) = (model.clone(), RUN.get());
        glib::spawn_future_local(async move {
            let h = host.clone();
            let png = m.call(move |c| c.fetch_site_icon(account, h).as_deref().and_then(Pixels::of)).await;
            if RUN.get() != run {
                return;
            }
            let (tiles, save) = STATE.with_borrow_mut(|s| {
                s.running -= 1;
                s.unsaved += 1;
                match png.and_then(Pixels::surface) {
                    Some(icon) => {
                        s.icons.insert(host.clone(), Some(icon));
                    }
                    None => {
                        s.icons.entry(host.clone()).or_insert(None);
                    }
                }
                // Saved every few, so a lock or a quit before a long list is done loses little (a lock saves too).
                let save = (s.running == 0 && s.queue.is_empty()) || s.unsaved >= 16;
                if save {
                    s.unsaved = 0;
                }
                (s.tiles.remove(&host).unwrap_or_default(), save)
            });
            for t in tiles.iter().filter_map(|t| t.upgrade()) {
                t.queue_draw();
            }
            pump(&m);
            if save {
                m.call(|c| c.save_site_icons()).await;
            }
        });
    }
}

fn rgb(cr: &cairo::Context, c: u32) {
    cr.set_source_rgb(((c >> 16) & 0xff) as f64 / 255.0, ((c >> 8) & 0xff) as f64 / 255.0, (c & 0xff) as f64 / 255.0);
}

fn border(cr: &cairo::Context, s: f64, c: u32) {
    cr.save().ok();
    cr.translate(0.5, 0.5);
    ui::rounded(cr, s - 1.0);
    rgb(cr, c);
    cr.set_line_width(1.0);
    cr.stroke().ok();
    cr.restore().ok();
}

/// The brand's logo on a tile of its color (the colors come from the shared Rust, so every app draws it alike).
fn draw_brand(cr: &cairo::Context, s: f64, t: &BrandTile) {
    ui::rounded(cr, s);
    rgb(cr, t.fill);
    cr.fill().ok();
    if let Some(c) = t.border {
        border(cr, s, c);
    }
    let k = s * 0.56 / t.w.max(t.h) as f64;
    cr.save().ok();
    cr.translate((s - t.w as f64 * k) / 2.0, (s - t.h as f64 * k) / 2.0);
    cr.scale(k, k);
    cr.set_fill_rule(cairo::FillRule::Winding);
    if t.layers.is_empty() {
        fill_path(cr, &t.slug, &t.path, t.glyph);
    }
    for (i, l) in t.layers.iter().enumerate() {
        fill_path(cr, &format!("{}#{i}", t.slug), &l.path, l.color);
    }
    cr.restore().ok();
}

fn fill_path(cr: &cairo::Context, key: &str, svg: &str, color: u32) {
    let path = STATE.with_borrow_mut(|st| st.paths.entry(key.to_string()).or_insert_with(|| kurbo::BezPath::from_svg(svg).ok()).clone());
    let Some(path) = path else { return };
    for el in path.elements() {
        match *el {
            kurbo::PathEl::MoveTo(p) => cr.move_to(p.x, p.y),
            kurbo::PathEl::LineTo(p) => cr.line_to(p.x, p.y),
            kurbo::PathEl::QuadTo(q, p) => {
                let (x0, y0) = cr.current_point().unwrap_or((q.x, q.y));
                let (c1, c2) = ((x0 + 2.0 / 3.0 * (q.x - x0), y0 + 2.0 / 3.0 * (q.y - y0)), (p.x + 2.0 / 3.0 * (q.x - p.x), p.y + 2.0 / 3.0 * (q.y - p.y)));
                cr.curve_to(c1.0, c1.1, c2.0, c2.1, p.x, p.y);
            }
            kurbo::PathEl::CurveTo(a, b, p) => cr.curve_to(a.x, a.y, b.x, b.y, p.x, p.y),
            kurbo::PathEl::ClosePath => cr.close_path(),
        }
    }
    rgb(cr, color);
    cr.fill().ok();
}

/// A site's icon on a white tile, which most are made for, with a border in light mode.
fn draw_icon(cr: &cairo::Context, s: f64, icon: &cairo::ImageSurface, dark: bool) {
    ui::rounded(cr, s);
    cr.set_source_rgb(1.0, 1.0, 1.0);
    cr.fill().ok();
    if !dark {
        border(cr, s, 0xe4e3dc);
    }
    let (w, h) = (icon.width() as f64, icon.height() as f64);
    let k = s * 0.66 / w.max(h);
    cr.save().ok();
    cr.translate((s - w * k) / 2.0, (s - h * k) / 2.0);
    cr.scale(k, k);
    cr.set_source_surface(icon, 0.0, 0.0).ok();
    cr.source().set_filter(cairo::Filter::Good);
    cr.paint().ok();
    cr.restore().ok();
}
