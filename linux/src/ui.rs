//! Shared widgets: the palette, the wordmark, the monogram, field rows, the strength meter.

use crate::l10n::{t, tf};
use crate::model::Model;
use adw::prelude::*;
use gtk::{gdk, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// UI.md's tokens as libadwaita's colors (light, dark), so stock widgets follow them in both themes: the sidebar on
/// `surface`, the list and the item (a split view inside it: the secondary sidebar) on `bg`, pane borders in `line`.
const PALETTE: [(&str, &str, &str); 36] = [
    ("accent_bg_color", "#1f7a4d", "#4cc38a"),
    ("accent_color", "#1f7a4d", "#4cc38a"),
    ("accent_fg_color", "#ffffff", "#0d1f16"),
    ("window_bg_color", "#fbfbf8", "#111110"),
    ("window_fg_color", "#1b1b19", "#ecebe5"),
    ("view_bg_color", "#fbfbf8", "#111110"),
    ("view_fg_color", "#1b1b19", "#ecebe5"),
    ("headerbar_bg_color", "#fbfbf8", "#111110"),
    ("headerbar_fg_color", "#1b1b19", "#ecebe5"),
    ("headerbar_backdrop_color", "#fbfbf8", "#111110"),
    ("headerbar_border_color", "#e4e3dc", "#282825"),
    ("sidebar_bg_color", "#f3f2ec", "#191917"),
    ("sidebar_fg_color", "#1b1b19", "#ecebe5"),
    ("sidebar_backdrop_color", "#f3f2ec", "#191917"),
    ("sidebar_border_color", "#e4e3dc", "#282825"),
    ("secondary_sidebar_bg_color", "#fbfbf8", "#111110"),
    ("secondary_sidebar_fg_color", "#1b1b19", "#ecebe5"),
    ("secondary_sidebar_backdrop_color", "#fbfbf8", "#111110"),
    ("secondary_sidebar_border_color", "#e4e3dc", "#282825"),
    ("card_bg_color", "#f3f2ec", "#191917"),
    ("card_fg_color", "#1b1b19", "#ecebe5"),
    ("thumbnail_bg_color", "#f3f2ec", "#191917"),
    ("thumbnail_fg_color", "#1b1b19", "#ecebe5"),
    ("dialog_bg_color", "#fbfbf8", "#191917"),
    ("dialog_fg_color", "#1b1b19", "#ecebe5"),
    ("popover_bg_color", "#fbfbf8", "#191917"),
    ("popover_fg_color", "#1b1b19", "#ecebe5"),
    ("destructive_bg_color", "#b42318", "#f97066"),
    ("destructive_color", "#b42318", "#f97066"),
    ("error_bg_color", "#b42318", "#f97066"),
    ("error_color", "#b42318", "#f97066"),
    ("warning_color", "#b4561c", "#f0a060"),
    ("success_color", "#1f7a4d", "#4cc38a"),
    ("pt_code", "#efeee7", "#1d1d1b"),
    ("pt_muted", "#66665f", "#9a9991"),
    ("pt_line", "#e4e3dc", "#282825"),
];

/// The palette as named colors (every libadwaita), and from GTK 4.16 on also as the CSS variables libadwaita 1.6 and
/// later draws with instead (its sidebars ignore the named ones). Older GTK warns about the variables, so it gets none.
fn palette_css(dark: bool, variables: bool) -> String {
    let pick = |l: &'static str, d: &'static str| if dark { d } else { l };
    let mut css: String = PALETTE.iter().map(|(n, l, d)| format!("@define-color {n} {};\n", pick(l, d))).collect();
    if variables {
        css.push_str(":root {\n");
        for (n, l, d) in PALETTE.iter().filter(|(n, ..)| !n.starts_with("pt_")) {
            css.push_str(&format!("  --{}: {};\n", n.replace('_', "-"), pick(l, d)));
        }
        css.push_str("}\n");
    }
    css
}

const CSS: &str = "
.muted { color: @pt_muted; }
.code { background: @pt_code; border-radius: 10px; padding: 12px 14px; }
.secret-key { font-size: 1.35em; font-weight: bold; }
.wordmark { font-family: monospace; font-weight: bold; }
.field-row { min-height: 52px; }
.field-label { color: @pt_muted; font-size: 0.85em; }
.item-row { min-height: 52px; }
.setup-tile { background: alpha(@accent_color, 0.15); color: @accent_color; border-radius: 9px; min-width: 36px; min-height: 36px; }
.otp-code { font-family: monospace; font-size: 1.6em; font-weight: 600; letter-spacing: 0.04em; }
.otp-next { font-family: monospace; color: @pt_muted; font-size: 0.85em; }
/* A text view inside a boxed list row (notes, keys): the row is its background. */
textview.inline-text, textview.inline-text > text { background: transparent; }
.otp-ring { color: @accent_color; }
.otp-ring.low { color: @warning_color; }
.large-char { font-family: monospace; font-size: 30px; font-weight: 600; border-radius: 6px; padding: 4px 8px; background: @card_bg_color; }
.large-char.odd { background: @pt_code; }
.large-char.digit { color: @accent_color; }
.large-char.symbol { color: @warning_color; }
.error { color: @destructive_color; }
.warning-note { color: @warning_color; }
.tag { background: @card_bg_color; border-radius: 6px; padding: 4px 8px; color: @pt_muted; }
.tag-chip { border-radius: 999px; padding: 2px 12px; min-height: 26px; font-weight: normal; }
.choice { padding: 6px; }
.lock-column { padding: 32px 0; margin-bottom: 96px; }
.lock-who { margin-top: 6px; }
.lock-targets { margin-top: 44px; }
.lock-target { min-width: 96px; min-height: 96px; padding: 0; border-radius: 9999px; background: alpha(@accent_color, 0.12); color: @accent_color; box-shadow: 0 0 56px 6px alpha(@accent_color, 0.10); transition: background 300ms ease-out, color 300ms ease-out; }
.lock-target:hover { background: alpha(@accent_color, 0.18); }
.lock-target:active { background: alpha(@accent_color, 0.26); }
.lock-target image { -gtk-icon-size: 48px; }
.lock-target.listening { outline-style: solid; outline-width: 2px; animation: pt-listen 2.6s ease-out infinite; }
.lock-target.matched { background: @accent_bg_color; color: @accent_fg_color; box-shadow: 0 0 56px 10px alpha(@accent_color, 0.22); }
.lock-target.shake { outline-color: transparent; animation: pt-shake 420ms ease-in-out; }
@keyframes pt-listen { 0% { outline-color: alpha(@accent_color, 0.5); outline-offset: 0; } 75% { outline-color: alpha(@accent_color, 0); outline-offset: 18px; } 100% { outline-color: alpha(@accent_color, 0); outline-offset: 18px; } }
@keyframes pt-shake { 0% { transform: translateX(0); } 20% { transform: translateX(-10px); } 40% { transform: translateX(8px); } 60% { transform: translateX(-6px); } 80% { transform: translateX(3px); } 100% { transform: translateX(0); } }
.lock-status { margin-top: 16px; min-height: 42px; }
.lock-or { margin-top: 8px; }
.lock-form { margin-top: 18px; }
.lock-kit { font-weight: normal; font-size: 0.9em; color: @pt_muted; margin: 12px 0 16px 0; }
.lock-page.compact .lock-column { padding: 0; margin-bottom: 0; }
.lock-page.compact .lock-who { margin-top: 2px; }
.lock-page.compact .lock-targets { margin-top: 6px; }
.lock-page.compact .lock-target { min-width: 56px; min-height: 56px; box-shadow: none; }
.lock-page.compact .lock-target.listening { animation: pt-listen-compact 2.6s ease-out infinite; }
.lock-page.compact .lock-target.shake { outline-color: transparent; animation: pt-shake 420ms ease-in-out; }
.lock-page.compact .lock-target image { -gtk-icon-size: 28px; }
@keyframes pt-listen-compact { 0% { outline-color: alpha(@accent_color, 0.5); outline-offset: 0; } 75% { outline-color: alpha(@accent_color, 0); outline-offset: 12px; } 100% { outline-color: alpha(@accent_color, 0); outline-offset: 12px; } }
.lock-page.compact .lock-status { margin-top: 6px; min-height: 40px; }
.lock-page.compact .lock-or { margin-top: 2px; }
.lock-page.compact .lock-form { margin-top: 8px; }
.lock-page.compact .lock-kit { margin: 2px 0 4px 0; }
/* The keyboard's focus ring over the pulse and the shake (after the compact rules, which it outweighs). */
.lock-page .lock-target.listening:focus-visible:not(.shake) { animation: none; outline-color: alpha(@accent_color, 0.5); }
.lock-page .lock-target.shake:focus-visible { outline-color: alpha(@accent_color, 0.5); }
.navigation-sidebar > row.sidebar-account { margin-top: 10px; }
.sidebar-fold { min-width: 24px; min-height: 24px; padding: 0; margin: 0 -4px; }
.navigation-sidebar > row.sidebar-gap { min-height: 12px; padding: 0; background: none; }
.skeleton-block { background: @pt_line; border-radius: 6px; }
/* A button waiting on what it started (busy()): itself, not greyed out, with dots that light up in turn. */
button.busy:disabled, menubutton.busy:disabled, row.busy:disabled { filter: none; }
/* Any other button that can't be pressed looks the same whatever its color, in light and dark: the dimmed neutral
   button. Faded accent and red read as other colors (a pastel green, a muddy dark one), not as a button to wait for. */
button.suggested-action:disabled:not(.busy), button.destructive-action:disabled:not(.busy) { background-color: alpha(currentColor, 0.1); color: @window_fg_color; }
.busy-dot { min-width: 4px; min-height: 4px; border-radius: 2px; background: currentColor; opacity: 0.3; }
.busy-dot.on, .still > .busy-dot { opacity: 1; }
.skeleton-code { border: 1px solid @pt_line; border-radius: 12px; }
progressbar.thin > trough, progressbar.thin > trough > progress { min-height: 4px; border-radius: 2px; }
/* The vault under the pointer lights up as items are dragged over the sidebar, not the whole sidebar. */
.navigation-sidebar:drop(active) { box-shadow: none; }
.navigation-sidebar > row:drop(active) { background: alpha(@accent_bg_color, 0.2); box-shadow: inset 0 0 0 2px @accent_bg_color; }
.drag-chip { background: @accent_bg_color; color: @accent_fg_color; border-radius: 999px; padding: 6px 14px; font-weight: bold; }
/* A row being swiped (touch): to the right it copies the password, to the left it offers the row's actions. */
row.swipe-copy { background: alpha(@accent_bg_color, 0.25); }
row.swipe-actions { background: alpha(@window_fg_color, 0.12); }
";

/// Icons Adwaita doesn't have, as unthemed symbolic icons (GTK recolors them with the text).
const ICONS: [(&str, &str); 5] = [
    (
        "pt-wand-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16px" height="16px" viewBox="0 0 16 16"><path d="M10.3 4.3a1 1 0 0 1 1.4 1.4l-8 8a1 1 0 0 1-1.4-1.4zM12 0l.6 1.4L14 2l-1.4.6L12 4l-.6-1.4L10 2l1.4-.6zM6 1l.4 1 1 .4-1 .4L6 4l-.4-1-1-.4 1-.4zm8 6 .4 1 1 .4-1 .4L14 10l-.4-1-1-.4 1-.4z"/></svg>"##,
    ),
    (
        "pt-large-type-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16px" height="16px" viewBox="0 0 16 16"><path d="M4.5 2h2L10 14H8l-.9-3H3.9L3 14H1zm-.1 7h2.2L5.5 5.2zM12 6c1.7 0 3 1 3 2.6V14h-1.6l-.1-.7c-.5.5-1.1.8-1.9.8-1.4 0-2.4-.9-2.4-2.1 0-1.5 1.3-2.2 3.4-2.2h.8v-.3c0-.7-.5-1.1-1.3-1.1-.6 0-1.2.2-1.7.6l-.6-1.2C10.3 6.3 11.1 6 12 6zm.9 5h-.6c-1 0-1.6.3-1.6.9 0 .5.4.8 1 .8.7 0 1.2-.5 1.2-1.1z"/></svg>"##,
    ),
    // Import: an arrow down into a tray.
    (
        "pt-import-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16px" height="16px" viewBox="0 0 16 16"><path d="M7 1h2v7.2l2.3-2.3 1.4 1.4L8 12 3.3 7.3l1.4-1.4L7 8.2zM1 11h2v2h10v-2h2v4H1z"/></svg>"##,
    ),
    // Someone's own template's heart (`template::ICONS`).
    (
        "pt-heart-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16px" height="16px" viewBox="0 0 16 16"><path d="M8 14.5 2.3 8.9A4 4 0 0 1 8 3.3a4 4 0 0 1 5.7 5.6z"/></svg>"##,
    ),
    // The browser: a window with its address bar.
    (
        "pt-browser-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16px" height="16px" viewBox="0 0 16 16"><path d="M2.5 2h11A1.5 1.5 0 0 1 15 3.5v9a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 12.5v-9A1.5 1.5 0 0 1 2.5 2zM3 6v6h10V6zm0-3v2h2V3zm3 0v2h2V3z"/></svg>"##,
    ),
];

fn install_icons(display: &gdk::Display) {
    // GTK looks icons up in the desktop's icon theme and hicolor only, and other themes (KDE's Breeze) lack some of ours
    // or draw them in color. A value the app sets itself wins over the desktop's, whenever that one arrives.
    gtk::Settings::for_display(display).set_gtk_icon_theme_name(Some("Adwaita"));
    let Ok(root) = crate::store::runtime_dir().map(|d| d.join("icons")) else { return };
    // In the hicolor theme every theme falls back to, so they're recolored like the theme's own.
    let dir = root.join("hicolor").join("scalable").join("actions");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    for (name, svg) in ICONS {
        let _ = std::fs::write(dir.join(format!("{name}.svg")), svg);
    }
    gtk::IconTheme::for_display(display).add_search_path(&root);
}

pub fn install_css() {
    let display = gdk::Display::default().expect("a display");
    install_icons(&display);
    let base = gtk::CssProvider::new();
    base.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&display, &base, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let palette = gtk::CssProvider::new();
    gtk::style_context_add_provider_for_display(&display, &palette, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
    let sm = adw::StyleManager::default();
    let variables = gtk::minor_version() >= 16;
    let apply = move |sm: &adw::StyleManager| palette.load_from_string(&palette_css(sm.is_dark(), variables));
    apply(&sm);
    sm.connect_dark_notify(apply);
}

/// `plain` + `text` in accent, monospace bold.
pub fn wordmark(size_pt: u32) -> gtk::Label {
    let l = gtk::Label::new(None);
    set_wordmark_size(&l, size_pt);
    l.add_css_class("wordmark");
    l.set_accessible_role(gtk::AccessibleRole::Img);
    l.update_property(&[gtk::accessible::Property::Label("Plaintext")]);
    l
}

pub fn set_wordmark_size(l: &gtk::Label, size_pt: u32) {
    l.set_markup(&format!("<span size='{}pt'>plain<span foreground='{}'>text</span></span>", size_pt, accent_hex()));
}

pub fn accent_hex() -> &'static str {
    if adw::StyleManager::default().is_dark() { "#4cc38a" } else { "#1f7a4d" }
}

/// The keyhole mark (`docs/favicon.svg`) on accent green.
pub fn app_mark(size: i32) -> gtk::DrawingArea {
    let d = gtk::DrawingArea::new();
    d.set_content_width(size);
    d.set_content_height(size);
    d.set_halign(gtk::Align::Center);
    d.set_draw_func(|_, cr, w, _| {
        let s = w as f64 / 32.0;
        cr.scale(s, s);
        let r = 7.0;
        cr.new_sub_path();
        cr.arc(32.0 - r, r, r, -std::f64::consts::FRAC_PI_2, 0.0);
        cr.arc(32.0 - r, 32.0 - r, r, 0.0, std::f64::consts::FRAC_PI_2);
        cr.arc(r, 32.0 - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
        cr.arc(r, r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
        cr.close_path();
        cr.set_source_rgb(0.122, 0.478, 0.302);
        cr.fill().ok();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.arc(16.0, 13.0, 4.5, 0.0, 2.0 * std::f64::consts::PI);
        cr.fill().ok();
        cr.move_to(13.6, 15.5);
        cr.line_to(18.4, 15.5);
        cr.line_to(19.8, 24.5);
        cr.line_to(12.2, 24.5);
        cr.close_path();
        cr.fill().ok();
    });
    d
}

/// A tile's rounded square, `s` on a side, as the current path.
pub fn rounded(cr: &cairo::Context, s: f64) {
    let rad = s / 4.0;
    cr.new_sub_path();
    cr.arc(s - rad, rad, rad, -std::f64::consts::FRAC_PI_2, 0.0);
    cr.arc(s - rad, s - rad, rad, 0.0, std::f64::consts::FRAC_PI_2);
    cr.arc(rad, s - rad, rad, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(rad, rad, rad, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
    cr.close_path();
}

/// The first letter of the title on a tint derived from it: what an item shows with no logo (icons.rs).
pub fn draw_monogram(cr: &cairo::Context, s: f64, title: &str) {
    let letter = title.trim().chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_else(|| "?".into());
    let hue = (title.to_lowercase().chars().fold(7i64, |h, c| (h.wrapping_mul(31) + c as i64) & 0x7fff_ffff) % 360) as f32 / 360.0;
    let dark = adw::StyleManager::default().is_dark();
    let (r, g, b) = hsv(hue, 0.32, 0.78);
    rounded(cr, s);
    cr.set_source_rgba(r, g, b, if dark { 0.22 } else { 0.35 });
    cr.fill().ok();
    let (r, g, b) = hsv(hue, if dark { 0.35 } else { 0.55 }, if dark { 0.9 } else { 0.42 });
    cr.set_source_rgb(r, g, b);
    let l = pangocairo::functions::create_layout(cr);
    let mut fd = pango::FontDescription::from_string("Sans Semibold");
    fd.set_absolute_size(s * 0.45 * pango::SCALE as f64);
    l.set_font_description(Some(&fd));
    l.set_text(&letter);
    let (lw, lh) = l.pixel_size();
    cr.move_to((s - lw as f64) / 2.0, (s - lh as f64) / 2.0);
    pangocairo::functions::show_layout(cr, &l);
}

fn hsv(h: f32, s: f32, v: f32) -> (f64, f64, f64) {
    let i = (h * 6.0).floor();
    let f = h * 6.0 - i;
    let (p, q, t) = (v * (1.0 - s), v * (1.0 - f * s), v * (1.0 - (1.0 - f) * s));
    let (r, g, b) = match i as i32 % 6 {
        0 => (v, t, p),
        1 => (q, v, p),
        2 => (p, v, t),
        3 => (p, q, v),
        4 => (t, p, v),
        _ => (v, p, q),
    };
    (r as f64, g as f64, b as f64)
}

pub fn label(text: &str, classes: &[&str]) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.set_wrap(true);
    l.set_wrap_mode(pango::WrapMode::WordChar);
    l.set_xalign(0.0);
    for c in classes {
        l.add_css_class(c);
    }
    l
}

/// A sentence under a form: an error (red) or a note; hidden while empty.
pub fn note(class: &str) -> gtk::Label {
    let l = label("", &[class]);
    l.set_visible(false);
    l
}

pub fn set_note(l: &gtk::Label, text: Option<&str>) {
    l.set_text(text.unwrap_or(""));
    l.set_visible(text.is_some_and(|t| !t.is_empty()));
}

pub fn button(text: &str, classes: &[&str]) -> gtk::Button {
    let b = gtk::Button::with_label(text);
    for c in classes {
        b.add_css_class(c);
    }
    b
}

/// What a screen reader calls `b` in place of its own text, which GTK would take first: "Remove from Family", not
/// "Remove".
pub fn says(b: &gtk::Button, name: &str) {
    b.reset_relation(gtk::AccessibleRelation::LabelledBy);
    b.update_property(&[gtk::accessible::Property::Label(name)]);
}

pub fn pill(text: &str, suggested: bool) -> gtk::Button {
    button(text, if suggested { &["pill", "suggested-action"] } else { &["pill"] })
}

pub fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_tooltip_text(Some(tooltip));
    b.update_property(&[gtk::accessible::Property::Label(tooltip)]);
    b.add_css_class("flat");
    b.set_valign(gtk::Align::Center);
    b
}

/// How long a wait goes unseen (UI.md "Loading"): a quicker answer shows nothing.
const BUSY_AFTER: std::time::Duration = std::time::Duration::from_millis(150);
/// How long each of the busy dots stays lit.
const BUSY_STEP_MS: i64 = 250;

/// A button (or a menu button) waiting on what it started (UI.md "Loading"). It takes no clicks from now on, but looks
/// the same for 150 ms, so a quick answer shows nothing. Then its label says what it's doing (`doing`, such as
/// "Creating"; empty on an icon button) and three small dots after it light up in turn, four steps a second, still when
/// animations are off. It keeps its exact size: a button too narrow for the words shows only the dots (they're still
/// its accessible state). `unbusy` puts it back.
pub fn busy(w: &impl IsA<gtk::Widget>, doing: &str) {
    busy_since(w, doing, std::time::Instant::now());
}

/// `busy` for work that started at `since`: a button drawn again while it runs shows it at once once 150 ms are past.
pub fn busy_since(w: &impl IsA<gtk::Widget>, doing: &str, since: std::time::Instant) {
    let w = w.upcast_ref::<gtk::Widget>();
    w.set_sensitive(false);
    w.add_css_class("busy");
    w.update_state(&[gtk::accessible::State::Busy(true)]);
    let left = BUSY_AFTER.saturating_sub(since.elapsed());
    if left.is_zero() && w.is_mapped() {
        return show_busy(w, doing);
    }
    if left.is_zero() {
        // Drawn again while it runs: once it's in the window, so its own size can be read first.
        let (id, doing) = (Rc::new(Cell::new(None)), doing.to_string());
        let i2 = id.clone();
        id.set(Some(w.connect_map(move |w| {
            if let Some(h) = i2.take() {
                w.disconnect(h);
            }
            if w.has_css_class("busy") {
                show_busy(w, &doing);
            }
        })));
        return;
    }
    let (ww, doing) = (w.downgrade(), doing.to_string());
    glib::timeout_add_local_once(left, move || {
        if let Some(w) = ww.upgrade().filter(|w| w.has_css_class("busy")) {
            show_busy(&w, &doing);
        }
    });
}

/// A control that the running `key` covers, as a page draws it: busy with `doing` when `what` started it (the work keeps
/// its start, so a redraw neither restarts the wait nor flashes it), greyed out when something else on it did.
pub fn busy_for(w: &impl IsA<gtk::Widget>, m: &Model, key: &str, what: &str, doing: &str) {
    let run = m.running.borrow().get(key).cloned();
    match run {
        Some((x, since)) if x == what => busy_since(w, doing, since),
        Some(_) => w.set_sensitive(false),
        None => {}
    }
}

/// Back as it was before `busy`: its label or icon, and clickable. Nothing changes on a button that wasn't busy but that.
pub fn unbusy(b: &gtk::Button) {
    b.remove_css_class("busy");
    b.set_size_request(-1, -1);
    b.update_state(&[gtk::accessible::State::Busy(false)]);
    b.set_sensitive(true);
    let Some(c) = b.child().and_downcast::<gtk::Box>().filter(|c| c.has_css_class("busy-content")) else { return };
    match c.first_child().filter(|o| !o.has_css_class("busy-row")) {
        // As `set_label` made it, so `label()` reads it again.
        Some(o) if o.is::<gtk::Label>() => b.set_label(&o.downcast::<gtk::Label>().expect("label").label()),
        Some(o) if o.downcast_ref::<gtk::Image>().and_then(|i| i.icon_name()).is_some() => {
            b.set_icon_name(&o.downcast::<gtk::Image>().expect("image").icon_name().expect("icon"));
        }
        Some(o) => {
            c.remove(&o);
            o.set_visible(true);
            b.set_child(Some(&o));
        }
        None => b.set_child(None::<&gtk::Widget>),
    }
}

fn show_busy(w: &gtk::Widget, doing: &str) {
    let old = if let Some(b) = w.downcast_ref::<gtk::Button>() { b.child() } else { w.downcast_ref::<gtk::MenuButton>().and_then(|b| b.child()) };
    // Busy already (a second lookup while one runs): just the words.
    if let Some(c) = old.as_ref().filter(|c| c.has_css_class("busy-content")) {
        if let Some(l) = c.last_child().and_then(|r| r.first_child()).and_downcast::<gtk::Label>() {
            l.set_text(doing);
        }
        return;
    }
    let set_child = |c: Option<&gtk::Box>| {
        if let Some(b) = w.downcast_ref::<gtk::Button>() {
            b.set_child(c);
        } else if let Some(b) = w.downcast_ref::<gtk::MenuButton>() {
            b.set_child(c);
        }
    };
    // Its size as it was, padding and all (a menu button's label isn't a child it hands out), kept exactly.
    // Measured, padding and border included (`width()` leaves them out); a button stretched along its line still is.
    let width = w.measure(gtk::Orientation::Horizontal, -1).1;
    w.set_size_request(width, w.measure(gtk::Orientation::Vertical, -1).1);
    // GTK drops these with a child of our own, and with them the padding of a text or an icon button. A menu button's
    // are on the button inside it (without its `image-button`, a busy menu button grew by 2 px).
    let styled = if w.is::<gtk::MenuButton>() { w.first_child().unwrap_or_else(|| w.clone()) } else { w.clone() };
    let kept: Vec<&str> = ["text-button", "image-button"].into_iter().filter(|c| styled.has_css_class(c)).collect();
    let content = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    content.add_css_class("busy-content");
    // The row below centers in it, without making the button take more of its line.
    content.set_hexpand(false);
    if let Some(o) = &old {
        // Kept, hidden, to be put back.
        set_child(None);
        o.set_visible(false);
        content.append(o);
    }
    let row = hbox(4);
    row.add_css_class("busy-row");
    row.set_hexpand(true);
    row.set_halign(gtk::Align::Center);
    row.set_valign(gtk::Align::Center);
    if !doing.is_empty() {
        row.append(&gtk::Label::new(Some(doing)));
    }
    row.append(&dots());
    content.append(&row);
    set_child(Some(&content));
    for c in kept {
        styled.add_css_class(c);
    }
    // Wider than it was with the words ("Save" saying "Saving"): only the dots, so nothing beside it moves.
    if !doing.is_empty() && w.measure(gtk::Orientation::Horizontal, -1).0 > width
        && let Some(l) = row.first_child()
    {
        row.remove(&l);
    }
}

/// The three dots of a control that's busy, lighting up in turn (UI.md "Loading").
fn dots() -> gtk::Box {
    let dots = hbox(2);
    // Centred on the words' line: at the bottom they sank below the text (#1567).
    dots.set_valign(gtk::Align::Center);
    for _ in 0..3 {
        let d = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        d.add_css_class("busy-dot");
        dots.append(&d);
    }
    if !gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations()) {
        dots.add_css_class("still");
        return dots;
    }
    // Steps, not a CSS animation: GTK would draw every frame (UI.md "Loading"). Which dot is lit comes from the clock,
    // so one drawn again carries on where the last one was.
    let light = |dots: &gtk::Box| {
        let n = (glib::monotonic_time() / 1000 / BUSY_STEP_MS) % 3;
        let mut d = dots.first_child();
        let mut i = 0;
        while let Some(x) = d {
            if i == n {
                x.add_css_class("on");
            } else {
                x.remove_css_class("on");
            }
            d = x.next_sibling();
            i += 1;
        }
    };
    light(&dots);
    let dw = dots.downgrade();
    glib::timeout_add_local(std::time::Duration::from_millis(BUSY_STEP_MS as u64), move || match dw.upgrade() {
        // Gone with the button, or put back by `unbusy`.
        None => glib::ControlFlow::Break,
        Some(d) => {
            if d.is_mapped() {
                light(&d);
            }
            glib::ControlFlow::Continue
        }
    });
    dots
}

/// `busy_for` for a row that acts as a button (Add attachment): it takes no clicks while `key` runs, and once 150 ms
/// are past since `what` started it, its title says what it's doing (`doing`) with the dots after it.
pub fn busy_row_for(row: &adw::ActionRow, m: &Model, key: &str, what: &str, doing: &str) {
    let run = m.running.borrow().get(key).cloned();
    let Some((x, since)) = run else { return };
    row.set_sensitive(false);
    if x != what {
        return;
    }
    row.upcast_ref::<gtk::Widget>().update_state(&[gtk::accessible::State::Busy(true)]);
    let (rw, doing) = (row.downgrade(), doing.to_string());
    glib::timeout_add_local_once(BUSY_AFTER.saturating_sub(since.elapsed()), move || {
        if let Some(r) = rw.upgrade() {
            r.add_css_class("busy");
            r.set_title(&doing);
            r.add_suffix(&dots());
        }
    });
}

/// A soft block `w`×`h` standing in for something still loading.
pub fn block(w: i32, h: i32) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    b.add_css_class("skeleton-block");
    b.set_size_request(w, h);
    b.set_halign(gtk::Align::Start);
    b.set_valign(gtk::Align::Center);
    b
}

/// Shown only once whatever it waits for has taken 200 ms, so a quick load doesn't flash. Nothing to cancel: a widget
/// the data replaced in the meantime is no longer in a window.
pub fn reveal_later(w: &impl IsA<gtk::Widget>) {
    w.set_opacity(0.0);
    let w = w.upcast_ref::<gtk::Widget>().downgrade();
    glib::timeout_add_local_once(std::time::Duration::from_millis(200), move || {
        if let Some(w) = w.upgrade() {
            w.set_opacity(1.0);
        }
    });
}

/// `rows` rows standing in for a list's rows while it loads (UI.md: no spinners): a block where the icon goes, two for
/// the title and subtitle and, `suffix` wide, one where a button or switch goes, revealed after 200 ms. Static: an
/// animated shimmer kept GTK drawing every frame, several times a spinner's CPU with software rendering.
pub fn skeleton_rows(list: &gtk::ListBox, rows: usize, suffix: Option<i32>) {
    for i in 0..rows {
        let row = gtk::ListBoxRow::new();
        row.set_activatable(false);
        row.set_selectable(false);
        row.set_focusable(false);
        // Said once, not once a row.
        if i == 0 {
            row.update_property(&[gtk::accessible::Property::Label(t("Loading…"))]);
        }
        let h = hbox(12);
        h.set_margin_top(12);
        h.set_margin_bottom(12);
        h.set_margin_start(12);
        h.set_margin_end(12);
        h.append(&block(32, 32));
        let col = vbox(8);
        col.set_hexpand(true);
        col.set_valign(gtk::Align::Center);
        col.append(&block([150, 110, 130, 90, 140][i % 5], 12));
        col.append(&block([210, 170, 230, 150, 190][i % 5], 10));
        h.append(&col);
        if let Some(w) = suffix {
            h.append(&block(w, 26));
        }
        row.set_child(Some(&h));
        reveal_later(&row);
        list.append(&row);
    }
}

/// A thin bar under words saying what's being done, for work with no count to show (a few requests, not one per item).
/// It fills a little five times a second, slower as it goes, until it leaves the window: set steps, not `pulse`, whose
/// sliding block GTK draws every frame. Still while GTK's animations are off.
pub fn bar() -> gtk::ProgressBar {
    let b = gtk::ProgressBar::new();
    b.add_css_class("thin");
    if gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations()) {
        let w = b.downgrade();
        glib::timeout_add_local(std::time::Duration::from_millis(200), move || match w.upgrade() {
            Some(b) if b.root().is_some() => {
                b.set_fraction(b.fraction() + (0.9 - b.fraction()) * 0.15);
                glib::ControlFlow::Continue
            }
            _ => glib::ControlFlow::Break,
        });
    }
    b
}

