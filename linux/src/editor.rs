//! Adding and editing items (a dialog with Save always in reach), the kind picker, and the password generator.

use crate::model::{ItemRef, Model, error_text};
use crate::store::{GenKind, GenOptions};
use crate::ui::{self, boxed_list, hbox, label, vbox};
use adw::prelude::*;
use gtk::{glib, pango};
use plaintext_ffi::{FieldData, ItemData, Recipe, SectionData};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Whose password: an account's starts on memorable words (it gets typed) and can't be a PIN; an item's starts on
/// random characters.
#[derive(Clone, Copy, PartialEq)]
pub enum GenScope {
    Account,
    Item,
}

const SEPARATORS: [(&str, &str); 5] = [("-", "Hyphens"), (".", "Periods"), ("_", "Underscores"), (" ", "Spaces"), (",", "Commas")];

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

/// The generator: a live preview with its strength, another one, copy, the options and Use.
pub fn generator(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, scope: GenScope, on_use: impl Fn(String) + 'static) {
    let opts = Rc::new(RefCell::new(options(model, scope)));
    let password = Rc::new(RefCell::new(plaintext_ffi::generate_password(recipe(&opts.borrow()))));
    let d = adw::Dialog::new();
    d.set_title("Generate a password");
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
    let another = ui::pill("Another one", false);
    let copy = ui::pill("Copy", false);
    row.append(&another);
    row.append(&copy);
    body.append(&row);

    let kinds: Vec<(GenKind, &str)> = match scope {
        GenScope::Account => vec![(GenKind::Random, "Characters"), (GenKind::Words, "Words")],
        GenScope::Item => vec![(GenKind::Random, "Characters"), (GenKind::Words, "Words"), (GenKind::Pin, "PIN")],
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
    length.set_title("Length");
    let digits = adw::SwitchRow::new();
    digits.set_title("Digits");
    let symbols = adw::SwitchRow::new();
    symbols.set_title("Symbols");
    random.append(&length);
    random.append(&digits);
    random.append(&symbols);
    let words_list = boxed_list();
    let words = adw::SpinRow::with_range(3.0, 10.0, 1.0);
    words.set_title("Words");
    let sep = ui::combo_row();
    sep.set_title("Separator");
    sep.set_model(Some(&gtk::StringList::new(&SEPARATORS.map(|s| s.1))));
    let capitalize = adw::SwitchRow::new();
    capitalize.set_title("Capitalize");
    let number = adw::SwitchRow::new();
    number.set_title("Add a number");
    words_list.append(&words);
    words_list.append(&sep);
    words_list.append(&capitalize);
    words_list.append(&number);
    let pin_list = boxed_list();
    let pin = adw::SpinRow::with_range(4.0, 12.0, 1.0);
    pin.set_title("Length");
    pin_list.append(&pin);
    body.append(&random);
    body.append(&words_list);
    body.append(&pin_list);
    let weak = label("Too weak for your account password. Make it longer or add digits or symbols.", &["warning-note"]);
    body.append(&weak);
    let use_it = ui::pill("Use", true);
    body.append(&use_it);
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
    let (m, p) = (model.clone(), password.clone());
    copy.connect_clicked(move |b| {
        m.copy(&p.borrow(), "Password", true);
        b.set_label("Copied");
    });
    let (dd, p) = (d.downgrade(), password.clone());
    use_it.connect_clicked(move |_| {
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
/// under the group's list.
fn password_editor(model: &Rc<Model>, group: &adw::PreferencesGroup, title: &str, value: &str, on_change: impl Fn(String) + 'static) {
    let e = adw::PasswordEntryRow::new();
    e.set_title(&glib::markup_escape_text(title));
    e.set_text(value);
    let refresh = ui::icon_button("view-refresh-symbolic", "Replace with a new password");
    let wand = ui::icon_button("pt-wand-symbolic", "Generate a password");
    e.add_suffix(&refresh);
    e.add_suffix(&wand);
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
    let (m, e2) = (model.clone(), e.downgrade());
    refresh.connect_clicked(move |_| {
        if let Some(e) = e2.upgrade() {
            e.set_text(&generate_for(&m, GenScope::Item, false));
        }
    });
    let (m, e2) = (model.clone(), e.downgrade());
    wand.connect_clicked(move |b| {
        let e3 = e2.clone();
        generator(b, &m, GenScope::Item, move |p| {
            if let Some(e) = e3.upgrade() {
                e.set_text(&p);
            }
        });
    });
}

const FIELD_KINDS: [(&str, &str); 10] = [
    ("text", "Text"),
    ("concealed", "Hidden"),
    ("url", "Website"),
    ("email", "Email"),
    ("phone", "Phone"),
    ("date", "Date"),
    ("month_year", "Month and year"),
    ("otp", "One-time code"),
    ("address", "Address"),
    ("ssh_key", "SSH key"),
];

pub fn kind_name(kind: &str) -> String {
    plaintext_ffi::item_kinds().into_iter().find(|k| k.id == kind).map(|k| k.name).unwrap_or_else(|| {
        let s = kind.replace('_', " ");
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
    })
}

pub fn kind_icon(kind: &str) -> &'static str {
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
        _ => "dialog-password-symbolic",
    }
}

/// The kind picker: a grid of every kind; Login first. `title` starts the item's title (a search that found nothing).
pub fn new_item(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, title: &str) {
    let Some((account, vault)) = model.new_item_target() else {
        return model.say("There's no vault you can add items to yet.");
    };
    let d = adw::Dialog::new();
    d.set_title("New item");
    d.set_content_width(520);
    let flow = gtk::FlowBox::new();
    flow.set_selection_mode(gtk::SelectionMode::None);
    flow.set_max_children_per_line(4);
    flow.set_min_children_per_line(2);
    flow.set_row_spacing(8);
    flow.set_column_spacing(8);
    flow.set_homogeneous(true);
    for k in plaintext_ffi::item_kinds() {
        let b = gtk::Button::new();
        b.add_css_class("card");
        b.add_css_class("kind-card");
        let v = vbox(8);
        v.set_margin_top(14);
        v.set_margin_bottom(12);
        let i = gtk::Image::from_icon_name(kind_icon(&k.id));
        i.set_pixel_size(20);
        i.add_css_class("setup-tile");
        i.set_halign(gtk::Align::Center);
        v.append(&i);
        let l = gtk::Label::new(Some(&k.name));
        l.set_ellipsize(pango::EllipsizeMode::End);
        v.append(&l);
        b.set_child(Some(&v));
        let (m, dd, a, vv, id, t) = (model.clone(), d.downgrade(), account.clone(), vault.clone(), k.id.clone(), title.to_string());
        // The window, not the widget: a redraw may take the button that opened this away before a kind is picked.
        let p = parent.as_ref().root().map(|r| r.upcast::<gtk::Widget>()).unwrap_or_else(|| parent.as_ref().clone());
        b.connect_clicked(move |_| {
            if let Some(d) = dd.upgrade() {
                d.close();
            }
            let mut data = plaintext_ffi::item_template(id.clone());
            data.title = t.clone();
            if id == "login" || id == "password" {
                data.password = generate_for(&m, GenScope::Item, true);
            }
            editor(&p, &m, a.clone(), vv.clone(), None, data);
        });
        flow.insert(&b, -1);
    }
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&flow, 520)));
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

