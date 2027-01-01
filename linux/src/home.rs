//! The vaults: a sidebar (categories and each account's vaults), the item list with search, and the item's detail.
//! Three panes when wide; the sidebar folds away first, then list and detail become one page at a time.

use crate::editor::{self, kind_icon, kind_name};
use crate::l10n::{lookup, t, tf};
use crate::location::Fix;
use crate::model::{Filter, Fold, ItemRef, Model, Page, account_label, date_text, day_text};
use crate::sharing::vault_name;
use crate::store::Known;
use crate::ui::{self, boxed_list, hbox, label, vbox};
use adw::prelude::*;
use gtk::{glib, pango};
use plaintext_ffi::{Finding, ItemData, ItemSummary, Role, WatchItem};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// The widgets the window's actions reach (find, copy, edit).
pub struct Home {
    pub root: gtk::Widget,
    pub search: gtk::SearchEntry,
    refresh: Rc<dyn Fn()>,
    open: Rc<dyn Fn(Option<Page>)>,
    find: Rc<dyn Fn()>,
    /// Show an item, in the list that has it.
    pub show: Rc<dyn Fn(&ItemSummary)>,
    /// Show Watchtower at one of its lists.
    pub show_finding: Rc<dyn Fn(Option<Finding>)>,
    list: gtk::ListBox,
    model: Rc<Model>,
    inner: adw::NavigationSplitView,
}

impl Home {
    pub fn refresh(&self) {
        (self.refresh)()
    }

    /// Select every row the list shows (Ctrl+A): after a search, only the matches.
    pub fn select_all(&self) {
        // Not the list hidden behind a page (the Inbox, say), nor behind the item's page when the panes are folded.
        let hidden = self.model.page.get().is_some() || (self.inner.is_collapsed() && self.inner.shows_content());
        if !hidden && self.list.selection_mode() == gtk::SelectionMode::Multiple {
            self.list.emit_select_all();
        }
    }

    /// Into the search (Ctrl+F), showing it first.
    pub fn find(&self) {
        (self.find)()
    }

    /// Show a page (the Inbox, say) in place of the list and the item, or the items again.
    pub fn open(&self, page: Option<Page>) {
        (self.open)(page)
    }
}

/// What a sidebar row shows.
#[derive(Clone, PartialEq)]
enum Nav {
    Items(Filter),
    Page(Page),
    /// Shows or hides the kinds or the tags under it.
    Fold(Fold),
    /// An account over its vaults, or its *Unlock*: opens its page in Settings.
    Account(String),
    NewVault(String),
    People(String),
    Heading,
}

/// A page shown in place of the list and the item: its widget, and what redraws it when the data changed.
pub struct Pane {
    pub root: gtk::Widget,
    pub refresh: Box<dyn Fn()>,
}