/// `skeleton_rows` in a list of their own, for a page that adds its list once the data is in.
pub fn skeleton(rows: usize, suffix: Option<i32>) -> gtk::ListBox {
    let l = boxed_list();
    skeleton_rows(&l, rows, suffix);
    // Its frame too, or a quick load would flash an empty one.
    reveal_later(&l);
    l
}

/// A page's body: a scrolled, centered column.
pub fn page_body(content: &impl IsA<gtk::Widget>, max_width: i32) -> gtk::ScrolledWindow {
    let clamp = adw::Clamp::new();
    clamp.set_maximum_size(max_width);
    clamp.set_child(Some(content));
    clamp.set_margin_top(24);
    clamp.set_margin_bottom(24);
    clamp.set_margin_start(16);
    clamp.set_margin_end(16);
    let sw = gtk::ScrolledWindow::new();
    sw.set_hscrollbar_policy(gtk::PolicyType::Never);
    sw.set_child(Some(&clamp));
    sw.set_vexpand(true);
    // In a dialog: as tall as the content, up to the window.
    sw.set_propagate_natural_height(true);
    sw
}

/// Focus `w` each time `on` is shown (after GTK has settled the window's focus).
pub fn focus_when_shown(on: &impl IsA<gtk::Widget>, w: &impl IsA<gtk::Widget>) {
    let w = w.as_ref().downgrade();
    on.connect_map(move |_| {
        let w = w.clone();
        glib::idle_add_local_once(move || {
            if let Some(w) = w.upgrade() {
                w.grab_focus();
            }
        });
    });
}

