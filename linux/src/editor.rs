//! Adding and editing items (a dialog with Save always in reach), the kind picker, and the password generator.

use crate::l10n::{self, t, tf};
use crate::model::{ItemRef, Model, error_text};
use crate::store::{GenKind, GenOptions};
use crate::ui::{self, boxed_list, hbox, label, vbox};
use adw::prelude::*;
use gtk::{glib, pango};
use plaintext_ffi::{FieldData, ItemData, ItemSummary, Recipe, SectionData};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Whose password: an account's starts on memorable words (it gets typed) and can't be a PIN; an item's starts on
/// random characters.
#[derive(Clone, Copy, PartialEq)]
pub enum GenScope {
    Account,
    Item,
}

const SEPARATORS: [(&str, &str); 5] = [("-", /* i18n */ "Hyphens"), (".", /* i18n */ "Periods"), ("_", /* i18n */ "Underscores"), (" ", /* i18n */ "Spaces"), (",", /* i18n */ "Commas")];

fn recipe(o: &GenOptions) -> Recipe {
    match o.kind {
        GenKind::Random => Recipe::Random { length: o.length.clamp(8, 64), digits: o.digits, symbols: o.symbols },
        GenKind::Words => Recipe::Memorable { words: o.words.clamp(3, 10), separator: o.separator.clone(), capitalize: o.capitalize, number: o.number },
        GenKind::Pin => Recipe::Pin { length: o.pin_length.clamp(4, 12) },
    }
}

fn options(model: &Model, scope: GenScope) -> GenOptions {
    let s = model.settings.borrow();
    let mut o = if scope == GenScope::Account { s.gen_account.clone() } else { s.gen_item.clone() };
    if scope == GenScope::Account && o.kind == GenKind::Pin {
        o.kind = GenKind::Words;
    }
    o
}

/// A new password from the last settings for `scope`. A new item never starts with a PIN, even when the last one
/// generated was, so a PIN picked for a card doesn't become every new login's password.
pub fn generate_for(model: &Model, scope: GenScope, prefill: bool) -> String {
    let mut o = options(model, scope);
    if prefill && o.kind == GenKind::Pin {
        o.kind = GenKind::Random;
    }
    plaintext_ffi::generate_password(recipe(&o))
}

/// A generated value was used: it goes into the history (DESIGN "Generated values").
fn used(model: &Model, scope: GenScope, value: &str, site: &str) {
    // Never an account's own password, which opens the history.
    if scope == GenScope::Item {
        model.core.record_generated(value.into(), false, site.into());
    }
}

/// The generator: a live preview with its strength, another one, copy, the options and Use. `site`: the website it's
/// for, for the history.
pub fn generator(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, scope: GenScope, site: &str, on_use: impl Fn(String) + 'static) {
    let opts = Rc::new(RefCell::new(options(model, scope)));
    let password = Rc::new(RefCell::new(plaintext_ffi::generate_password(recipe(&opts.borrow()))));
    let d = adw::Dialog::new();
    d.set_title(t("Generate a password"));
    d.set_content_width(440);
    let body = vbox(14);
    let preview = label(&password.borrow(), &["code", "monospace", "title-4"]);
    preview.set_selectable(false);
    body.append(&preview);
    let (meter, update_meter) = ui::strength_meter();
    update_meter(&password.borrow());
    body.append(&meter);
    let row = hbox(10);
    row.set_homogeneous(true);
    let another = ui::pill(t("Another one"), false);
    let copy = ui::pill(t("Copy"), false);
    row.append(&another);
    row.append(&copy);
    body.append(&row);

    let kinds: Vec<(GenKind, &str)> = match scope {
        GenScope::Account => vec![(GenKind::Random, t("Characters")), (GenKind::Words, t("Words"))],
        GenScope::Item => vec![(GenKind::Random, t("Characters")), (GenKind::Words, t("Words")), (GenKind::Pin, t("PIN"))],
    };
    let seg = hbox(0);
    seg.add_css_class("linked");
    seg.set_homogeneous(true);
    let mut first: Option<gtk::ToggleButton> = None;
    let mut toggles = vec![];
    for (k, name) in &kinds {
        let t = gtk::ToggleButton::with_label(name);
        t.set_group(first.as_ref());
        t.set_active(opts.borrow().kind == *k);
        first.get_or_insert(t.clone());
        seg.append(&t);
        toggles.push((t, *k));
    }
    body.append(&seg);

    let random = boxed_list();
    let length = adw::SpinRow::with_range(8.0, 64.0, 1.0);
    length.set_title(t("Length"));
    let digits = adw::SwitchRow::new();
    digits.set_title(t("Digits"));
    let symbols = adw::SwitchRow::new();
    symbols.set_title(t("Symbols"));
    random.append(&length);
    random.append(&digits);
    random.append(&symbols);
    let words_list = boxed_list();
    let words = adw::SpinRow::with_range(3.0, 10.0, 1.0);
    words.set_title(t("Words"));
    let sep = ui::combo_row();
    sep.set_title(t("Separator"));
    sep.set_model(Some(&gtk::StringList::new(&SEPARATORS.map(|s| t(s.1)))));
    let capitalize = adw::SwitchRow::new();
    capitalize.set_title(t("Capitalize"));
    let number = adw::SwitchRow::new();
    number.set_title(t("Add a number"));
    words_list.append(&words);
    words_list.append(&sep);
    words_list.append(&capitalize);
    words_list.append(&number);
    let pin_list = boxed_list();
    let pin = adw::SpinRow::with_range(4.0, 12.0, 1.0);
    pin.set_title(t("Length"));
    pin_list.append(&pin);
    body.append(&random);
    body.append(&words_list);
    body.append(&pin_list);
    let weak = label(t("Too weak for your account password. Make it longer or add digits or symbols."), &["warning-note"]);
    body.append(&weak);
    let use_it = ui::pill(t("Use"), true);
    body.append(&use_it);
    if scope == GenScope::Item {
        body.append(&crate::generated::history_button(model));
    }
    {
        let o = opts.borrow();
        length.set_value(o.length as f64);
        digits.set_active(o.digits);
        symbols.set_active(o.symbols);
        words.set_value(o.words as f64);
        sep.set_selected(SEPARATORS.iter().position(|s| s.0 == o.separator).unwrap_or(0) as u32);
        capitalize.set_active(o.capitalize);
        number.set_active(o.number);
        pin.set_value(o.pin_length as f64);
    }

    let loading = Rc::new(Cell::new(true));
    let refresh = {
        let (opts, password, preview, m, random, words_list, pin_list, weak, use_it, loading) =
            (opts.clone(), password.clone(), preview.clone(), model.clone(), random.clone(), words_list.clone(), pin_list.clone(), weak.clone(), use_it.clone(), loading.clone());
        let (length, digits, symbols, words, sep, capitalize, number, pin) =
            (length.clone(), digits.clone(), symbols.clone(), words.clone(), sep.clone(), capitalize.clone(), number.clone(), pin.clone());
        let toggles = toggles.clone();
        Rc::new(move || {
            if loading.get() {
                return;
            }
            {
                let mut o = opts.borrow_mut();
                if let Some((_, k)) = toggles.iter().find(|(t, _)| t.is_active()) {
                    o.kind = *k;
                }
                o.length = length.value() as u32;
                o.digits = digits.is_active();
                o.symbols = symbols.is_active();
                o.words = words.value() as u32;
                o.separator = SEPARATORS[(sep.selected() as usize).min(SEPARATORS.len() - 1)].0.to_string();
                o.capitalize = capitalize.is_active();
                o.number = number.is_active();
                o.pin_length = pin.value() as u32;
            }
            let o = opts.borrow().clone();
            random.set_visible(o.kind == GenKind::Random);
            words_list.set_visible(o.kind == GenKind::Words);
            pin_list.set_visible(o.kind == GenKind::Pin);
            {
                let mut s = m.settings.borrow_mut();
                if scope == GenScope::Account { s.gen_account = o.clone() } else { s.gen_item = o.clone() }
            }
            m.save_settings();
            let p = plaintext_ffi::generate_password(recipe(&o));
            preview.set_text(&p);
            update_meter(&p);
            // An account password must be at least fair (what signup and change password ask for).
            let too_weak = scope == GenScope::Account && plaintext_ffi::password_strength(p.clone()).level < 1;
            weak.set_visible(too_weak);
            use_it.set_sensitive(!too_weak);
            *password.borrow_mut() = p;
        })
    };
    loading.set(false);
    refresh();
    for (t, _) in &toggles {
        let r = Rc::downgrade(&refresh);
        t.connect_toggled(move |t| {
            if t.is_active()
                && let Some(r) = r.upgrade()
            {
                r()
            }
        });
    }
    for s in [&length, &words, &pin] {
        let r = Rc::downgrade(&refresh);
        s.connect_value_notify(move |_| r.upgrade().into_iter().for_each(|r| r()));
    }
    for s in [&digits, &symbols, &capitalize, &number] {
        let r = Rc::downgrade(&refresh);
        s.connect_active_notify(move |_| r.upgrade().into_iter().for_each(|r| r()));
    }
    let r = Rc::downgrade(&refresh);
    sep.connect_selected_notify(move |_| r.upgrade().into_iter().for_each(|r| r()));
    let r = Rc::downgrade(&refresh);
    another.connect_clicked(move |_| r.upgrade().into_iter().for_each(|r| r()));
    // The controls hold `refresh` weakly (it holds them); the dialog keeps it.
    d.connect_closed(move |_| {
        let _ = &refresh;
    });
    let (m, p, site2) = (model.clone(), password.clone(), site.to_string());
    copy.connect_clicked(move |b| {
        m.copy(&p.borrow(), t("Password"), true);
        used(&m, scope, &p.borrow(), &site2);
        b.set_label(t("Copied"));
    });
    let (dd, p, m, site) = (d.downgrade(), password.clone(), model.clone(), site.to_string());
    use_it.connect_clicked(move |_| {
        used(&m, scope, &p.borrow(), &site);
        on_use(p.borrow().clone());
        if let Some(d) = dd.upgrade() {
            d.close();
        }
    });
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 440)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
}