pub fn home(model: &Rc<Model>) -> Home {
    // ---- Sidebar.
    let sidebar_list = gtk::ListBox::new();
    sidebar_list.add_css_class("navigation-sidebar");
    let sidebar_tv = adw::ToolbarView::new();
    let sb_header = adw::HeaderBar::new();
    sb_header.set_title_widget(Some(&ui::wordmark(13)));
    let menu = gio_menu();
    let menu_button = gtk::MenuButton::new();
    menu_button.set_icon_name("open-menu-symbolic");
    menu_button.set_tooltip_text(Some(t("Main menu")));
    menu_button.set_menu_model(Some(&menu));
    menu_button.set_primary(true);
    sb_header.pack_end(&menu_button);
    sidebar_tv.add_top_bar(&sb_header);
    let sw = gtk::ScrolledWindow::new();
    sw.set_child(Some(&sidebar_list));
    sw.set_vexpand(true);
    sidebar_tv.set_content(Some(&sw));
    // *Send feedback…* (UI.md "Feedback"), always at the sidebar's foot.
    let feedback = gtk::Button::new();
    feedback.set_child(Some(&adw::ButtonContent::builder().icon_name("mail-send-symbolic").label(t("Feedback")).build()));
    feedback.add_css_class("flat");
    feedback.set_tooltip_text(Some(t("Send feedback")));
    feedback.set_action_name(Some("win.feedback"));
    feedback.set_margin_start(6);
    feedback.set_margin_end(6);
    feedback.set_margin_bottom(6);
    sidebar_tv.add_bottom_bar(&feedback);

    // ---- List.
    let search = ui::search_entry(t("Search"));
    search.set_hexpand(true);
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    list.set_selection_mode(gtk::SelectionMode::Multiple);
    let list_sw = gtk::ScrolledWindow::new();
    let watch = WatchHeader::new(model);
    let setup = Setup::new(model);
    let list_box = vbox(0);
    list_box.append(&setup.root);
    list_box.append(&watch.root);
    list_box.append(&list);
    // Under Nearby's items: how rough the position is, when that's why something farther away is listed, and another look.
    let near_note = vbox(6);
    near_note.set_margin_top(12);
    near_note.set_margin_bottom(12);
    near_note.set_margin_start(12);
    near_note.set_margin_end(12);
    let near_rough = label("", &["muted", "caption"]);
    near_note.append(&near_rough);
    let near_again = look_again(model, false);
    near_note.append(&near_again);
    list_box.append(&near_note);
    list_sw.set_child(Some(&list_box));
    list_sw.set_vexpand(true);
    let empty = adw::StatusPage::new();
    let empty_actions = hbox(10);
    empty_actions.set_halign(gtk::Align::Center);
    let first = ui::pill(t("New item"), true);
    first.set_action_name(Some("win.new-item"));
    let import = ui::pill(t("Import…"), false);
    import.set_action_name(Some("win.import"));
    empty_actions.append(&first);
    empty_actions.append(&import);
    let empty_box = vbox(0);
    empty_box.append(&empty_actions);
    let empty_again = look_again(model, true);
    empty_box.append(&empty_again);
    empty.set_child(Some(&empty_box));
    empty.set_vexpand(true);
    // A search that found nothing, while list and item are one page at a time (beside the list, the item pane says it).
    let nomatch = nomatch_page(model);
    let list_stack = gtk::Stack::new();
    list_stack.add_named(&list_sw, Some("list"));
    list_stack.add_named(&nomatch, Some("nomatch"));
    let list_tv = adw::ToolbarView::new();
    let list_header = adw::HeaderBar::new();
    let list_title = adw::WindowTitle::new(t("All items"), "");
    list_header.set_title_widget(Some(&list_title));
    let show_sidebar = gtk::ToggleButton::new();
    show_sidebar.set_icon_name("sidebar-show-symbolic");
    show_sidebar.set_tooltip_text(Some(t("Vaults")));
    list_header.pack_start(&show_sidebar);
    // New item, and Import beside it, into the list's vault (`fill_list` names it).
    let add = ui::icon_button("list-add-symbolic", t("New item"));
    add.set_action_name(Some("win.new-item"));
    list_header.pack_end(&add);
    let add_import = ui::icon_button("pt-import-symbolic", t("Import…"));
    add_import.set_action_name(Some("win.import"));
    list_header.pack_end(&add_import);
    list_tv.add_top_bar(&list_header);
    let search_bar = hbox(0);
    search_bar.set_margin_start(8);
    search_bar.set_margin_end(8);
    search_bar.set_margin_bottom(6);
    search_bar.append(&search);
    list_tv.add_top_bar(&search_bar);
    // A sync asked for by hand (F5, Sync now): what it's doing, over a thin bar (`fill_list`).
    let syncing = vbox(4);
    syncing.set_margin_start(12);
    syncing.set_margin_end(12);
    syncing.set_margin_bottom(6);
    list_tv.add_top_bar(&syncing);
    // In one vault: who's in it, and Share (or Members), over the list and in its empty place.
    let people_bars = [people_bar(), people_bar()];
    list_tv.add_top_bar(&people_bars[0].0);
    list_tv.set_content(Some(&list_stack));
    // Several selected while list and item are one page at a time: what the item pane offers, under the list.
    let many_bar = gtk::ActionBar::new();
    let many_count = label("", &["heading"]);
    many_count.set_halign(gtk::Align::Center);
    let merge_why = label("", &["muted"]);
    merge_why.set_wrap(true);
    merge_why.set_halign(gtk::Align::Center);
    merge_why.set_justify(gtk::Justification::Center);
    let mv = ui::button(t("Move to vault…"), &[]);
    let (m, w) = (model.clone(), list.downgrade());
    mv.connect_clicked(move |b| {
        let rs = m.picked.borrow().clone();
        if rs.len() > 1 && w.upgrade().is_some() {
            move_dialog(b.upcast_ref(), &m, rs);
        }
    });
    let merge = ui::button(t("Merge…"), &[]);
    let m = model.clone();
    merge.connect_clicked(move |b| merge_dialog(b, &m, m.picked.borrow().clone()));
    let del = ui::button(t("Delete"), &["destructive-action"]);
    let m = model.clone();
    del.connect_clicked(move |_| {
        let rs = m.picked.borrow().clone();
        if rs.len() > 1 {
            m.delete_many(rs);
        }
    });
    // How many above what can be done to them, which fills a narrow window's width.
    let many_buttons = hbox(6);
    many_buttons.set_halign(gtk::Align::Center);
    for b in [&mv, &merge, &del] {
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_ellipsize(pango::EllipsizeMode::End);
        }
        many_buttons.append(b);
    }
    let many_col = vbox(6);
    many_col.append(&many_count);
    many_col.append(&many_buttons);
    many_col.append(&merge_why);
    many_bar.set_center_widget(Some(&many_col));
    many_bar.set_revealed(false);
    list_tv.add_bottom_bar(&many_bar);
    let list_page = adw::NavigationPage::new(&list_tv, t("Items"));

    // ---- Detail.
    let detail_page = adw::NavigationPage::new(&in_pane(&adw::Bin::new()), t("Item"));
    let inner = adw::NavigationSplitView::new();
    inner.set_sidebar(Some(&list_page));
    inner.set_content(Some(&detail_page));
    // The list's width is the split view's max, which the fraction asks for nearly all of (`list_width` keeps it in
    // bounds; 1.0 would divide by zero in libadwaita's measuring).
    inner.set_sidebar_width_unit(adw::LengthUnit::Px);
    inner.set_sidebar_width_fraction(0.99);
    let sp = |v: f64| adw::LengthUnit::Sp.to_px(v, Some(&inner.settings()));
    let (list_min, list_dflt) = (sp(300.0), sp(420.0));
    inner.set_min_sidebar_width(list_min);
    let saved = f64::from(model.settings.borrow().list_width);
    inner.set_max_sidebar_width(if saved > 0.0 { saved } else { list_min });
    // Dragged wider or narrower by its edge (libadwaita's split views can't be), and remembered on this computer.
    let handle = gtk::Box::new(gtk::Orientation::Vertical, 0);
    handle.set_width_request(8);
    handle.set_cursor_from_name(Some("col-resize"));
    handle.set_tooltip_text(Some(t("Drag to resize the list")));
    let panes = gtk::Overlay::new();
    panes.set_child(Some(&inner));
    panes.add_overlay(&handle);
    inner.bind_property("collapsed", &handle, "visible").invert_boolean().sync_create().build();
    // The width while it's dragged, before it's saved.
    let live: Rc<std::cell::Cell<Option<f64>>> = Rc::default();
    {
        // On the edge between list and item, and the width kept within the window as it resizes.
        let (m, inner_w, lp, live1) = (Rc::downgrade(model), inner.downgrade(), list_page.downgrade(), live.clone());
        panes.connect_get_child_position(move |o, child| {
            let (Some(m), Some(inner), Some(lp)) = (m.upgrade(), inner_w.upgrade(), lp.upgrade()) else { return None };
            let want = list_width(live1.get().unwrap_or(f64::from(m.settings.borrow().list_width)), f64::from(o.width()), list_min, list_dflt);
            if (want - inner.max_sidebar_width()).abs() >= 1.0 {
                // Not in the middle of the window's layout.
                let inner_w = inner.downgrade();
                glib::idle_add_local_once(move || {
                    if let Some(i) = inner_w.upgrade() {
                        i.set_max_sidebar_width(want);
                    }
                });
            }
            // Mostly over the item pane, clear of the list's scrollbar (on the left, right to left).
            let rtl = o.direction() == gtk::TextDirection::Rtl;
            let w = child.width_request().max(1);
            let x = lp.compute_bounds(o).map_or(0, |b| if rtl { b.x() as i32 - w + 2 } else { (b.x() + b.width()) as i32 - 2 });
            Some(gtk::gdk::Rectangle::new(x, 0, w, o.height()))
        });
        // Measured on the panes, which stay put while the edge moves under the pointer.
        let drag = gtk::GestureDrag::new();
        let (start, inner_w, h, lp, m) = (Rc::new(std::cell::Cell::new(0.0)), inner.downgrade(), handle.downgrade(), list_page.downgrade(), model.clone());
        let s2 = start.clone();
        drag.connect_drag_begin(move |g, x, y| {
            let (Some(h), Some(lp), Some(o)) = (h.upgrade(), lp.upgrade(), g.widget()) else { return };
            let on = h.is_visible() && h.compute_bounds(&o).is_some_and(|b| b.contains_point(&gtk::graphene::Point::new(x as f32, y as f32)));
            if !on {
                g.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            g.set_state(gtk::EventSequenceState::Claimed);
            s2.set(f64::from(lp.width()));
        });
        let (s2, live2, iw) = (start.clone(), live.clone(), inner_w.clone());
        drag.connect_drag_update(move |g, dx, _| {
            let (Some(i), Some(o)) = (iw.upgrade(), g.widget()) else { return };
            // A click that slips a pixel isn't a drag (it would pin the width).
            if live2.get().is_none() && dx.abs() < 3.0 {
                return;
            }
            let dx = if o.direction() == gtk::TextDirection::Rtl { -dx } else { dx };
            // At least the minimum: 0 would read as never dragged.
            let w = list_width((s2.get() + dx).max(list_min), f64::from(o.width()), list_min, list_dflt);
            live2.set(Some(w));
            i.set_max_sidebar_width(w);
        });
        // Only once it moved: a click on the edge keeps the width as it was (a quarter of the panes, never dragged).
        drag.connect_drag_end(move |_, _, _| {
            let Some(w) = live.take() else { return };
            m.settings.borrow_mut().list_width = w.round() as u32;
            m.save_settings();
        });
        panes.add_controller(drag);
    }
    let outer = adw::OverlaySplitView::new();
    outer.set_sidebar(Some(&sidebar_tv));
    outer.set_min_sidebar_width(220.0);
    outer.set_max_sidebar_width(280.0);
    outer.bind_property("show-sidebar", &show_sidebar, "active").bidirectional().sync_create().build();
    outer.bind_property("collapsed", &show_sidebar, "visible").sync_create().build();

    // Pages (the Inbox, Vaults and sharing, People, Agents) take the list and detail panes' place, a page at a time.
    let content = gtk::Stack::new();
    content.add_named(&panes, Some("items"));
    // A list with nothing in it, and no search, takes the list's and the item's place, with what to do first.
    let span_tv = adw::ToolbarView::new();
    let span_header = adw::HeaderBar::new();
    let span_title = adw::WindowTitle::new("", "");
    span_header.set_title_widget(Some(&span_title));
    let span_toggle = gtk::ToggleButton::new();
    span_toggle.set_icon_name("sidebar-show-symbolic");
    span_toggle.set_tooltip_text(Some(t("Vaults")));
    span_header.pack_start(&span_toggle);
    span_tv.add_top_bar(&span_header);
    span_tv.add_top_bar(&people_bars[1].0);
    let span_setup = Setup::new(model);
    let span_body = vbox(0);
    span_body.append(&span_setup.root);
    span_body.append(&empty);
    span_tv.set_content(Some(&span_body));
    content.add_named(&span_tv, Some("empty"));
    outer.bind_property("show-sidebar", &span_toggle, "active").bidirectional().sync_create().build();
    outer.bind_property("collapsed", &span_toggle, "visible").sync_create().build();
    let page_host = adw::Bin::new();
    content.add_named(&page_host, Some("page"));
    outer.set_content(Some(&content));
    let pane: Rc<RefCell<Option<Pane>>> = Rc::default();

    let bin = adw::BreakpointBin::new();
    bin.set_size_request(360, 400);
    bin.set_child(Some(&outer));
    let wide = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 900sp").expect("condition"));
    wide.add_setter(&outer, "collapsed", Some(&true.to_value()));
    bin.add_breakpoint(wide);
    let narrow = adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 600sp").expect("condition"));
    narrow.add_setter(&outer, "collapsed", Some(&true.to_value()));
    narrow.add_setter(&inner, "collapsed", Some(&true.to_value()));
    bin.add_breakpoint(narrow);

    // ---- Data into widgets.
    let refs: Rc<RefCell<Vec<ItemRef>>> = Rc::default();
    let filters: Rc<RefCell<Vec<Nav>>> = Rc::default();
    let shown_detail: Rc<RefCell<String>> = Rc::default();
    let filling = Rc::new(std::cell::Cell::new(false));
    // The next draw selects the top match (the search changed), and whether the selection is one the list chose itself
    // rather than a person (dropped when the panes fold into one).
    let want_top = Rc::new(std::cell::Cell::new(false));
    let auto: Rc<RefCell<Option<ItemRef>>> = Rc::default();
    // How many of the list's rows are drawn (`fill_list`), and whether it has more.
    let limit = Rc::new(std::cell::Cell::new(PAGE));
    let more = Rc::new(std::cell::Cell::new(false));
    // The list of Watchtower's the next draw brings into view, and the one the rows drawn start at (`first_row`) until
    // the list is scrolled back to its top.
    let want_list: Rc<RefCell<Option<Option<Finding>>>> = Rc::default();
    let from: Rc<RefCell<Option<Option<Finding>>>> = Rc::default();

    let fill_sidebar = {
        let (m, sidebar_list, filters, filling) = (model.clone(), sidebar_list.clone(), filters.clone(), filling.clone());
        let drawn = RefCell::new(String::new());
        move || {
            filling.set(true);
            let accounts: Vec<(Known, bool)> = m.known().into_iter().map(|k| { let open = m.account(&k.id).is_some(); (k, open) }).collect();
            let vaults = m.vaults.borrow().clone();
            let unread = m.inbox_count();
            let watch = m.watch_count();
            let (kinds, tags) = (m.kinds.borrow().clone(), m.tags.borrow().clone());
            let (categories, tags_open) = (m.unfolded(&Fold::Categories), m.unfolded(&Fold::Tags));
            // Drawn again only when the rows change: a selection alone keeps them (and the keyboard's place in them).
            let sig = format!(
                "{:?}|{:?}|{kinds:?}|{categories}|{tags:?}|{tags_open}|{unread}|{watch}|{:?}|{}",
                accounts,
                vaults.iter().map(|v| (&v.account_id, &v.id, &v.name, v.role == Some(Role::Reader), v.item_count)).collect::<Vec<_>>(),
                m.settings.borrow().accounts_folded,
                m.has_places.get()
            );
            let toggled = m.folded.take();
            let focused = sidebar_list.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(&sidebar_list));
            if *drawn.borrow() != sig {
                *drawn.borrow_mut() = sig;
                while let Some(r) = sidebar_list.row_at_index(0) {
                    sidebar_list.remove(&r);
                }
                let mut fs = vec![];
                let row_with = |icon: &str, text: &str, count: Option<u32>, class: &str| {
                    let h = hbox(10);
                    h.set_margin_top(4);
                    h.set_margin_bottom(4);
                    h.append(&gtk::Image::from_icon_name(icon));
                    let l = label(text, &[]);
                    l.set_ellipsize(pango::EllipsizeMode::End);
                    l.set_hexpand(true);
                    h.append(&l);
                    if let Some(n) = count {
                        let c = label(&n.to_string(), &[class, "caption"]);
                        // The name gives way, never the count (three digits went over two lines).
                        c.set_wrap(false);
                        h.append(&c);
                    }
                    let r = gtk::ListBoxRow::new();
                    r.set_child(Some(&h));
                    r
                };
                let row = |icon: &str, text: &str, count: Option<u32>| row_with(icon, text, count, "muted");
                // Pressing it shows or hides what's under it; it's no list of its own.
                let folds = |r: &gtk::ListBoxRow, open: bool| {
                    if let Some(h) = r.child().and_downcast::<gtk::Box>() {
                        h.append(&gtk::Image::from_icon_name(fold_icon(open)));
                    }
                    r.set_selectable(false);
                    r.update_state(&[gtk::accessible::State::Expanded(Some(open))]);
                };
                // As UI.md's sidebar: every item, then by kind, vault and tag; the pages; Archive and Recently Deleted.
                sidebar_list.append(&row("view-list-symbolic", t("All items"), None));
                fs.push(Nav::Items(Filter::All));
                sidebar_list.append(&row("starred-symbolic", t("Favorites"), None));
                fs.push(Nav::Items(Filter::Favorites));
                if m.has_places.get() {
                    sidebar_list.append(&row("mark-location-symbolic", t("Nearby"), None));
                    fs.push(Nav::Items(Filter::Nearby));
                }
                if !kinds.is_empty() {
                    let r = row("view-app-grid-symbolic", t("Categories"), None);
                    folds(&r, categories);
                    sidebar_list.append(&r);
                    fs.push(Nav::Fold(Fold::Categories));
                }
                for (k, n, icon) in kinds.iter().filter(|_| categories) {
                    let r = row(kind_icon(k, icon), &kind_plural(k), Some(*n));
                    if let Some(h) = r.child() {
                        h.set_margin_start(16);
                    }
                    sidebar_list.append(&r);
                    fs.push(Nav::Items(Filter::Kind(k.clone())));
                }
                for (a, open) in &accounts {
                    // The account over its vaults, *New vault* and *People*, which its arrow folds away; the rest of it opens
                    // its page in Settings. A locked one has *Unlock*, and no arrow.
                    let who = tf("{name} on {host}", &[("name", &a.username), ("host", &a.host())]);
                    let names = vbox(0);
                    names.set_hexpand(true);
                    let host = if *open { a.host().to_string() } else { format!("{} · {}", a.host(), t("Locked")) };
                    for l in [label(&a.username, &["heading"]), label(&host, &["muted", "caption"])] {
                        l.set_ellipsize(pango::EllipsizeMode::End);
                        names.append(&l);
                    }
                    let h = hbox(10);
                    h.set_margin_top(4);
                    h.set_margin_bottom(4);
                    let fold = Fold::Account(a.id.clone());
                    let shown = m.unfolded(&fold);
                    if *open {
                        let arrow = ui::icon_button(fold_icon(shown), t("Vaults"));
                        arrow.add_css_class("sidebar-fold");
                        arrow.update_property(&[gtk::accessible::Property::Label(&format!("{}, {who}", t("Vaults")))]);
                        arrow.update_state(&[gtk::accessible::State::Expanded(Some(shown))]);
                        let m = m.clone();
                        arrow.connect_clicked(move |_| {
                            // After the press is over: it draws the rows again, this one too.
                            let (m, fold) = (m.clone(), fold.clone());
                            glib::idle_add_local_once(move || m.toggle_fold(fold));
                        });
                        h.append(&arrow);
                    }
                    h.append(&names);
                    let gear = gtk::Image::from_icon_name("applications-system-symbolic");
                    gear.add_css_class("muted");
                    h.append(&gear);
                    let r = gtk::ListBoxRow::new();
                    r.add_css_class("sidebar-account");
                    r.set_child(Some(&h));
                    r.set_selectable(false);
                    r.set_tooltip_text(Some(t("Account settings")));
                    r.update_property(&[gtk::accessible::Property::Label(&who)]);
                    sidebar_list.append(&r);
                    fs.push(Nav::Account(a.id.clone()));
                    // The rows that say the same under each account name it to a screen reader.
                    let its = |icon: &str, text: &str| {
                        let r = row(icon, text, None);
                        r.update_property(&[gtk::accessible::Property::Label(&format!("{text}, {who}"))]);
                        r
                    };
                    if !open {
                        let r = its("changes-allow-symbolic", t("Unlock"));
                        r.set_selectable(false);
                        sidebar_list.append(&r);
                        fs.push(Nav::Account(a.id.clone()));
                        continue;
                    }
                    if !shown {
                        continue;
                    }
                    for v in vaults.iter().filter(|v| v.account_id == a.id) {
                        let name = vault_name(&v.name);
                        sidebar_list.append(&row(if v.role == Some(Role::Reader) { "view-reveal-symbolic" } else { "drive-harddisk-symbolic" }, name, Some(v.item_count)));
                        fs.push(Nav::Items(Filter::Vault(v.account_id.clone(), v.id.clone())));
                    }
                    let r = its("list-add-symbolic", t("New vault"));
                    r.set_selectable(false);
                    sidebar_list.append(&r);
                    fs.push(Nav::NewVault(a.id.clone()));
                    sidebar_list.append(&its("system-users-symbolic", t("People")));
                    fs.push(Nav::People(a.id.clone()));
                }
                if !tags.is_empty() {
                    let l = label(t("Tags"), &["heading", "muted"]);
                    l.set_hexpand(true);
                    l.set_ellipsize(pango::EllipsizeMode::End);
                    let h = hbox(10);
                    h.set_margin_top(4);
                    h.set_margin_bottom(4);
                    h.append(&l);
                    let r = gtk::ListBoxRow::new();
                    r.add_css_class("sidebar-account");
                    r.set_child(Some(&h));
                    folds(&r, tags_open);
                    sidebar_list.append(&r);
                    fs.push(Nav::Fold(Fold::Tags));
                    for (t, n) in tags.iter().filter(|_| tags_open) {
                        sidebar_list.append(&row("user-bookmarks-symbolic", t, Some(*n)));
                        fs.push(Nav::Items(Filter::Tag(t.clone())));
                    }
                }
                let gap = gtk::ListBoxRow::new();
                gap.set_child(Some(&gtk::Box::new(gtk::Orientation::Horizontal, 0)));
                gap.set_activatable(false);
                gap.set_selectable(false);
                gap.set_can_focus(false);
                gap.add_css_class("sidebar-gap");
                sidebar_list.append(&gap);
                fs.push(Nav::Heading);
                sidebar_list.append(&row("security-high-symbolic", t("Watchtower"), Some(watch).filter(|n| *n > 0)));
                fs.push(Nav::Items(Filter::Watchtower));
                // The Inbox's count is news, in the accent.
                let inbox = row_with("mail-unread-symbolic", t("Inbox"), (unread > 0).then_some(unread as u32), "accent");
                inbox.update_property(&[gtk::accessible::Property::Label(&if unread > 0 { tf("Inbox, {n} new", &[("n", &unread)]) } else { t("Inbox").into() })]);
                sidebar_list.append(&inbox);
                fs.push(Nav::Page(Page::Inbox));
                sidebar_list.append(&row("system-users-symbolic", t("Vaults and sharing"), None));
                fs.push(Nav::Page(Page::Sharing));
                sidebar_list.append(&row("application-x-executable-symbolic", t("Agents"), None));
                fs.push(Nav::Page(Page::Agents));
                sidebar_list.append(&row("folder-symbolic", t("Archive"), None));
                fs.push(Nav::Items(Filter::Archive));
                sidebar_list.append(&row("user-trash-symbolic", t("Recently Deleted"), None));
                fs.push(Nav::Items(Filter::Trash));
                *filters.borrow_mut() = fs;
            }
            let current = match m.page.get() {
                Some(Page::People) => Nav::People(m.people_account.borrow().clone()),
                Some(p) => Nav::Page(p),
                None => Nav::Items(m.filter.borrow().clone()),
            };
            // A list whose row is folded away: no row is selected, and the keyboard goes to what it's folded under.
            let over = match &current {
                Nav::Items(Filter::Vault(a, _)) | Nav::People(a) => Nav::Account(a.clone()),
                Nav::Items(Filter::Tag(_)) => Nav::Fold(Fold::Tags),
                _ => Nav::Fold(Fold::Categories),
            };
            let at = |n: &Nav| filters.borrow().iter().position(|f| f == n).and_then(|i| sidebar_list.row_at_index(i as i32));
            let selected = at(&current);
            if sidebar_list.selected_row() != selected {
                sidebar_list.select_row(selected.as_ref());
            }
            let row = match &toggled {
                // On its arrow, not the row, which opens Settings.
                Some(Fold::Account(a)) => at(&Nav::Account(a.clone())).and_then(|r| r.child()?.first_child()),
                Some(f) => at(&Nav::Fold(f.clone())).and_upcast(),
                None => selected.or_else(|| at(&over)).and_upcast::<gtk::Widget>(),
            };
            // Drawn again with the keyboard in it: back to the selected row, so arrow keys keep moving.
            if focused
                && sidebar_list.focus_child().is_none()
                && let Some(r) = row
            {
                r.grab_focus();
            }
            filling.set(false);
        }
    };

    let fill_detail = {
        let (m, detail_page, shown) = (model.clone(), detail_page.clone(), shown_detail.clone());
        let (many_bar, many_count, merge_why, inner_w, mv, merge, del) = (many_bar.clone(), many_count.clone(), merge_why.clone(), inner.downgrade(), mv.clone(), merge.clone(), del.clone());
        move || {
            let sel = m.selected.borrow().clone();
            let picked = m.picked.borrow().clone();
            let folded = inner_w.upgrade().is_some_and(|i| i.is_collapsed());
            many_bar.set_revealed(folded && picked.len() > 1);
            many_count.set_text(&tf("{n} items selected", &[("n", &picked.len())]));
            // As in the item pane: view-only vaults' items can be neither moved nor deleted.
            let any = picked.iter().any(|r| m.can_write(&r.account, &r.vault));
            mv.set_sensitive(any);
            del.set_sensitive(any);
            let why = merge_ready(&merge, &m, if folded { &picked } else { &[] });
            merge_why.set_visible(why.is_some());
            merge_why.set_text(&why.unwrap_or_default());
            // An earlier version (open or just closed) belongs to the one item drawn: not after another is picked.
            let drawn = |r: &ItemRef| picked.len() < 2 && sel.as_ref() == Some(r);
            if m.open_version.borrow().as_ref().is_some_and(|(r, _)| !drawn(r)) {
                m.open_version.take();
            }
            if m.closed_version.borrow().as_ref().is_some_and(|(r, _)| !drawn(r)) {
                m.closed_version.take();
            }
            let fine = watch_fine(&m);
            // What's running on the item drawn (`ItemRef::busy_key`, its files, an attachment being added): drawn
            // again as it starts and ends, so its button shows it (UI.md "Loading").
            let mut busy: Vec<String> = sel.as_ref().map_or(vec![], |r| {
                let k = r.key();
                m.running.borrow().iter().filter(|(x, _)| x.contains(&k)).map(|(x, (w, _))| format!("{x}={w}")).collect()
            });
            busy.sort();
            // Nothing selected, the pane may name the search.
            let q = if sel.is_none() { m.query.borrow().clone() } else { String::new() };
            let key = format!("{sel:?}|{picked:?}|{}|{fine}|{:?}|{busy:?}|{q}|{:?}", m.version.get(), m.open_version.borrow(), sel.is_none().then(|| m.near.borrow().finding));
            if *shown.borrow() == key {
                return;
            }
            *shown.borrow_mut() = key;
            if picked.len() > 1 {
                detail_page.set_child(Some(&many(&m, &picked)));
                detail_page.set_title(&tf("{n} items", &[("n", &picked.len())]));
                return;
            }
            match &sel {
                Some(r) => {
                    let (w, title) = detail(&m, r);
                    detail_page.set_child(Some(&w));
                    detail_page.set_title(&title);
                }
                // Beside the list, nothing is selected only when it lists nothing: a search that found nothing,
                // Watchtower with nothing to fix, or an empty list. Otherwise (folded, or for a moment) a blank page.
                None => {
                    let none = m.items.borrow().is_empty();
                    let q = m.query.borrow().clone();
                    let (w, title) = if none && !q.is_empty() {
                        let p = nomatch_page(&m);
                        fill_nomatch(&p, &q, offers_new(&m));
                        (in_pane(&p), t("No matches"))
                    } else if none && *m.filter.borrow() == Filter::Watchtower {
                        let (head, d) = if fine && m.settings.borrow().breach_check {
                            (t("Nothing to fix"), t("No weak, reused or breached passwords, and no logins missing two-factor. Watchtower keeps checking."))
                        } else if fine {
                            (t("Nothing to fix"), t("No weak or reused passwords, and no logins missing two-factor. Turn on the breach check to look for breached passwords too."))
                        } else {
                            (t("Nothing found so far"), t("Items show up here as Watchtower finds something to fix."))
                        };
                        (in_pane(&status("security-high-symbolic", head, d)), t("Watchtower"))
                    } else if none {
                        // The list's empty state, while the search keeps the keyboard (it spans both panes otherwise).
                        let f = m.filter.borrow().clone();
                        let fix = m.near.borrow().finding;
                        let (head, d) = empty_text(&f, fix);
                        let p = status(empty_icon(&f), head, d);
                        if f == Filter::Nearby && fix != Fix::Looking {
                            p.set_child(Some(&look_again(&m, true)));
                        }
                        if matches!(f, Filter::All | Filter::Vault(..)) {
                            let actions = hbox(10);
                            actions.set_halign(gtk::Align::Center);
                            for (text, action, suggested) in [(t("New item"), "win.new-item", true), (t("Import…"), "win.import", false)] {
                                let b = ui::pill(text, suggested);
                                b.set_action_name(Some(action));
                                actions.append(&b);
                            }
                            p.set_child(Some(&actions));
                        }
                        (in_pane(&p), t("Item"))
                    } else {
                        (in_pane(&adw::Bin::new()), t("Item"))
                    };
                    detail_page.set_child(Some(&w));
                    detail_page.set_title(title);
                }
            }
        }
    };

    let fill_list = {
        let (m, list, refs, list_stack, empty, list_title, filling, watch, add_import) = (model.clone(), list.clone(), refs.clone(), list_stack.clone(), empty.clone(), list_title.clone(), filling.clone(), watch.clone(), add_import.clone());
        let (empty_actions, nomatch, span_title, setup, span_setup, content_w) = (empty_actions.clone(), nomatch.clone(), span_title.clone(), setup.clone(), span_setup.clone(), content.downgrade());
        let (empty_again, near_note, near_rough, near_again) = (empty_again.clone(), near_note.clone(), near_rough.clone(), near_again.clone());
        let search_w = search.downgrade();
        let (inner_w, want_top, auto) = (inner.downgrade(), want_top.clone(), auto.clone());
        let (syncing, limit, more, people_bars) = (syncing.clone(), limit.clone(), more.clone(), people_bars.clone());
        let (want_list, from, list_box, list_sw) = (want_list.clone(), from.clone(), list_box.downgrade(), list_sw.downgrade());
        // The list and search the rows were drawn for: another starts from the first `PAGE` again. This and the maps
        // below are shared by every clone of this closure: the fold handler's are taken before the first draw, and with
        // maps of their own they added every row again beside the ones shown.
        let drawn_for: Rc<RefCell<String>> = Rc::default();
        // The rows in the list, by `Row::key`, and the ones taken out (a search, say), kept to be put back.
        let drawn: Rc<RefCell<HashMap<String, gtk::ListBoxRow>>> = Rc::default();
        let spares: Rc<RefCell<HashMap<String, gtk::ListBoxRow>>> = Rc::default();
        move || {
            filling.set(true);
            // Kept while it runs, so the bar doesn't start again with each redraw meanwhile.
            match (m.running.borrow().contains_key(crate::model::SYNC), syncing.first_child()) {
                (true, None) => {
                    syncing.append(&label(t("Syncing…"), &["caption", "muted"]));
                    syncing.append(&ui::bar());
                    ui::reveal_later(&syncing);
                }
                (false, Some(_)) => {
                    while let Some(c) = syncing.first_child() {
                        syncing.remove(&c);
                    }
                }
                _ => {}
            }
            let items = m.items.borrow().clone();
            let filter = m.filter.borrow().clone();
            let mut rows: Vec<Row> = vec![];
            watch.fill(&m, filter == Filter::Watchtower);
            if filter == Filter::Watchtower {
                // Items changed under a finished check (an import, a sync): check again, once this redraw is over. Not
                // behind a sidebar page: going back to Watchtower does.
                if m.page.get().is_none() {
                    let m2 = m.clone();
                    glib::idle_add_local_once(move || m2.breaches_wanted());
                }
                rows = watch_rows(&m, &items);
            }
            // Favorites first, as their own section, in the full list.
            let (favs, rest): (Vec<&ItemSummary>, Vec<&ItemSummary>) =
                if filter == Filter::All { items.iter().partition(|i| i.favorite) } else { (vec![], items.iter().collect()) };
            let groups = if filter == Filter::Watchtower { vec![] } else { vec![(t("Favorites"), favs), ("", rest)] };
            for (h, group) in groups {
                if group.is_empty() {
                    continue;
                }
                if !h.is_empty() || (filter == Filter::All && !rows.is_empty()) {
                    rows.push(Row::Heading(if h.is_empty() { t("All items") } else { h }));
                }
                rows.extend(group.into_iter().map(|s| Row::Item(s.clone())));
            }
            let rs: Vec<Option<ItemRef>> = rows.iter().map(Row::item).collect();
            // Only the first rows are drawn, more as the list scrolls near its end (Ctrl+A draws them all): a ListBox
            // lays out every row it holds and tells the accessibility bus about each one it gains or loses, so with
            // 1,400 items clearing a search held the window up 0.1 s, and 0.7 s with a client on that bus.
            let now_for = format!("{filter:?}\u{1f}{}", m.query.borrow());
            if *drawn_for.borrow() != now_for {
                *drawn_for.borrow_mut() = now_for;
                limit.set(PAGE);
                from.take();
            }
            let heading = |f: Option<Finding>| rows.iter().position(|r| matches!(r, Row::Heading(h) if *h == list_name(f)));
            // The list asked for: as many more rows as it takes, or only those from it on.
            let want = want_list.take();
            let at = want.and_then(heading);
            if let Some(i) = at {
                let far = first_row(i, rows.len()) > 0;
                *from.borrow_mut() = want.filter(|_| far);
                limit.set(if far { i + PAGE } else { limit.get().max(i + PAGE) });
            }
            let start = from.borrow().and_then(heading).map_or(0, |i| first_row(i, rows.len()));
            if start == 0 && from.take().is_some() {
                // What it started at is gone (the last of them fixed).
                limit.set(PAGE);
            }
            let n = rows.len().min(limit.get()).max(start);
            more.set(n < rows.len() || start > 0);
            // Only the rows that changed are made again: the rest stay as they are, where they are (`Row::key` says
            // what a row shows). With hundreds of items, making and laying out every row held the window up for a
            // third of a second and more, and a sync, an action or a search key redrew them all.
            let keys: Vec<String> = rows[start..n].iter().map(|r| r.key(&m)).collect();
            let mut old = std::mem::take(&mut *drawn.borrow_mut());
            let mut spare = std::mem::take(&mut *spares.borrow_mut());
            // ponytail: spares only ever grow (edited items leave their old rows); dropped when there are far more
            // than any list shows. A lock builds the screen afresh anyway.
            if spare.len() > 4 * keys.len().max(1000) {
                spare.clear();
            }
            {
                let wanted: std::collections::HashSet<&String> = keys.iter().collect();
                for (k, r) in std::mem::take(&mut old) {
                    if wanted.contains(&k) {
                        old.insert(k, r);
                    } else {
                        list.remove(&r);
                        spare.insert(k, r);
                    }
                }
            }
            let mut now = HashMap::with_capacity(keys.len());
            for (i, (mut k, row)) in keys.into_iter().zip(&rows[start..]).enumerate() {
                // The same row twice (never expected): one of its own.
                if now.contains_key(&k) {
                    k = format!("{k}\u{1f}{i}");
                }
                let r = old.remove(&k).or_else(|| spare.remove(&k)).unwrap_or_else(|| row.make(&m));
                if list.row_at_index(i as i32).as_ref() != Some(&r) {
                    if r.parent().is_some() {
                        list.remove(&r);
                    }
                    list.insert(&r, i as i32);
                }
                now.insert(k, r);
            }
            *drawn.borrow_mut() = now;
            *spares.borrow_mut() = spare;
            let row_at = |i: usize| i.checked_sub(start).and_then(|i| list.row_at_index(i as i32));
            // Recently Deleted's items open one at a time; the other lists take a selection of many.
            list.set_selection_mode(if filter == Filter::Trash { gtk::SelectionMode::Single } else { gtk::SelectionMode::Multiple });
            list.unselect_all();
            let top = want_top.replace(false);
            // Nothing stays selected behind a page, so the copy and edit shortcuts reach nothing hidden.
            let behind = m.page.get().is_some();
            let picked: Vec<usize> = if top || behind || filter == Filter::Trash {
                vec![]
            } else {
                // Each item once: Watchtower lists one in each of its findings.
                let mut p: std::collections::HashSet<String> = m.picked.borrow().iter().map(ItemRef::key).collect();
                (0..rs.len()).filter(|i| rs[*i].as_ref().is_some_and(|r| p.remove(&r.key()))).collect()
            };
            if picked.len() > 1 {
                // One not drawn stays picked all the same (`select_row(None)` would unselect them all).
                for row in picked.iter().filter_map(|i| row_at(*i)) {
                    list.select_row(Some(&row));
                }
                *m.picked.borrow_mut() = picked.iter().filter_map(|i| rs[*i].clone()).collect();
                *m.selected.borrow_mut() = None;
            } else {
                // One item stays selected while the list and the item show side by side, so the copy shortcuts work
                // without a click. Folded into one page, nothing is until a person picks: selecting doesn't open it.
                let inner = inner_w.upgrade();
                let beside = inner.as_ref().is_some_and(|i| !i.is_collapsed()) && !behind;
                let mut sel = if behind { None } else { m.selected.borrow().clone() };
                if let Some(i) = picked.first() {
                    sel = rs[*i].clone();
                }
                // One the list chose itself goes when the panes fold, and the item page it showed with it.
                if !beside && sel.is_some() && *auto.borrow() == sel {
                    sel = None;
                    if let Some(i) = inner.filter(|i| i.shows_content()) {
                        i.set_show_content(false);
                    }
                }
                let i = pick(&rs, sel.as_ref(), &m.settings.borrow().last_item, top, beside);
                // Not opened by a person, or nothing to show (the item went, the search changed): the list, not the
                // item's page.
                if i.is_some_and(|i| rs[i] != sel) || i.is_none() {
                    if i.is_some() {
                        *auto.borrow_mut() = i.and_then(|i| rs[i].clone());
                    }
                    if let Some(inner) = inner_w.upgrade().filter(|i| i.shows_content()) {
                        inner.set_show_content(false);
                    }
                }
                m.picked.borrow_mut().clear();
                *m.selected.borrow_mut() = i.and_then(|i| rs[i].clone());
                // Not drawn yet (far down the list): the item pane shows it, and its row is selected once drawn.
                if let Some(row) = i.and_then(row_at) {
                    list.select_row(Some(&row));
                }
            }
            *refs.borrow_mut() = rs.into_iter().skip(start).map(|r| r.unwrap_or(ItemRef { account: String::new(), vault: String::new(), item: String::new() })).collect();
            let (title, sub) = match &filter {
                Filter::All => (t("All items").to_string(), String::new()),
                Filter::Favorites => (t("Favorites").into(), String::new()),
                Filter::Nearby => (t("Nearby").into(), String::new()),
                Filter::Archive => (t("Archive").into(), String::new()),
                Filter::Trash => (t("Recently Deleted").into(), t("Deleted items stay here for 30 days").into()),
                Filter::Watchtower => (t("Watchtower").into(), String::new()),
                Filter::Vault(a, v) => (
                    vault_name(&m.vault(a, v).map(|v| v.name).unwrap_or_default()).to_string(),
                    if m.accounts.borrow().len() > 1 { m.account(a).map(|a| account_label(&a.server, &a.username)).unwrap_or_default() } else { String::new() },
                ),
                Filter::Kind(k) => (kind_plural(k), String::new()),
                Filter::Tag(t) => (t.clone(), String::new()),
            };
            list_title.set_title(&title);
            let into = match &filter {
                Filter::Vault(a, v) if m.can_write(a, v) => tf("Import into {name}…", &[("name", &title)]),
                _ => t("Import…").into(),
            };
            add_import.set_tooltip_text(Some(&into));
            add_import.update_property(&[gtk::accessible::Property::Label(&into)]);
            list_title.set_subtitle(&sub);
            let vault = match &filter {
                Filter::Vault(a, v) => m.vault(a, v),
                _ => None,
            };
            for (bar, text, button) in &people_bars {
                bar.set_visible(vault.is_some());
                let Some(v) = &vault else { continue };
                // The count first: a narrow list cuts off the end.
                text.set_text(&format!("{} · {}", tf("{n} members", &[("n", &v.members.len())]), crate::sharing::role_name(v.role)));
                let share = crate::sharing::shareable(v);
                button.set_icon_name(if share { "contact-new-symbolic" } else { "system-users-symbolic" });
                button.set_label(if share { t("Share") } else { t("Members") });
            }
            let searching = !m.query.borrow().is_empty();
            // An empty list (no search) takes the item pane's place too: there's nothing to show beside it.
            // Not while the search has the keyboard (Ctrl+F there): that stays until Escape or another list.
            // On screen and the window's focus, kept while another app has the keyboard (not just focused while hidden,
            // as it is on unlock).
            let typing = search_w.upgrade().is_some_and(|s| s.is_mapped() && s.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(&s)));
            let span = items.is_empty() && !searching && filter != Filter::Watchtower && !typing;
            if span {
                empty.set_icon_name(Some(empty_icon(&filter)));
                let (t, d) = empty_text(&filter, m.near.borrow().finding);
                empty.set_title(t);
                empty.set_description(Some(d));
                empty_actions.set_visible(matches!(filter, Filter::All | Filter::Vault(..)));
                empty_again.set_visible(filter == Filter::Nearby && m.near.borrow().finding != Fix::Looking);
                span_title.set_title(&title);
                span_title.set_subtitle(&sub);
            }
            near_note.set_visible(filter == Filter::Nearby && !items.is_empty());
            if filter == Filter::Nearby {
                let near = m.near.borrow();
                let rough = near.here.map(|p| p.accuracy).filter(|a| *a > 1000.0);
                ui::set_note(&near_rough, rough.map(|a| tf("This device knows where you are only to within {distance}, so some of these may be farther away.", &[("distance", &crate::location::distance_text(a))])).as_deref());
                near_again.set_sensitive(near.finding != Fix::Looking);
            }
            // Behind a page, the page stays.
            if let Some(c) = content_w.upgrade().filter(|_| !behind) {
                c.set_visible_child_name(if span { "empty" } else { "items" });
            }
            // Beside the list, the item pane says a search found nothing.
            let folded = inner_w.upgrade().is_some_and(|i| i.is_collapsed());
            if items.is_empty() && searching && folded {
                fill_nomatch(&nomatch, &m.query.borrow(), offers_new(&m));
                list_stack.set_visible_child_name("nomatch");
            } else {
                list_stack.set_visible_child_name("list");
            }
            // Getting started over the lists a new person starts in, not over a search (its import is the empty
            // state's own button).
            let everyday = matches!(filter, Filter::All | Filter::Vault(..) | Filter::Kind(_) | Filter::Tag(_));
            setup.fill(&m, everyday && !searching && !span, !items.is_empty());
            span_setup.fill(&m, span && matches!(filter, Filter::All | Filter::Vault(..)), false);
            if let (Some(row), Some(all), Some(sw)) = (at.and_then(row_at), list_box.upgrade(), list_sw.upgrade()) {
                to_top(&row, &all, &sw);
            }
            filling.set(false);
        }
    };

    // `open`, below, for a page whose account is gone.
    let leave: Rc<RefCell<Option<Weak<dyn Fn(Option<Page>)>>>> = Rc::default();
    let refresh: Rc<dyn Fn()> = {
        let (fs, fl, fd, pane) = (fill_sidebar.clone(), fill_list.clone(), fill_detail.clone(), pane.clone());
        let (m, leave) = (model.clone(), leave.clone());
        Rc::new(move || {
            // Signed out in Settings, over its People: the items again, which draws all this.
            if m.page.get() == Some(Page::People)
                && m.account(&m.people_account.borrow()).is_none()
                && let Some(open) = leave.borrow().as_ref().and_then(Weak::upgrade)
            {
                return open(None);
            }
            fs();
            fl();
            fd();
            if let Some(p) = pane.borrow().as_ref() {
                (p.refresh)();
            }
        })
    };

    // A page built afresh each time it's opened; the items again with None.
    let open: Rc<dyn Fn(Option<Page>)> = {
        let (m, content, page_host, pane, outer_w) = (model.clone(), content.downgrade(), page_host.downgrade(), pane.clone(), outer.downgrade());
        let (search_w, bin_w) = (search.downgrade(), bin.downgrade());
        Rc::new(move |p: Option<Page>| {
            let (Some(content), Some(page_host), Some(outer)) = (content.upgrade(), page_host.upgrade(), outer_w.upgrade()) else { return };
            m.page.set(p);
            // Nearby knows where this computer is only while it's what the window shows.
            if p.is_some() {
                m.forget_position();
            } else {
                m.look_nearby();
            }
            // A page's keys are its own: typing there doesn't search the items behind it.
            if let (Some(s), Some(b)) = (search_w.upgrade(), bin_w.upgrade()) {
                s.set_key_capture_widget(if p.is_some() { None } else { Some(&b) });
            }
            let Some(p) = p else {
                pane.borrow_mut().take();
                page_host.set_child(None::<&gtk::Widget>);
                content.set_visible_child_name("items");
                // The list was last drawn behind the page, with nothing selected.
                m.reload();
                return;
            };
            // No item stays selected behind a page, so the copy and edit shortcuts reach nothing hidden.
            *m.selected.borrow_mut() = None;
            m.picked.borrow_mut().clear();
            let toggle = gtk::ToggleButton::new();
            toggle.set_icon_name("sidebar-show-symbolic");
            toggle.set_tooltip_text(Some(t("Vaults")));
            outer.bind_property("show-sidebar", &toggle, "active").bidirectional().sync_create().build();
            outer.bind_property("collapsed", &toggle, "visible").sync_create().build();
            let built = match p {
                Page::Inbox => crate::inbox::pane(&m, toggle.upcast()),
                Page::Sharing => crate::sharing::pane(&m, toggle.upcast()),
                Page::People => crate::people::pane(&m, toggle.upcast()),
                Page::Agents => crate::agents::pane(&m, toggle.upcast()),
            };
            page_host.set_child(Some(&built.root));
            *pane.borrow_mut() = Some(built);
            content.set_visible_child_name("page");
            if outer.is_collapsed() {
                outer.set_show_sidebar(false);
            }
            m.reload();
        })
    };
    *leave.borrow_mut() = Some(Rc::downgrade(&open));

    for (_, _, b) in &people_bars {
        let (m, open) = (model.clone(), open.clone());
        b.parent().and_downcast::<gtk::Button>().expect("its button").connect_clicked(move |_| {
            let Filter::Vault(a, v) = m.filter.borrow().clone() else { return };
            *m.people_of.borrow_mut() = Some((a, v));
            open(Some(Page::Sharing));
        });
    }

    // An item link's item, or one related to the item shown: in this list if it's there, else in all items, Archive or
    // Recently Deleted.
    let show: Rc<dyn Fn(&ItemSummary)> = {
        let (m, open, auto) = (model.clone(), open.clone(), auto.clone());
        let (inner_w, search_w, outer_w) = (inner.downgrade(), search.downgrade(), outer.downgrade());
        Rc::new(move |s| {
            if m.page.get().is_some() {
                open(None);
            }
            let r = ItemRef::of(s);
            let listed = *m.filter.borrow() != Filter::Watchtower && m.items.borrow().iter().any(|i| ItemRef::of(i) == r);
            if !listed {
                m.query.borrow_mut().clear();
                if let Some(s) = search_w.upgrade() {
                    s.set_text("");
                }
                *m.filter.borrow_mut() = if s.trashed > 0 {
                    Filter::Trash
                } else if s.archived {
                    Filter::Archive
                } else {
                    Filter::All
                };
            }
            *auto.borrow_mut() = None;
            *m.open_version.borrow_mut() = None;
            m.picked.borrow_mut().clear();
            *m.selected.borrow_mut() = Some(r);
            if let Some(o) = outer_w.upgrade().filter(|o| o.is_collapsed()) {
                o.set_show_sidebar(false);
            }
            m.reload();
            if let Some(i) = inner_w.upgrade() {
                i.set_show_content(true);
            }
        })
    };

    // One of Watchtower's lists, from an item's note or a count on the card. The whole list: the search is over.
    let show_finding: Rc<dyn Fn(Option<Finding>)> = {
        let (m, open) = (model.clone(), open.clone());
        let (inner_w, search_w, outer_w) = (inner.downgrade(), search.downgrade(), outer.downgrade());
        Rc::new(move |f| {
            if m.page.get().is_some() {
                open(None);
            }
            m.query.borrow_mut().clear();
            if let Some(s) = search_w.upgrade() {
                s.set_text("");
            }
            *m.filter.borrow_mut() = Filter::Watchtower;
            m.picked.borrow_mut().clear();
            *want_list.borrow_mut() = Some(f);
            if let Some(o) = outer_w.upgrade().filter(|o| o.is_collapsed()) {
                o.set_show_sidebar(false);
            }
            if let Some(i) = inner_w.upgrade() {
                i.set_show_content(false);
            }
            m.search();
            m.breaches_wanted();
        })
    };

    // The search, shown and focused: typing, or Ctrl+F, in an empty list's place or on the item's page when folded.
    let find: Rc<dyn Fn()> = {
        let (m, content, inner, search) = (Rc::downgrade(model), content.downgrade(), inner.downgrade(), search.downgrade());
        Rc::new(move || {
            let (Some(s), Some(m)) = (search.upgrade(), m.upgrade()) else { return };
            if m.page.get().is_none()
                && let Some(c) = content.upgrade()
            {
                c.set_visible_child_name("items");
            }
            if let Some(i) = inner.upgrade().filter(|i| i.is_collapsed() && i.shows_content()) {
                i.set_show_content(false);
            }
            s.grab_focus();
            s.set_position(-1);
        })
    };

    {
        // Weak: the panes hold these lists, and a lock must free them (and the secrets they show).
        let (m, filters, filling, outer, inner, open) = (model.clone(), filters.clone(), filling.clone(), outer.downgrade(), inner.downgrade(), Rc::downgrade(&open));
        // Return on a page's row goes into the page (Tab walks the sidebar's rows).
        let (filters2, page_host2) = (filters.clone(), page_host.downgrade());
        let (m2, open2, outer2, inner2) = (model.clone(), open.clone(), outer.clone(), inner.clone());
        sidebar_list.connect_row_activated(move |_, row| {
            let nav = filters2.borrow().get(row.index() as usize).cloned();
            match nav {
                Some(Nav::Fold(f)) => {
                    // After the press is over: it draws the rows again, this one too.
                    let m = m2.clone();
                    glib::idle_add_local_once(move || m.toggle_fold(f));
                }
                Some(Nav::Account(id)) => {
                    if let Some(k) = m2.known_one(&id) {
                        crate::settings::settings(row, &m2, Some(&k));
                    }
                }
                Some(Nav::NewVault(id)) => {
                    let (m, open, outer, inner) = (m2.clone(), open2.clone(), outer2.clone(), inner2.clone());
                    crate::settings::name_dialog(row, t("New vault"), t("Create"), "", Some(vec![(id, String::new())]), move |a, name| {
                        let (open, outer, inner) = (open.clone(), outer.clone(), inner.clone());
                        // Made: its list, not the page that was open, nor the sidebar over it in a narrow window.
                        m.create_vault(&a, &name, move |m, _| {
                            if m.page.get().is_some()
                                && let Some(open) = open.upgrade()
                            {
                                open(None);
                            }
                            if let Some(outer) = outer.upgrade().filter(|o| o.is_collapsed()) {
                                outer.set_show_sidebar(false);
                            }
                            if let Some(inner) = inner.upgrade() {
                                inner.set_show_content(false);
                            }
                        });
                    });
                }
                Some(Nav::Page(_) | Nav::People(_)) => {
                    if let Some(p) = page_host2.upgrade() {
                        p.child_focus(gtk::DirectionType::TabForward);
                    }
                }
                _ => {}
            }
        });
        sidebar_list.connect_row_selected(move |_, row| {
            let (Some(outer), Some(inner), Some(open)) = (outer.upgrade(), inner.upgrade(), open.upgrade()) else { return };
            if filling.get() {
                return;
            }
            let Some(row) = row else { return };
            // Not borrowed while it runs: opening a page draws the sidebar again.
            let nav = filters.borrow().get(row.index() as usize).cloned();
            let f = match nav {
                Some(Nav::Items(f)) => f,
                Some(Nav::Page(p)) => {
                    if m.page.get() != Some(p) {
                        open(Some(p));
                    }
                    return;
                }
                Some(Nav::People(a)) => {
                    if m.page.get() != Some(Page::People) || *m.people_account.borrow() != a {
                        *m.people_account.borrow_mut() = a;
                        open(Some(Page::People));
                    }
                    return;
                }
                _ => return,
            };
            let was_page = m.page.get().is_some();
            if was_page {
                open(None);
            }
            if *m.filter.borrow() == f && !was_page {
                return;
            }
            let (watchtower, nearby) = (f == Filter::Watchtower, f == Filter::Nearby);
            *m.filter.borrow_mut() = f;
            *m.selected.borrow_mut() = None;
            if outer.is_collapsed() {
                outer.set_show_sidebar(false);
            }
            inner.set_show_content(false);
            m.reload();
            if watchtower {
                m.breaches_wanted();
            }
            if nearby {
                m.look_nearby();
            }
        });
    }
    {
        let (m, refs, filling, fd, inner_w) = (model.clone(), refs.clone(), filling.clone(), fill_detail.clone(), inner.downgrade());
        let (auto, auto2) = (auto.clone(), auto.clone());
        // `last_item` reaches the disk a moment after the selection settles, not on each arrow key.
        let saving = Rc::new(std::cell::Cell::new(false));
        list.connect_selected_rows_changed(move |list| {
            if filling.get() {
                return;
            }
            let mut picked: Vec<ItemRef> = vec![];
            for row in list.selected_rows() {
                if let Some(r) = refs.borrow().get(row.index() as usize).filter(|r| !r.item.is_empty())
                    && !picked.contains(r)
                {
                    picked.push(r.clone());
                }
            }
            *auto.borrow_mut() = None;
            if picked.is_empty() {
                // Unselected (Ctrl+click on the last one, Ctrl+Shift+A): nothing the list doesn't show stays selected.
                // Then, side by side, the list picks one again, as it does on any redraw.
                *m.selected.borrow_mut() = None;
                m.picked.borrow_mut().clear();
                // Weakly, and only if it's still empty: the list holds this handler, and a lock must free them.
                let (m, inner_w) = (Rc::downgrade(&m), inner_w.clone());
                glib::idle_add_local_once(move || {
                    if let Some(m) = m.upgrade()
                        && m.selected.borrow().is_none()
                        && m.picked.borrow().is_empty()
                        && inner_w.upgrade().is_some_and(|i| !i.is_collapsed())
                    {
                        m.changed();
                    }
                });
            } else if picked.len() == 1 {
                let r = picked.remove(0);
                if m.settings.borrow().last_item != r.key() {
                    m.settings.borrow_mut().last_item = r.key();
                    if !saving.replace(true) {
                        let (m, saving) = (m.clone(), saving.clone());
                        glib::timeout_add_local_once(std::time::Duration::from_secs(2), move || {
                            saving.set(false);
                            m.save_settings();
                        });
                    }
                }
                *m.selected.borrow_mut() = Some(r);
                m.picked.borrow_mut().clear();
                // Picked beside the list: it stays open when the window narrows into one page.
                if let Some(i) = inner_w.upgrade().filter(|i| !i.is_collapsed()) {
                    i.set_show_content(true);
                }
            } else {
                *m.selected.borrow_mut() = None;
                *m.picked.borrow_mut() = picked;
            }
            fd();
        });
        // Near the end of the rows drawn: the next `PAGE` of them. Weakly: the list holds these, and a lock must free them.
        // Also as the list's height changes: a window taller than the rows drawn never scrolls.
        let pending = Rc::new(std::cell::Cell::new(false));
        let (mw, lim, mo) = (Rc::downgrade(model), limit.clone(), more.clone());
        let grow = Rc::new(move |a: &gtk::Adjustment| {
            if !mo.get() || pending.get() || a.value() + 2.0 * a.page_size() < a.upper() {
                return;
            }
            pending.set(true);
            let (mw, lim, pending) = (mw.clone(), lim.clone(), pending.clone());
            glib::idle_add_local_once(move || {
                pending.set(false);
                lim.set(lim.get() + PAGE);
                if let Some(m) = mw.upgrade() {
                    m.changed();
                }
            });
        });
        let adj = list_sw.vadjustment();
        let g = grow.clone();
        // Back at the top, the rows start from the first again.
        let (mw, lim, fr) = (Rc::downgrade(model), limit.clone(), from.clone());
        adj.connect_value_changed(move |a| {
            if a.value() > 0.0 || fr.take().is_none() {
                return g(a);
            }
            lim.set(PAGE);
            let mw = mw.clone();
            glib::idle_add_local_once(move || mw.upgrade().iter().for_each(|m| m.changed()));
        });
        adj.connect_changed(move |a| grow(a));
        // Ctrl+A (the list's own, the search's, the window's): every row first, so a move or delete takes every match.
        let (mw, lim, mo, fr) = (Rc::downgrade(model), limit.clone(), more.clone(), from.clone());
        list.connect_select_all(move |_| {
            if mo.get() {
                fr.take();
                lim.set(usize::MAX);
                if let Some(m) = mw.upgrade() {
                    m.changed();
                }
            }
        });
        // Clicks select (Ctrl adds or removes, Shift selects a range): with GTK's activate-on-single-click, a click in a
        // list of many only ever adds. Return or a double click opens just that row's item.
        list.set_activate_on_single_click(false);
        let inner2 = inner.downgrade();
        list.connect_row_activated(move |l, row| {
            // Opened by a person: it stays when the panes fold.
            *auto2.borrow_mut() = None;
            // A double click's second press activates without selecting: opening a row selects just it.
            if row.is_selectable() && (l.selected_rows().len() > 1 || !row.is_selected()) {
                select_only(l, row);
            }
            if let Some(i) = inner2.upgrade() {
                i.set_show_content(true);
            }
        });
        // Folded into one page, a plain click opens the item, as it did.
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let inner2 = inner.downgrade();
        // On release over the row the press was on (not a drag or a scroll), and not on one of its buttons (copy, Change).
        let pressed: Rc<std::cell::Cell<i32>> = Rc::new(std::cell::Cell::new(-1));
        let (p, l) = (pressed.clone(), list.downgrade());
        click.connect_pressed(move |_, _, _, y| p.set(l.upgrade().and_then(|l| l.row_at_y(y as i32)).map_or(-1, |r| r.index())));
        let l = list.downgrade();
        click.connect_released(move |g, n, x, y| {
            let plain = !g.current_event_state().intersects(gtk::gdk::ModifierType::CONTROL_MASK | gtk::gdk::ModifierType::SHIFT_MASK);
            let (Some(inner), Some(l)) = (inner2.upgrade(), l.upgrade()) else { return };
            let Some(row) = l.row_at_y(y as i32).filter(|r| r.is_selectable() && r.index() == pressed.get()) else { return };
            let on_button = l.pick(x, y, gtk::PickFlags::INSENSITIVE).and_then(|w| w.ancestor(gtk::Button::static_type())).is_some_and(|b| b.is_ancestor(&row));
            if n == 1 && plain && inner.is_collapsed() && !on_button {
                // After the list's own release handler has selected it: activating narrows any selection left (a
                // touch toggles) to this row and opens it.
                glib::idle_add_local_once(move || row.emit_activate());
            }
        });
        list.add_controller(click);
    }
    {
        // A row dragged onto a vault in the sidebar moves there, with the rest of the selection when it's one of them.
        // GTK starts the drag only once the pointer has moved a few pixels, so clicks select and open as before.
        let drag = gtk::DragSource::new();
        drag.set_actions(gtk::gdk::DragAction::MOVE);
        let chip: Rc<RefCell<String>> = Rc::default();
        let swipe_refs = refs.clone();
        let (m, refs, l, chip2, outer_w) = (model.clone(), refs.clone(), list.downgrade(), chip.clone(), outer.downgrade());
        drag.connect_prepare(move |d, x, y| {
            let l = l.upgrade()?;
            // A finger across a row swipes it (below).
            if d.current_event_device().is_some_and(|dev| dev.source() == gtk::gdk::InputSource::Touchscreen) {
                return None;
            }
            // Recently Deleted's items restore rather than move; and only with the vaults on screen to drop them on.
            if *m.filter.borrow() == Filter::Trash || outer_w.upgrade().is_none_or(|o| o.is_collapsed()) {
                return None;
            }
            let row = l.row_at_y(y as i32).filter(|r| r.is_selectable())?;
            // Not from its buttons (copy, Change).
            if l.pick(x, y, gtk::PickFlags::DEFAULT).and_then(|w| w.ancestor(gtk::Button::static_type())).is_some_and(|b| b.is_ancestor(&row)) {
                return None;
            }
            let r = refs.borrow().get(row.index() as usize).filter(|r| !r.item.is_empty())?.clone();
            let picked = m.picked.borrow().clone();
            let rs = if picked.len() > 1 && picked.contains(&r) { picked } else { vec![r] };
            // As Move to vault…: view-only vaults' items stay.
            if !rs.iter().any(|r| m.can_write(&r.account, &r.vault)) {
                return None;
            }
            *chip2.borrow_mut() = match rs.as_slice() {
                [one] => m.items.borrow().iter().find(|i| ItemRef::of(i) == *one).map(|i| i.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| t("Untitled").into()),
                _ => tf("{n} items", &[("n", &rs.len())]),
            };
            Some(gtk::gdk::ContentProvider::for_value(&Dragged(rs).to_value()))
        });
        // Under the pointer: the item's title, or how many.
        drag.connect_drag_begin(move |_, d| {
            let l = label(&chip.borrow(), &["drag-chip"]);
            l.set_ellipsize(pango::EllipsizeMode::End);
            l.set_max_width_chars(32);
            gtk::DragIcon::for_drag(d).set_child(Some(&l));
        });
        list.add_controller(drag);

        // Swipe actions on a touch screen, as on phones (UI.md "Home"): a row swiped right copies its password, left
        // offers Favorite, Archive and Delete (Restore in Recently Deleted). A swipe that's mostly up or down scrolls.
        // On the scrolled window, before its own touch drag (which scrolls, and claims the touch after 8 px in any
        // direction): a mostly sideways move claims it first, a mostly up-or-down one leaves it to scroll.
        let swipe = gtk::GestureDrag::new();
        swipe.set_touch_only(true);
        swipe.set_propagation_phase(gtk::PropagationPhase::Capture);
        // The row, its item, and what a swipe right (copy) and left (actions) may do there.
        let at: Rc<RefCell<Option<(gtk::ListBoxRow, ItemSummary, bool, bool)>>> = Rc::default();
        let swiping = Rc::new(std::cell::Cell::new(false));
        let (a, r, l, scw, m) = (at.clone(), swipe_refs, list.downgrade(), list_sw.downgrade(), model.clone());
        swipe.connect_drag_begin(move |_, x, y| {
            *a.borrow_mut() = None;
            let (Some(l), Some(scw)) = (l.upgrade(), scw.upgrade()) else { return };
            let Some(p) = scw.compute_point(&l, &gtk::graphene::Point::new(x as f32, y as f32)) else { return };
            let Some(row) = l.row_at_y(p.y() as i32).filter(|r| r.is_selectable()) else { return };
            let Some(rf) = r.borrow().get(row.index() as usize).filter(|r| !r.item.is_empty()).cloned() else { return };
            let Some(s) = m.items.borrow().iter().find(|i| ItemRef::of(i) == rf).cloned() else { return };
            let (copy, act) = (s.has_password && s.trashed == 0, m.can_write(&rf.account, &rf.vault));
            *a.borrow_mut() = Some((row, s, copy, act));
        });
        let (a, sw) = (at.clone(), swiping.clone());
        swipe.connect_drag_update(move |g, dx, dy| {
            let Some((row, copy, act)) = a.borrow().as_ref().map(|(r, _, c, x)| (r.clone(), *c, *x)) else { return };
            if !sw.get() {
                if dx.abs() > 6.0 && dx.abs() > dy.abs() * 2.0 {
                    sw.set(true);
                    g.set_state(gtk::EventSequenceState::Claimed);
                } else if dy.abs() > 6.0 {
                    g.set_state(gtk::EventSequenceState::Denied);
                }
                return;
            }
            // Only toward what it can do there: no password to copy, or a vault you can only view, doesn't move.
            let dx = if dx > 0.0 && copy || dx < 0.0 && act { dx } else { 0.0 };
            if let Some(c) = row.child() {
                c.set_margin_start(dx.max(0.0) as i32);
                c.set_margin_end((-dx).max(0.0) as i32);
            }
            let to = swipe_to(dx, row.width() as f64);
            for (class, on) in [("swipe-copy", to == Swipe::Copy), ("swipe-actions", to == Swipe::Actions)] {
                if on { row.add_css_class(class) } else { row.remove_css_class(class) }
            }
        });
        let (m, l) = (model.clone(), list.downgrade());
        swipe.connect_drag_end(move |_, dx, _| {
            let was = swiping.replace(false);
            let Some((row, s, copy, act)) = at.borrow_mut().take() else { return };
            if let Some(c) = row.child() {
                c.set_margin_start(0);
                c.set_margin_end(0);
            }
            row.remove_css_class("swipe-copy");
            row.remove_css_class("swipe-actions");
            match swipe_to(dx, row.width() as f64) {
                Swipe::Copy if was && copy => m.copy_field(&ItemRef::of(&s), "password"),
                Swipe::Actions if was && act => {
                    if let Some(l) = l.upgrade() {
                        row_actions(&m, &l, &row, &s);
                    }
                }
                _ => {}
            }
        });
        list_sw.add_controller(swipe);

        // Only vaults you can write to take them, and not one they're all in already; the one under the pointer lights up.
        let (m, filters, sl) = (model.clone(), filters.clone(), sidebar_list.downgrade());
        let vault_at = move |y: f64, d: Option<&Dragged>| -> Option<(gtk::ListBoxRow, plaintext_ffi::VaultInfo)> {
            let row = sl.upgrade()?.row_at_y(y as i32)?;
            let Some(Nav::Items(Filter::Vault(a, v))) = filters.borrow().get(row.index() as usize).cloned() else { return None };
            if !m.can_write(&a, &v) || d.is_some_and(|d| d.0.iter().all(|r| r.account == a && r.vault == v)) {
                return None;
            }
            Some((row, m.vault(&a, &v)?))
        };
        let drop = gtk::DropTarget::new(Dragged::static_type(), gtk::gdk::DragAction::MOVE);
        drop.set_preload(true);
        let (va, sl) = (vault_at.clone(), sidebar_list.downgrade());
        drop.connect_motion(move |t, _, y| {
            let Some(sl) = sl.upgrade() else { return gtk::gdk::DragAction::empty() };
            let d = t.value().and_then(|v| v.get::<Dragged>().ok());
            match va(y, d.as_ref()) {
                Some((row, _)) => {
                    sl.drag_highlight_row(&row);
                    gtk::gdk::DragAction::MOVE
                }
                None => {
                    sl.drag_unhighlight_row();
                    gtk::gdk::DragAction::empty()
                }
            }
        });
        let sl = sidebar_list.downgrade();
        drop.connect_leave(move |_| {
            if let Some(sl) = sl.upgrade() {
                sl.drag_unhighlight_row();
            }
        });
        let (m, sl) = (model.clone(), sidebar_list.downgrade());
        drop.connect_drop(move |_, v, _, y| {
            let Some(sl) = sl.upgrade() else { return false };
            sl.drag_unhighlight_row();
            let Ok(d) = v.get::<Dragged>() else { return false };
            let Some((_, to)) = vault_at(y, Some(&d)) else { return false };
            // After the drop has finished: the move's dialog shouldn't start inside the drag. Not after a lock meanwhile.
            let (m, w, e) = (m.clone(), sl.root().and_downcast::<gtk::Window>(), m.epoch());
            glib::idle_add_local_once(move || {
                if m.epoch() != e {
                    return;
                }
                match <[ItemRef; 1]>::try_from(d.0) {
                    Ok([one]) => move_one(&m, one, &to),
                    Err(rs) => {
                        if let Some(w) = w {
                            move_many(w.upcast_ref(), &m, rs, &to);
                        }
                    }
                }
            });
            true
        });
        sidebar_list.add_controller(drop);
    }
    {
        // A tag's menu: a right-click, a long press, or the Menu key (Shift+F10) on its row.
        let (m, filters, sl) = (model.clone(), filters.clone(), sidebar_list.downgrade());
        let menu = Rc::new(move |row: &gtk::ListBoxRow| -> bool {
            let Some(Nav::Items(Filter::Tag(tag))) = filters.borrow().get(row.index() as usize).cloned() else { return false };
            let Some(l) = sl.upgrade() else { return false };
            tag_menu(&m, &l, row, &tag);
            true
        });
        let right = gtk::GestureClick::new();
        right.set_button(3);
        let (mn, sl) = (menu.clone(), sidebar_list.downgrade());
        right.connect_pressed(move |g, _, _, y| {
            if let Some(row) = sl.upgrade().and_then(|l| l.row_at_y(y as i32))
                && mn(&row)
            {
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        sidebar_list.add_controller(right);
        let long = gtk::GestureLongPress::new();
        long.set_touch_only(true);
        let (mn, sl) = (menu.clone(), sidebar_list.downgrade());
        long.connect_pressed(move |g, _, y| {
            if let Some(row) = sl.upgrade().and_then(|l| l.row_at_y(y as i32))
                && mn(&row)
            {
                g.set_state(gtk::EventSequenceState::Claimed);
            }
        });
        sidebar_list.add_controller(long);
        let keys = gtk::EventControllerKey::new();
        let sl = sidebar_list.downgrade();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let asked = key == gtk::gdk::Key::Menu || (key == gtk::gdk::Key::F10 && mods.contains(gtk::gdk::ModifierType::SHIFT_MASK));
            match sl.upgrade().and_then(|l| l.focus_child().and_downcast::<gtk::ListBoxRow>()) {
                Some(row) if asked && menu(&row) => glib::Propagation::Stop,
                _ => glib::Propagation::Proceed,
            }
        });
        sidebar_list.add_controller(keys);
    }
    {
        let (m, top) = (model.clone(), want_top.clone());
        search.connect_search_changed(move |s| {
            *m.query.borrow_mut() = s.text().to_string();
            // Cleared, the item found stays.
            top.set(!s.text().is_empty());
            m.search();
        });
        // Escape: back from an earlier version, else to one item when there are several, else the search is cleared.
        let (l, mw, bw, iw) = (list.downgrade(), Rc::downgrade(model), bin.downgrade(), inner.downgrade());
        search.connect_stop_search(move |s| {
            if (on_item(&iw) && mw.upgrade().is_some_and(|m| crate::history::close(&m))) || l.upgrade().is_some_and(|l| to_one(&l)) {
                return;
            }
            if !s.text().is_empty() {
                s.set_text("");
            } else if let Some(m) = mw.upgrade().filter(|m| m.items.borrow().is_empty() && *m.filter.borrow() != Filter::Watchtower) {
                // Ctrl+F showed the list in place of an empty state: back to it, the keyboard with it.
                if let Some(r) = s.root() {
                    r.set_focus(None::<&gtk::Widget>);
                }
                m.redraw();
                // Somewhere typing reaches the search again.
                if let Some(b) = bw.upgrade() {
                    b.child_focus(gtk::DirectionType::TabForward);
                }
            }
        });
        // ↓ from the search field goes into the list, at the selected row. Ctrl+A there selects the matches, not the
        // search's text: caught before the field's own shortcut.
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let l = list.downgrade();
        keys.connect_key_pressed(move |_, key, _, mods| {
            let Some(l) = l.upgrade() else { return glib::Propagation::Proceed };
            let mods = mods & gtk::accelerator_get_default_mod_mask();
            // Where the list takes no selection of many (Recently Deleted, an empty list), the text's own.
            if matches!(key, gtk::gdk::Key::a | gtk::gdk::Key::A)
                && mods == gtk::gdk::ModifierType::CONTROL_MASK
                && l.selection_mode() == gtk::SelectionMode::Multiple
                && (0..).map_while(|i| l.row_at_index(i)).any(|r| r.is_selectable())
            {
                l.emit_select_all();
                return glib::Propagation::Stop;
            }
            if key != gtk::gdk::Key::Down || !mods.is_empty() {
                return glib::Propagation::Proceed;
            }
            let row = l.selected_rows().into_iter().next().or_else(|| (0..).map_while(|i| l.row_at_index(i)).find(|r| r.is_selectable()));
            match row {
                Some(r) => {
                    r.grab_focus();
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        search.add_controller(keys);
        // Escape anywhere in the window (the list, the item pane's buttons) goes back to one item, else clears the search.
        // Not on a page (the Inbox, say): its Escape is its own.
        let keys = gtk::EventControllerKey::new();
        let (l, se, mw, iw) = (list.downgrade(), search.downgrade(), Rc::downgrade(model), inner.downgrade());
        keys.connect_key_pressed(move |_, key, _, mods| {
            if key != gtk::gdk::Key::Escape || !(mods & gtk::accelerator_get_default_mod_mask()).is_empty() || mw.upgrade().is_none_or(|m| m.page.get().is_some()) {
                return glib::Propagation::Proceed;
            }
            // An earlier version open goes back to the item first.
            if (on_item(&iw) && mw.upgrade().is_some_and(|m| crate::history::close(&m))) || l.upgrade().is_some_and(|l| to_one(&l)) {
                return glib::Propagation::Stop;
            }
            match se.upgrade().filter(|s| !s.text().is_empty()) {
                Some(s) => {
                    s.set_text("");
                    glib::Propagation::Stop
                }
                None => glib::Propagation::Proceed,
            }
        });
        bin.add_controller(keys);
        // Typing anywhere in the window (not in a field) searches: the letters go to the search, and so does the focus.
        search.set_key_capture_widget(Some(&bin));
        // Typed into from elsewhere (an empty list's place, a folded item page): shown and focused. Every change, not
        // just the first letter, as the search may already hold some.
        let f = find.clone();
        search.connect_changed(move |s| {
            if !s.text().is_empty() && !s.state_flags().contains(gtk::StateFlags::FOCUS_WITHIN) {
                f();
            }
        });
        // Return in the search field opens the first item it lists.
        let l = list.downgrade();
        search.connect_activate(move |_| {
            let Some(l) = l.upgrade() else { return };
            if let Some(r) = (0..).map_while(|i| l.row_at_index(i)).find(|r| r.is_selectable()) {
                select_only(&l, &r);
                r.grab_focus();
                // Narrow, that opens the item too.
                r.emit_activate();
            }
        });
    }
    {
        // Folded into one page or unfolded: the selection follows (`beside` in fill_list).
        let (fl, fd) = (fill_list.clone(), fill_detail.clone());
        inner.connect_collapsed_notify(move |_| {
            // Not in the middle of the window's layout.
            let (fl, fd) = (fl.clone(), fd.clone());
            glib::idle_add_local_once(move || {
                fl();
                fd();
            });
        });
    }
    refresh();
    ui::focus_when_shown(&bin, &search);
    Home { root: bin.upcast(), search, refresh, open, find, show, show_finding, list, model: model.clone(), inner }
}

/// The arrow of what folds in the sidebar.
fn fold_icon(open: bool) -> &'static str {
    if open { "pan-down-symbolic" } else { "pan-end-symbolic" }
}

/// The item pane's narrowest beside a list dragged wide (px).
const ITEM_MIN: f64 = 360.0;
/// The item list's rows drawn at a time (`fill_list`): screens' worth, few enough to add or take out in milliseconds.
pub const PAGE: usize = 60;

/// The first row drawn of `len`, to have row `at` in view: all of them from the first, or, far down, from `at` on (and
/// no fewer than `PAGE`), since thousands of rows take seconds to draw.
fn first_row(at: usize, len: usize) -> usize {
    if at > 3 * PAGE { at.min(len.saturating_sub(PAGE)) } else { 0 }
}

/// The list's width beside the item (px), in panes `total` wide: as last dragged, else a quarter of them between `min`
/// and `dflt`; never under `min`, nor so wide the item pane gets under `ITEM_MIN`.
fn list_width(saved: f64, total: f64, min: f64, dflt: f64) -> f64 {
    let want = if saved > 0.0 { saved } else { (total * 0.25).clamp(min, dflt) };
    want.min(total - ITEM_MIN).max(min)
}

/// Items dragged from the list onto a vault in the sidebar: a type of this app's own, so they drop nowhere else.
#[derive(Clone, glib::Boxed)]
#[boxed_type(name = "PlaintextDraggedItems")]
struct Dragged(Vec<ItemRef>);

fn gio_menu() -> gtk::gio::Menu {
    let menu = gtk::gio::Menu::new();
    let s1 = gtk::gio::Menu::new();
    s1.append(Some(t("New item")), Some("win.new-item"));
    s1.append(Some(t("Import…")), Some("win.import"));
    s1.append(Some(t("Select All")), Some("win.select-all"));
    s1.append(Some(t("Sync now")), Some("win.sync"));
    menu.append_section(None, &s1);
    let s2 = gtk::gio::Menu::new();
    s2.append(Some(t("Settings")), Some("win.settings"));
    s2.append(Some(t("Lock")), Some("win.lock"));
    menu.append_section(None, &s2);
    let s3 = gtk::gio::Menu::new();
    s3.append(Some(t("Send Feedback…")), Some("win.feedback"));
    s3.append(Some(t("Keyboard Shortcuts")), Some("win.show-help-overlay"));
    s3.append(Some(t("About Plaintext")), Some("win.about"));
    s3.append(Some(t("Quit")), Some("app.quit"));
    menu.append_section(None, &s3);
    menu
}

/// The item pane's other contents, under a header bar with no title (the window's buttons, and Back when folded).
fn in_pane(w: &impl IsA<gtk::Widget>) -> gtk::Widget {
    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_title(false);
    tv.add_top_bar(&header);
    tv.set_content(Some(w));
    tv.upcast()
}

fn status(icon: &str, title: &str, description: &str) -> adw::StatusPage {
    let s = adw::StatusPage::new();
    s.set_icon_name(Some(icon));
    s.set_title(title);
    s.set_description(Some(&glib::markup_escape_text(description)));
    s
}

/// Where a touch swipe across a list row ends up, by how far it went (px) in a row this wide.
#[derive(Debug, PartialEq)]
enum Swipe {
    /// Right, past a third of the row (at least 80 px): copy the password.
    Copy,
    /// Left as far: the row's actions.
    Actions,
    /// Less: it springs back.
    Back,
}

fn swipe_to(dx: f64, width: f64) -> Swipe {
    let far = (width / 3.0).max(80.0);
    match dx {
        d if d >= far => Swipe::Copy,
        d if d <= -far => Swipe::Actions,
        _ => Swipe::Back,
    }
}

/// A row swiped to the left: Favorite, Archive and Delete, or Restore in Recently Deleted, by the row.
fn row_actions(model: &Rc<Model>, list: &gtk::ListBox, row: &gtk::ListBoxRow, s: &ItemSummary) {
    let r = ItemRef::of(s);
    let actions: Vec<(&str, &[&str], Box<dyn Fn(&Rc<Model>)>)> = if s.trashed > 0 {
        vec![(t("Restore"), &[], Box::new(move |m| m.restore(&r)))]
    } else {
        let (fav, arch, title) = (s.favorite, s.archived, s.title.clone());
        let (r1, r2, r3) = (r.clone(), r.clone(), r);
        vec![
            (if fav { t("Remove from Favorites") } else { t("Add to Favorites") }, &[], Box::new(move |m| m.set_flags(&r1, !fav, arch))),
            (if arch { t("Unarchive") } else { t("Archive") }, &[], Box::new(move |m| m.set_flags(&r2, fav, !arch))),
            (t("Delete"), &["error"], Box::new(move |m| m.delete(&r3, &title))),
        ]
    };
    let pop = gtk::Popover::new();
    let col = vbox(0);
    for (text, classes, f) in actions {
        let b = ui::button(text, &[&["flat"], classes].concat());
        b.set_halign(gtk::Align::Fill);
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        let (m, p) = (model.clone(), pop.downgrade());
        b.connect_clicked(move |_| {
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            f(&m);
        });
        col.append(&b);
    }
    pop.set_child(Some(&col));
    pop.set_position(gtk::PositionType::Left);
    popup_by(&pop, list, row);
}

/// Show `pop` pointing at `row`, on the scrolled window around its list: a sync that draws the list again replaces its
/// rows, not the menu. Not on the list itself, which can only take rows out: emptying it (a redraw, a lock) would
/// spin on a popover it can't remove.
fn popup_by(pop: &gtk::Popover, list: &gtk::ListBox, row: &gtk::ListBoxRow) {
    let on = list.ancestor(gtk::ScrolledWindow::static_type()).unwrap_or_else(|| row.clone().upcast());
    pop.set_parent(&on);
    if let Some(b) = row.compute_bounds(&on) {
        pop.set_pointing_to(Some(&gtk::gdk::Rectangle::new(b.x() as i32, b.y() as i32, b.width() as i32, b.height() as i32)));
    }
    // A lock drops the screen it's on, with it still up: it goes with its parent then, as the scrolled window only
    // takes out its own children. Otherwise it goes once closed, and so does that watch.
    let p = pop.downgrade();
    let watch: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::new(RefCell::new(Some(on.connect_destroy(move |_| {
        if let Some(p) = p.upgrade() {
            p.unparent();
        }
    }))));
    pop.connect_closed(move |p| {
        let (p, watch) = (p.clone(), watch.clone());
        glib::idle_add_local_once(move || {
            if let Some(on) = p.parent() {
                if let Some(id) = watch.take() {
                    on.disconnect(id);
                }
                p.unparent();
            }
        });
    });
    pop.popup();
}

/// A tag's menu in the sidebar: *Rename tag…* and *Remove tag…*, on every item that has it in every vault you can edit
/// (UI.md "Home").
fn tag_menu(model: &Rc<Model>, list: &gtk::ListBox, row: &gtk::ListBoxRow, tag: &str) {
    let pop = gtk::Popover::new();
    let col = vbox(0);
    for (text, remove) in [(t("Rename tag…"), false), (t("Remove tag…"), true)] {
        let b = ui::button(text, if remove { &["flat", "error"] } else { &["flat"] });
        b.set_halign(gtk::Align::Fill);
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        let (m, tag, p, l) = (model.clone(), tag.to_string(), pop.downgrade(), list.downgrade());
        b.connect_clicked(move |_| {
            // On the window: a sync may draw the sidebar again while the dialog is up.
            let Some(w) = l.upgrade().and_then(|l| l.root()) else { return };
            if let Some(p) = p.upgrade() {
                p.popdown();
            }
            let (m, from) = (m.clone(), tag.clone());
            if remove {
                let body = t("It comes off every item that has it. Each item keeps its earlier version in its history.");
                ui::confirm(&w, &tf("Remove the tag “{tag}”?", &[("tag", &tag)]), body, t("Remove tag"), move || m.retag(&from, None));
            } else {
                crate::settings::name_dialog(&w, t("Rename tag"), t("Rename"), &tag, None, move |_, to| m.retag(&from, Some(&to)));
            }
        });
        col.append(&b);
    }
    pop.set_child(Some(&col));
    popup_by(&pop, list, row);
}

/// An empty list's title and what to do about it.
fn empty_text(filter: &Filter, fix: Fix) -> (&'static str, &'static str) {
    match filter {
        Filter::Nearby => match fix {
            Fix::Looking => (t("Finding where you are…"), ""),
            Fix::Denied => (t("Plaintext can’t see where you are"), t("Allow location for Plaintext in this device’s settings, then try again. Nearby uses it only while it’s open, and Plaintext sends it nowhere.")),
            Fix::Failed => (t("Couldn’t find where you are"), t("Check that location is turned on for this device, then try again.")),
            Fix::Found => (t("Nothing nearby"), t("Items with a location within a kilometer of you show here.")),
        },
        Filter::Favorites => (t("No favorites yet"), t("Star an item to keep it here.")),
        Filter::Archive => (t("Nothing archived"), t("Archived items stay out of the way, but they're still here and in search.")),
        Filter::Trash => (t("Nothing deleted"), t("Deleted items stay here for 30 days.")),
        _ => (t("No items yet"), t("Add your first login, or import from 1Password or Bitwarden.")),
    }
}

fn empty_icon(filter: &Filter) -> &'static str {
    if *filter == Filter::Nearby { "mark-location-symbolic" } else { "dialog-password-symbolic" }
}

/// Nearby's *Look again*.
fn look_again(model: &Rc<Model>, pill: bool) -> gtk::Button {
    let b = if pill { ui::pill(t("Look again"), false) } else { ui::button(t("Look again"), &[]) };
    b.set_halign(gtk::Align::Center);
    let m = Rc::downgrade(model);
    b.connect_clicked(move |_| m.upgrade().into_iter().for_each(|m| m.look_nearby()));
    b
}

/// A search that found nothing: says so, and offers a new item with the search as its title.
fn nomatch_page(model: &Rc<Model>) -> adw::StatusPage {
    let s = status("system-search-symbolic", t("No matches"), "");
    let new = ui::pill(t("New item"), true);
    new.set_halign(gtk::Align::Center);
    let m = model.clone();
    new.connect_clicked(move |b| {
        let q = m.query.borrow().trim().to_string();
        editor::new_item(b, &m, &q);
    });
    s.set_child(Some(&new));
    s
}

/// `offer`: New item, where the item it makes would show (every item, a vault).
fn fill_nomatch(s: &adw::StatusPage, q: &str, offer: bool) {
    let q = q.trim();
    let d = if offer { tf("Nothing in this list matches “{query}”. New item starts one with that title.", &[("query", &q)]) } else { tf("Nothing in this list matches “{query}”.", &[("query", &q)]) };
    s.set_description(Some(&glib::markup_escape_text(&d)));
    if let Some(b) = s.child() {
        b.set_visible(offer);
    }
}

/// Where a new item shows up once saved: every item, or a vault you can add to.
fn offers_new(m: &Model) -> bool {
    match &*m.filter.borrow() {
        Filter::All => true,
        Filter::Vault(a, v) => m.can_write(a, v),
        _ => false,
    }
}

/// The sidebar's name for a kind of item.
fn kind_plural(kind: &str) -> String {
    match kind {
        "login" => t("Logins").into(),
        "password" => t("Passwords").into(),
        "note" => t("Secure Notes").into(),
        "card" => t("Payment Cards").into(),
        "identity" => t("Identities").into(),
        "document" => t("Documents").into(),
        "ssh_key" => t("SSH Keys").into(),
        "api_credential" => t("API Credentials").into(),
        "bank" => t("Bank Accounts").into(),
        "database" => t("Databases").into(),
        "server" => t("Servers").into(),
        "wifi" => t("Wi-Fi Networks").into(),
        "passport" => t("Passports").into(),
        "driver_license" => t("Driver Licenses").into(),
        "membership" => t("Memberships").into(),
        "crypto_wallet" => t("Crypto Wallets").into(),
        "software_license" => t("Software Licenses").into(),
        // Someone's own kind, or one newer than this app: its name (`every_kind_has_a_plural` catches it).
        k => kind_name(k),
    }
}

/// Back to one selected item from several: the focused row if it's one of them, else the first. False when there
/// weren't several.
fn to_one(list: &gtk::ListBox) -> bool {
    let rows = list.selected_rows();
    if rows.len() < 2 {
        return false;
    }
    let keep = list.focus_child().and_downcast::<gtk::ListBoxRow>().filter(|r| r.is_selected()).unwrap_or_else(|| rows[0].clone());
    select_only(list, &keep);
    true
}

/// Select `row` and no other, in two steps however many were selected (the empty step between them redraws nothing:
/// the selection handler's idle sees it set again). Left alone when it's already the only one, so its item isn't drawn
/// again (a revealed password stays).
fn select_only(list: &gtk::ListBox, row: &gtk::ListBoxRow) {
    if list.selected_rows().iter().any(|r| r != row) {
        list.unselect_all();
    }
    list.select_row(Some(row));
}

/// The row to select as the list is drawn (`rows` in list order, None for headings): the item selected before, else
/// (only while the item shows beside the list) the last one opened, else the first. As the search changes, the top match.
fn pick(rows: &[Option<ItemRef>], current: Option<&ItemRef>, last: &str, top: bool, beside: bool) -> Option<usize> {
    let at = |want: &dyn Fn(&ItemRef) -> bool| rows.iter().position(|r| r.as_ref().is_some_and(want));
    if !top && let Some(i) = current.and_then(|c| at(&|r| r == c)) {
        return Some(i);
    }
    if !beside {
        return None;
    }
    (!top).then(|| at(&|r| r.key() == last)).flatten().or_else(|| at(&|_| true))
}

/// The item pane with several items selected: how many, and what can be done to all of them.
fn many(model: &Rc<Model>, refs: &[ItemRef]) -> gtk::Widget {
    let s = status(
        "edit-select-all-symbolic",
        &tf("{n} items selected", &[("n", &refs.len())]),
        t("Ctrl+click adds or removes an item, and Shift+click selects a range. Escape goes back to one."),
    );
    let actions = hbox(10);
    actions.set_halign(gtk::Align::Center);
    let mv = ui::pill(t("Move to vault…"), true);
    let (m, rs) = (model.clone(), refs.to_vec());
    mv.connect_clicked(move |b| move_dialog(b.upcast_ref(), &m, rs.clone()));
    let del = ui::pill(t("Delete"), false);
    del.add_css_class("destructive-action");
    let (m, rs) = (model.clone(), refs.to_vec());
    del.connect_clicked(move |_| m.delete_many(rs.clone()));
    // Read-only vaults' items can be neither.
    let any = refs.iter().any(|r| model.can_write(&r.account, &r.vault));
    mv.set_sensitive(any);
    del.set_sensitive(any);
    let merge = ui::pill(t("Merge…"), false);
    let (m, rs) = (model.clone(), refs.to_vec());
    merge.connect_clicked(move |b| merge_dialog(b, &m, rs.clone()));
    let off = merge_ready(&merge, model, refs);
    actions.append(&mv);
    actions.append(&merge);
    actions.append(&del);
    let col = vbox(12);
    col.append(&actions);
    if let Some(why) = off {
        let l = label(&why, &["muted"]);
        l.set_wrap(true);
        l.set_halign(gtk::Align::Center);
        l.set_justify(gtk::Justification::Center);
        col.append(&l);
    }
    s.set_child(Some(&col));
    in_pane(&s)
}

/// Turns *Merge…* off for items that can't be merged, or while a merge runs; why, if it's about the items.
fn merge_ready(b: &gtk::Button, model: &Model, refs: &[ItemRef]) -> Option<String> {
    let off = model.merge_off(refs);
    b.set_tooltip_text(off.as_deref());
    // A vault two of your accounts share lists its items twice: one of those has nothing to merge with.
    let several = refs.iter().map(|r| &r.item).collect::<std::collections::HashSet<_>>().len() > 1;
    b.set_sensitive(several && off.is_none() && !model.is_running("items-merge"));
    off
}

/// A row of the item list, as `fill_list` plans it.
enum Row {
    Heading(&'static str),
    Item(ItemSummary),
    /// In a Watchtower group: why it's there, and its button.
    Watch(ItemSummary, String, WatchAct),
    /// Under a group of copies: its buttons, *Dismiss* for the ones in Duplicates.
    Copies(Vec<ItemSummary>, bool),
    /// In Reused passwords, over the items that share one: how many they are, and the first.
    Same(usize, String),
    /// At the end of Watchtower: whose lists it goes by, as their licence (CC BY 4.0) asks.
    Credit,
}

impl Row {
    fn item(&self) -> Option<ItemRef> {
        match self {
            Row::Heading(_) | Row::Copies(..) | Row::Same(..) | Row::Credit => None,
            Row::Item(s) | Row::Watch(s, ..) => Some(ItemRef::of(s)),
        }
    }

    /// Everything the row shows and does, so a row drawn before with the same key can stay.
    fn key(&self, m: &Model) -> String {
        let item = |s: &ItemSummary, sub: &str| {
            // Its tile asks for the website's icon only with the setting on.
            let icons = m.settings.borrow().site_icons;
            let flags = [s.favorite, s.has_username, s.has_password, s.has_totp, s.trashed > 0, icons].map(|b| if b { '1' } else { '0' });
            let flags: String = flags.iter().collect();
            format!("{}/{}/{}\u{1f}{}\u{1f}{sub}\u{1f}{}\u{1f}{}\u{1f}{flags}", s.account_id, s.vault_id, s.id, s.title, s.brand, s.icon_host)
        };
        match self {
            Row::Heading(t) => format!("h\u{1f}{t}"),
            Row::Item(s) => format!("i\u{1f}{}", item(s, &row_subtitle(m, s))),
            Row::Watch(s, sub, act) => {
                let act = if m.can_write(&s.account_id, &s.vault_id) { *act } else { WatchAct::None };
                format!("w\u{1f}{act:?}\u{1f}{}", item(s, sub))
            }
            Row::Copies(g, off) => format!("c\u{1f}{off}\u{1f}{}", g.iter().map(|i| item(i, &copy_text(i))).collect::<Vec<_>>().join("\u{1f}")),
            Row::Same(n, first) => format!("s\u{1f}{n}\u{1f}{first}"),
            Row::Credit => "credit".to_string(),
        }
    }

    fn make(&self, m: &Rc<Model>) -> gtk::ListBoxRow {
        match self {
            Row::Heading(text) => {
                let h = label(text, &["heading", "muted"]);
                h.set_margin_top(8);
                h.set_margin_start(6);
                let r = quiet_row();
                r.set_child(Some(&h));
                r
            }
            Row::Item(s) => item_row(m, s),
            Row::Watch(s, sub, act) => watch_row(m, s, sub, *act),
            Row::Copies(g, off) => copies_row(m, g, *off),
            Row::Same(n, _) => {
                let l = label(&tf("Same password in {n} items", &[("n", n)]), &["muted", "caption"]);
                l.set_margin_top(6);
                l.set_margin_start(6);
                let r = quiet_row();
                r.set_child(Some(&l));
                r
            }
            Row::Credit => {
                let r = quiet_row();
                let l = label("", &["muted", "caption"]);
                let text = t("The lists of breached sites and of sites that take passkeys come from Have I Been Pwned and 2factorauth (CC BY 4.0).");
                l.set_markup(&format!("{}\n<a href=\"https://haveibeenpwned.com\">haveibeenpwned.com</a> · <a href=\"https://passkeys.2fa.directory\">passkeys.2fa.directory</a>", glib::markup_escape_text(text)));
                l.set_margin_top(12);
                l.set_margin_bottom(12);
                l.set_margin_start(6);
                l.set_margin_end(6);
                l.connect_activate_link(|l, url| {
                    if let Some(w) = l.root().and_downcast::<gtk::Window>() {
                        ui::open_url(&w, url);
                    }
                    glib::Propagation::Stop
                });
                r.set_child(Some(&l));
                r
            }
        }
    }
}

/// A row that's neither an item nor opens anything.
fn quiet_row() -> gtk::ListBoxRow {
    let r = gtk::ListBoxRow::new();
    r.set_activatable(false);
    r.set_selectable(false);
    r
}

/// The line under an item's title in the list.
fn row_subtitle(model: &Model, s: &ItemSummary) -> String {
    let multi = model.accounts.borrow().len() > 1 || model.vaults.borrow().len() > 1;
    if s.trashed > 0 {
        tf("Deleted {date}", &[("date", &date_text(s.trashed))])
    } else if multi && *model.filter.borrow() == Filter::All && s.subtitle.is_empty() {
        vault_name(&s.vault_name).to_string()
    } else if let Some(meters) = model.near.borrow().meters.get(&ItemRef::of(s).key()) {
        let far = crate::location::distance_text(*meters);
        if s.subtitle.is_empty() { far } else { format!("{far} · {}", s.subtitle) }
    } else {
        s.subtitle.clone()
    }
}

/// A list row: monogram, title, the secondary line, and copy buttons on hover.
fn item_row(model: &Rc<Model>, s: &ItemSummary) -> gtk::ListBoxRow {
    let row = gtk::ListBoxRow::new();
    row.add_css_class("item-row");
    let h = hbox(12);
    h.set_margin_top(6);
    h.set_margin_bottom(6);
    h.append(&crate::icons::tile(model, &s.title, &s.brand, &s.account_id, &s.icon_host, 36, false));
    let v = vbox(2);
    v.set_hexpand(true);
    v.set_valign(gtk::Align::Center);
    let title = if s.title.is_empty() { t("Untitled") } else { &s.title }.to_string();
    let tl = label(&title, &["heading"]);
    tl.set_ellipsize(pango::EllipsizeMode::End);
    tl.set_wrap(false);
    v.append(&tl);
    // A title cut short says itself in full on hover.
    row.set_has_tooltip(true);
    let tw = tl.downgrade();
    row.connect_query_tooltip(move |_, _, _, _, tip| {
        let cut = tw.upgrade().is_some_and(|t| t.layout().is_ellipsized());
        if cut {
            tip.set_text(Some(&title));
        }
        cut
    });
    let sub = row_subtitle(model, s);
    if !sub.is_empty() {
        let l = label(&sub, &["muted", "caption"]);
        l.set_ellipsize(pango::EllipsizeMode::End);
        l.set_wrap(false);
        v.append(&l);
    }
    h.append(&v);
    if s.favorite {
        let star = gtk::Image::from_icon_name("starred-symbolic");
        star.add_css_class("accent");
        star.update_property(&[gtk::accessible::Property::Label(t("Favorite"))]);
        h.append(&star);
    }
    let r = ItemRef::of(s);
    // Shown on hover only, so the titles get the width otherwise (the copy shortcuts reach the selected item).
    let quick = hbox(0);
    quick.set_visible(false);
    for (show, icon, tip, which) in [
        (s.has_username, "avatar-default-symbolic", t("Copy username"), "username"),
        (s.has_password, "dialog-password-symbolic", t("Copy password"), "password"),
        (s.has_totp, "preferences-system-time-symbolic", t("Copy one-time code"), "totp"),
    ] {
        if show && s.trashed == 0 {
            let b = ui::icon_button(icon, tip);
            let (m, r) = (model.clone(), r.clone());
            b.connect_clicked(move |_| m.copy_field(&r, which));
            quick.append(&b);
        }
    }
    h.append(&quick);
    row.set_child(Some(&h));
    let hover = gtk::EventControllerMotion::new();
    let q1 = quick.clone();
    hover.connect_enter(move |_, _, _| q1.set_visible(true));
    hover.connect_leave(move |_| quick.set_visible(false));
    row.add_controller(hover);
    row
}

/// The item's page: its header actions and every field.
fn detail(model: &Rc<Model>, r: &ItemRef) -> (gtk::Widget, String) {
    let tv = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    // The item's title is in the pane.
    header.set_show_title(false);
    tv.add_top_bar(&header);
    let Ok(d) = model.core.item(r.account.clone(), r.vault.clone(), r.item.clone()) else {
        let s = adw::StatusPage::new();
        s.set_title(t("This item is no longer here."));
        tv.set_content(Some(&s));
        return (tv.upcast(), t("Item").into());
    };
    // An earlier version open (History): shown in its place while it's still kept.
    let open = model.open_version.borrow().clone();
    if let Some((_, at)) = open {
        match d.history.iter().position(|v| v.updated == at) {
            Some(i) => return (crate::history::version_page(model, r, &d, i), t("Version").into()),
            None => *model.open_version.borrow_mut() = None,
        }
    }
    let title = if d.title.is_empty() { t("Untitled").to_string() } else { d.title.clone() };
    let vault = model.vault(&r.account, &r.vault);
    let can_write = model.can_write(&r.account, &r.vault);
    let trashed = d.trashed > 0;
    let can_edit = can_write && !trashed;

    if trashed {
        if can_write {
            let restore = ui::button(t("Restore"), &[]);
            ui::busy_for(&restore, model, &r.busy_key(), "restore", t("Restoring"));
            let (m, rr) = (model.clone(), r.clone());
            restore.connect_clicked(move |_| m.restore(&rr));
            header.pack_end(&restore);
            let purge = ui::button(t("Delete for good"), &["destructive-action"]);
            ui::busy_for(&purge, model, &r.busy_key(), "purge", t("Deleting"));
            let (m, rr, title) = (model.clone(), r.clone(), title.clone());
            purge.connect_clicked(move |b| {
                let (m, rr) = (m.clone(), rr.clone());
                ui::confirm(
                    b,
                    &tf("Delete {title} for good?", &[("title", &title)]),
                    t("It's gone from every device, with its attachments and history. This can't be undone."),
                    t("Delete for good"),
                    move || m.delete_for_good(&rr),
                );
            });
            header.pack_end(&purge);
        }
    } else {
        let more = gtk::MenuButton::new();
        more.set_icon_name("view-more-symbolic");
        more.set_tooltip_text(Some(t("More actions")));
        // Its Move to vault… (or a version brought back from History) running: dots here.
        ui::busy_for(&more, model, &r.busy_key(), "move", "");
        let pop = gtk::Popover::new();
        let pv = vbox(0);
        let add_action = |text: &str, classes: &[&str], f: Box<dyn Fn(&gtk::Button)>| {
            let b = ui::button(text, &[&["flat"], classes].concat());
            b.set_halign(gtk::Align::Fill);
            let p = pop.downgrade();
            b.connect_clicked(move |b| {
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
                f(b);
            });
            pv.append(&b);
        };
        let (m, rr) = (model.clone(), r.clone());
        add_action(t("Copy item link"), &[], Box::new(move |_| m.copy_link(&rr)));
        // Its fields, never what's in them, to change and save: in its own vault when it can be, else where new items go.
        if let Some((a, v)) = if can_edit { Some((r.account.clone(), r.vault.clone())) } else { model.new_item_target() } {
            let (m, tpl, more2) = (model.clone(), plaintext_ffi::template_from_item(d.clone()), more.downgrade());
            add_action(
                t("Save as template"),
                &[],
                Box::new(move |_| {
                    if let Some(more) = more2.upgrade() {
                        crate::templates::editor(&more, &m, &a, &v, tpl.clone(), true, Rc::new(|| {}));
                    }
                }),
            );
        }
        if can_edit {
            let (m, rr) = (model.clone(), r.clone());
            let more2 = more.downgrade();
            add_action(
                t("Move to vault…"),
                &[],
                Box::new(move |_| {
                    if let Some(more) = more2.upgrade() {
                        move_dialog(more.upcast_ref(), &m, vec![rr.clone()])
                    }
                }),
            );
            let (m, rr, fav, arch) = (model.clone(), r.clone(), d.favorite, d.archived);
            add_action(if d.archived { t("Unarchive") } else { t("Archive") }, &[], Box::new(move |_| m.set_flags(&rr, fav, !arch)));
            let (m, rr, title) = (model.clone(), r.clone(), d.title.clone());
            add_action(t("Delete"), &["error"], Box::new(move |_| m.delete(&rr, &title)));
        }
        pop.set_child(Some(&pv));
        more.set_popover(Some(&pop));
        header.pack_end(&more);
        if can_edit {
            let edit = ui::icon_button("document-edit-symbolic", t("Edit"));
            edit.set_action_name(Some("win.edit"));
            header.pack_end(&edit);
        }
        let share = ui::icon_button("send-to-symbolic", t("Share"));
        let (m, rr, it) = (model.clone(), r.clone(), d.title.clone());
        share.connect_clicked(move |b| crate::sharing::share_item(b, &m, &rr, &it));
        header.pack_end(&share);
        let star = ui::icon_button(
            if d.favorite { "starred-symbolic" } else { "non-starred-symbolic" },
            if d.favorite { t("Remove from Favorites") } else { t("Add to Favorites") },
        );
        let (m, rr, fav, arch) = (model.clone(), r.clone(), d.favorite, d.archived);
        star.connect_clicked(move |_| m.set_flags(&rr, !fav, arch));
        header.pack_end(&star);
    }

    let body = vbox(12);
    let top = hbox(14);
    let brand = plaintext_ffi::item_brand(d.title.clone(), d.urls.clone(), d.kind.clone(), d.sections.clone());
    top.append(&crate::icons::tile(model, &d.title, &brand, &r.account, &crate::icons::host(model, r, &d.urls), 56, true));
    let tv2 = vbox(2);
    tv2.set_valign(gtk::Align::Center);
    let tl = label(&title, &["title-2"]);
    tl.set_selectable(true);
    tv2.append(&tl);
    let mut info = vec![];
    if let Some(v) = &vault {
        info.push(vault_name(&v.name).to_string());
    }
    info.push(kind_name(&d.kind));
    tv2.append(&label(&info.join(" · "), &["muted"]));
    top.append(&tv2);
    body.append(&top);
    if trashed {
        body.append(&label(&tf("Deleted {date}. It’s deleted for good 30 days after that.", &[("date", &date_text(d.trashed))]), &["muted"]));
    }
    // Each note, and the finding it's about: Dismiss takes off the ones that can be, where the item can be edited.
    let mut texts = vec![];
    if let Some(n) = model.breached.borrow().get(&r.key()) {
        texts.push((tf("This password appeared in {n} data breaches. Change it.", &[("n", n)]), None));
    }
    if let Some(w) = model.watch.borrow().iter().find(|w| w.account_id == r.account && w.vault_id == r.vault && w.id == r.item) {
        texts.extend(w.findings.iter().map(|f| {
            let text = match f {
                Finding::BreachedSite => tf("{site} had a data breach on {date}, after this password was set. Change it.", &[("site", &w.breach), ("date", &day_text(w.breach_day))]),
                Finding::Weak => t("This password is easy to guess. Change it.").to_string(),
                Finding::Reused => tf("This password is reused in {n} other items. Change it.", &[("n", &w.reused_with)]),
                Finding::Unsecured => t("This website address doesn't use https.").to_string(),
                Finding::Expiring if w.expired => tf("This expired on {date}. Update it, or archive it if you don’t need it any more.", &[("date", &day_text(w.expires))]),
                Finding::Expiring => tf("This expires on {date}.", &[("date", &day_text(w.expires))]),
                Finding::Duplicate => tf("This looks like a copy of {n} other items in this vault. Watchtower can merge them.", &[("n", &w.copies)]),
                Finding::NoTwoFactor => t("This site offers two-factor authentication. Add a one-time code.").to_string(),
                Finding::PasskeyAvailable => t("This site takes passkeys. You can make one in your account’s settings there.").to_string(),
            };
            (text, Some(*f))
        }));
    }
    if !texts.is_empty() {
        let notes = vbox(6);
        notes.add_css_class("card");
        let inner = vbox(6);
        inner.set_margin_top(12);
        inner.set_margin_bottom(12);
        inner.set_margin_start(12);
        inner.set_margin_end(12);
        for (text, finding) in texts {
            let l = label(&text, &["warning-note"]);
            let dismissable = |f: &Finding| can_edit && matches!(f, Finding::BreachedSite | Finding::Expiring | Finding::NoTwoFactor | Finding::PasskeyAvailable);
            let Some(f) = finding.filter(dismissable) else {
                inner.append(&l);
                if let Some(f @ (Finding::Reused | Finding::Duplicate)) = finding {
                    others(model, r, f, &inner);
                }
                continue;
            };
            let line = hbox(8);
            l.set_hexpand(true);
            line.append(&l);
            let b = ui::button(t("Dismiss"), &["flat"]);
            b.set_valign(gtk::Align::Center);
            b.set_tooltip_text(Some(if f == Finding::NoTwoFactor { t("Stop suggesting two-factor for this item, on every device") } else { t("Dismiss this for this item, on every device") }));
            let (m, rr, it) = (model.clone(), r.clone(), d.title.clone());
            b.connect_clicked(move |_| m.dismiss_finding(f, &rr, vec![rr.item.clone()], &it, true));
            line.append(&b);
            inner.append(&line);
        }
        notes.append(&inner);
        body.append(&notes);
    }
    fields(model, &d, &body);
    related(model, r, can_edit, &body);
    crate::files::attachments(model, r, &d, can_edit, &body);
    passkeys(model, r, can_edit, &body);
    if !d.password_history.is_empty() {
        let h = label(t("Password history"), &["heading"]);
        h.set_margin_top(8);
        body.append(&h);
        let g = boxed_list();
        for p in &d.password_history {
            g.append(&ui::field_row(model, &date_text(p.changed), &p.password, true, true, true));
        }
        body.append(&g);
    }
    crate::history::section(model, r, &d, &body);
    let dates = label(&tf("Created {created} · Updated {updated}", &[("created", &date_text(d.created)), ("updated", &date_text(d.updated))]), &["muted", "caption"]);
    dates.set_margin_top(12);
    body.append(&dates);
    tv.set_content(Some(&ui::page_body(&body, 640)));
    (tv.upcast(), title)
}

/// An item's fields as its page shows them, from the login's to its tags: the item's own or an earlier version's.
pub fn fields(model: &Rc<Model>, d: &ItemData, body: &gtk::Box) {
    if !d.username.is_empty() || !d.password.is_empty() || !d.totp.is_empty() || !d.urls.is_empty() {
        let g = boxed_list();
        if !d.username.is_empty() {
            g.append(&ui::field_row(model, t("Username"), &d.username, false, false, false));
        }
        if !d.password.is_empty() {
            g.append(&ui::field_row(model, t("Password"), &d.password, true, true, true));
        }
        if !d.totp.is_empty() {
            g.append(&ui::totp_row(model, &d.totp, t("One-time code")));
        }
        for u in &d.urls {
            g.append(&ui::url_row(model, t("Website"), u));
        }
        body.append(&g);
    }
    for s in &plaintext_ffi::shown_sections(d.kind.clone(), d.sections.clone()) {
        let fields: Vec<_> = s.fields.iter().filter(|f| !f.value.is_empty()).collect();
        if fields.is_empty() {
            continue;
        }
        if !s.title.is_empty() {
            let h = label(&lookup(&s.title), &["heading"]);
            h.set_margin_top(8);
            body.append(&h);
        }
        let g = boxed_list();
        for f in fields {
            let l = if f.label.is_empty() { t("Field").to_string() } else { lookup(&f.label) };
            let l = l.as_str();
            g.append(&match f.kind.as_str() {
                "otp" => ui::totp_row(model, &f.value, l),
                "url" => ui::url_row(model, l, &f.value),
                "location" => ui::location_row(model, l, &f.value),
                k => ui::field_row(model, l, &plaintext_ffi::date_shown(f.kind.clone(), f.value.clone(), crate::model::date_sample()), plaintext_ffi::hidden_kind(k.into()), plaintext_ffi::hidden_kind(k.into()), true),
            });
        }
        body.append(&g);
    }
    if let Some(w) = ui::wifi_code(d) {
        body.append(&w);
    }
    if let Some(k) = crate::ssh_keys::shown(model, d) {
        body.append(&k);
    }
    if !d.notes.is_empty() {
        let g = boxed_list();
        g.append(&ui::notes_row(model, t("Notes"), &d.notes, d.conceal_notes));
        body.append(&g);
    }
    if !d.tags.is_empty() {
        let flow = gtk::FlowBox::new();
        flow.set_selection_mode(gtk::SelectionMode::None);
        flow.set_max_children_per_line(8);
        for t in &d.tags {
            flow.insert(&label(&format!("#{t}"), &["tag"]), -1);
        }
        body.append(&flow);
    }
}

/// An item as a row of the item page or a picker: its tile, title and second line.
fn item_line(model: &Rc<Model>, s: &ItemSummary) -> adw::ActionRow {
    let row = adw::ActionRow::new();
    row.set_title(&glib::markup_escape_text(if s.title.is_empty() { t("Untitled") } else { &s.title }));
    row.set_subtitle(&glib::markup_escape_text(&if s.subtitle.is_empty() { kind_name(&s.kind) } else { s.subtitle.clone() }));
    row.set_title_lines(1);
    row.set_subtitle_lines(1);
    row.add_prefix(&crate::icons::tile(model, &s.title, &s.brand, &s.account_id, &s.icon_host, 32, false));
    row.set_activatable(true);
    row
}

/// Under the note about a reused password or copies: the other items, each opening on a click, and all of them in
/// Watchtower.
fn others(model: &Rc<Model>, r: &ItemRef, f: Finding, body: &gtk::Box) {
    let of = |items: &[ItemSummary]| items.iter().any(|i| ItemRef::of(i) == *r).then(|| items.iter().filter(|i| ItemRef::of(i) != *r).take(5).cloned().collect::<Vec<_>>());
    let found = if f == Finding::Reused { model.reused.borrow().iter().find_map(|g| of(&g.items)) } else { model.duplicates.borrow().iter().find_map(|g| of(&g.items)) };
    let g = boxed_list();
    for s in found.unwrap_or_default() {
        let row = item_line(model, &s);
        let m = model.clone();
        row.connect_activated(move |_| m.show_item(&s));
        g.append(&row);
    }
    let all = adw::ActionRow::new();
    all.set_title(t("Show in Watchtower"));
    all.add_prefix(&gtk::Image::from_icon_name("security-high-symbolic"));
    all.set_activatable(true);
    all.add_css_class("accent");
    let m = model.clone();
    all.connect_activated(move |_| m.show_finding(Some(f)));
    g.append(&all);
    body.append(&g);
}

/// The items that belong with this one (UI.md "Item detail"), each opening on a click, and where the item can be
/// changed, taken off, and more added.
fn related(model: &Rc<Model>, r: &ItemRef, can_edit: bool, body: &gtk::Box) {
    let items = model.core.related_items(r.account.clone(), r.vault.clone(), r.item.clone());
    if items.is_empty() && !can_edit {
        return;
    }
    let h = label(t("Related items"), &["heading"]);
    h.set_margin_top(8);
    body.append(&h);
    let g = boxed_list();
    for s in &items {
        let row = item_line(model, s);
        let (m, s2) = (model.clone(), s.clone());
        row.connect_activated(move |_| m.show_item(&s2));
        if can_edit {
            let title = if s.title.is_empty() { t("Untitled") } else { &s.title };
            let rm = ui::icon_button("list-remove-symbolic", &tf("Remove {name} from related items", &[("name", &title)]));
            let (m, rr, id) = (model.clone(), r.clone(), s.id.clone());
            rm.connect_clicked(move |_| m.set_related(&rr, &id, false));
            row.add_suffix(&rm);
        }
        g.append(&row);
    }
    if can_edit {
        let row = adw::ActionRow::new();
        row.set_title(t("Add related item"));
        row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
        row.set_activatable(true);
        row.add_css_class("accent");
        let (m, rr) = (model.clone(), r.clone());
        let taken: Vec<String> = items.iter().map(|s| s.id.clone()).collect();
        row.connect_activated(move |b| related_dialog(b.upcast_ref(), &m, &rr, &taken));
        g.append(&row);
    }
    body.append(&g);
}

/// Pick another item of the same vault to show on this one's page.
fn related_dialog(parent: &gtk::Widget, model: &Rc<Model>, r: &ItemRef, taken: &[String]) {
    let body = vbox(12);
    body.append(&label(t("Pick an item in the same vault. Each will show the other on its page."), &["muted"]));
    let search = ui::search_entry(t("Search"));
    body.append(&search);
    let list = boxed_list();
    body.append(&list);
    let none = label("", &["muted"]);
    body.append(&none);
    let d = ui::dialog(t("Add related item"), 420, &body);
    d.set_content_height(520);
    let fill = {
        let (m, r, taken, dw) = (model.clone(), r.clone(), taken.to_vec(), d.downgrade());
        move |q: &str| {
            while let Some(row) = list.row_at_index(0) {
                list.remove(&row);
            }
            let all = m.core.items(Some(r.account.clone()), Some(r.vault.clone()), q.to_string(), false);
            let left: Vec<_> = all.into_iter().filter(|s| s.id != r.item && !taken.contains(&s.id)).collect();
            none.set_visible(left.is_empty());
            list.set_visible(!left.is_empty());
            none.set_text(if q.is_empty() { t("This vault has no other items to add.") } else { t("No matches") });
            // Enough to pick from; the search finds the rest.
            for s in left.iter().take(PAGE) {
                let row = item_line(&m, s);
                let (m, rr, id, dw) = (m.clone(), r.clone(), s.id.clone(), dw.clone());
                row.connect_activated(move |_| {
                    if let Some(d) = dw.upgrade() {
                        d.close();
                    }
                    m.set_related(&rr, &id, true);
                });
                list.append(&row);
            }
        }
    };
    fill("");
    search.connect_search_changed(move |s| fill(&s.text()));
    d.present(Some(parent));
    search.grab_focus();
}

/// `code_dialog`'s widget name, by which another link finds it.
pub const CODE_DIALOG: &str = "code-link";

/// A site's *Open in authenticator app* (DESIGN "One-time code links"): the login the code goes in, the likeliest first.
/// The editor opens with it, and nothing is saved until Save.
pub fn code_dialog(win: &adw::ApplicationWindow, model: &Rc<Model>, link: &str) {
    let body = vbox(12);
    let who: Vec<String> = plaintext_ffi::code_setup(link.into()).into_iter().flat_map(|c| [c.issuer, c.account]).filter(|s| !s.is_empty()).collect();
    if !who.is_empty() {
        body.append(&label(&who.join(" · "), &["title-4"]));
    }
    body.append(&label(t("Choose a login to add it to, then save."), &["muted"]));
    let new = adw::ActionRow::new();
    new.set_title(t("New login"));
    new.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
    new.set_activatable(true);
    new.add_css_class("accent");
    let first = boxed_list();
    first.append(&new);
    body.append(&first);
    let search = ui::search_entry(t("Search logins"));
    body.append(&search);
    let list = boxed_list();
    body.append(&list);
    let none = label(t("No matches"), &["muted"]);
    body.append(&none);
    let d = ui::dialog(t("Add a one-time code"), 420, &body);
    d.set_widget_name(CODE_DIALOG);
    d.set_content_height(560);
    let pick = {
        let (m, w, dw, link) = (model.clone(), win.downgrade(), d.downgrade(), link.to_string());
        Rc::new(move |login: Option<&ItemSummary>| {
            if let Some(d) = dw.upgrade() {
                d.close();
            }
            if let Some(w) = w.upgrade() {
                editor::add_code(w.upcast_ref(), &m, &link, login);
            }
        })
    };
    let fill = {
        let (m, link, pick) = (model.clone(), link.to_string(), pick.clone());
        move |q: &str| {
            list.remove_all();
            let found = m.core.code_logins(link.clone(), q.to_string());
            list.set_visible(!found.is_empty());
            none.set_visible(found.is_empty() && !q.is_empty());
            for s in found {
                let mut shown = s.clone();
                shown.subtitle = [s.subtitle.as_str(), vault_name(&s.vault_name)].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ");
                let row = item_line(&m, &shown);
                let pick = pick.clone();
                row.connect_activated(move |_| pick(Some(&s)));
                list.append(&row);
            }
        }
    };
    fill("");
    search.connect_search_changed(move |s| fill(&s.text()));
    new.connect_activated(move |_| pick(None));
    d.present(Some(win));
    search.grab_focus();
}

/// The item's passkeys, each with Delete where the item can be edited. Sites and
/// user names come from websites and imports, so they're escaped.
fn passkeys(model: &Rc<Model>, r: &ItemRef, can_edit: bool, body: &gtk::Box) {
    let Ok(p) = model.core.item_passkeys(r.account.clone(), r.vault.clone(), r.item.clone()) else { return };
    if p.passkeys.is_empty() && p.unreadable == 0 {
        return;
    }
    let h = label(t("Passkeys"), &["heading"]);
    h.set_margin_top(8);
    body.append(&h);
    if !p.passkeys.is_empty() {
        let g = boxed_list();
        for k in p.passkeys {
            let row = adw::ActionRow::new();
            row.set_title(&glib::markup_escape_text(&k.rp_id));
            let sub: Vec<String> = [k.user_name.clone(), if k.created > 0 { tf("Created {date}", &[("date", &date_text(k.created))]) } else { String::new() }].into_iter().filter(|s| !s.is_empty()).collect();
            row.set_subtitle(&glib::markup_escape_text(&sub.join(" · ")));
            row.add_prefix(&gtk::Image::from_icon_name("dialog-password-symbolic"));
            if can_edit {
                let rm = ui::icon_button("user-trash-symbolic", &tf("Delete the passkey for {site}", &[("site", &k.rp_id)]));
                let (m, rr) = (model.clone(), r.clone());
                rm.connect_clicked(move |b| {
                    let (m, rr, id) = (m.clone(), rr.clone(), k.credential_id.clone());
                    ui::confirm(
                        b,
                        &tf("Delete the passkey for {site}?", &[("site", &k.rp_id)]),
                        t("You won't be able to sign in to that site with it on any of your devices. This can't be undone."),
                        t("Delete"),
                        move || {
                            let (rr, id) = (rr.clone(), id.clone());
                            m.act(move |c| c.remove_passkey(rr.account, rr.vault, rr.item, id), |m, _| m.toast(t("Passkey deleted")));
                        },
                    );
                });
                row.add_suffix(&rm);
            }
            g.append(&row);
        }
        body.append(&g);
    }
    if p.unreadable > 0 {
        let n = p.unreadable;
        body.append(&label(&tf("{n} passkeys couldn't be imported.", &[("n", &n)]), &["muted"]));
    }
}

/// Move one item, or several (the list's selection), to a vault you can write to, in any account.
fn move_dialog(parent: &gtk::Widget, model: &Rc<Model>, refs: Vec<ItemRef>) {
    let one = (refs.len() == 1).then(|| refs[0].clone());
    let targets: Vec<_> = model
        .vaults
        .borrow()
        .iter()
        // Several may come from different vaults: each one already in the chosen vault is skipped.
        .filter(|v| matches!(v.role, Some(Role::Writer | Role::Owner)) && !one.as_ref().is_some_and(|r| v.account_id == r.account && v.id == r.vault))
        .cloned()
        .collect();
    let d = adw::Dialog::new();
    d.set_title(t("Move to vault"));
    d.set_content_width(400);
    let body = vbox(12);
    if refs.len() > 1 {
        body.append(&label(&tf("Move {n} items to:", &[("n", &refs.len())]), &["muted"]));
    }
    if targets.is_empty() {
        body.append(&label(if one.is_some() { t("There’s no other vault you can move it to.") } else { t("There's no vault you can move them to.") }, &["muted"]));
    }
    let list = boxed_list();
    let multi = model.accounts.borrow().len() > 1;
    for v in targets {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(vault_name(&v.name)));
        if multi && let Some(a) = model.account(&v.account_id) {
            row.set_subtitle(&glib::markup_escape_text(&account_label(&a.server, &a.username)));
        }
        row.set_activatable(true);
        // The window, not the button: a sync meanwhile draws the item pane (and its buttons) again.
        let win = parent.root().and_downcast::<gtk::Window>().map(|w| w.downgrade());
        let (m, refs, one, dd) = (model.clone(), refs.clone(), one.clone(), d.downgrade());
        row.connect_activated(move |_| {
            if let Some(dd) = dd.upgrade() {
                dd.close();
            }
            let Some(rr) = one.clone() else {
                if let Some(w) = win.as_ref().and_then(|w| w.upgrade()) {
                    move_many(w.upcast_ref(), &m, refs.clone(), &v);
                }
                return;
            };
            move_one(&m, rr, &v);
        });
        list.append(&row);
    }
    body.append(&list);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 400)));
    d.set_child(Some(&tv));
    d.present(Some(parent));
}