pub fn vbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Vertical, spacing)
}

/// A search field over items, which answers each key at once: GTK's own waits 150 ms for the next one, for searches that
/// ask a server.
pub fn search_entry(placeholder: &str) -> gtk::SearchEntry {
    let s = gtk::SearchEntry::new();
    s.set_placeholder_text(Some(placeholder));
    s.set_search_delay(0);
    s
}

pub fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

/// A choice row over a `gtk::StringList`. libadwaita's own labels stop at 20 characters ("Credential Exchange (.j…"); these
/// take the room their text needs and ellipsize only when the window is too narrow. The list marks the chosen one.
pub fn combo_row() -> adw::ComboRow {
    let c = adw::ComboRow::new();
    // The row shows the chosen entry; its list shows them all.
    for list in [false, true] {
        let f = gtk::SignalListItemFactory::new();
        let cw = c.downgrade();
        f.connect_setup(move |_, li| {
            let li = li.downcast_ref::<gtk::ListItem>().unwrap();
            let b = hbox(6);
            let l = gtk::Label::new(None);
            l.set_xalign(0.0);
            l.set_ellipsize(pango::EllipsizeMode::End);
            l.set_hexpand(list);
            if list {
                // A very long vault name wraps instead of stretching the list across the screen.
                l.set_wrap(true);
                l.set_wrap_mode(pango::WrapMode::WordChar);
                l.set_lines(3);
                l.set_max_width_chars(50);
            }
            b.append(&l);
            if list && let Some(c) = cw.upgrade() {
                // The chosen entry's check (the list's own selection follows the pointer); opacity, so every entry
                // keeps its width.
                let i = gtk::Image::from_icon_name("object-select-symbolic");
                i.set_accessible_role(gtk::AccessibleRole::Presentation);
                b.append(&i);
                let id = Cell::new(Some(c.connect_selected_item_notify(glib::clone!(#[weak] li, #[weak] i, move |c| mark(c, &li, &i)))));
                i.connect_destroy(glib::clone!(#[weak] c, move |_| if let Some(id) = id.take() { c.disconnect(id) }));
            }
            li.set_child(Some(&b));
        });
        let cw = c.downgrade();
        f.connect_bind(move |_, li| {
            let li = li.downcast_ref::<gtk::ListItem>().unwrap();
            let Some(b) = li.child() else { return };
            if let Some(l) = b.first_child().and_downcast::<gtk::Label>() {
                let text = li.item().and_downcast::<gtk::StringObject>().map(|s| s.string()).unwrap_or_default();
                l.set_label(&text);
                // On the row, a short choice ("After 5 minutes") stays whole beside a long subtitle; a long one gives
                // way below 160 px.
                if !list {
                    l.set_size_request(l.create_pango_layout(Some(&text)).pixel_size().0.min(160), -1);
                }
            }
            if let (Some(c), Some(i)) = (cw.upgrade(), b.last_child().and_downcast::<gtk::Image>()) {
                mark(&c, li, &i);
            }
        });
        if list { c.set_list_factory(Some(&f)) } else { c.set_factory(Some(&f)) }
    }
    c
}

fn mark(c: &adw::ComboRow, li: &gtk::ListItem, i: &gtk::Image) {
    i.set_opacity(if li.item().is_some() && li.item() == c.selected_item() { 1.0 } else { 0.0 });
}

pub fn boxed_list() -> gtk::ListBox {
    let l = gtk::ListBox::new();
    l.add_css_class("boxed-list");
    l.set_selection_mode(gtk::SelectionMode::None);
    l
}

/// `f`, once `w` and what's around it, just added or moved, are laid out: where they are is known.
pub fn laid_out<W: IsA<gtk::Widget>>(w: &W, f: impl Fn(&W) + 'static) {
    let frames = Cell::new(0);
    w.add_tick_callback(move |w, _| {
        // The first frame's layout comes after this runs in it.
        frames.set(frames.get() + 1);
        if frames.get() < 3 {
            return glib::ControlFlow::Continue;
        }
        f(w);
        glib::ControlFlow::Break
    });
}

/// Under a field of tags separated by commas, its row in the same list: the tags in use that fit what's typed, as chips
/// (UI.md "The editor"). It shows while the field or a chip has the keyboard and there are any.
pub fn tag_chips(model: &Rc<Model>, field: &adw::EntryRow) -> adw::PreferencesRow {
    let row = adw::PreferencesRow::new();
    row.set_activatable(false);
    row.set_focusable(false);
    row.set_visible(false);
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_max_children_per_line(6);
    flow.set_row_spacing(6);
    flow.set_column_spacing(6);
    flow.set_margin_top(8);
    flow.set_margin_bottom(8);
    flow.set_margin_start(8);
    flow.set_margin_end(8);
    flow.set_halign(gtk::Align::Start);
    flow.update_property(&[gtk::accessible::Property::Label(t("Tags"))]);
    row.set_child(Some(&flow));
    let (m, f, r) = (Rc::downgrade(model), field.downgrade(), row.downgrade());
    let shown: RefCell<Vec<String>> = RefCell::default();
    let fill = Rc::new(move || {
        let (Some(m), Some(field), Some(row)) = (m.upgrade(), f.upgrade(), r.upgrade()) else { return };
        let Some(flow) = row.child().and_downcast::<gtk::FlowBox>() else { return };
        let on = [field.state_flags(), row.state_flags()].iter().any(|s| s.contains(gtk::StateFlags::FOCUS_WITHIN));
        let tags = if on { m.core.suggest_tags(field.text().into()) } else { vec![] };
        row.set_visible(!tags.is_empty());
        if *shown.borrow() == tags {
            return;
        }
        flow.remove_all();
        for tag in &tags {
            let l = gtk::Label::new(Some(tag));
            l.set_ellipsize(pango::EllipsizeMode::End);
            l.set_max_width_chars(24);
            let b = gtk::Button::new();
            b.set_child(Some(&l));
            b.add_css_class("tag-chip");
            // The keyboard stays in the field as one is clicked.
            b.set_focus_on_click(false);
            let (f, tag) = (field.downgrade(), tag.clone());
            b.connect_clicked(move |_| {
                let Some(f) = f.upgrade() else { return };
                f.set_text(&plaintext_ffi::pick_tag(f.text().into(), tag.clone()));
                f.grab_focus();
                f.set_position(-1);
            });
            flow.insert(&b, -1);
            // Tab goes to the chip itself.
            b.parent().iter().for_each(|c| c.set_focusable(false));
        }
        *shown.borrow_mut() = tags;
        // The field may be the last thing in the window.
        laid_out(&row, |row| {
            if let Some(v) = row.ancestor(gtk::Viewport::static_type()).and_downcast::<gtk::Viewport>().filter(|_| row.is_visible()) {
                v.scroll_to(row, None);
            }
        });
    });
    let g = fill.clone();
    field.connect_changed(move |_| g());
    // As the keyboard comes and goes. Gone, they stay a moment (it may be on its way to a chip, or a finger is down), and
    // while a button of the mouse is: what's under them would move away from the press, and the click be lost.
    let waiting = Rc::new(Cell::new(false));
    let focus = move |w: &gtk::Widget, before: gtk::StateFlags| {
        let has = |s: gtk::StateFlags| s.contains(gtk::StateFlags::FOCUS_WITHIN);
        let fill = fill.clone();
        if has(w.state_flags()) == has(before) {
            return;
        }
        if has(w.state_flags()) {
            glib::idle_add_local_once(move || fill());
            return;
        }
        if waiting.replace(true) {
            return;
        }
        let (waiting, w) = (waiting.clone(), w.downgrade());
        glib::timeout_add_local(std::time::Duration::from_millis(300), move || {
            let held = || w.upgrade()?.native()?.surface()?.device_position(&gdk::Display::default()?.default_seat()?.pointer()?);
            if held().is_some_and(|(_, _, m)| m.contains(gdk::ModifierType::BUTTON1_MASK)) {
                return glib::ControlFlow::Continue;
            }
            waiting.set(false);
            fill();
            glib::ControlFlow::Break
        });
    };
    let on = focus.clone();
    field.connect_state_flags_changed(move |w, before| on(w.upcast_ref(), before));
    row.connect_state_flags_changed(move |w, before| focus(w.upcast_ref(), before));
    row
}

/// The meter under a password field: a bar and "Good · 74 bits".
pub fn strength_meter() -> (gtk::Box, impl Fn(&str)) {
    let b = hbox(10);
    let bar = gtk::LevelBar::for_interval(0.0, 4.0);
    bar.set_mode(gtk::LevelBarMode::Discrete);
    bar.set_hexpand(true);
    bar.set_valign(gtk::Align::Center);
    bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_LOW));
    bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_HIGH));
    bar.remove_offset_value(Some(gtk::LEVEL_BAR_OFFSET_FULL));
    bar.add_offset_value("weak", 1.0);
    bar.add_offset_value("fair", 2.0);
    bar.add_offset_value("good", 4.0);
    let text = label("", &["muted", "caption"]);
    text.set_hexpand(false);
    b.append(&bar);
    b.append(&text);
    b.set_visible(false);
    let bb = b.clone();
    let update = move |pw: &str| {
        bb.set_visible(!pw.is_empty());
        if pw.is_empty() {
            return;
        }
        let s = plaintext_ffi::password_strength(pw.to_string());
        let name = [t("Weak"), t("Fair"), t("Good"), t("Strong")][s.level.min(3) as usize];
        bar.set_value(s.level as f64 + 1.0);
        text.set_text(&tf("{label} · {n} bits", &[("label", &name), ("n", &(s.bits as u32))]));
    };
    (b, update)
}

/// Clicking the row, or Enter on it, runs `f`. Through an action: a row's own `activate` signal is only the keyboard's.
fn on_activate(row: &gtk::ListBoxRow, f: impl Fn() + 'static) {
    let a = gtk::gio::SimpleAction::new("activate", None);
    a.connect_activate(move |_, _| f());
    let g = gtk::gio::SimpleActionGroup::new();
    g.add_action(&a);
    row.insert_action_group("row", Some(&g));
    row.set_action_name(Some("row.activate"));
    row.set_activatable(true);
}

/// Label above value. Clicking the row copies, so the value isn't selectable text; secrets show dots, with reveal and
/// large-type buttons.
/// `large`: a secret also gets the Large type button (not notes, which can be long and span lines).
pub fn field_row(model: &Rc<Model>, label_text: &str, value: &str, secret: bool, mono: bool, large: bool) -> gtk::ListBoxRow {
    value_row(model, label_text, value, secret, mono, large, false)
}

/// Notes: selectable text, so part of them can be copied; the button copies them all, as typed. Concealed notes never
/// are, even revealed: a selection skips the clipboard's auto-clear (`Model::copy`).
pub fn notes_row(model: &Rc<Model>, label_text: &str, value: &str, secret: bool) -> gtk::ListBoxRow {
    value_row(model, label_text, value, secret, false, false, true)
}

fn value_row(model: &Rc<Model>, label_text: &str, value: &str, secret: bool, mono: bool, large: bool, select: bool) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.add_css_class("field-row");
    let h = hbox(6);
    h.set_margin_start(12);
    h.set_margin_end(6);
    h.set_margin_top(6);
    h.set_margin_bottom(6);
    let v = vbox(2);
    v.set_hexpand(true);
    v.set_valign(gtk::Align::Center);
    let l = label(label_text, &["field-label"]);
    let val = label(if secret { "••••••••••••" } else { value }, &[]);
    if mono {
        val.add_css_class("monospace");
    }
    v.append(&l);
    // Notes show their Markdown; hidden ones are made when they're revealed.
    val.set_visible(secret || !select);
    v.append(&val);
    if select && !secret {
        v.append(&notes_view(value, true));
    }
    h.append(&v);
    if secret {
        let shown = Rc::new(Cell::new(false));
        let eye = icon_button("view-reveal-symbolic", &tf("Reveal {label}", &[("label", &label_text)]));
        let (v2, val2, value2, lt) = (v.clone(), val.clone(), value.to_string(), label_text.to_string());
        eye.connect_clicked(move |b| {
            let s = !shown.get();
            shown.set(s);
            if select {
                val2.set_visible(!s);
                if s {
                    v2.append(&notes_view(&value2, false));
                } else if let Some(n) = v2.last_child() {
                    v2.remove(&n);
                }
            } else {
                val2.set_text(if s { &value2 } else { "••••••••••••" });
            }
            b.set_icon_name(if s { "view-conceal-symbolic" } else { "view-reveal-symbolic" });
            let tip = if s { tf("Hide {label}", &[("label", &lt)]) } else { tf("Reveal {label}", &[("label", &lt)]) };
            b.set_tooltip_text(Some(&tip));
            b.update_property(&[gtk::accessible::Property::Label(&tip)]);
        });
        if select {
            eye.set_valign(gtk::Align::Start);
        }
        h.append(&eye);
    }
    if secret && large {
        let large = icon_button("pt-large-type-symbolic", &tf("Show {label} in large type", &[("label", &label_text)]));
        let value2 = value.to_string();
        large.connect_clicked(move |b| large_type(b, &value2));
        h.append(&large);
    }
    let copy = icon_button("edit-copy-symbolic", &tf("Copy {label}", &[("label", &label_text)]));
    let (m, value2, lt) = (model.clone(), value.to_string(), label_text.to_string());
    copy.connect_clicked(move |_| m.copy_value(&value2, &lt, secret));
    h.append(&copy);
    row.set_child(Some(&h));
    if select {
        // By the first line of a long note.
        copy.set_valign(gtk::Align::Start);
        row.set_activatable(false);
        return row;
    }
    let (m, value2, lt) = (model.clone(), value.to_string(), label_text.to_string());
    on_activate(&row, move || m.copy(&value2, &lt, secret));
    row
}

/// Notes with their Markdown shown, as the core reads it (`notes_blocks`, DESIGN "Notes"): a label a block, its pieces
/// escaped, since anyone who can write to the vault wrote them. A link's address is always in the text.
fn notes_view(notes: &str, selectable: bool) -> gtk::Box {
    use plaintext_ffi::NoteKind;
    let v = vbox(8);
    // The list being filled: its items are closer than two paragraphs.
    let mut list: Option<gtk::Box> = None;
    for b in plaintext_ffi::notes_blocks(notes.to_string()) {
        let markup: String = b
            .spans
            .iter()
            .map(|s| {
                let mut m = glib::markup_escape_text(&s.text).to_string();
                for (on, tag) in [(s.code, "tt"), (s.italic, "i"), (s.bold, "b")] {
                    if on {
                        m = format!("<{tag}>{m}</{tag}>");
                    }
                }
                match &s.link {
                    Some(u) => format!("<a href=\"{}\">{m}</a>", glib::markup_escape_text(u)),
                    None => m,
                }
            })
            .collect();
        let l = label("", &[]);
        l.set_markup(&markup);
        l.set_selectable(selectable);
        l.connect_activate_link(|l, u| {
            if !appimage_launch(u) {
                launch(l, u, |_| {});
            }
            glib::Propagation::Stop
        });
        match b.kind {
            NoteKind::Item => {
                let row = hbox(8);
                row.set_margin_start(20 * b.level.min(5) as i32);
                let m = label(&b.marker, &["muted"]);
                m.set_valign(gtk::Align::Start);
                l.set_hexpand(true);
                row.append(&m);
                row.append(&l);
                list.get_or_insert_with(|| {
                    let b = vbox(3);
                    v.append(&b);
                    b
                })
                .append(&row);
                continue;
            }
            NoteKind::Heading => {
                l.add_css_class(if b.level == 1 { "title-4" } else { "heading" });
                l.set_accessible_role(gtk::AccessibleRole::Heading);
            }
            NoteKind::Code => {
                l.add_css_class("monospace");
                l.add_css_class("code");
            }
            NoteKind::Text => {}
        }
        list = None;
        v.append(&l);
    }
    v
}

/// A Wi-Fi item's code for a phone's camera (DESIGN "Wi-Fi codes"): it holds the password, so it's drawn only on a
/// click, as a password shows, and goes with the item's page. None for any other item.
pub fn wifi_code(d: &plaintext_ffi::ItemData) -> Option<gtk::Box> {
    let v = vbox(12);
    match plaintext_ffi::wifi_code(d.clone())? {
        plaintext_ffi::WifiCode::Enterprise => v.append(&label(t("Networks that sign each person in (WPA Enterprise) can't be joined with a QR code."), &["muted"])),
        plaintext_ffi::WifiCode::Code { text } => {
            let b = button(t("Show QR code"), &[]);
            b.set_halign(gtk::Align::Start);
            let shown = vbox(8);
            shown.set_visible(false);
            let (s, text) = (shown.clone(), zeroize::Zeroizing::new(text));
            b.connect_clicked(move |b| {
                let hide = s.first_child().is_some();
                clear(&s);
                if !hide {
                    s.append(&qr(&text, 220, t("Wi-Fi QR code")));
                    s.append(&label(t("Scan it with a phone's camera to join the network. Anyone who can see it can join too."), &["muted"]));
                }
                s.set_visible(!hide);
                b.set_label(if hide { t("Show QR code") } else { t("Hide QR code") });
            });
            v.append(&b);
            v.append(&shown);
        }
    }
    Some(v)
}

/// A website: clicking the row copies it, the button opens it in the browser.
pub fn url_row(model: &Rc<Model>, label_text: &str, url: &str) -> gtk::ListBoxRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(label_text));
    row.set_subtitle(&glib::markup_escape_text(url));
    row.add_css_class("property");
    let copy = icon_button("edit-copy-symbolic", &tf("Copy {label}", &[("label", &label_text)]));
    let (m, u, lt) = (model.clone(), url.to_string(), label_text.to_string());
    copy.connect_clicked(move |_| m.copy_value(&u, &lt, false));
    row.add_suffix(&copy);
    let open = icon_button("adw-external-link-symbolic", t("Open in the browser"));
    let u = url.to_string();
    open.connect_clicked(move |b| open_url(b, &u));
    row.add_suffix(&open);
    let (m, u, lt) = (model.clone(), url.to_string(), label_text.to_string());
    on_activate(row.upcast_ref(), move || m.copy(&u, &lt, false));
    row.upcast()
}