/// The editor. Save stays in the header bar; leaving with changes asks first.
pub fn editor(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>, account: String, vault: String, item: Option<String>, data: ItemData) {
    let original = data.clone();
    open_editor(parent.as_ref(), model, account, vault, item, data, original, None);
}

/// `editor` with what it started from (`original`, which leaving compares with), and why the last save failed.
#[allow(clippy::too_many_arguments)]
fn open_editor(parent: &gtk::Widget, model: &Rc<Model>, account: String, vault: String, item: Option<String>, data: ItemData, original: ItemData, failed: Option<String>) {
    let d = Rc::new(RefCell::new(data));
    // A new item's id, made up front: a save the server refused still leaves the item here, and saving again must
    // edit it rather than add another.
    let new_id = plaintext_ffi::new_item_id();
    let dialog = adw::Dialog::new();
    dialog.set_content_width(560);
    dialog.set_content_height(720);
    let kind = d.borrow().kind.clone();
    let heading = if item.is_none() { format!("New {}", kind_name(&kind)) } else { format!("Edit {}", kind_name(&kind)) };
    dialog.set_title(&heading);
    let page = adw::PreferencesPage::new();
    // A failed save: a banner under the header bar, in view however far the form is scrolled.
    let error = adw::Banner::new("");
    error.set_use_markup(false);
    if let Some(f) = &failed {
        error.set_title(f);
        error.set_revealed(true);
    }

    let main = adw::PreferencesGroup::new();
    let title = adw::EntryRow::new();
    title.set_title("Title");
    title.set_text(&d.borrow().title);
    let dd = d.clone();
    title.connect_changed(move |e| dd.borrow_mut().title = e.text().to_string());
    main.add(&title);
    if kind == "login" || kind == "password" {
        if kind == "login" {
            let u = adw::EntryRow::new();
            u.set_title("Username");
            u.set_text(&d.borrow().username);
            let dd = d.clone();
            u.connect_changed(move |e| dd.borrow_mut().username = e.text().to_string());
            main.add(&u);
        }
        let dd = d.clone();
        let pw = d.borrow().password.clone();
        password_editor(model, &main, "Password", &pw, move |p| dd.borrow_mut().password = p);
    }
    page.add(&main);

    if kind == "login" {
        let sites = adw::PreferencesGroup::new();
        sites.set_title("Websites");
        let add = gtk::Button::new();
        add.set_child(Some(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label("Add").build()));
        add.add_css_class("flat");
        add.set_tooltip_text(Some("Add a website"));
        sites.set_header_suffix(Some(&add));
        let exact = adw::SwitchRow::new();
        exact.set_title("Fill only on these exact websites");
        exact.set_subtitle("Not on other subdomains of their sites");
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
                e.set_title("Website");
                e.set_input_purpose(gtk::InputPurpose::Url);
                e.set_text(&dd.borrow().urls[i]);
                let d3 = dd.clone();
                e.connect_changed(move |e| {
                    if let Some(u) = d3.borrow_mut().urls.get_mut(i) {
                        *u = e.text().to_string();
                    }
                });
                let rm = ui::icon_button("list-remove-symbolic", "Remove website");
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
            g.set_description(if n == 0 { Some("The sites you sign in to with this login.") } else { None });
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
        otp.set_title("One-time code");
        otp.set_description(Some("Paste the otpauth:// link or the setup key the site shows when you turn on two-factor."));
        let t = adw::PasswordEntryRow::new();
        t.set_title("Setup key");
        t.add_css_class("monospace");
        t.set_text(&d.borrow().totp);
        let dd = d.clone();
        t.connect_changed(move |e| dd.borrow_mut().totp = e.text().to_string());
        otp.add(&t);
        page.add(&otp);
    }

    // Notes and tags, made first: a rebuild of the sections puts them back after the new groups (a page only adds
    // at the end).
    let notes_group = adw::PreferencesGroup::new();
    notes_group.set_title("Notes");
    let notes = gtk::TextView::new();
    notes.add_css_class("inline-text");
    notes.set_wrap_mode(gtk::WrapMode::WordChar);
    notes.set_top_margin(12);
    notes.set_bottom_margin(12);
    notes.set_left_margin(12);
    notes.set_right_margin(12);
    notes.set_size_request(-1, 110);
    notes.update_property(&[gtk::accessible::Property::Label("Notes")]);
    notes.buffer().set_text(&d.borrow().notes);
    let dd = d.clone();
    notes.buffer().connect_changed(move |b| dd.borrow_mut().notes = b.text(&b.start_iter(), &b.end_iter(), false).to_string());
    let notes_row = adw::PreferencesRow::new();
    notes_row.set_activatable(false);
    notes_row.set_child(Some(&notes));
    notes_group.add(&notes_row);
    let hide = adw::SwitchRow::new();
    hide.set_title("Hide notes until revealed");
    hide.set_active(d.borrow().conceal_notes);
    let dd = d.clone();
    hide.connect_active_notify(move |r| dd.borrow_mut().conceal_notes = r.is_active());
    notes_group.add(&hide);
    let tags_group = adw::PreferencesGroup::new();
    let tags = adw::EntryRow::new();
    tags.set_title("Tags");
    tags.set_text(&d.borrow().tags.join(", "));
    let dd = d.clone();
    tags.connect_changed(move |e| dd.borrow_mut().tags = e.text().split(',').map(|t| t.trim().to_string()).collect());
    tags_group.add(&tags);
    let hint = label("Separate tags with commas.", &["dim-label", "caption"]);
    hint.set_margin_top(8);
    hint.set_margin_start(2);
    tags_group.add(&hint);

    // Sections, each a group of fields; Add field sits on the last one.
    let add_field = gtk::MenuButton::new();
    add_field.set_child(Some(&adw::ButtonContent::builder().icon_name("list-add-symbolic").label("Add field").build()));
    add_field.add_css_class("flat");
    add_field.set_valign(gtk::Align::Center);
    let rebuild_sections: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::default();
    {
        // Weak, as the websites' above.
        let (dd, sb, m, rs, af) = (d.clone(), page.downgrade(), model.clone(), Rc::downgrade(&rebuild_sections), add_field.downgrade());
        let tail = [notes_group.downgrade(), tags_group.downgrade()];
        let kind = kind.clone();
        let groups: Rc<RefCell<Vec<adw::PreferencesGroup>>> = Rc::default();
        *rebuild_sections.borrow_mut() = Some(Rc::new(move || {
            let (Some(page), Some(af)) = (sb.upgrade(), af.upgrade()) else { return };
            for g in groups.borrow_mut().drain(..) {
                g.set_header_suffix(None::<&gtk::Widget>);
                page.remove(&g);
            }
            let mut sections = dd.borrow().sections.clone();
            if sections.is_empty() {
                sections.push(SectionData { title: String::new(), fields: vec![] });
            }
            let n = sections.len();
            for (si, s) in sections.iter().enumerate() {
                let v = adw::PreferencesGroup::new();
                v.set_title(&glib::markup_escape_text(if !s.title.is_empty() { &s.title } else if kind == "login" || kind == "password" { "More fields" } else { "Details" }));
                if s.fields.is_empty() {
                    v.set_description(Some("Anything else to keep with it: a PIN, recovery codes, a security question."));
                }
                if si + 1 == n {
                    v.set_header_suffix(Some(&af));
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
                    let remove = {
                        let (dd, rs) = (dd.clone(), rs.clone());
                        move || {
                            if let Some(s) = dd.borrow_mut().sections.get_mut(si) {
                                s.fields.remove(fi);
                            }
                            let f = rs.upgrade().and_then(|r| r.borrow().clone());
                            if let Some(f) = f {
                                f();
                            }
                        }
                    };
                    let title = if f.label.is_empty() { "Field".to_string() } else { f.label.clone() };
                    if f.kind == "concealed" && f.label.to_lowercase().contains("password") {
                        password_editor(&m, &v, &title, &f.value, set);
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
                        let rm = ui::icon_button("list-remove-symbolic", "Remove field");
                        rm.connect_clicked(move |_| remove());
                        top.append(&rm);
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
                        row.set_child(Some(&rv));
                        v.add(&row);
                        continue;
                    }
                    let e: adw::EntryRow = if ui::concealed(&f.kind) || f.kind == "otp" { adw::PasswordEntryRow::new().upcast() } else { adw::EntryRow::new() };
                    // Row titles are markup; a label like "Q&A" must show as typed.
                    e.set_title(&glib::markup_escape_text(&match f.kind.as_str() {
                        "date" => format!("{title} (YYYY-MM-DD)"),
                        "month_year" => format!("{title} (MM/YYYY)"),
                        _ => title.clone(),
                    }));
                    e.set_text(&f.value);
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
                    e.connect_changed(move |e| set(e.text().to_string()));
                    let rm = ui::icon_button("list-remove-symbolic", "Remove field");
                    rm.connect_clicked(move |_| remove());
                    e.add_suffix(&rm);
                    v.add(&e);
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
        let b = ui::button(name, &["flat"]);
        b.set_halign(gtk::Align::Fill);
        b.child().and_downcast::<gtk::Label>().into_iter().for_each(|l| l.set_xalign(0.0));
        let (dd, rs, pop2) = (d.clone(), rebuild_sections.clone(), pop.downgrade());
        b.connect_clicked(move |_| {
            if let Some(p) = pop2.upgrade() {
                p.popdown();
            }
            {
                let mut data = dd.borrow_mut();
                let f = FieldData { label: name.to_string(), kind: k.to_string(), value: String::new(), extra_json: String::new() };
                match data.sections.last_mut() {
                    Some(s) => s.fields.push(f),
                    None => data.sections.push(SectionData { title: String::new(), fields: vec![f] }),
                }
            }
            let f = rs.borrow().clone();
            if let Some(f) = f {
                f();
            }
        });
        pl.append(&b);
    }
    pop.set_child(Some(&pl));
    add_field.set_popover(Some(&pop));

    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);
    let vault_name = model.vault(&account, &vault).map(|v| v.name).unwrap_or_default();
    header.set_title_widget(Some(&adw::WindowTitle::new(&heading, &vault_name)));
    let cancel = ui::button("Cancel", &[]);
    let save = ui::button("Save", &["suggested-action"]);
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
        let (d2, original, busy) = (d.clone(), original.clone(), busy.clone());
        dialog.connect_close_attempt(move |dlg| {
            if busy.get() {
                return;
            }
            let mut now = d2.borrow().clone();
            now.tags.retain(|t| !t.is_empty());
            if now == original {
                dlg.force_close();
                return;
            }
            let a = adw::AlertDialog::new(Some("Discard your changes?"), None);
            a.add_response("keep", "Keep editing");
            a.add_response("discard", "Discard changes");
            a.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
            a.set_close_response("keep");
            let dlg2 = dlg.clone();
            a.connect_response(Some("discard"), move |_, _| dlg2.force_close());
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
                error.set_title("That isn't a valid one-time code setup.");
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
                        c.save_here(&a2, &v2, &id, new, data2).map(|_| changed)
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
                        m.toast("Saved");
                        // Offline it waits for the next sync; the server refusing it (a 507, a vault now read-only) is
                        // said on the banner, and the change stays here as an offline one does.
                        m.act(move |c| c.push_vault(&a, &v), |_, _| {});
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
    let ctrl = gtk::ShortcutController::new();
    ctrl.set_scope(gtk::ShortcutScope::Managed);
    ctrl.add_shortcut(gtk::Shortcut::new(
        gtk::ShortcutTrigger::parse_string("<Control>s"),
        Some(gtk::CallbackAction::new(move |_, _| {
            do_save();
            glib::Propagation::Stop
        })),
    ));
    dialog.add_controller(ctrl);
    dialog.present(Some(parent));
    title.grab_focus();
}