/// One item moved, and selected where it went.
fn move_one(model: &Rc<Model>, rr: ItemRef, to: &plaintext_ffi::VaultInfo) {
    let (va, vi, name) = (to.account_id.clone(), to.id.clone(), vault_name(&to.name).to_string());
    let (va2, vi2) = (va.clone(), vi.clone());
    let key = rr.busy_key();
    model.act_key(&key, "move", move |c| c.move_item(rr.account, rr.vault, rr.item, va2, vi2), move |m, nid| {
        *m.selected.borrow_mut() = Some(ItemRef { account: va, vault: vi, item: nid });
        m.reload();
        m.toast(&tf("Moved to {vault}", &[("vault", &name)]));
    });
}

/// Several items moved at once (`move_items`: a few requests in all, however many items, with each one's attachments
/// re-encrypted for the new vault), with progress by step; ones already there are skipped, and ones that fail are listed
/// at the end while the rest stay moved. Closing the dialog leaves it running, and a toast says how it went; a lock
/// says it after the unlock.
fn move_many(parent: &gtk::Widget, model: &Rc<Model>, refs: Vec<ItemRef>, to: &plaintext_ffi::VaultInfo) {
    use plaintext_ffi::MoveStep;
    // One batch at a time.
    if !model.hold("items-move", "move") {
        return model.toast(t("Still moving the last items"));
    }
    let name = vault_name(&to.name).to_string();
    let d = adw::Dialog::new();
    d.set_title(t("Move to vault"));
    d.set_content_width(400);
    let body = vbox(12);
    let status = label("", &[]);
    status.set_wrap(true);
    let bar = gtk::ProgressBar::new();
    body.append(&status);
    body.append(&bar);
    let failures = vbox(6);
    body.append(&failures);
    let button = ui::pill(t("Close"), false);
    let dd = d.downgrade();
    button.connect_clicked(move |_| {
        if let Some(d) = dd.upgrade() {
            d.close();
        }
    });
    body.append(&button);
    let tv = adw::ToolbarView::new();
    tv.add_top_bar(&adw::HeaderBar::new());
    tv.set_content(Some(&ui::page_body(&body, 400)));
    d.set_child(Some(&tv));
    let closed = Rc::new(std::cell::Cell::new(false));
    let c2 = closed.clone();
    d.connect_closed(move |_| c2.set(true));
    d.present(Some(parent));
    let titles: std::collections::HashMap<String, String> = model.items.borrow().iter().map(|i| (ItemRef::of(i).key(), if i.title.is_empty() { t("Untitled").into() } else { i.title.clone() })).collect();
    let title = move |r: &ItemRef| titles.get(&r.key()).cloned().unwrap_or_else(|| t("Untitled").into());
    let n = refs.len();
    let (mut skipped, mut failed, mut work) = (0u64, vec![], vec![]);
    for r in refs {
        if r.account == to.account_id && r.vault == to.id {
            skipped += 1;
        } else if !model.can_write(&r.account, &r.vault) {
            failed.push(tf("{title}: you can only view its vault.", &[("title", &title(&r))]));
        } else {
            work.push(r);
        }
    }
    let moving = work.len();
    // The step the core is at, read here every tenth of a second.
    let step = std::sync::Arc::new(std::sync::Mutex::new(MoveStep::Checking));
    let (st, s2, b2, nm) = (step.clone(), status.clone(), bar.clone(), name.clone());
    let ticking = glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        match *st.lock().unwrap_or_else(|e| e.into_inner()) {
            MoveStep::Checking => s2.set_text(&tf("Checking {n} items…", &[("n", &moving)])),
            MoveStep::Files { done, total } => {
                s2.set_text(&tf("Re-encrypting attachments for {name} ({done} of {total})…", &[("name", &nm), ("done", &(done + 1)), ("total", &total)]));
                b2.set_fraction(done as f64 / total.max(1) as f64);
                return glib::ControlFlow::Continue;
            }
            MoveStep::Copying => s2.set_text(&tf("Copying {n} items to {name}…", &[("n", &moving), ("name", &nm)])),
            MoveStep::Removing => s2.set_text(t("Removing them from where they were…")),
        }
        b2.pulse();
        glib::ControlFlow::Continue
    });
    status.set_text(&tf("Checking {n} items…", &[("n", &moving)]));
    let (m, e, ta, tv_id) = (model.clone(), model.epoch(), to.account_id.clone(), to.id.clone());
    glib::spawn_future_local(async move {
        let triples: Vec<_> = work.iter().map(ItemRef::triple).collect();
        let results = if triples.is_empty() {
            vec![]
        } else {
            m.call(move |c| c.move_items(triples, &ta, &tv_id, &|s| *step.lock().unwrap_or_else(|e| e.into_inner()) = s)).await
        };
        ticking.remove();
        let (mut moved, mut cut) = (0u64, 0u64);
        for (r, res) in work.iter().zip(results) {
            match res {
                Ok(_) => moved += 1,
                Err(x) => {
                    // Said after the unlock when the app locked; one account signed out meanwhile lists it here.
                    cut += u64::from(matches!(x, plaintext_ffi::PlaintextError::Locked));
                    failed.push(tf("{title}: {error}", &[("title", &title(r)), ("error", &crate::model::error_text(&x))]));
                }
            }
        }
        m.release("items-move");
        // Locked meanwhile: the lock closed the dialog, and the banner says it after the unlock. The ones it had
        // already copied finish moving with the unlock's sync (`finish_moves`).
        if m.epoch() != e {
            if moved > 0 || cut > 0 {
                m.after_unlock(tf(
                    "Plaintext locked while moving {n} items to {name}, with {moved} moved. Any it had already copied there finish moving now; the rest stayed where they were.",
                    &[("n", &n), ("name", &name), ("moved", &moved)],
                ));
            }
            return;
        }
        m.picked.borrow_mut().clear();
        *m.selected.borrow_mut() = None;
        m.reload();
        if closed.get() {
            // Closed meanwhile: said where it can be seen.
            if moved > 0 {
                m.toast(&tf("Moved {n} items to {name}", &[("n", &moved), ("name", &name)]));
            }
            if !failed.is_empty() {
                m.say(&tf("{n} items couldn't be moved to {name}: {failures}", &[("n", &failed.len()), ("name", &name), ("failures", &failed.join("; "))]));
            }
            return;
        }
        bar.set_fraction(1.0);
        // Whole sentences, one after another.
        let mut text = if moved == 0 && failed.is_empty() { tf("They were all in {name} already.", &[("name", &name)]) } else { tf("Moved {n} items to {name}.", &[("n", &moved), ("name", &name)]) };
        if skipped > 0 && (moved > 0 || !failed.is_empty()) {
            text.push(' ');
            text.push_str(&tf("{n} items were already there.", &[("n", &skipped)]));
        }
        if !failed.is_empty() {
            text.push(' ');
            text.push_str(&tf("{n} items couldn't be moved:", &[("n", &failed.len())]));
        }
        status.set_text(&text);
        for f in failed {
            let l = label(&f, &["error"]);
            l.set_wrap(true);
            l.set_xalign(0.0);
            failures.append(&l);
        }
        button.set_label(t("Done"));
        button.add_css_class("suggested-action");
        button.grab_focus();
    });
}