/// A location: its text to copy, and a button that says which map gets it before it goes there.
pub fn location_row(model: &Rc<Model>, label_text: &str, value: &str) -> gtk::ListBoxRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(label_text));
    row.set_subtitle(&glib::markup_escape_text(value));
    row.add_css_class("property");
    if let Some((text, link)) = crate::location::map_link(value) {
        let open = button(text, &["flat"]);
        open.set_valign(gtk::Align::Center);
        open.connect_clicked(move |b| {
            if link.starts_with("geo:") {
                launch(b, &link, |_| {});
            } else {
                open_url(b, &link);
            }
        });
        row.add_suffix(&open);
    }
    let copy = icon_button("edit-copy-symbolic", &tf("Copy {label}", &[("label", &label_text)]));
    let (m, v, lt) = (model.clone(), value.to_string(), label_text.to_string());
    copy.connect_clicked(move |_| m.copy_value(&v, &lt, false));
    row.add_suffix(&copy);
    let (m, v, lt) = (model.clone(), value.to_string(), label_text.to_string());
    on_activate(row.upcast_ref(), move || m.copy(&v, &lt, false));
    row.upcast()
}

/// *Send feedback…* (UI.md "Feedback"): the mail app with the email filled in. Where nothing opens `mailto:`, the
/// address and details go on the clipboard instead (a plain copy: nothing in them is secret), and a toast says so.
pub fn send_feedback(w: &impl IsA<gtk::Widget>, model: &Rc<Model>) {
    let f = feedback_mail(model);
    let m = model.clone();
    let failed = move |text: &str| {
        crate::clip::copy(text, 0, false);
        m.toast(t("No mail app opened, so the address and details are copied: paste them into an email."));
    };
    // In an AppImage, xdg-open's exit status says whether anything took the link (it fails with none).
    if let Some(mut cmd) = appimage_open(&f.url) {
        glib::spawn_future_local(async move {
            let opened = gtk::gio::spawn_blocking(move || cmd.status().is_ok_and(|s| s.success())).await.unwrap_or(false);
            if !opened {
                failed(&f.text);
            }
        });
        return;
    }
    launch(w, &f.url, move |ok| {
        if !ok {
            failed(&f.text);
        }
    });
}

