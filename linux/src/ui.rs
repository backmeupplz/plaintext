//! Shared widgets: the palette, the wordmark, the monogram, field rows, the strength meter.

use crate::model::Model;
use adw::prelude::*;
use gtk::{gdk, glib, pango};
use std::cell::Cell;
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
.otp-code { font-family: monospace; font-size: 1.4em; }
.large-char { font-family: monospace; font-size: 30px; font-weight: 600; border-radius: 6px; padding: 4px 8px; background: @card_bg_color; }
.large-char.odd { background: @pt_code; }
.large-char.digit { color: @accent_color; }
.large-char.symbol { color: @warning_color; }
.error { color: @destructive_color; }
.warning-note { color: @warning_color; }
.tag { background: @card_bg_color; border-radius: 6px; padding: 4px 8px; color: @pt_muted; }
.choice { padding: 6px; }
.navigation-sidebar > row.sidebar-gap { min-height: 12px; padding: 0; background: none; }
.skeleton-block { background: @pt_line; border-radius: 6px; }
.skeleton-code { border: 1px solid @pt_line; border-radius: 12px; }
progressbar.thin > trough, progressbar.thin > trough > progress { min-height: 4px; border-radius: 2px; }
";

/// Icons Adwaita doesn't have, as unthemed symbolic icons (GTK recolors them with the text).
const ICONS: [(&str, &str); 4] = [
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
    // The browser: a window with its address bar.
    (
        "pt-browser-symbolic",
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="16px" height="16px" viewBox="0 0 16 16"><path d="M2.5 2h11A1.5 1.5 0 0 1 15 3.5v9a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 1 12.5v-9A1.5 1.5 0 0 1 2.5 2zM3 6v6h10V6zm0-3v2h2V3zm3 0v2h2V3z"/></svg>"##,
    ),
];

fn install_icons(display: &gdk::Display) {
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
    l.set_markup(&format!("<span size='{}pt'>plain<span foreground='{}'>text</span></span>", size_pt, accent_hex()));
    l.add_css_class("wordmark");
    l.set_accessible_role(gtk::AccessibleRole::Img);
    l.update_property(&[gtk::accessible::Property::Label("Plaintext")]);
    l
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

/// A button waiting on what it started: greyed out, its label and size as they were (UI.md: no spinners).
pub fn set_busy(b: &gtk::Button, busy: bool, text: &str) {
    b.set_label(text);
    b.set_sensitive(!busy);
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
            row.update_property(&[gtk::accessible::Property::Label("Loading")]);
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

pub fn hbox(spacing: i32) -> gtk::Box {
    gtk::Box::new(gtk::Orientation::Horizontal, spacing)
}

pub fn boxed_list() -> gtk::ListBox {
    let l = gtk::ListBox::new();
    l.add_css_class("boxed-list");
    l.set_selection_mode(gtk::SelectionMode::None);
    l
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
        let name = ["Weak", "Fair", "Good", "Strong"][s.level.min(3) as usize];
        bar.set_value(s.level as f64 + 1.0);
        text.set_text(&format!("{name} · {} bits", s.bits as u32));
    };
    (b, update)
}

/// Field kinds whose values are secrets: dots until revealed, copied as sensitive.
pub fn concealed(kind: &str) -> bool {
    kind == "concealed" || kind == "ssh_key"
}

/// Label above value. Activating copies; secrets show dots, with reveal and large-type buttons, never selectable text.
/// `large`: a secret also gets the Large type button (not notes, which can be long and span lines).
pub fn field_row(model: &Rc<Model>, label_text: &str, value: &str, secret: bool, mono: bool, large: bool) -> gtk::ListBoxRow {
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
    // Plain text only: links in notes and fields are never live.
    val.set_selectable(!secret);
    v.append(&l);
    v.append(&val);
    h.append(&v);
    if secret {
        let shown = Rc::new(Cell::new(false));
        let eye = icon_button("view-reveal-symbolic", &format!("Reveal {label_text}"));
        let (val2, value2, lt) = (val.clone(), value.to_string(), label_text.to_string());
        eye.connect_clicked(move |b| {
            let s = !shown.get();
            shown.set(s);
            val2.set_text(if s { &value2 } else { "••••••••••••" });
            b.set_icon_name(if s { "view-conceal-symbolic" } else { "view-reveal-symbolic" });
            let tip = format!("{} {lt}", if s { "Hide" } else { "Reveal" });
            b.set_tooltip_text(Some(&tip));
            b.update_property(&[gtk::accessible::Property::Label(&tip)]);
        });
        h.append(&eye);
    }
    if secret && large {
        let large = icon_button("pt-large-type-symbolic", &format!("Show {label_text} in large type"));
        let value2 = value.to_string();
        large.connect_clicked(move |b| large_type(b, &value2));
        h.append(&large);
    }
    let copy = icon_button("edit-copy-symbolic", &format!("Copy {label_text}"));
    let (m, value2, lt) = (model.clone(), value.to_string(), label_text.to_string());
    copy.connect_clicked(move |_| m.copy(&value2, &lt, secret));
    h.append(&copy);
    row.set_child(Some(&h));
    row.set_activatable(true);
    let (m, value2, lt) = (model.clone(), value.to_string(), label_text.to_string());
    row.connect_activate(move |_| m.copy(&value2, &lt, secret));
    row
}

/// A website: opens in the browser, with a copy button.
pub fn url_row(model: &Rc<Model>, label_text: &str, url: &str) -> gtk::ListBoxRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(label_text));
    row.set_subtitle(&glib::markup_escape_text(url));
    row.add_css_class("property");
    let copy = icon_button("edit-copy-symbolic", &format!("Copy {label_text}"));
    let (m, u, lt) = (model.clone(), url.to_string(), label_text.to_string());
    copy.connect_clicked(move |_| m.copy(&u, &lt, false));
    row.add_suffix(&copy);
    let open = icon_button("adw-external-link-symbolic", "Open in the browser");
    let u = url.to_string();
    open.connect_clicked(move |b| open_url(b, &u));
    row.add_suffix(&open);
    row.set_activatable_widget(Some(&open));
    row.upcast()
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
    let win = w.root().and_downcast::<gtk::Window>();
    gtk::UriLauncher::new(&u).launch(win.as_ref(), gtk::gio::Cancellable::NONE, |_| {});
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
    let Some(appdir) = std::env::var("APPDIR").ok().filter(|_| std::env::var_os("APPIMAGE").is_some()) else {
        return false;
    };
    let mut cmd = std::process::Command::new("xdg-open");
    cmd.arg(uri);
    for var in APPIMAGE_ENV {
        cmd.env_remove(var);
    }
    match data_dirs_outside(&std::env::var("XDG_DATA_DIRS").unwrap_or_default(), &appdir) {
        Some(dirs) => cmd.env("XDG_DATA_DIRS", dirs),
        None => cmd.env_remove("XDG_DATA_DIRS"),
    };
    match cmd.spawn() {
        Ok(mut child) => {
            // xdg-open hands over and quits; wait for it so it doesn't linger as a zombie.
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    }
}