/// Whether the item pane shows: beside the list, or on its own when folded (not the list in its place).
fn on_item(inner: &glib::WeakRef<adw::NavigationSplitView>) -> bool {
    inner.upgrade().is_none_or(|i| !i.is_collapsed() || i.shows_content())
}

/// Edit the selected item (⌃E).
pub fn edit_selected(parent: &impl IsA<gtk::Widget>, model: &Rc<Model>) {
    if let Some(r) = model.selected.borrow().clone() {
        // From an earlier version, the item it edits comes back first: only when there's an editor to open.
        let editable = model.can_write(&r.account, &r.vault) && model.core.item(r.account.clone(), r.vault.clone(), r.item.clone()).is_ok_and(|d| d.trashed == 0);
        if editable && model.open_version.take().is_some() {
            model.redraw();
        }
        editor::edit(parent, model, &r);
    }
}

/// What Watchtower shows above its lists: the counts and the opt-in breach check. Kept across redraws, so the switch
/// keeps the focus while it's toggled.
#[derive(Clone)]
struct WatchHeader {
    root: gtk::Box,
    counts: Vec<(gtk::Label, gtk::Button)>,
    breach: adw::SwitchRow,
    status: gtk::Label,
    /// The running check's progress, under `status`.
    bar: gtk::ProgressBar,
    /// A check is running and `bar` follows it, a few times a second.
    ticking: Rc<std::cell::Cell<bool>>,
    retry: gtk::Button,
    fine: gtk::Label,
}