/// Whether this desktop minimizes windows. Tiling ones (Hyprland, Sway) ignore the request; they say so to GTK 4.20 and
/// later, and older GTK goes by the desktop's name.
pub fn minimizes(w: &impl IsA<gtk::Native>) -> bool {
    // An X11 desktop says nothing.
    let caps = w.surface().filter(|s| crate::autotype::wayland() && s.find_property("capabilities").is_some()).map(|s| s.property_value("capabilities"));
    let bits = caps.and_then(|v| glib::FlagsValue::from_value(&v).map(|(_, set)| set.iter().fold(0, |b, f| b | f.value())));
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    can_minimize(bits, &desktop)
}

fn can_minimize(bits: Option<u32>, desktop: &str) -> bool {
    /// GDK_TOPLEVEL_CAPABILITIES_MINIMIZE, and with the window menu, maximize and fullscreen, all a desktop tells of.
    const MINIMIZE: u32 = 1 << 6;
    const TOLD: u32 = 0b1111 << 3;
    match bits {
        Some(b) if b & TOLD != 0 => b & MINIMIZE != 0,
        _ => !desktop.split(':').any(|d| ["hyprland", "sway", "niri", "river", "i3"].contains(&d.to_lowercase().as_str())),
    }
}

/// The feedback email with this computer's details.
pub fn feedback_mail(model: &Model) -> plaintext_ffi::FeedbackMail {
    // Inside a Flatpak, /etc is the runtime's: the host's own file is under /run/host.
    let os = ["/run/host/os-release", "/etc/os-release"]
        .iter()
        .find_map(|p| std::fs::read_to_string(p).ok())
        .and_then(|r| r.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_string()))
        .unwrap_or_else(|| "Linux".into());
    // The hardware's model as the firmware names it, which any user may read.
    let device = std::fs::read_to_string("/sys/devices/virtual/dmi/id/product_name").map(|s| s.trim().to_string()).unwrap_or_default();
    let language = glib::language_names().first().map(|l| l.split(['.', '@']).next().unwrap_or("").replace('_', "-")).filter(|l| l != "C" && l != "POSIX").unwrap_or_default();
    let servers = model.known().into_iter().map(|k| k.server).collect();
    plaintext_ffi::feedback("Linux".into(), env!("CARGO_PKG_VERSION").into(), String::new(), os, device, language, servers)
}