/// A password entry with its refresh (a new one from the last settings) and wand (the generator), plus the meter
/// under the group's list. `site`: gives the item's website, for the generator's history; `more`: the field's own menu, after those.
fn password_editor(model: &Rc<Model>, group: &adw::PreferencesGroup, title: &str, value: &str, more: Option<&gtk::MenuButton>, site: impl Fn() -> String + 'static, on_change: impl Fn(String) + 'static) {
    let e = adw::PasswordEntryRow::new();
    e.set_title(&glib::markup_escape_text(title));
    e.set_text(value);
    let refresh = ui::icon_button("view-refresh-symbolic", t("Replace with a new password"));
    let wand = ui::icon_button("pt-wand-symbolic", t("Generate a password"));
    e.add_suffix(&refresh);
    e.add_suffix(&wand);
    more.into_iter().for_each(|m| e.add_suffix(m));
    group.add(&e);
    let (meter, update) = ui::strength_meter();
    meter.set_margin_top(10);
    meter.set_margin_start(2);
    meter.set_margin_end(2);
    update(value);
    group.add(&meter);
    e.connect_changed(move |e| {
        update(&e.text());
        on_change(e.text().to_string());
    });
    // Weak: the row holds these buttons.
    let site = Rc::new(site);
    let (m, e2, site2) = (model.clone(), e.downgrade(), site.clone());
    refresh.connect_clicked(move |_| {
        if let Some(e) = e2.upgrade() {
            let p = generate_for(&m, GenScope::Item, false);
            used(&m, GenScope::Item, &p, &site2());
            e.set_text(&p);
        }
    });
    let (m, e2) = (model.clone(), e.downgrade());
    wand.connect_clicked(move |b| {
        let e3 = e2.clone();
        generator(b, &m, GenScope::Item, &site(), move |p| {
            if let Some(e) = e3.upgrade() {
                e.set_text(&p);
            }
        });
    });
}

/// The editor's one-line fields, by section and place.
type Rows = HashMap<(usize, usize), glib::WeakRef<adw::EntryRow>>;

/// After a card's number changed in the editor: its network goes into the Type, and into its row, unless that holds
/// somebody's own word (`plaintext_ffi::fill_card_type`).
fn type_from_number(d: &RefCell<ItemData>, rows: &Rows) {
    let (kind, was) = (d.borrow().kind.clone(), d.borrow().sections.clone());
    let now = plaintext_ffi::fill_card_type(kind, was.clone());
    d.borrow_mut().sections = now.clone();
    for (si, (a, b)) in was.iter().zip(&now).enumerate() {
        for (fi, (_, f)) in a.fields.iter().zip(&b.fields).enumerate().filter(|(_, (x, y))| x.value != y.value) {
            if let Some(row) = rows.get(&(si, fi)).and_then(|r| r.upgrade()) {
                row.set_text(&f.value);
            }
        }
    }
}

/// A card's address in its separate fields (`plaintext_ffi::split_address`), one from before they were, or just added.
fn part_address(d: ItemData) -> ItemData {
    ItemData { sections: plaintext_ffi::split_address(d.kind.clone(), d.sections), ..d }
}