/// XDG_DATA_DIRS as it was before the hook put the bundle's folders and /usr/share in front, or None for unset.
fn data_dirs_outside(dirs: &str, appdir: &str) -> Option<String> {
    let before = match dirs.strip_prefix(&format!("{appdir}/usr/share:/usr/share:")) {
        Some(rest) => rest.to_string(),
        None => dirs.split(':').filter(|d| !d.is_empty() && !std::path::Path::new(d).starts_with(appdir)).collect::<Vec<_>>().join(":"),
    };
    (!before.is_empty()).then_some(before)
}

/// The current code with the seconds left; the next code shows in the last five seconds.
pub fn totp_row(model: &Rc<Model>, spec: &str, label_text: &str) -> gtk::ListBoxRow {
    if plaintext_ffi::totp_code(spec.to_string()).is_none() {
        return field_row(model, label_text, "That one-time code setup isn't valid.", false, false, false);
    }
    let row = gtk::ListBoxRow::new();
    row.add_css_class("field-row");
    let h = hbox(8);
    h.set_margin_start(12);
    h.set_margin_end(6);
    h.set_margin_top(6);
    h.set_margin_bottom(6);
    let v = vbox(2);
    v.set_hexpand(true);
    let code = label("", &["otp-code"]);
    let next = label("", &["muted", "caption", "monospace"]);
    v.append(&label(label_text, &["field-label"]));
    v.append(&code);
    v.append(&next);
    h.append(&v);
    let secs = label("", &["muted", "numeric"]);
    secs.set_valign(gtk::Align::Center);
    h.append(&secs);
    let copy = icon_button("edit-copy-symbolic", "Copy one-time code");
    h.append(&copy);
    row.set_child(Some(&h));
    let grouped = |s: &str| if s.len() == 6 { format!("{} {}", &s[..3], &s[3..]) } else { s.to_string() };
    let spec = spec.to_string();
    let update = {
        let spec = spec.clone();
        move || {
            if let Some(c) = plaintext_ffi::totp_code(spec.clone()) {
                code.set_text(&grouped(&c.code));
                next.set_text(&format!("Next: {}", grouped(&c.next)));
                next.set_visible(c.remaining <= 5);
                secs.set_text(&format!("{}s", c.remaining));
                if c.remaining <= 5 { secs.add_css_class("warning-note") } else { secs.remove_css_class("warning-note") }
                secs.update_property(&[gtk::accessible::Property::Label(&format!("{} seconds left", c.remaining))]);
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
    let copy_code = {
        let (m, spec) = (model.clone(), spec.clone());
        move || {
            if let Some(c) = plaintext_ffi::totp_code(spec.clone()) {
                m.copy(&c.code, "One-time code", true);
            }
        }
    };
    let cc = copy_code.clone();
    copy.connect_clicked(move |_| cc());
    row.set_activatable(true);
    row.connect_activate(move |_| copy_code());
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
    d.set_title("Large type");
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
    d.add_response("cancel", "Cancel");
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
}