/// The small *Send feedback* link at the foot of the first-run and unlock screens, where people get stuck.
pub fn feedback_link(model: &Rc<Model>) -> gtk::Button {
    let b = button(t("Send feedback"), &["flat", "dim-label", "caption"]);
    b.set_halign(gtk::Align::Center);
    let m = model.clone();
    b.connect_clicked(move |b| send_feedback(b, &m));
    b
}

/// Only http(s): an item's "website" is never run as anything else.
pub fn open_url(w: &impl IsA<gtk::Widget>, url: &str) {
    let u = if url.contains("://") { url.to_string() } else { format!("https://{url}") };
    if !(u.starts_with("https://") || u.starts_with("http://")) {
        return;
    }
    if appimage_launch(&u) {
        return;
    }
    launch(w, &u, |_| {});
}

/// Opens `uri` (a link, or a file's) in the app the desktop picks for it. After Settings → Language, which set LANGUAGE
/// for this whole process (l10n::init), first with a launch context that gives that app the desktop's own LANGUAGE:
/// where GTK's launchers can't go through the desktop's portal, the app they start would take Plaintext's language on.
/// Failing that (a file with no app for its type, whose portal offers a choice), or in Flatpak and the snap, where a
/// portal always starts it, through GTK's.
pub fn launch(w: &impl IsA<gtk::Widget>, uri: &str, done: impl FnOnce(bool) + 'static) {
    let win = w.root().and_downcast::<gtk::Window>();
    let sandboxed = std::env::var_os("FLATPAK_ID").is_some() || crate::store::in_snap();
    let Some(lang) = crate::l10n::desktop_language().filter(|_| !sandboxed) else { return gtk_launch(win, uri, done) };
    let ctx = w.display().app_launch_context();
    match lang {
        Some(v) => ctx.setenv("LANGUAGE", v),
        None => ctx.unsetenv("LANGUAGE"),
    }
    let u = uri.to_string();
    gtk::gio::AppInfo::launch_default_for_uri_async(uri, Some(&ctx), gtk::gio::Cancellable::NONE, move |r| match r {
        Ok(()) => done(true),
        Err(_) => gtk_launch(win, &u, done),
    });
}