/// Each type of field: its id, and the name it goes by in the menu and starts with (kept in English, like every
/// built-in label).
pub const FIELD_KINDS: [(&str, &str); 12] = [
    ("text", /* i18n */ "Text"),
    ("concealed", /* i18n */ "Hidden"),
    ("url", /* i18n */ "Website"),
    ("email", /* i18n */ "Email"),
    ("phone", /* i18n */ "Phone"),
    ("date", /* i18n */ "Date"),
    ("month_year", /* i18n */ "Month and year"),
    ("otp", /* i18n */ "One-time code"),
    ("sign_in", /* i18n */ "Sign in with"),
    ("address", /* i18n */ "Address"),
    ("location", /* i18n */ "Location"),
    ("ssh_key", /* i18n */ "SSH key"),
];

/// A field's name as shown: a built-in one in the app's language.
fn field_name(label: &str) -> String {
    if label.is_empty() { t("Field").to_string() } else { l10n::lookup(label) }
}

/// Ask for a field's name, starting with `label`'s: a new field's (`new`, whose type's name can be taken as it is), or
/// another for one that's there. `done` gets what to keep: a built-in name left as it's shown stays in English.
fn ask_field_name(parent: &impl IsA<gtk::Widget>, label: &str, new: bool, done: impl Fn(String) + 'static) {
    let (label, shown) = (label.to_string(), field_name(label));
    crate::settings::name_dialog_from(parent, t("Field name"), if new { t("Add") } else { t("Save") }, &shown.clone(), new, None, move |_, name| done(if name == shown.trim() { label.clone() } else { name }));
}

/// The menu in a section's heading, which shows as `heading`: another name for it, or taking it off with its fields,
/// asked first when one of them holds something.
fn section_options(page: &adw::PreferencesPage, d: &Rc<RefCell<ItemData>>, si: usize, heading: &str, redraw: impl Fn() + Clone + 'static) -> gtk::MenuButton {
    // Weak: the page holds this menu.
    let (on, dd, again) = (page.downgrade(), d.clone(), redraw.clone());
    let rename = move || {
        let (Some(on), dd, again) = (on.upgrade(), dd.clone(), again.clone()) else { return };
        let now = dd.borrow().sections.get(si).map(|s| if s.title.is_empty() { String::new() } else { l10n::lookup(&s.title) }).unwrap_or_default();
        crate::settings::name_dialog(&on, t("Section name"), t("Save"), &now, None, move |_, name| {
            if let Some(s) = dd.borrow_mut().sections.get_mut(si) {
                s.title = name;
            }
            again();
        });
    };
    let (on, dd) = (page.downgrade(), d.clone());
    let remove = move || {
        let (dd, again) = (dd.clone(), redraw.clone());
        let filled = dd.borrow().sections.get(si).is_some_and(|s| s.fields.iter().any(|f| !f.value.is_empty()));
        let go = move || {
            if si < dd.borrow().sections.len() {
                dd.borrow_mut().sections.remove(si);
            }
            again();
        };
        match on.upgrade() {
            Some(on) if filled => drop(ui::confirm(&on, t("Remove this section?"), t("This also removes the fields in it."), t("Remove section"), go)),
            _ => go(),
        }
    };
    let more = ui::menu_button("", vec![(t("Rename").to_string(), Box::new(rename) as Box<dyn Fn()>), (t("Remove section").to_string(), Box::new(remove))]);
    more.set_icon_name("view-more-symbolic");
    more.add_css_class("flat");
    more.set_valign(gtk::Align::Center);
    // In line with the menus of the fields under it.
    more.set_margin_end(14);
    more.set_tooltip_text(Some(t("Section options")));
    more.update_property(&[gtk::accessible::Property::Label(&format!("{}: {heading}", t("Section options")))]);
    more
}

/// The one-time code's *Scan QR code*: from a picture (a photo, a screenshot) or from the screen, as sign-in reads codes.
/// What it reads goes into the setup key, if it's a one-time code setup; otherwise the editor's banner says why.
fn scan_otp(model: &Rc<Model>, key: &adw::PasswordEntryRow, error: &adw::Banner) -> gtk::MenuButton {
    let found = {
        let (k, e) = (key.downgrade(), error.downgrade());
        Rc::new(move |code: Option<String>, none: &'static str| {
            let (Some(k), Some(e)) = (k.upgrade(), e.upgrade()) else { return };
            match code.filter(|c| plaintext_ffi::totp_code(c.trim().to_string()).is_some()) {
                Some(c) => {
                    k.set_text(c.trim());
                    e.set_revealed(false);
                }
                None => {
                    e.set_title(none);
                    e.set_revealed(true);
                }
            }
        })
    };
    let pop = gtk::Popover::new();
    let col = vbox(0);
    let image = ui::button(t("Choose an image of the code…"), &["flat"]);
    let screen = ui::button(t("Scan the screen…"), &["flat"]);
    for b in [&image, &screen] {
        b.set_halign(gtk::Align::Fill);
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        col.append(b);
    }
    pop.set_child(Some(&col));
    let (f, p) = (found.clone(), pop.downgrade());
    image.connect_clicked(move |b| {
        if let Some(p) = p.upgrade() {
            p.popdown();
        }
        let f = f.clone();
        crate::kit::choose_qr_image(b, move |code| f(code.clone(), if code.is_some() { t("That isn't a valid one-time code setup.") } else { t("There's no QR code in that image.") }));
    });
    let (p, error, model) = (pop.downgrade(), error.downgrade(), Rc::downgrade(model));
    screen.connect_clicked(move |_| {
        if let Some(p) = p.upgrade() {
            p.popdown();
        }
        let f = found.clone();
        let (e, m) = (error.clone(), model.clone());
        crate::kit::screen_qr(move |r| match r {
            Ok((code, kept)) => {
                f(code.clone(), if code.is_some() { t("That isn't a valid one-time code setup.") } else { t("There's no QR code on the screen.") });
                // Said over anything else: the file shows the code's secret. On the window's banner when the editor
                // closed meanwhile.
                if let Some(path) = kept {
                    let text = tf("Plaintext couldn't delete the screenshot {path}. Delete it yourself: it shows the code.", &[("path", &path)]);
                    match (e.upgrade(), m.upgrade()) {
                        (Some(e), _) => {
                            e.set_title(&text);
                            e.set_revealed(true);
                        }
                        (None, Some(m)) => m.warn(&text),
                        _ => {}
                    }
                }
            }
            Err(()) => f(None, t("This desktop doesn't let apps take a screenshot. Save one yourself, then choose it as an image.")),
        });
    });
    let mb = gtk::MenuButton::new();
    mb.set_child(Some(&adw::ButtonContent::builder().icon_name("camera-photo-symbolic").label(t("Scan QR code")).build()));
    mb.add_css_class("flat");
    mb.set_valign(gtk::Align::Center);
    mb.set_popover(Some(&pop));
    mb
}