/// The counts, and the list each one is of (`list_name`).
const STATS: [&str; 9] = [
    /* i18n */ "Breached",
    /* i18n */ "Breached sites",
    /* i18n */ "Weak",
    /* i18n */ "Reused",
    /* i18n */ "Unsecured",
    /* i18n */ "Expiring",
    /* i18n */ "Duplicates",
    /* i18n */ "No 2FA",
    /* i18n */ "No passkey",
];
const LISTS: [Option<Finding>; 9] = [
    None,
    Some(Finding::BreachedSite),
    Some(Finding::Weak),
    Some(Finding::Reused),
    Some(Finding::Unsecured),
    Some(Finding::Expiring),
    Some(Finding::Duplicate),
    Some(Finding::NoTwoFactor),
    Some(Finding::PasskeyAvailable),
];

impl WatchHeader {
    fn new(model: &Rc<Model>) -> WatchHeader {
        let root = vbox(10);
        root.set_margin_top(6);
        root.set_margin_bottom(6);
        root.set_margin_start(8);
        root.set_margin_end(8);
        let flow = gtk::FlowBox::new();
        flow.set_selection_mode(gtk::SelectionMode::None);
        flow.set_homogeneous(true);
        flow.set_min_children_per_line(3);
        flow.set_max_children_per_line(5);
        flow.set_column_spacing(6);
        flow.set_row_spacing(6);
        let counts = STATS
            .iter()
            .zip(LISTS)
            .map(|(name, list)| {
                let v = vbox(0);
                let n = label("", &["title-3"]);
                n.set_xalign(0.5);
                n.set_margin_top(8);
                let l = label(t(name), &["muted", "caption"]);
                l.set_xalign(0.5);
                l.set_margin_bottom(8);
                v.append(&n);
                v.append(&l);
                let card = gtk::Button::new();
                card.add_css_class("card");
                card.set_child(Some(&v));
                let (m, count) = (Rc::downgrade(model), n.downgrade());
                card.connect_clicked(move |_| {
                    // With something in its list: `fill` marks those.
                    if let (Some(m), Some(_)) = (m.upgrade(), count.upgrade().filter(|n| n.has_css_class("warning"))) {
                        m.show_finding(list);
                    }
                });
                flow.insert(&card, -1);
                // Tab goes to the button itself.
                card.parent().iter().for_each(|c| c.set_focusable(false));
                (n, card)
            })
            .collect();
        root.append(&flow);
        let list = boxed_list();
        let breach = adw::SwitchRow::new();
        breach.set_title(t("Check for breached passwords and sites"));
        breach.set_subtitle(&format!(
            "{}\n\n{}",
            t("Plaintext asks Have I Been Pwned about each password. Only the first 5 characters of its hash leave this device, never the password."),
            t("It also downloads Have I Been Pwned’s list of breached sites and compares it with your items here, so nobody learns which sites you use.")
        ));
        breach.set_active(model.settings.borrow().breach_check);
        let m = model.clone();
        breach.connect_active_notify(move |s| {
            if s.is_active() != m.settings.borrow().breach_check {
                m.set_breach_check(s.is_active());
            }
        });
        list.append(&breach);
        root.append(&list);
        let line = hbox(8);
        let status = label("", &[]);
        status.set_hexpand(true);
        line.append(&status);
        let retry = ui::button(t("Try again"), &["flat"]);
        retry.set_valign(gtk::Align::Center);
        let m = model.clone();
        retry.connect_clicked(move |_| m.check_breaches());
        line.append(&retry);
        root.append(&line);
        let bar = gtk::ProgressBar::new();
        bar.add_css_class("thin");
        root.append(&bar);
        let ticking: Rc<std::cell::Cell<bool>> = Rc::default();
        // Back on screen mid-check: it follows the check again.
        let (sw, p, tk) = (status.downgrade(), model.breach_progress.clone(), ticking.clone());
        bar.connect_map(move |bar| {
            if let Some(status) = sw.upgrade().filter(|_| bar.is_visible()) {
                breach_ticker(bar, &status, &p, &tk);
            }
        });
        let fine = label(t("Nothing to fix. Nice."), &["accent", "heading"]);
        fine.set_margin_top(12);
        root.append(&fine);
        WatchHeader { root, counts, breach, status, bar, ticking, retry, fine }
    }