fn gtk_launch(win: Option<gtk::Window>, uri: &str, done: impl FnOnce(bool) + 'static) {
    if uri.starts_with("file:") {
        gtk::FileLauncher::new(Some(&gtk::gio::File::for_uri(uri))).launch(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| done(r.is_ok()));
    } else {
        gtk::UriLauncher::new(uri).launch(win.as_ref(), gtk::gio::Cancellable::NONE, move |r| done(r.is_ok()));
    }
}

/// What the AppImage's AppRun hook sets (linux/packaging/build.sh) or its runtime does, pointing GTK at the bundle.
const APPIMAGE_ENV: [&str; 10] =
    ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GTK_DATA_PREFIX", "GTK_EXE_PREFIX", "GTK_PATH", "GDK_PIXBUF_MODULE_FILE", "GSETTINGS_SCHEMA_DIR", "GI_TYPELIB_PATH"];

/// In an AppImage, GTK's launchers would hand the app that opens a link or a file this process's environment, which
/// points GTK at the bundle's modules, schemas and data: gone once Plaintext quits, and not that app's own (where there's
/// no OpenURI portal to start it instead). So there this has the system's xdg-open open it without them, and says it
/// did; elsewhere, or without xdg-open, it leaves it to GTK. Not GIO's own launcher: the bundle's GLib looks for its
/// gio-launch-desktop helper where Ubuntu keeps it.
pub fn appimage_launch(uri: &str) -> bool {
    let Some(mut cmd) = appimage_open(uri) else { return false };
    match cmd.spawn() {
        Ok(mut child) => {
            // xdg-open hands over and quits; wait for it so it doesn't linger as a zombie.
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    }
}

/// The system's xdg-open for `uri` without the AppImage's environment, or None outside an AppImage.
fn appimage_open(uri: &str) -> Option<std::process::Command> {
    let appdir = std::env::var("APPDIR").ok().filter(|_| std::env::var_os("APPIMAGE").is_some())?;
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(uri);
    for var in APPIMAGE_ENV {
        cmd.env_remove(var);
    }
    match data_dirs_outside(&std::env::var("XDG_DATA_DIRS").unwrap_or_default(), &appdir) {
        Some(dirs) => cmd.env("XDG_DATA_DIRS", dirs),
        None => cmd.env_remove("XDG_DATA_DIRS"),
    };
    // The desktop's language, not one chosen in Settings → Language (see `launch`).
    match crate::l10n::desktop_language() {
        Some(Some(v)) => cmd.env("LANGUAGE", v),
        Some(None) => cmd.env_remove("LANGUAGE"),
        None => &mut cmd,
    };
    Some(cmd)
}

/// XDG_DATA_DIRS as it was before the hook put the bundle's folders and /usr/share in front, or None for unset.
fn data_dirs_outside(dirs: &str, appdir: &str) -> Option<String> {
    let before = match dirs.strip_prefix(&format!("{appdir}/usr/share:/usr/share:")) {
        Some(rest) => rest.to_string(),
        None => dirs.split(':').filter(|d| !d.is_empty() && !std::path::Path::new(d).starts_with(appdir)).collect::<Vec<_>>().join(":"),
    };
    (!before.is_empty()).then_some(before)
}

/// The current code, big, with a countdown ring holding the seconds left (a fixed size, so nothing reflows as they
/// tick); the next code shows beside it in the last five seconds. Clicking the row or Copy copies the code.
pub fn totp_row(model: &Rc<Model>, spec: &str, label_text: &str) -> gtk::ListBoxRow {
    if plaintext_ffi::totp_code(spec.to_string()).is_none() {
        return field_row(model, label_text, t("That one-time code setup isn't valid."), false, false, false);
    }
    let row = gtk::ListBoxRow::new();
    row.add_css_class("field-row");
    let h = hbox(10);
    h.set_margin_start(12);
    h.set_margin_end(6);
    h.set_margin_top(6);
    h.set_margin_bottom(6);
    let v = vbox(0);
    v.set_hexpand(true);
    v.set_valign(gtk::Align::Center);
    v.append(&label(label_text, &["field-label"]));
    let line = hbox(12);
    let code = gtk::Label::new(None);
    code.add_css_class("otp-code");
    let next = gtk::Label::new(None);
    next.add_css_class("otp-next");
    next.set_valign(gtk::Align::Baseline);
    code.set_valign(gtk::Align::Baseline);
    line.append(&code);
    line.append(&next);
    v.append(&line);
    h.append(&v);
    // The ring: what's left of the period, drawn in the label color its CSS gives (accent, warning at the end).
    let left = Rc::new(Cell::new(1.0f64));
    let shown = Rc::new(Cell::new(0u64));
    let ring = gtk::DrawingArea::new();
    ring.set_content_width(30);
    ring.set_content_height(30);
    ring.add_css_class("otp-ring");
    let (l2, s2) = (left.clone(), shown.clone());
    ring.set_draw_func(move |w, cr, width, height| {
        let (cx, cy, r) = (width as f64 / 2.0, height as f64 / 2.0, width.min(height) as f64 / 2.0 - 2.0);
        let c = w.color();
        cr.set_line_width(2.5);
        cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 0.18);
        cr.arc(cx, cy, r, 0.0, std::f64::consts::TAU);
        cr.stroke().ok();
        cr.set_source_rgba(c.red() as f64, c.green() as f64, c.blue() as f64, 1.0);
        cr.set_line_cap(cairo::LineCap::Round);
        let start = -std::f64::consts::FRAC_PI_2;
        cr.arc(cx, cy, r, start, start + std::f64::consts::TAU * l2.get());
        cr.stroke().ok();
        // The seconds, centred on the digits' own ink (a label's box has the font's ascent and descent, which sit
        // them off the ring's middle).
        let l = w.create_pango_layout(Some(&s2.get().to_string()));
        let mut fd = w.pango_context().font_description().unwrap_or_default();
        fd.set_weight(pango::Weight::Semibold);
        fd.set_absolute_size(11.0 * pango::SCALE as f64);
        l.set_font_description(Some(&fd));
        let (ink, _) = l.pixel_extents();
        cr.move_to(cx - ink.x() as f64 - ink.width() as f64 / 2.0, cy - ink.y() as f64 - ink.height() as f64 / 2.0);
        pangocairo::functions::show_layout(cr, &l);
    });
    let o = ring.clone();
    o.set_valign(gtk::Align::Center);
    h.append(&o);
    let copy = icon_button("edit-copy-symbolic", t("Copy one-time code"));
    h.append(&copy);
    row.set_child(Some(&h));
    let grouped = |s: &str| if s.len() == 6 { format!("{} {}", &s[..3], &s[3..]) } else { s.to_string() };
    let spec = spec.to_string();
    let update = {
        let spec = spec.clone();
        move || {
            if let Some(c) = plaintext_ffi::totp_code(spec.clone()) {
                code.set_text(&grouped(&c.code));
                next.set_text(&tf("Next: {code}", &[("code", &grouped(&c.next))]));
                next.set_visible(c.remaining <= 5);
                shown.set(c.remaining);
                if c.remaining <= 5 { ring.add_css_class("low") } else { ring.remove_css_class("low") }
                left.set(c.remaining as f64 / c.period.max(1) as f64);
                ring.queue_draw();
                o.update_property(&[gtk::accessible::Property::Label(&tf("{n} seconds left", &[("n", &c.remaining)]))]);
            }
        }
    };
    update();
    let weak = row.downgrade();
    glib::timeout_add_seconds_local(1, move || {
        if weak.upgrade().is_none() {
            return glib::ControlFlow::Break;
        }
        update();
        glib::ControlFlow::Continue
    });
    let copy_code = |put: fn(&Model, &str, &str, bool)| {
        let (m, spec) = (model.clone(), spec.clone());
        move || {
            if let Some(c) = plaintext_ffi::totp_code(spec.clone()) {
                put(&m, &c.code, t("One-time code"), true);
            }
        }
    };
    let button = copy_code(Model::copy_value);
    copy.connect_clicked(move |_| button());
    on_activate(&row, copy_code(Model::copy));
    row
}