/// A kind's name as shown: a built-in one's in the app's language, someone's own as they typed it.
pub fn kind_name(kind: &str) -> String {
    plaintext_ffi::own_kind(kind.into()).unwrap_or_else(|| plaintext_ffi::item_kinds().into_iter().find(|k| k.id == kind).map(|k| l10n::lookup(&k.name)).unwrap_or_default())
}

/// `icon`: the picture of the template it's from (`template_icons`), or "" for the kind's own.
pub fn kind_icon(kind: &str, icon: &str) -> &'static str {
    match icon {
        "key" => return "dialog-password-symbolic",
        "home" => return "user-home-symbolic",
        "heart" => return "pt-heart-symbolic",
        "star" => return "starred-symbolic",
        "people" => return "system-users-symbolic",
        "phone" => return "phone-symbolic",
        "mail" => return "mail-unread-symbolic",
        "calendar" => return "x-office-calendar-symbolic",
        "clock" => return "preferences-system-time-symbolic",
        "camera" => return "camera-photo-symbolic",
        "computer" => return "computer-symbolic",
        "document" => return "x-office-document-symbolic",
        "game" => return "applications-games-symbolic",
        "music" => return "folder-music-symbolic",
        "plane" => return "airplane-mode-symbolic",
        "place" => return "mark-location-symbolic",
        _ => {}
    }
    match kind {
        "login" => "web-browser-symbolic",
        "password" => "dialog-password-symbolic",
        "note" => "accessories-text-editor-symbolic",
        "card" => "auth-smartcard-symbolic",
        "identity" => "user-info-symbolic",
        "document" => "x-office-document-symbolic",
        "ssh_key" => "utilities-terminal-symbolic",
        "server" => "network-server-symbolic",
        "database" => "drive-multidisk-symbolic",
        "wifi" => "network-wireless-symbolic",
        "api_credential" => "network-transmit-receive-symbolic",
        "passport" => "preferences-desktop-locale-symbolic",
        "driver_license" => "contact-new-symbolic",
        "membership" => "system-users-symbolic",
        "software_license" => "application-certificate-symbolic",
        // Someone's own without a picture.
        k if plaintext_ffi::own_kind(k.into()).is_some() => "folder-templates-symbolic",
        _ => "dialog-password-symbolic",
    }
}

/// The kind picker's grid.
pub fn kind_flow() -> gtk::FlowBox {
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_max_children_per_line(4);
    flow.set_min_children_per_line(2);
    flow.set_row_spacing(8);
    flow.set_column_spacing(8);
    flow.set_homogeneous(true);
    flow
}

fn kind_tile(icon: &str, name: &str, vault: Option<&str>) -> gtk::Button {
    let b = gtk::Button::new();
    b.add_css_class("card");
    b.add_css_class("kind-card");
    let v = vbox(8);
    v.set_margin_top(14);
    v.set_margin_bottom(12);
    let i = gtk::Image::from_icon_name(icon);
    i.set_pixel_size(20);
    i.add_css_class("setup-tile");
    i.set_halign(gtk::Align::Center);
    v.append(&i);
    for (text, classes) in [(Some(name), &[][..]), (vault, &["muted", "caption"])] {
        let Some(text) = text else { continue };
        let l = gtk::Label::new(Some(text));
        l.set_ellipsize(pango::EllipsizeMode::End);
        l.set_css_classes(classes);
        v.append(&l);
    }
    b.set_child(Some(&v));
    b
}

/// The kind picker: a grid of every kind, Login first, then the vaults' own templates. `title` starts the item's title (a search that found nothing).
pub fn new_item(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, title: &str) {
    let Some((account, vault)) = model.new_item_target() else {
        return model.say(t("There's no vault you can add items to yet."));
    };
    let d = adw::Dialog::new();
    d.set_title(t("New item"));
    d.set_content_width(520);
    let start = {
        let (m, dd, a, v, title) = (model.clone(), d.downgrade(), account.clone(), vault.clone(), title.to_string());
        // The window, not the widget: a redraw may take the button that opened this away before a kind is picked.
        let p = parent.as_ref().root().map(|r| r.upcast::<gtk::Widget>()).unwrap_or_else(|| parent.as_ref().clone());
        Rc::new(move |mut data: ItemData| {
            if let Some(d) = dd.upgrade() {
                d.close();
            }
            data.title = title.clone();
            if data.kind == "login" || data.kind == "password" {
                data.password = generate_for(&m, GenScope::Item, true);
            }
            editor(&p, &m, a.clone(), v.clone(), None, data);
        })
    };
    let flow = kind_flow();
    for k in plaintext_ffi::item_kinds() {
        let b = kind_tile(kind_icon(&k.id, ""), &l10n::lookup(&k.name), None);
        let s = start.clone();
        b.connect_clicked(move |_| s(plaintext_ffi::item_template(k.id.clone())));
        flow.insert(&b, -1);
    }
    let all = vbox(8);
    all.append(&flow);
    all.append(&crate::templates::tiles(model, &account, &vault, kind_tile, Rc::new(move |x| start(plaintext_ffi::item_from_template(x)))));
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&all, 520)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
    // Login is the first and the usual pick: Return takes it.
    if let Some(first) = flow.child_at_index(0).and_then(|c| c.child()) {
        first.grab_focus();
    }
}

/// Edit an existing item.
pub fn edit(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, r: &ItemRef) {
    match model.core.item(r.account.clone(), r.vault.clone(), r.item.clone()) {
        Ok(d) if model.can_write(&r.account, &r.vault) && d.trashed == 0 => editor(parent, model, r.account.clone(), r.vault.clone(), Some(r.item.clone()), d),
        Ok(_) => {}
        Err(e) => model.show(&e),
    }
}

/// The website an item is for, as the generator's history notes it.
fn site_of(d: &ItemData) -> String {
    d.urls.iter().find(|u| !u.trim().is_empty()).cloned().unwrap_or_default()
}

/// The editor. Save stays in the header bar; leaving with changes asks first.
pub fn editor(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, account: String, vault: String, item: Option<String>, data: ItemData) {
    // What the item is now: Watchtower's *Change* opens with a new password already in it.
    let original = item.clone().and_then(|i| model.core.item(account.clone(), vault.clone(), i).ok()).unwrap_or_else(|| data.clone());
    open_editor(parent.as_ref(), model, account, vault, item, data, original, None);
}