    fn fill(&self, m: &Model, shown: bool) {
        self.root.set_visible(shown);
        if !shown {
            return;
        }
        let on = m.settings.borrow().breach_check;
        if self.breach.is_active() != on {
            self.breach.set_active(on);
        }
        let watch = m.watch.borrow();
        let with = |f: Finding| watch.iter().filter(|w| w.findings.contains(&f)).count();
        let breached = m.live_breaches().len();
        // The count the Breached list shows: a finished check's, or what an edit, a change to the items or a check
        // that didn't finish left of the last one while the next one runs.
        let known = on && (m.breach_checked.get() || breached > 0);
        let sites = (on && m.sites_known.get()).then(|| with(Finding::BreachedSite));
        let ns = LISTS.map(|f| match f {
            None => known.then_some(breached),
            Some(Finding::BreachedSite) => sites,
            Some(f) => Some(with(f)),
        });
        for ((l, card), (n, name)) in self.counts.iter().zip(ns.iter().zip(STATS)) {
            l.set_text(&n.map_or("–".to_string(), |n| n.to_string()));
            if n.is_some_and(|n| n > 0) {
                l.add_css_class("warning");
            } else {
                l.remove_css_class("warning");
            }
            card.update_property(&[gtk::accessible::Property::Label(&match n {
                Some(n) => tf("{label}: {count}", &[("label", &t(name)), ("count", &crate::model::grouped(*n as u64))]),
                None => tf("{label}: not checked", &[("label", &t(name))]),
            })]);
        }
        let error = m.breach_error.borrow().clone().filter(|_| on && !m.breach_checking.get());
        let checking = on && m.breach_checking.get();
        self.bar.set_visible(checking);
        self.retry.set_visible(error.is_some());
        if checking {
            show_breach_progress(&self.bar, &self.status, &m.breach_progress);
            breach_ticker(&self.bar, &self.status, &m.breach_progress, &self.ticking);
        }
        if !checking {
            self.status.set_text(error.as_deref().unwrap_or(""));
        }
        self.status.set_css_classes(if error.is_some() { &["error"] } else { &["muted"] });
        self.status.set_wrap(true);
        self.status.set_xalign(0.0);
        self.status.parent().expect("line").set_visible(checking || error.is_some());
        drop(watch);
        self.fine.set_visible(watch_fine(m));
    }
}