/// One character per box; digits and symbols tinted differently.
pub fn large_type(parent: &impl IsA<gtk::Widget>, text: &str) {
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_max_children_per_line(12);
    flow.set_row_spacing(4);
    flow.set_column_spacing(4);
    for (i, ch) in text.chars().enumerate() {
        let cell = vbox(0);
        let c = gtk::Label::new(Some(&ch.to_string()));
        c.add_css_class("large-char");
        if i % 2 == 1 {
            c.add_css_class("odd");
        }
        if ch.is_ascii_digit() {
            c.add_css_class("digit");
        } else if !ch.is_alphabetic() {
            c.add_css_class("symbol");
        }
        cell.append(&c);
        let n = label(&(i + 1).to_string(), &["muted", "caption"]);
        n.set_xalign(0.5);
        cell.append(&n);
        flow.insert(&cell, -1);
    }
    let d = adw::Dialog::new();
    d.set_title(t("Large type"));
    d.set_content_width(560);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    let body = vbox(0);
    body.set_margin_start(16);
    body.set_margin_end(16);
    body.set_margin_bottom(16);
    body.append(&flow);
    tv.set_content(Some(&body));
    d.set_child(Some(&tv));
    d.present(Some(parent));
}

/// Ask before something that can't be undone; `on_yes` runs on the destructive answer.
pub fn confirm(parent: &impl IsA<gtk::Widget>, heading: &str, body: &str, yes: &str, on_yes: impl Fn() + 'static) -> adw::AlertDialog {
    let d = adw::AlertDialog::new(Some(heading), Some(body));
    d.add_response("cancel", t("Cancel"));
    d.add_response("yes", yes);
    d.set_response_appearance("yes", adw::ResponseAppearance::Destructive);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    d.connect_response(None, move |_, r| {
        if r == "yes" {
            on_yes();
        }
    });
    d.present(Some(parent));
    d
}

/// A button opening a list of choices; each closes it and runs. Insensitive with none.
pub fn menu_button(text: &str, choices: Vec<(String, Box<dyn Fn()>)>) -> gtk::MenuButton {
    let mb = gtk::MenuButton::new();
    mb.set_label(text);
    mb.set_halign(gtk::Align::Start);
    let pop = gtk::Popover::new();
    let col = vbox(0);
    mb.set_sensitive(!choices.is_empty());
    for (name, f) in choices {
        let b = button(&name, &["flat"]);
        b.set_halign(gtk::Align::Fill);
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        let p = pop.downgrade();
        b.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            f();
        });
        col.append(&b);
    }
    pop.set_child(Some(&col));
    mb.set_popover(Some(&pop));
    mb
}

/// A QR code to scan from the screen, black on white whatever the theme.
pub fn qr(text: &str, size: i32, name: &str) -> gtk::DrawingArea {
    let d = gtk::DrawingArea::new();
    d.set_content_width(size);
    d.set_content_height(size);
    d.set_halign(gtk::Align::Start);
    d.set_accessible_role(gtk::AccessibleRole::Img);
    d.update_property(&[gtk::accessible::Property::Label(name)]);
    let text = text.to_string();
    d.set_draw_func(move |_, cr, w, _| crate::kit::draw_qr(cr, &text, 0.0, 0.0, w as f64));
    d
}

/// A dialog with a header bar (its close button) over a scrolled body.
pub fn dialog(title: &str, width: i32, body: &gtk::Box) -> adw::Dialog {
    dialog_with_header(title, width, body).0
}

pub fn dialog_with_header(title: &str, width: i32, body: &gtk::Box) -> (adw::Dialog, adw::HeaderBar) {
    let d = adw::Dialog::new();
    d.set_title(title);
    d.set_content_width(width);
    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    tv.add_top_bar(&header);
    tv.set_content(Some(&page_body(body, width)));
    d.set_child(Some(&tv));
    (d, header)
}

/// Remove every child of `b`.
pub fn clear(b: &gtk::Box) {
    while let Some(c) = b.first_child() {
        b.remove(&c);
    }
}

/// Before drawing `b` again: clears it, and says whether the keyboard focus was in there (for `refocus`).
pub fn begin_refill(b: &gtk::Box) -> bool {
    let had = b.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(b));
    clear(b);
    had
}

/// After drawing `b` again: the focus, if it was in there, goes to the first thing it can reach in the new content
/// (or the window's first), so Tab keeps working after a redraw took the focused widget away.
pub fn refocus(b: &gtk::Box, had: bool) {
    if had
        && !b.child_focus(gtk::DirectionType::TabForward)
        && let Some(r) = b.root()
    {
        r.set_focus(None::<&gtk::Widget>);
        r.child_focus(gtk::DirectionType::TabForward);
    }
}

#[cfg(test)]
mod tests {
    use gtk::gio;

    /// Every icon the app names is in the Adwaita theme, built into GTK or libadwaita, or one of `ICONS`: any other shows
    /// as a broken image. Needs the adwaita-icon-theme package, which GTK brings. The snap isn't covered: it finds the
    /// older Adwaita of the gtk-common-themes snap first, which lacks newer icons (of ours, only `auth-face-symbolic`,
    /// for the face unlock snaps don't have).
    #[test]
    fn every_icon_exists() {
        fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for p in std::fs::read_dir(dir).unwrap_or_else(|e| panic!("{}: {e}", dir.display())).map(|e| e.unwrap().path()) {
                if p.is_dir() { files(&p, out) } else { out.push(p) }
            }
        }
        fn built_in(dir: &str, out: &mut Vec<String>) {
            for c in gio::resources_enumerate_children(dir, gio::ResourceLookupFlags::NONE).unwrap_or_default() {
                if c.ends_with('/') { built_in(&format!("{dir}{c}"), out) } else { out.push(c.into()) }
            }
        }
        // Called so that the linker keeps libadwaita, with its icons, in a test program that calls nothing else of it.
        assert!(<adw::Bin as gtk::glib::types::StaticType>::static_type().is_valid());
        let (mut theme, mut src, mut have) = (vec![], vec![], vec![]);
        files("/usr/share/icons/Adwaita".as_ref(), &mut theme);
        files(concat!(env!("CARGO_MANIFEST_DIR"), "/src").as_ref(), &mut src);
        built_in("/org/gtk/libgtk/icons/", &mut have);
        built_in("/org/gnome/Adwaita/icons/", &mut have);
        have.extend(theme.iter().filter_map(|p| Some(p.file_name()?.to_str()?.to_owned())));
        have.extend(super::ICONS.map(|(name, _)| format!("{name}.svg")));
        let code: String = src.iter().filter(|p| p.extension().is_some_and(|e| e == "rs")).map(|p| std::fs::read_to_string(p).unwrap()).collect();
        // Every string literal that is an icon's name, split at the quotes.
        let mut used: Vec<_> = code.split('"').filter(|w| w.len() > 9 && w.ends_with("-symbolic") && w.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')).collect();
        used.sort_unstable();
        used.dedup();
        assert!(used.len() > 50, "the names aren't found in the source any more: {used:?}");
        used.retain(|n| !have.contains(&format!("{n}.svg")));
        assert!(used.is_empty(), "no such icon in Adwaita or ICONS: {used:?}");
    }

    #[test]
    fn data_dirs_lose_only_the_bundle() {
        let appdir = "/tmp/.mount_PlainXy";
        // what the hook makes of an unset XDG_DATA_DIRS, and of a set one
        assert_eq!(super::data_dirs_outside("/tmp/.mount_PlainXy/usr/share:/usr/share:", appdir), None);
        assert_eq!(super::data_dirs_outside("/tmp/.mount_PlainXy/usr/share:/usr/share:/usr/local/share:/usr/share", appdir).as_deref(), Some("/usr/local/share:/usr/share"));
        // something else changed it since: only the bundle's folders go, and another AppImage's mount with a longer name stays
        assert_eq!(super::data_dirs_outside("/opt/x/share:/tmp/.mount_PlainXy/usr/share:/tmp/.mount_PlainXyz/usr/share", appdir).as_deref(), Some("/opt/x/share:/tmp/.mount_PlainXyz/usr/share"));
        assert_eq!(super::data_dirs_outside("/tmp/.mount_PlainXy/usr/share", appdir), None);
    }

    #[test]
    fn the_palette_reaches_libadwaita_old_and_new() {
        let old = super::palette_css(true, false);
        assert!(old.contains("@define-color sidebar_bg_color #191917;") && old.contains("@define-color pt_muted #9a9991;"));
        assert!(!old.contains("--"), "GTK before 4.16 warns about CSS variables");
        let new = super::palette_css(true, true);
        assert!(new.contains("--sidebar-bg-color: #191917;") && new.contains("--secondary-sidebar-bg-color: #111110;") && new.contains("--accent-bg-color: #4cc38a;"));
        assert!(!new.contains("--pt-"));
        assert!(super::palette_css(false, true).contains("--window-bg-color: #fbfbf8;"));
    }

    #[test]
    fn a_tiling_desktop_doesnt_minimize() {
        // What Hyprland (fullscreen, maximize), Sway (fullscreen) and GNOME tell GTK, whatever their name says.
        assert!(!super::can_minimize(Some(1 | 1 << 5 | 1 << 4), ""));
        assert!(!super::can_minimize(Some(1 | 1 << 5), ""));
        assert!(super::can_minimize(Some(0b1111 << 3 | 1), "sway"));
        // Nothing told, or an older GTK: by name.
        assert!(super::can_minimize(Some(1), "GNOME"));
        assert!(super::can_minimize(None, "ubuntu:GNOME"));
        assert!(!super::can_minimize(None, "Hyprland"));
    }
}