/// The editor with a one-time code's `link` in it (DESIGN "One-time code links"), over the login picked or, with none, as
/// a new one. That's unsaved work from the start: leaving asks.
pub fn add_code(parent: &gtk::Widget, model: &Rc<Model>, link: &str, login: Option<&ItemSummary>) {
    let Some(s) = login else {
        let Some((account, vault)) = model.new_item_target() else {
            return model.say(t("There's no vault you can add items to yet."));
        };
        let blank = plaintext_ffi::item_template("login".into());
        let mut d = blank.clone();
        if let Some(c) = plaintext_ffi::code_setup(link.into()) {
            (d.title, d.username) = (c.issuer, c.account);
        }
        d.totp = link.into();
        return open_editor(parent, model, account, vault, None, d, blank, None);
    };
    // What Save goes back to, with the code to type into the site.
    model.show_item(s);
    let r = ItemRef::of(s);
    // By the codes it gives: the same setup may be written differently (GIO rewrites `%40`, someone pasted the bare key).
    let gives = |spec: &str| plaintext_ffi::totp_code(spec.trim().into()).map(|c| (c.code, c.next, c.period));
    match model.core.item(r.account.clone(), r.vault.clone(), r.item.clone()) {
        Ok(d) if gives(&d.totp) == gives(link) => model.toast(t("Already saved in Plaintext")),
        Ok(now) if model.can_write(&r.account, &r.vault) && now.trashed == 0 => {
            let had = (!now.totp.trim().is_empty()).then(|| t("This login already has a one-time code. Saving replaces it.").to_string());
            let mut d = now.clone();
            d.totp = link.into();
            open_editor(parent, model, r.account, r.vault, Some(r.item), d, now, had);
        }
        Ok(_) => {}
        Err(e) => model.show(&e),
    }
}