/// The bar and its words follow the check a few times a second (not the page: a long check costs a few small redraws a
/// second), while they're on screen; off it, or once the check is over, it stops, and the bar showing again starts it.
fn breach_ticker(bar: &gtk::ProgressBar, status: &gtk::Label, p: &std::sync::Arc<[std::sync::atomic::AtomicU64; 2]>, ticking: &Rc<std::cell::Cell<bool>>) {
    if ticking.replace(true) {
        return;
    }
    let (bar, status, p, ticking) = (bar.downgrade(), status.downgrade(), p.clone(), ticking.clone());
    glib::timeout_add_local(std::time::Duration::from_millis(250), move || match (bar.upgrade(), status.upgrade()) {
        (Some(bar), Some(status)) if bar.is_visible() && bar.is_mapped() => {
            show_breach_progress(&bar, &status, &p);
            glib::ControlFlow::Continue
        }
        _ => {
            ticking.set(false);
            glib::ControlFlow::Break
        }
    });
}

/// "Checking 40 of 200 passwords", with the bar that far along.
fn show_breach_progress(bar: &gtk::ProgressBar, status: &gtk::Label, p: &[std::sync::atomic::AtomicU64; 2]) {
    use std::sync::atomic::Ordering;
    let (done, total) = (p[0].load(Ordering::SeqCst), p[1].load(Ordering::SeqCst));
    bar.set_fraction(if total == 0 { 0.0 } else { done as f64 / total as f64 });
    status.set_text(&if total == 0 { t("Checking your passwords…").to_string() } else { tf("Checking {done} of {n} passwords", &[("done", &crate::model::grouped(done)), ("n", &total)]) });
}

/// Watchtower found nothing, and the breach check (when on) has finished.
fn watch_fine(m: &Model) -> bool {
    let on = m.settings.borrow().breach_check;
    let breached = m.live_breaches().len();
    m.watch.borrow().is_empty() && breached == 0 && (!on || (m.breach_checked.get() && m.breach_error.borrow().is_none()))
}

/// Getting started: what makes the everyday paths work (an import, then the browser extension), one step at a time in a
/// card over the list, until each is done or dismissed on this computer.
#[derive(Clone)]
struct Setup {
    root: adw::Clamp,
    import: gtk::Overlay,
    browser: gtk::Overlay,
}

impl Setup {
    fn new(model: &Rc<Model>) -> Setup {
        // Like an item: its tile, a line of title and one of text, then the button that does it; ✕ in the corner.
        let card = |icon: &str, title: &str, sub: &str, button: &gtk::Button, dismiss: fn(&mut crate::store::Settings)| {
            let h = hbox(12);
            h.add_css_class("card");
            h.set_margin_start(8);
            h.set_margin_end(8);
            h.set_margin_top(4);
            h.set_margin_bottom(8);
            let tile = gtk::Image::builder().icon_name(icon).accessible_role(gtk::AccessibleRole::Presentation).build();
            tile.add_css_class("setup-tile");
            tile.set_valign(gtk::Align::Start);
            tile.set_margin_start(12);
            tile.set_margin_top(12);
            h.append(&tile);
            let v = vbox(2);
            v.set_hexpand(true);
            v.set_margin_top(12);
            v.set_margin_bottom(12);
            v.set_margin_end(12);
            let tl = label(title, &["heading"]);
            tl.set_wrap(false);
            tl.set_ellipsize(pango::EllipsizeMode::End);
            // Clear of the ✕.
            tl.set_margin_end(28);
            v.append(&tl);
            let l = label(sub, &["muted", "caption"]);
            l.set_wrap(false);
            l.set_ellipsize(pango::EllipsizeMode::End);
            v.append(&l);
            button.set_halign(gtk::Align::Start);
            button.set_margin_top(8);
            v.append(button);
            h.append(&v);
            let close = ui::icon_button("window-close-symbolic", &tf("Dismiss {title}", &[("title", &title)]));
            close.add_css_class("circular");
            close.set_halign(gtk::Align::End);
            close.set_valign(gtk::Align::Start);
            close.set_margin_top(9);
            close.set_margin_end(13);
            let m = model.clone();
            close.connect_clicked(move |_| {
                dismiss(&mut m.settings.borrow_mut());
                m.save_settings();
                m.redraw();
            });
            let o = gtk::Overlay::new();
            o.set_child(Some(&h));
            o.add_overlay(&close);
            o
        };
        let b = ui::button(t("Import…"), &[]);
        b.set_action_name(Some("win.import"));
        let import = card("pt-import-symbolic", t("Import your passwords"), t("From 1Password, Bitwarden or CSV."), &b, |s| s.imported = true);
        let b = ui::button(t("Get the extension"), &[]);
        b.connect_clicked(|b| ui::open_url(b, "https://getplaintext.org/#get-extension"));
        let browser = card("pt-browser-symbolic", t("Connect your browser"), t("Fills in logins and passkeys."), &b, |s| s.browser_dismissed = true);
        let steps = vbox(0);
        steps.append(&import);
        steps.append(&browser);
        // Not stretched across the window over an empty list.
        let root = adw::Clamp::new();
        root.set_maximum_size(640);
        root.set_child(Some(&steps));
        Setup { root, import, browser }
    }

    /// `shown` where the card belongs; `import` with its import step (the empty state has its own Import).
    fn fill(&self, m: &Model, shown: bool, import: bool) {
        let s = m.settings.borrow();
        // An older card's ✕ dismissed all of it.
        let import = import && !s.imported && !s.setup_dismissed && m.total.get() < 20;
        // A browser can't start the snap's native-messaging host.
        let browser = !import && !crate::store::in_snap() && !s.browser_dismissed && !s.setup_dismissed && !s.paired.iter().any(|p| !p.cli);
        self.import.set_visible(import);
        self.browser.set_visible(browser);
        self.root.set_visible(shown && (import || browser));
    }
}

/// What a Watchtower row's button does.
#[derive(Clone, Copy, PartialEq, Debug)]
enum WatchAct {
    /// Nothing fixes it from here.
    None,
    /// A new password fixes it.
    Change,
    /// The same, in a list of its own: an item that's in both has a row in each (`Row::key`).
    ChangeReused,
    /// The same, or the finding (a breached site) can be dismissed.
    ChangeOrDismiss,
    /// Stop showing the finding, or show it again.
    Dismiss(Finding),
    ShowAgain(Finding),
}

/// A finding, as Watchtower's lists name it.
fn finding_name(f: Finding) -> &'static str {
    match f {
        Finding::BreachedSite => t("Breached sites"),
        Finding::Weak => t("Weak passwords"),
        Finding::Reused => t("Reused passwords"),
        Finding::Unsecured => t("Unsecured websites"),
        Finding::Expiring => t("Expired or expiring soon"),
        Finding::Duplicate => t("Duplicates"),
        Finding::NoTwoFactor => t("Two-factor available"),
        Finding::PasskeyAvailable => t("Passkey available"),
    }
}

/// The heading of a finding's list, or of the breached passwords'.
fn list_name(f: Option<Finding>) -> &'static str {
    f.map_or_else(|| t("Breached"), finding_name)
}

/// Scroll to `row` of the list in `all`, and put the keyboard on the first item under it, once the rows are laid out.
fn to_top(row: &gtk::ListBoxRow, all: &gtk::Box, sw: &gtk::ScrolledWindow) {
    let (all, sw) = (all.downgrade(), sw.downgrade());
    ui::laid_out(row, move |row| {
        if let (Some(all), Some(sw)) = (all.upgrade(), sw.upgrade()) {
            let mut next = row.next_sibling();
            while let Some(r) = next.take_if(|r| !r.downcast_ref::<gtk::ListBoxRow>().is_some_and(|r| r.is_selectable())) {
                next = r.next_sibling();
            }
            next.iter().for_each(|r| _ = r.grab_focus());
            if let Some(p) = row.compute_point(&all, &gtk::graphene::Point::zero()) {
                sw.vadjustment().set_value(f64::from(p.y()));
            }
        }
    });
}

/// One of a group of copies: what it is and when it changed.
fn copy_text(s: &ItemSummary) -> String {
    let changed = tf("Changed {date}", &[("date", &day_text(s.updated / 1000))]);
    if s.subtitle.is_empty() { changed } else { format!("{} · {changed}", s.subtitle) }
}

/// One of the items that share a password: its secondary line, and its vault when there are `several`.
fn reused_text(s: &ItemSummary, several: bool) -> String {
    let vault = if several { vault_name(&s.vault_name) } else { "" };
    [s.subtitle.as_str(), vault].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ")
}

/// Watchtower's lists, each item with the line saying why and its button, then what was dismissed.
fn watch_rows(m: &Model, items: &[ItemSummary]) -> Vec<Row> {
    let (watch, dismissed) = (m.watch.borrow(), m.dismissed.borrow());
    let breached = m.breached.borrow();
    // By item, so a long list isn't gone through once for each.
    let by = |l: &[WatchItem]| -> HashMap<String, usize> { l.iter().enumerate().map(|(n, w)| (ItemRef { account: w.account_id.clone(), vault: w.vault_id.clone(), item: w.id.clone() }.key(), n)).collect() };
    let (watch_by, dismissed_by) = (by(&watch), by(&dismissed));
    let with = |f: Finding, act: WatchAct| -> Vec<Row> {
        items
            .iter()
            .filter_map(|s| {
                let w = watch_by.get(&ItemRef::of(s).key()).map(|n| &watch[*n]).filter(|w| w.findings.contains(&f))?;
                let sub = match f {
                    Finding::Expiring if w.expired => tf("Expired {date}", &[("date", &day_text(w.expires))]),
                    Finding::Expiring => tf("Expires {date}", &[("date", &day_text(w.expires))]),
                    Finding::BreachedSite => format!("{} · {}", w.breach, day_text(w.breach_day)),
                    _ => w.subtitle.clone(),
                };
                Some(Row::Watch(s.clone(), sub, act))
            })
            .collect()
    };
    let gone = items
        .iter()
        .filter_map(|s| breached.get(&ItemRef::of(s).key()).map(|n| Row::Watch(s.clone(), tf("Seen in {n} breaches", &[("n", n)]), WatchAct::Change)))
        .collect();
    // A group a search finds one of shows whole: what there is to merge.
    let listed: std::collections::HashSet<(&str, &str, &str)> = items.iter().map(|s| (s.account_id.as_str(), s.vault_id.as_str(), s.id.as_str())).collect();
    let found = |g: &[ItemSummary]| g.iter().any(|i| listed.contains(&(i.account_id.as_str(), i.vault_id.as_str(), i.id.as_str())));
    let groups = m.duplicates.borrow().iter().filter(|g| found(&g.items)).cloned().collect::<Vec<_>>();
    let copies = groups
        .into_iter()
        .flat_map(|g| {
            let rows: Vec<Row> = g.items.iter().map(|i| Row::Watch(i.clone(), copy_text(i), WatchAct::None)).collect();
            rows.into_iter().chain(m.can_write(&g.account_id, &g.vault_id).then_some(Row::Copies(g.items, true)))
        })
        .collect();
    let several = m.vaults.borrow().len() > 1;
    let reused = m
        .reused
        .borrow()
        .iter()
        .filter(|g| found(&g.items))
        .flat_map(|g| {
            let merge = g.same.len() > 1 && g.same.iter().all(|i| m.can_write(&i.account_id, &i.vault_id));
            std::iter::once(Row::Same(g.items.len(), ItemRef::of(&g.items[0]).key()))
                .chain(g.items.iter().map(|i| Row::Watch(i.clone(), reused_text(i, several), WatchAct::ChangeReused)))
                .chain(merge.then(|| Row::Copies(g.same.clone(), false)))
                .collect::<Vec<_>>()
        })
        .collect();
    // The list is narrow: its shorter name for what expires.
    let off = items
        .iter()
        .flat_map(|s| dismissed_by.get(&ItemRef::of(s).key()).into_iter().flat_map(|n| &dismissed[*n].findings).map(|f| Row::Watch(s.clone(), if *f == Finding::Expiring { t("Expiring") } else { finding_name(*f) }.to_string(), WatchAct::ShowAgain(*f))))
        .collect();
    let groups: Vec<(&'static str, Vec<Row>)> = vec![
        (list_name(None), gone),
        (finding_name(Finding::BreachedSite), with(Finding::BreachedSite, WatchAct::ChangeOrDismiss)),
        (finding_name(Finding::Weak), with(Finding::Weak, WatchAct::Change)),
        (finding_name(Finding::Reused), reused),
        (finding_name(Finding::Unsecured), with(Finding::Unsecured, WatchAct::None)),
        (finding_name(Finding::Expiring), with(Finding::Expiring, WatchAct::Dismiss(Finding::Expiring))),
        (finding_name(Finding::Duplicate), copies),
        (finding_name(Finding::NoTwoFactor), with(Finding::NoTwoFactor, WatchAct::Dismiss(Finding::NoTwoFactor))),
        (finding_name(Finding::PasskeyAvailable), with(Finding::PasskeyAvailable, WatchAct::Dismiss(Finding::PasskeyAvailable))),
        (t("Dismissed"), off),
    ];
    let mut rows: Vec<Row> = groups.into_iter().filter(|(_, g)| !g.is_empty()).flat_map(|(h, g)| std::iter::once(Row::Heading(h)).chain(g)).collect();
    rows.push(Row::Credit);
    rows
}

/// Under a group of copies: Merge…, and with `dismiss` Dismiss, for all of it.
fn copies_row(model: &Rc<Model>, g: &[ItemSummary], dismiss: bool) -> gtk::ListBoxRow {
    let row = quiet_row();
    let h = hbox(8);
    h.set_halign(gtk::Align::End);
    h.set_margin_bottom(8);
    let first = &g[0];
    let title = if first.title.is_empty() { t("Untitled") } else { &first.title };
    let merge = ui::button(t("Merge…"), &["flat"]);
    merge.set_tooltip_text(Some(&tf("Merge the copies of {title}", &[("title", &title)])));
    let (m, refs) = (model.clone(), g.iter().map(ItemRef::of).collect::<Vec<_>>());
    merge.connect_clicked(move |b| merge_dialog(b, &m, refs.clone()));
    if dismiss {
        let off = ui::button(t("Dismiss"), &["flat"]);
        off.set_tooltip_text(Some(&tf("Dismiss this for {title}", &[("title", &title)])));
        let (m, r, it, ids) = (model.clone(), ItemRef::of(first), first.title.clone(), g.iter().map(|i| i.id.clone()).collect::<Vec<_>>());
        off.connect_clicked(move |_| m.dismiss_finding(Finding::Duplicate, &r, ids.clone(), &it, true));
        h.append(&off);
    }
    if g.iter().all(|i| i.kind == first.kind) {
        h.append(&merge);
    }
    row.set_child(Some(&h));
    row
}

/// Merge… (UI.md "Merging") for a group of copies or the list's selection: which one to keep, asked first, with who
/// would see something new in its vault.
fn merge_dialog(parent: &gtk::Button, model: &Rc<Model>, refs: Vec<ItemRef>) {
    let p = model.core.merge_preview(refs.into_iter().map(|r| plaintext_ffi::ItemKey { account: r.account, vault: r.vault, id: r.item }).collect());
    if p.rows.len() < 2 {
        return;
    }
    let mut body = t("It gets everything the others have that it doesn’t. The others go to Recently Deleted.").to_string();
    if p.passwords_differ {
        body += "\n\n";
        body += t("Their passwords are different. The one you keep stays in use, and the others go to its password history.");
    }
    let d = adw::AlertDialog::new(Some(&tf("Merge {n} items into one?", &[("n", &p.rows.len())])), Some(&body));
    let list = boxed_list();
    list.set_tooltip_text(Some(t("Which one do you want to keep?")));
    let several = model.accounts.borrow().len() > 1;
    let readers = label("", &[]);
    readers.set_wrap(true);
    readers.set_xalign(0.0);
    let mut checks: Vec<gtk::CheckButton> = vec![];
    for r in &p.rows {
        let i = &r.item;
        let row = adw::ActionRow::new();
        row.set_use_markup(false);
        row.set_title(if i.title.is_empty() { t("Untitled") } else { &i.title });
        let account = model.account(&i.account_id).filter(|_| several).map(|a| account_label(&a.server, &a.username));
        let parts = [i.subtitle.clone(), vault_name(&i.vault_name).to_string(), account.unwrap_or_default(), tf("Changed {date}", &[("date", &day_text(i.updated / 1000))])];
        row.set_subtitle(&parts.iter().filter(|p| !p.is_empty()).map(String::as_str).collect::<Vec<_>>().join(" · "));
        let c = gtk::CheckButton::new();
        c.set_valign(gtk::Align::Center);
        c.set_group(checks.first());
        let said = if r.readers.is_empty() { String::new() } else { tf("It stays in {vault}, so these people and agents will see everything in it: {names}", &[("vault", &vault_name(&i.vault_name)), ("names", &r.readers.join(", "))]) };
        let l = readers.clone();
        c.connect_toggled(move |c| {
            if c.is_active() {
                l.set_visible(!said.is_empty());
                l.set_text(&said);
            }
        });
        c.set_active(checks.is_empty());
        row.add_prefix(&c);
        row.set_activatable_widget(Some(&c));
        list.append(&row);
        checks.push(c);
    }
    let col = vbox(6);
    col.append(&label(t("Which one do you want to keep?"), &["heading"]));
    col.append(&list);
    let scroll = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).max_content_height(320).child(&col).build();
    let extra = vbox(12);
    extra.append(&scroll);
    extra.append(&readers);
    d.set_extra_child(Some(&extra));
    d.add_response("cancel", t("Cancel"));
    d.add_response("merge", t("Merge"));
    d.set_response_appearance("merge", adw::ResponseAppearance::Suggested);
    d.set_default_response(Some("cancel"));
    d.set_close_response("cancel");
    let m = model.clone();
    d.connect_response(None, move |_, r| {
        if r == "merge" {
            let keep = checks.iter().position(|c| c.is_active()).unwrap_or(0);
            m.merge(&p.rows[keep].item, p.rows.iter().enumerate().filter(|(n, _)| *n != keep).map(|(_, r)| r.item.clone()).collect());
        }
    });
    d.present(Some(parent));
}

/// An item in a Watchtower list: why it's there, and its button where the vault takes edits.
fn watch_row(model: &Rc<Model>, s: &ItemSummary, sub: &str, act: WatchAct) -> gtk::ListBoxRow {
    let mut shown = s.clone();
    shown.subtitle = sub.to_string();
    let row = item_row(model, &shown);
    if act == WatchAct::None || !model.can_write(&s.account_id, &s.vault_id) {
        return row;
    }
    let title = if s.title.is_empty() { t("Untitled") } else { &s.title };
    let r = ItemRef::of(s);
    let change = || {
        let (m, r) = (model.clone(), r.clone());
        let b = ui::button(t("Change"), &["flat"]);
        b.set_tooltip_text(Some(&tf("Change the password of {title}", &[("title", &title)])));
        b.connect_clicked(move |b| {
            // The window: this row is drawn again once the new password is kept.
            let Some(win) = b.root().and_downcast::<gtk::Window>() else { return };
            let r2 = r.clone();
            m.change_item_password(&r, move |m, d| {
                let url = d.urls.first().cloned();
                editor::editor(&win, m, r2.account, r2.vault, Some(r2.item), d);
                if let Some(u) = url {
                    ui::open_url(&win, &u);
                }
            });
        });
        b
    };
    let dismiss = |f: Finding, on: bool| {
        let (m, r, it) = (model.clone(), r.clone(), s.title.clone());
        let b = ui::button(if on { t("Dismiss") } else { t("Show again") }, &["flat"]);
        b.set_tooltip_text(Some(&match (f == Finding::NoTwoFactor, on) {
            (true, true) => tf("Stop suggesting two-factor for {title}", &[("title", &title)]),
            (true, false) => tf("Suggest two-factor for {title} again", &[("title", &title)]),
            (false, true) => tf("Dismiss this for {title}", &[("title", &title)]),
            (false, false) => tf("Show this for {title} again", &[("title", &title)]),
        }));
        b.connect_clicked(move |_| m.dismiss_finding(f, &r, vec![r.item.clone()], &it, on));
        b
    };
    let buttons = match act {
        WatchAct::None => vec![],
        WatchAct::Change | WatchAct::ChangeReused => vec![change()],
        WatchAct::ChangeOrDismiss => vec![change(), dismiss(Finding::BreachedSite, true)],
        WatchAct::Dismiss(f) => vec![dismiss(f, true)],
        WatchAct::ShowAgain(f) => vec![dismiss(f, false)],
    };
    if let Some(h) = row.child().and_downcast::<gtk::Box>() {
        for b in buttons {
            b.set_valign(gtk::Align::Center);
            h.append(&b);
        }
    }
    row
}

/// The bar over a vault's list: your role and how many are in it, and the button to its people (its icon and name are
/// the last one).
fn people_bar() -> (gtk::Box, gtk::Label, adw::ButtonContent) {
    let bar = hbox(8);
    bar.set_margin_start(12);
    bar.set_margin_end(8);
    bar.set_margin_bottom(6);
    let text = label("", &["muted"]);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    text.set_wrap(false);
    text.set_ellipsize(gtk::pango::EllipsizeMode::End);
    let content = adw::ButtonContent::new();
    let button = gtk::Button::new();
    button.set_child(Some(&content));
    bar.append(&text);
    bar.append(&button);
    (bar, text, content)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_has_a_plural() {
        for k in plaintext_ffi::item_kinds() {
            let p = kind_plural(&k.id);
            assert!(p.ends_with('s') && !p.ends_with("tys"), "{p}");
        }
    }

    fn r(id: &str) -> Option<ItemRef> {
        Some(ItemRef { account: "a".into(), vault: "v".into(), item: id.into() })
    }

    #[test]
    fn the_list_keeps_its_width_within_the_window() {
        // Never dragged: a quarter of the panes, between the default bounds.
        assert_eq!(list_width(0.0, 1000.0, 300.0, 420.0), 300.0);
        assert_eq!(list_width(0.0, 1400.0, 300.0, 420.0), 350.0);
        assert_eq!(list_width(0.0, 2400.0, 300.0, 420.0), 420.0);
        // Dragged: as wide as it was, past the default, while the item pane keeps its minimum.
        assert_eq!(list_width(700.0, 1400.0, 300.0, 420.0), 700.0);
        assert_eq!(list_width(1200.0, 1400.0, 300.0, 420.0), 1400.0 - ITEM_MIN);
        // Never under the minimum, however narrow (the panes fold before the item would get squeezed).
        assert_eq!(list_width(100.0, 1400.0, 300.0, 420.0), 300.0);
        // Dragged as far left as it goes: the minimum, not the default (`connect_drag_update` passes at least it).
        assert_eq!(list_width(300.0, 1400.0, 300.0, 420.0), 300.0);
        assert_eq!(list_width(700.0, 620.0, 300.0, 420.0), 300.0);
    }

    #[test]
    fn a_list_far_down_is_drawn_from_its_heading() {
        assert_eq!(first_row(0, 5000), 0);
        assert_eq!(first_row(3 * PAGE, 5000), 0);
        assert_eq!(first_row(4000, 5000), 4000);
        // Near the end: still enough rows to fill a window and scroll back.
        assert_eq!(first_row(4990, 5000), 5000 - PAGE);
    }

    #[test]
    fn each_count_has_its_list() {
        assert_eq!(list_name(LISTS[0]), "Breached");
        for (stat, list) in [("Weak", "Weak passwords"), ("Reused", "Reused passwords"), ("No 2FA", "Two-factor available"), ("No passkey", "Passkey available")] {
            assert_eq!(list_name(LISTS[STATS.iter().position(|s| *s == stat).unwrap()]), list);
        }
    }

    #[test]
    fn a_swipe_acts_past_a_third_of_the_row() {
        assert_eq!(swipe_to(150.0, 420.0), Swipe::Copy);
        assert_eq!(swipe_to(-150.0, 420.0), Swipe::Actions);
        assert_eq!(swipe_to(120.0, 420.0), Swipe::Back);
        // A narrow row still needs 80 px.
        assert_eq!(swipe_to(-70.0, 150.0), Swipe::Back);
        assert_eq!(swipe_to(-80.0, 150.0), Swipe::Actions);
    }

    #[test]
    fn one_item_is_selected_while_it_shows_beside_the_list() {
        // A heading, then three items.
        let rows = [None, r("x"), r("y"), r("z")];
        let last = r("z").unwrap().key();
        // The one selected before stays, even folded into one page (a person picked it).
        assert_eq!(pick(&rows, r("y").as_ref(), &last, false, true), Some(2));
        assert_eq!(pick(&rows, r("y").as_ref(), &last, false, false), Some(2));
        // Else the last one opened, else the first, but only beside the list.
        assert_eq!(pick(&rows, None, &last, false, true), Some(3));
        assert_eq!(pick(&rows, r("gone").as_ref(), "a/v/gone", false, true), Some(1));
        assert_eq!(pick(&rows, None, &last, false, false), None);
        // A search picks its top match over both.
        assert_eq!(pick(&rows, r("y").as_ref(), &last, true, true), Some(1));
        assert_eq!(pick(&rows, r("y").as_ref(), &last, true, false), None);
        assert_eq!(pick(&[None], None, "", false, true), None);
    }
}