/// `editor` with what it started from (`original`, which leaving compares with), and what it says at first: why the last
/// save failed, or that this one replaces a code.
#[allow(clippy::too_many_arguments)]
fn open_editor(parent: &gtk::Widget, model: &Rc<Model>, account: String, vault: String, item: Option<String>, data: ItemData, original: ItemData, failed: Option<String>) {
    let (data, original) = (part_address(data), part_address(original));
    let d = Rc::new(RefCell::new(data));
    // A new item's id, made up front: a save the server refused still leaves the item here, and saving again must
    // edit it rather than add another.
    let new_id = plaintext_ffi::new_item_id();
    let dialog = adw::Dialog::new();
    dialog.set_content_width(560);
    dialog.set_content_height(720);
    let kind = d.borrow().kind.clone();
    let heading = if item.is_none() { tf("New {kind}", &[("kind", &kind_name(&kind))]) } else { tf("Edit {kind}", &[("kind", &kind_name(&kind))]) };
    dialog.set_title(&heading);
    let page = adw::PreferencesPage::new();
    let save = ui::button(t("Save"), &["suggested-action"]);
    // A failed save: a banner under the header bar, in view however far the form is scrolled.
    let error = adw::Banner::new("");
    error.set_use_markup(false);
    if let Some(f) = &failed {
        error.set_title(f);
        error.set_revealed(true);
    }

    let main = adw::PreferencesGroup::new();
    let title = adw::EntryRow::new();
    title.set_title(t("Title"));
    title.set_text(&d.borrow().title);
    let dd = d.clone();
    title.connect_changed(move |e| dd.borrow_mut().title = e.text().to_string());
    main.add(&title);
    if kind == "login" || kind == "password" {
        if kind == "login" {
            let u = adw::EntryRow::new();
            u.set_title(t("Username"));
            u.set_text(&d.borrow().username);
            let dd = d.clone();
            u.connect_changed(move |e| dd.borrow_mut().username = e.text().to_string());
            let wand = ui::icon_button("pt-wand-symbolic", t("Generate a username"));
            u.add_suffix(&wand);
            let (m, u2, dd) = (model.clone(), u.downgrade(), d.clone());
            wand.connect_clicked(move |b| {
                let u = u2.clone();
                crate::generated::usernames(b, &m, &site_of(&dd.borrow()), move |name| {
                    if let Some(u) = u.upgrade() {
                        u.set_text(&name);
                    }
                });
            });
            main.add(&u);
        }
        let (dd, d2) = (d.clone(), d.clone());
        let pw = d.borrow().password.clone();
        password_editor(model, &main, t("Password"), &pw, None, move || site_of(&d2.borrow()), move |p| dd.borrow_mut().password = p);
    }
    page.add(&main);

    if kind == "login" {
        let sites = adw::PreferencesGroup::new();
        sites.set_title(t("Websites"));
        let add = gtk::Button::new();
        add.set_child(Some(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label(t("Add")).build()));
        add.add_css_class("flat");
        add.set_tooltip_text(Some(t("Add a website")));
        sites.set_header_suffix(Some(&add));
        let exact = adw::SwitchRow::new();
        exact.set_title(t("Fill only on this subdomain"));
        exact.set_subtitle(t("A login for app.example.com fills there and on anything under it, like www.app.example.com, but not on example.com."));
        exact.set_active(d.borrow().exact_host);
        let dd = d.clone();
        exact.connect_active_notify(move |r| dd.borrow_mut().exact_host = r.is_active());
        let rows: Rc<RefCell<Vec<adw::EntryRow>>> = Rc::default();
        let rebuild: Rc<RefCell<Option<Rc<dyn Fn(bool)>>>> = Rc::default();
        // Weak: the rows it makes hold it, and the group holds them. The switch is held here, as it's out of the group
        // while there's no website (it holds nothing back).
        let r2 = Rc::downgrade(&rebuild);
        let (dd, g2) = (d.clone(), sites.downgrade());
        *rebuild.borrow_mut() = Some(Rc::new(move |focus_last| {
            let Some(g) = g2.upgrade() else { return };
            for r in rows.borrow_mut().drain(..) {
                g.remove(&r);
            }
            if exact.parent().is_some() {
                g.remove(&exact);
            }
            let n = dd.borrow().urls.len();
            for i in 0..n {
                let e = adw::EntryRow::new();
                e.set_title(t("Website"));
                e.set_input_purpose(gtk::InputPurpose::Url);
                e.set_text(&dd.borrow().urls[i]);
                let d3 = dd.clone();
                e.connect_changed(move |e| {
                    if let Some(u) = d3.borrow_mut().urls.get_mut(i) {
                        *u = e.text().to_string();
                    }
                });
                let rm = ui::icon_button("list-remove-symbolic", t("Remove website"));
                let (d3, r3) = (dd.clone(), r2.clone());
                rm.connect_clicked(move |_| {
                    d3.borrow_mut().urls.remove(i);
                    let f = r3.upgrade().and_then(|r| r.borrow().clone());
                    if let Some(f) = f {
                        f(false);
                    }
                });
                e.add_suffix(&rm);
                g.add(&e);
                if focus_last && i + 1 == n {
                    e.grab_focus();
                }
                rows.borrow_mut().push(e);
            }
            g.set_description(if n == 0 { Some(t("The sites you sign in to with this login.")) } else { None });
            if n > 0 {
                g.add(&exact);
            }
        }));
        let f = rebuild.borrow().clone().expect("set above");
        f(false);
        let (dd, rb) = (d.clone(), rebuild.clone());
        add.connect_clicked(move |_| {
            dd.borrow_mut().urls.push(String::new());
            let f = rb.borrow().clone();
            if let Some(f) = f {
                f(true);
            }
        });
        page.add(&sites);

        let otp = adw::PreferencesGroup::new();
        otp.set_title(t("One-time code"));
        otp.set_description(Some(t("Paste the otpauth:// link or the setup key the site shows when you turn on two-factor.")));
        let t = adw::PasswordEntryRow::new();
        t.set_title(crate::l10n::t("Setup key"));
        t.add_css_class("monospace");
        t.set_text(&d.borrow().totp);
        let dd = d.clone();
        t.connect_changed(move |e| dd.borrow_mut().totp = e.text().to_string());
        otp.add(&t);
        otp.set_header_suffix(Some(&scan_otp(model, &t, &error)));
        page.add(&otp);
    }

    // Notes and tags, made first: a rebuild of the sections puts them back after the new groups (a page only adds
    // at the end).
    let notes_group = adw::PreferencesGroup::new();
    notes_group.set_title(t("Notes"));
    let notes = gtk::TextView::new();
    notes.add_css_class("inline-text");
    notes.set_wrap_mode(gtk::WrapMode::WordChar);
    notes.set_top_margin(12);
    notes.set_bottom_margin(12);
    notes.set_left_margin(12);
    notes.set_right_margin(12);
    notes.set_size_request(-1, 110);
    notes.update_property(&[gtk::accessible::Property::Label(t("Notes"))]);
    notes.buffer().set_text(&d.borrow().notes);
    let dd = d.clone();
    notes.buffer().connect_changed(move |b| dd.borrow_mut().notes = b.text(&b.start_iter(), &b.end_iter(), false).to_string());
    let notes_row = adw::PreferencesRow::new();
    notes_row.set_activatable(false);
    notes_row.set_child(Some(&notes));
    notes_group.add(&notes_row);
    let hide = adw::SwitchRow::new();
    hide.set_title(t("Hide notes until revealed"));
    hide.set_active(d.borrow().conceal_notes);
    let dd = d.clone();
    hide.connect_active_notify(move |r| dd.borrow_mut().conceal_notes = r.is_active());
    notes_group.add(&hide);
    // Under the sections: Add field, which goes on the last one, and Add section, a new one with a name.
    let section_group = adw::PreferencesGroup::new();
    let add_field = gtk::MenuButton::new();
    add_field.set_child(Some(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label(t("Add field")).build()));
    add_field.add_css_class("flat");
    let add_section = gtk::Button::new();
    add_section.set_child(Some(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label(t("Add section")).build()));
    add_section.add_css_class("flat");
    let adds = hbox(6);
    adds.append(&add_field);
    adds.append(&add_section);
    section_group.add(&adds);
    let tags_group = adw::PreferencesGroup::new();
    let tags = adw::EntryRow::new();
    tags.set_title(t("Tags"));
    tags.set_text(&d.borrow().tags.join(", "));
    let dd = d.clone();
    tags.connect_changed(move |e| dd.borrow_mut().tags = e.text().split(',').map(|t| t.trim().to_string()).collect());
    tags_group.add(&tags);
    tags_group.add(&ui::tag_chips(model, &tags));
    let hint = label(t("Separate tags with commas."), &["dim-label", "caption"]);
    hint.set_margin_top(8);
    hint.set_margin_start(2);
    tags_group.add(&hint);

    // Sections, each a group of fields, with its options in its heading.
    let rebuild_sections: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    {
        // Weak, as the websites' above.
        let (dd, sb, m, rs) = (d.clone(), page.downgrade(), model.clone(), Rc::downgrade(&rebuild_sections));
        // Save waits for SSH keys being made: how many are.
        let making: Rc<dyn Fn(bool)> = {
            let (save, n) = (save.downgrade(), Cell::new(0));
            Rc::new(move |on| {
                n.set(if on { n.get() + 1 } else { n.get() - 1 });
                save.upgrade().into_iter().for_each(|s| s.set_sensitive(n.get() == 0));
            })
        };
        let tail = [section_group.downgrade(), notes_group.downgrade(), tags_group.downgrade()];
        let kind = kind.clone();
        let groups: Rc<RefCell<Vec<adw::PreferencesGroup>>> = Rc::default();
        *rebuild_sections.borrow_mut() = Some(Rc::new(move || {
            let Some(page) = sb.upgrade() else { return };
            for g in groups.borrow_mut().drain(..) {
                page.remove(&g);
            }
            let mut sections = dd.borrow().sections.clone();
            // With none, an empty one to say what fields are for: it isn't in the item, so it has no options.
            let none = sections.is_empty();
            if none {
                sections.push(SectionData { title: String::new(), fields: vec![] });
            }
            let redraw = {
                let rs = rs.clone();
                move || {
                    let f = rs.upgrade().and_then(|r| r.borrow().clone());
                    if let Some(f) = f {
                        f();
                    }
                }
            };
            // The one-line fields' rows, by section and place: a card's number fills its Type's.
            let rows: Rc<RefCell<Rows>> = Rc::default();
            for (si, s) in sections.iter().enumerate() {
                let v = adw::PreferencesGroup::new();
                let heading = if !s.title.is_empty() { l10n::lookup(&s.title) } else if kind == "login" || kind == "password" { t("More fields").into() } else { t("Details").into() };
                v.set_title(&glib::markup_escape_text(&heading));
                if s.fields.is_empty() {
                    v.set_description(Some(t("Anything else to keep with it: a PIN, recovery codes, a security question.")));
                }
                if !none {
                    v.set_header_suffix(Some(&section_options(&page, &dd, si, &heading, redraw.clone())));
                }
                for (fi, f) in s.fields.iter().enumerate() {
                    let set = {
                        let dd = dd.clone();
                        move |val: String| {
                            if let Some(f) = dd.borrow_mut().sections.get_mut(si).and_then(|s| s.fields.get_mut(fi)) {
                                f.value = val;
                            }
                        }
                    };
                    let title = field_name(&f.label);
                    let redraw = redraw.clone();
                    // Weak: the page holds this menu.
                    let (d2, again, label_now, on) = (dd.clone(), redraw.clone(), f.label.clone(), page.downgrade());
                    let rename = move || {
                        let (Some(on), dd, again) = (on.upgrade(), d2.clone(), again.clone()) else { return };
                        ask_field_name(&on, &label_now, false, move |name| {
                            if let Some(f) = dd.borrow_mut().sections.get_mut(si).and_then(|s| s.fields.get_mut(fi)) {
                                f.label = name;
                            }
                            again();
                        });
                    };
                    let (d2, again) = (dd.clone(), redraw.clone());
                    let remove = move || {
                        if let Some(s) = d2.borrow_mut().sections.get_mut(si) {
                            s.fields.remove(fi);
                        }
                        again();
                    };
                    let more = ui::menu_button("", vec![(t("Rename").to_string(), Box::new(rename) as Box<dyn Fn()>), (t("Remove field").to_string(), Box::new(remove))]);
                    more.set_icon_name("view-more-symbolic");
                    more.add_css_class("flat");
                    more.set_valign(gtk::Align::Center);
                    more.set_tooltip_text(Some(t("Field options")));
                    more.update_property(&[gtk::accessible::Property::Label(&format!("{}: {title}", t("Field options")))]);
                    if f.kind == "concealed" && f.label.to_lowercase().contains("password") {
                        let dd = dd.clone();
                        password_editor(&m, &v, &title, &f.value, Some(&more), move || site_of(&dd.borrow()), set);
                        continue;
                    }
                    if f.kind == "ssh_key" || f.kind == "address" {
                        // Several lines: a text view under its label.
                        let row = adw::PreferencesRow::new();
                        row.set_activatable(false);
                        let rv = vbox(4);
                        rv.set_margin_start(12);
                        rv.set_margin_end(12);
                        rv.set_margin_top(6);
                        rv.set_margin_bottom(10);
                        let top = hbox(6);
                        let l = label(&title, &["field-label"]);
                        l.set_hexpand(true);
                        top.append(&l);
                        top.append(&more);
                        rv.append(&top);
                        let tv = gtk::TextView::new();
                        tv.add_css_class("inline-text");
                        tv.set_wrap_mode(gtk::WrapMode::WordChar);
                        tv.set_monospace(f.kind == "ssh_key");
                        tv.set_margin_end(6);
                        tv.buffer().set_text(&f.value);
                        tv.set_accessible_role(gtk::AccessibleRole::TextBox);
                        tv.update_property(&[gtk::accessible::Property::Label(&title)]);
                        tv.buffer().connect_changed(move |b| set(b.text(&b.start_iter(), &b.end_iter(), false).to_string()));
                        rv.append(&tv);
                        if f.kind == "ssh_key" {
                            let (dd, now) = (dd.clone(), dd.clone());
                            let now = move || now.borrow().sections.get(si).and_then(|s| s.fields.get(fi)).map(|f| f.value.clone()).unwrap_or_default();
                            rv.append(&crate::ssh_keys::tools(making.clone(), now, move |was, key| {
                                let filled = plaintext_ffi::ssh_fill(dd.borrow().clone(), si as u32, fi as u32, was, key);
                                *dd.borrow_mut() = filled;
                                redraw();
                            }));
                        }
                        row.set_child(Some(&rv));
                        v.add(&row);
                        continue;
                    }
                    let e: adw::EntryRow = if f.kind == "concealed" || f.kind == "otp" { adw::PasswordEntryRow::new().upcast() } else { adw::EntryRow::new() };
                    // Row titles are markup; a label like "Q&A" must show as typed.
                    let sample = crate::model::date_sample();
                    let hint = if f.kind == "location" { t("Address or coordinates").to_string() } else { plaintext_ffi::date_hint(f.kind.clone(), sample.clone()) };
                    e.set_title(&glib::markup_escape_text(&if hint.is_empty() { title.clone() } else { format!("{title} ({hint})") }));
                    e.set_text(&plaintext_ffi::date_shown(f.kind.clone(), f.value.clone(), sample.clone()));
                    if f.kind == "card_number" || f.kind == "otp" {
                        e.add_css_class("monospace");
                    }
                    if f.kind == "card_number" {
                        e.set_input_purpose(gtk::InputPurpose::Digits);
                    }
                    if f.kind == "url" {
                        e.set_input_purpose(gtk::InputPurpose::Url);
                    }
                    if f.kind == "email" {
                        e.set_input_purpose(gtk::InputPurpose::Email);
                    }
                    if f.kind == "phone" {
                        e.set_input_purpose(gtk::InputPurpose::Phone);
                    }
                    let kind = f.kind.clone();
                    rows.borrow_mut().insert((si, fi), e.downgrade());
                    let number = (f.kind == "card_number").then(|| (dd.clone(), rows.clone()));
                    e.connect_changed(move |e| {
                        set(plaintext_ffi::date_typed(kind.clone(), e.text().to_string(), sample.clone()));
                        if let Some((dd, rows)) = &number {
                            type_from_number(dd, &rows.borrow());
                        }
                    });
                    if f.kind == "sign_in" {
                        // The well-known ones to pick, or any other name typed. Weak: the row holds this menu.
                        let pick = |name: String| {
                            let (e, to) = (e.downgrade(), name.clone());
                            (name, Box::new(move || e.upgrade().into_iter().for_each(|e| e.set_text(&to))) as Box<dyn Fn()>)
                        };
                        let known = ui::menu_button("", plaintext_ffi::sign_in_providers().into_iter().map(pick).collect());
                        known.set_icon_name("pan-down-symbolic");
                        known.add_css_class("flat");
                        known.set_valign(gtk::Align::Center);
                        known.set_tooltip_text(Some(t("Choose a provider")));
                        known.update_property(&[gtk::accessible::Property::Label(t("Choose a provider"))]);
                        e.add_suffix(&known);
                    }
                    e.add_suffix(&more);
                    v.add(&e);
                    if f.kind == "location" {
                        v.add(&crate::location::tools(&e));
                    }
                }
                page.add(&v);
                groups.borrow_mut().push(v);
            }
            for g in tail.iter().filter_map(|g| g.upgrade()) {
                if g.parent().is_some() {
                    page.remove(&g);
                }
                page.add(&g);
            }
        }));
    }
    let f = rebuild_sections.borrow().clone().expect("set above");
    f();

    let pop = gtk::Popover::new();
    let pl = vbox(0);
    for (k, name) in FIELD_KINDS {
        let b = ui::button(t(name), &["flat"]);
        b.set_halign(gtk::Align::Fill);
        b.child().and_downcast::<gtk::Label>().into_iter().for_each(|l| l.set_xalign(0.0));
        let (dd, rs, pop2, on) = (d.clone(), rebuild_sections.clone(), pop.downgrade(), dialog.downgrade());
        b.connect_clicked(move |_| {
            if let Some(p) = pop2.upgrade() {
                p.popdown();
            }
            let Some(on) = on.upgrade() else { return };
            let (dd, rs) = (dd.clone(), rs.clone());
            ask_field_name(&on, name, true, move |label| {
                {
                    let mut data = dd.borrow_mut();
                    let f = FieldData { label, kind: k.to_string(), value: String::new(), extra_json: String::new() };
                    match data.sections.last_mut() {
                        Some(s) => s.fields.push(f),
                        None => data.sections.push(SectionData { title: String::new(), fields: vec![f] }),
                    }
                    let parted = part_address(data.clone());
                    *data = parted;
                }
                let f = rs.borrow().clone();
                if let Some(f) = f {
                    f();
                }
            });
        });
        pl.append(&b);
    }
    pop.set_child(Some(&pl));
    add_field.set_popover(Some(&pop));
    let (dd, rs) = (d.clone(), rebuild_sections.clone());
    add_section.connect_clicked(move |b| {
        let (dd, rs) = (dd.clone(), rs.clone());
        crate::settings::name_dialog(b, t("Add section"), t("Add"), "", None, move |_, name| {
            // With a field to fill, as Add field makes one, so it's never an empty heading.
            let (kind, label) = FIELD_KINDS[0];
            dd.borrow_mut().sections.push(SectionData { title: name, fields: vec![FieldData { label: label.into(), kind: kind.into(), value: String::new(), extra_json: String::new() }] });
            let f = rs.borrow().clone();
            if let Some(f) = f {
                f();
            }
        });
    });

    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);
    let vault_name = model.vault(&account, &vault).map(|v| crate::sharing::vault_name(&v.name).to_string()).unwrap_or_default();
    header.set_title_widget(Some(&adw::WindowTitle::new(&heading, &vault_name)));
    let cancel = ui::button(t("Cancel"), &[]);
    header.pack_start(&cancel);
    header.pack_end(&save);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&header);
    tv.add_top_bar(&error);
    tv.set_content(Some(&page));
    dialog.set_child(Some(&tv));

    // Leaving with changes asks first; not while saving (its error would have nowhere to show).
    let busy = Rc::new(Cell::new(false));
    dialog.set_can_close(false);
    {
        let (d2, original, busy, m) = (d.clone(), original.clone(), busy.clone(), model.clone());
        let asking = Rc::new(Cell::new(false));
        dialog.connect_close_attempt(move |dlg| {
            if busy.get() || asking.get() {
                return;
            }
            let mut now = d2.borrow().clone();
            now.tags.retain(|t| !t.is_empty());
            if now == original {
                dlg.force_close();
                return;
            }
            let a = adw::AlertDialog::new(Some(t("Discard your changes?")), None);
            a.add_response("keep", t("Keep editing"));
            a.add_response("discard", t("Discard changes"));
            a.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
            a.set_close_response("keep");
            let dlg2 = dlg.clone();
            asking.set(true);
            let (asked, m) = (asking.clone(), m.clone());
            a.connect_response(None, move |_, r| {
                asked.set(false);
                if r == "discard" {
                    dlg2.force_close();
                } else if !m.finding.get() {
                    // An item link asked: it isn't wanted after all.
                    m.link.take();
                }
            });
            a.present(Some(dlg));
        });
    }
    // Weak: the dialog holds these buttons and the shortcut.
    let dlg = dialog.downgrade();
    cancel.connect_clicked(move |_| {
        if let Some(d) = dlg.upgrade() {
            d.close();
        }
    });
    let do_save = {
        let (m, d, dialog, error, busy) = (model.clone(), d.clone(), dialog.downgrade(), error.clone(), busy.clone());
        // Where the editor comes back should this device not keep the save: the window, which outlives the editor.
        let win = parent.root().map(|r| r.upcast::<gtk::Widget>().downgrade());
        Rc::new(move || {
            let Some(dialog) = dialog.upgrade() else { return };
            if busy.get() {
                return;
            }
            let data = d.borrow().clone();
            if !data.totp.trim().is_empty() && plaintext_ffi::totp_code(data.totp.trim().to_string()).is_none() {
                error.set_title(t("That isn't a valid one-time code setup."));
                return error.set_revealed(true);
            }
            busy.set(true);
            // Saved on this device first (milliseconds), so the editor closes at once and the list shows the change; the
            // server gets it in the background (`push_vault`), which never holds the window or the next action up. Over a
            // slow link the old save waited a pull and a push, and behind a sync seconds more (DESIGN "Saving an item").
            dialog.force_close();
            let id = item.clone().unwrap_or_else(|| new_id.clone());
            let r = ItemRef { account: account.clone(), vault: vault.clone(), item: id.clone() };
            let (m, item, original, win, new) = (m.clone(), item.clone(), original.clone(), win.clone(), item.is_none());
            let (a, v) = (account.clone(), vault.clone());
            let e = m.epoch();
            m.saving.set(m.saving.get() + 1);
            glib::spawn_future_local(async move {
                let (a2, v2, data2) = (a.clone(), v.clone(), data.clone());
                let res = m
                    .call(move |c| {
                        // Watchtower's breach count for the old password goes with it.
                        let before = (!new).then(|| c.item(a2.clone(), v2.clone(), id.clone()).ok()).flatten();
                        let changed = before.as_ref().map_or("", |d| &d.password) != data2.password;
                        if let Some(b) = before {
                            crate::model::scrub(b);
                        }
                        c.save_here(a2, v2, id, new, data2).map(|_| changed)
                    })
                    .await;
                m.saving.set(m.saving.get() - 1);
                // Locked meanwhile: nothing shows over the lock screen.
                if m.epoch() != e {
                    return;
                }
                match res {
                    Ok(changed) => {
                        crate::model::scrub(data);
                        if changed {
                            m.password_changed(&r);
                        }
                        *m.selected.borrow_mut() = Some(r);
                        m.picked.borrow_mut().clear();
                        m.reload();
                        m.toast(t("Saved"));
                        // Offline it waits for the next sync; the server refusing it (a 507, a vault now read-only) is
                        // said on the banner, and the change stays here as an offline one does.
                        m.act(move |c| c.push_vault(a.clone(), v.clone()), |_, _| {});
                    }
                    // Not kept here (a vault this device knows is read-only, say): the editor again, with what was typed.
                    Err(x) => {
                        m.reload();
                        if let Some(w) = win.and_then(|w| w.upgrade()) {
                            open_editor(&w, &m, a, v, item, data, original, Some(error_text(&x)));
                        }
                    }
                }
            });
        })
    };
    let s = do_save.clone();
    save.connect_clicked(move |_| s());
    let save = save.downgrade();
    let ctrl = gtk::ShortcutController::new();
    ctrl.set_scope(gtk::ShortcutScope::Managed);
    ctrl.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>s"),
        Some(gtk::CallbackAction::new(move |_, _| {
            if save.upgrade().is_some_and(|s| s.is_sensitive()) {
                do_save();
            }
            glib::Propagation::Stop
        })),
    ));
    dialog.add_controller(ctrl);
    // An item link opened meanwhile shows its item once this has closed.
    *model.editor.borrow_mut() = dialog.downgrade();
    let m = model.clone();
    dialog.connect_closed(move |_| {
        *m.editor.borrow_mut() = Default::default();
        m.follow_link();
    });
    dialog.present(Some(parent));
    title.grab_focus();
}
