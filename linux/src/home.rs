//! The vaults: a sidebar (categories and each account's vaults), the item list with search, and the item's detail.
//! Three panes when wide; the sidebar folds away first, then list and detail become one page at a time.

use crate::editor::{self, kind_icon, kind_name};
use crate::model::{Filter, ItemRef, Model, Page, account_label, count, date_text};
use crate::ui::{self, boxed_list, hbox, label, vbox};
use adw::prelude::*;
use gtk::{glib, pango};
use plaintext_ffi::{Finding, ItemData, ItemSummary, Role, WatchItem};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// The widgets the window's actions reach (find, copy, edit).
pub struct Home {
    pub root: gtk::Widget,
    pub search: gtk::SearchEntry,
    refresh: Rc<dyn Fn()>,
    open: Rc<dyn Fn(Option<Page>)>,
    find: Rc<dyn Fn()>,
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
    menu_button.set_tooltip_text(Some("Main menu"));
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
    feedback.set_child(Some(&adw::ButtonContent::builder().icon_name("mail-send-symbolic").label("Feedback").build()));
    feedback.add_css_class("flat");
    feedback.set_tooltip_text(Some("Send feedback"));
    feedback.set_action_name(Some("win.feedback"));
    feedback.set_margin_start(6);
    feedback.set_margin_end(6);
    feedback.set_margin_bottom(6);
    sidebar_tv.add_bottom_bar(&feedback);

    // ---- List.
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some("Search"));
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
    list_sw.set_child(Some(&list_box));
    list_sw.set_vexpand(true);
    let empty = adw::StatusPage::new();
    let empty_actions = hbox(10);
    empty_actions.set_halign(gtk::Align::Center);
    let first = ui::pill("New item", true);
    first.set_action_name(Some("win.new-item"));
    let import = ui::pill("Import…", false);
    import.set_action_name(Some("win.import"));
    empty_actions.append(&first);
    empty_actions.append(&import);
    empty.set_child(Some(&empty_actions));
    empty.set_vexpand(true);
    // A search that found nothing, while list and item are one page at a time (beside the list, the item pane says it).
    let nomatch = nomatch_page(model);
    let list_stack = gtk::Stack::new();
    list_stack.add_named(&list_sw, Some("list"));
    list_stack.add_named(&nomatch, Some("nomatch"));
    let list_tv = adw::ToolbarView::new();
    let list_header = adw::HeaderBar::new();
    let list_title = adw::WindowTitle::new("All items", "");
    list_header.set_title_widget(Some(&list_title));
    let show_sidebar = gtk::ToggleButton::new();
    show_sidebar.set_icon_name("sidebar-show-symbolic");
    show_sidebar.set_tooltip_text(Some("Vaults"));
    list_header.pack_start(&show_sidebar);
    // New item, and Import beside it, into the list's vault (`fill_list` names it).
    let add = ui::icon_button("list-add-symbolic", "New item");
    add.set_action_name(Some("win.new-item"));
    list_header.pack_end(&add);
    let add_import = ui::icon_button("pt-import-symbolic", "Import…");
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
    list_tv.set_content(Some(&list_stack));
    // Several selected while list and item are one page at a time: what the item pane offers, under the list.
    let many_bar = gtk::ActionBar::new();
    let many_count = label("", &["heading"]);
    many_bar.set_center_widget(Some(&many_count));
    let mv = ui::button("Move to vault…", &[]);
    let (m, w) = (model.clone(), list.downgrade());
    mv.connect_clicked(move |b| {
        let rs = m.picked.borrow().clone();
        if rs.len() > 1 && w.upgrade().is_some() {
            move_dialog(b.upcast_ref(), &m, rs);
        }
    });
    many_bar.pack_start(&mv);
    let del = ui::button("Delete", &["destructive-action"]);
    let m = model.clone();
    del.connect_clicked(move |_| {
        let rs = m.picked.borrow().clone();
        if rs.len() > 1 {
            m.delete_many(rs);
        }
    });
    many_bar.pack_end(&del);
    many_bar.set_revealed(false);
    list_tv.add_bottom_bar(&many_bar);
    let list_page = adw::NavigationPage::new(&list_tv, "Items");

    // ---- Detail.
    let detail_page = adw::NavigationPage::new(&in_pane(&adw::Bin::new()), "Item");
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
    handle.set_tooltip_text(Some("Drag to resize the list"));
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

    // Pages (the Inbox, Vaults and sharing, Agents) take the list and detail panes' place, a page at a time.
    let content = gtk::Stack::new();
    content.add_named(&panes, Some("items"));
    // A list with nothing in it, and no search, takes the list's and the item's place, with what to do first.
    let span_tv = adw::ToolbarView::new();
    let span_header = adw::HeaderBar::new();
    let span_title = adw::WindowTitle::new("", "");
    span_header.set_title_widget(Some(&span_title));
    let span_toggle = gtk::ToggleButton::new();
    span_toggle.set_icon_name("sidebar-show-symbolic");
    span_toggle.set_tooltip_text(Some("Vaults"));
    span_header.pack_start(&span_toggle);
    span_tv.add_top_bar(&span_header);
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

    let fill_sidebar = {
        let (m, sidebar_list, filters, filling) = (model.clone(), sidebar_list.clone(), filters.clone(), filling.clone());
        let drawn = RefCell::new(String::new());
        move || {
            filling.set(true);
            let accounts = m.accounts.borrow().clone();
            let vaults = m.vaults.borrow().clone();
            let unread = m.inbox_count();
            let watch = m.watch_count();
            let (kinds, tags) = (m.kinds.borrow().clone(), m.tags.borrow().clone());
            // Drawn again only when the rows change: a selection alone keeps them (and the keyboard's place in them).
            let sig = format!(
                "{:?}|{:?}|{kinds:?}|{tags:?}|{unread}|{watch}",
                accounts.iter().map(|a| (&a.id, &a.server, &a.username)).collect::<Vec<_>>(),
                vaults.iter().map(|v| (&v.account_id, &v.id, &v.name, v.role == Some(Role::Reader), v.item_count)).collect::<Vec<_>>()
            );
            let focused = sidebar_list.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(&sidebar_list));
            if *drawn.borrow() != sig {
                *drawn.borrow_mut() = sig;
                while let Some(c) = sidebar_list.first_child() {
                    sidebar_list.remove(&c);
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
                        h.append(&label(&n.to_string(), &[class, "caption"]));
                    }
                    let r = gtk::ListBoxRow::new();
                    r.set_child(Some(&h));
                    r
                };
                let row = |icon: &str, text: &str, count: Option<u32>| row_with(icon, text, count, "muted");
                let heading = |text: &str| {
                    let h = label(text, &["heading", "muted"]);
                    h.set_margin_top(12);
                    h.set_margin_start(6);
                    h.set_ellipsize(pango::EllipsizeMode::End);
                    let r = gtk::ListBoxRow::new();
                    r.set_child(Some(&h));
                    r.set_activatable(false);
                    r.set_selectable(false);
                    r
                };
                // As UI.md's sidebar: every item, then by kind, vault and tag; the pages; Archive and Recently Deleted.
                sidebar_list.append(&row("view-list-symbolic", "All items", None));
                fs.push(Nav::Items(Filter::All));
                sidebar_list.append(&row("starred-symbolic", "Favorites", None));
                fs.push(Nav::Items(Filter::Favorites));
                for (k, n) in &kinds {
                    sidebar_list.append(&row(kind_icon(k), &kind_plural(k), Some(*n)));
                    fs.push(Nav::Items(Filter::Kind(k.clone())));
                }
                for a in &accounts {
                    sidebar_list.append(&heading(&if accounts.len() > 1 { account_label(&a.server, &a.username) } else { "Vaults".into() }));
                    fs.push(Nav::Heading);
                    for v in vaults.iter().filter(|v| v.account_id == a.id) {
                        let name = if v.name.is_empty() { "Untitled vault" } else { &v.name };
                        sidebar_list.append(&row(if v.role == Some(Role::Reader) { "view-reveal-symbolic" } else { "drive-harddisk-symbolic" }, name, Some(v.item_count)));
                        fs.push(Nav::Items(Filter::Vault(v.account_id.clone(), v.id.clone())));
                    }
                }
                if !tags.is_empty() {
                    sidebar_list.append(&heading("Tags"));
                    fs.push(Nav::Heading);
                    for (t, n) in &tags {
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
                sidebar_list.append(&row("security-high-symbolic", "Watchtower", Some(watch).filter(|n| *n > 0)));
                fs.push(Nav::Items(Filter::Watchtower));
                // The Inbox's count is news, in the accent.
                let inbox = row_with("mail-unread-symbolic", "Inbox", (unread > 0).then_some(unread as u32), "accent");
                inbox.update_property(&[gtk::accessible::Property::Label(&if unread > 0 { format!("Inbox, {unread} new") } else { "Inbox".into() })]);
                sidebar_list.append(&inbox);
                fs.push(Nav::Page(Page::Inbox));
                sidebar_list.append(&row("system-users-symbolic", "Vaults and sharing", None));
                fs.push(Nav::Page(Page::Sharing));
                sidebar_list.append(&row("application-x-executable-symbolic", "Agents", None));
                fs.push(Nav::Page(Page::Agents));
                sidebar_list.append(&row("folder-symbolic", "Archive", None));
                fs.push(Nav::Items(Filter::Archive));
                sidebar_list.append(&row("user-trash-symbolic", "Recently Deleted", None));
                fs.push(Nav::Items(Filter::Trash));
                *filters.borrow_mut() = fs;
            }
            let current = match m.page.get() {
                Some(p) => Nav::Page(p),
                None => Nav::Items(m.filter.borrow().clone()),
            };
            let idx = filters.borrow().iter().position(|f| *f == current).unwrap_or(0);
            let row = sidebar_list.row_at_index(idx as i32);
            if sidebar_list.selected_row() != row {
                sidebar_list.select_row(row.as_ref());
            }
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
        let (many_bar, many_count, inner_w, mv, del) = (many_bar.clone(), many_count.clone(), inner.downgrade(), mv.clone(), del.clone());
        move || {
            let sel = m.selected.borrow().clone();
            let picked = m.picked.borrow().clone();
            let folded = inner_w.upgrade().is_some_and(|i| i.is_collapsed());
            many_bar.set_revealed(folded && picked.len() > 1);
            many_count.set_text(&format!("{} selected", count(picked.len() as u64, "item", "items")));
            // As in the item pane: view-only vaults' items can be neither moved nor deleted.
            let any = picked.iter().any(|r| m.can_write(&r.account, &r.vault));
            mv.set_sensitive(any);
            del.set_sensitive(any);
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
            let key = format!("{sel:?}|{picked:?}|{}|{fine}|{:?}|{busy:?}", m.version.get(), m.open_version.borrow());
            if *shown.borrow() == key {
                return;
            }
            *shown.borrow_mut() = key;
            if picked.len() > 1 {
                detail_page.set_child(Some(&many(&m, &picked)));
                detail_page.set_title(&count(picked.len() as u64, "item", "items"));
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
                        (in_pane(&p), "No matches")
                    } else if none && *m.filter.borrow() == Filter::Watchtower {
                        let (t, d) = if fine && m.settings.borrow().breach_check {
                            ("Nothing to fix", "No weak, reused or breached passwords, and no logins missing two-factor. Watchtower keeps checking.")
                        } else if fine {
                            ("Nothing to fix", "No weak or reused passwords, and no logins missing two-factor. Turn on the breach check to look for breached passwords too.")
                        } else {
                            ("Nothing found so far", "Items show up here as Watchtower finds something to fix.")
                        };
                        (in_pane(&status("security-high-symbolic", t, d)), "Watchtower")
                    } else if none {
                        // The list's empty state, while the search keeps the keyboard (it spans both panes otherwise).
                        let f = m.filter.borrow().clone();
                        let (t, d) = empty_text(&f);
                        let p = status("dialog-password-symbolic", t, d);
                        if matches!(f, Filter::All | Filter::Vault(..)) {
                            let actions = hbox(10);
                            actions.set_halign(gtk::Align::Center);
                            for (text, action, suggested) in [("New item", "win.new-item", true), ("Import…", "win.import", false)] {
                                let b = ui::pill(text, suggested);
                                b.set_action_name(Some(action));
                                actions.append(&b);
                            }
                            p.set_child(Some(&actions));
                        }
                        (in_pane(&p), "Item")
                    } else {
                        (in_pane(&adw::Bin::new()), "Item")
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
        let search_w = search.downgrade();
        let (inner_w, want_top, auto) = (inner.downgrade(), want_top.clone(), auto.clone());
        let (syncing, limit, more) = (syncing.clone(), limit.clone(), more.clone());
        // The list and search the rows were drawn for: another starts from the first `PAGE` again.
        let drawn_for: RefCell<String> = RefCell::default();
        // The rows in the list, by `Row::key`, and the ones taken out (a search, say), kept to be put back.
        let drawn: RefCell<HashMap<String, gtk::ListBoxRow>> = RefCell::default();
        let spares: RefCell<HashMap<String, gtk::ListBoxRow>> = RefCell::default();
        move || {
            filling.set(true);
            // Kept while it runs, so the bar doesn't start again with each redraw meanwhile.
            match (m.running.borrow().contains_key(crate::model::SYNC), syncing.first_child()) {
                (true, None) => {
                    syncing.append(&label("Syncing…", &["caption", "muted"]));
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
                for (title, group) in watch_groups(&m, &items) {
                    if group.is_empty() {
                        continue;
                    }
                    rows.push(Row::Heading(title));
                    rows.extend(group.into_iter().map(|(s, sub, act)| Row::Watch(s, sub, act)));
                }
            }
            // Favorites first, as their own section, in the full list.
            let (favs, rest): (Vec<&ItemSummary>, Vec<&ItemSummary>) =
                if filter == Filter::All { items.iter().partition(|i| i.favorite) } else { (vec![], items.iter().collect()) };
            let groups = if filter == Filter::Watchtower { vec![] } else { vec![("Favorites", favs), ("", rest)] };
            for (h, group) in groups {
                if group.is_empty() {
                    continue;
                }
                if !h.is_empty() || (filter == Filter::All && !rows.is_empty()) {
                    rows.push(Row::Heading(if h.is_empty() { "All items" } else { h }));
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
            }
            let n = rows.len().min(limit.get());
            more.set(n < rows.len());
            // Only the rows that changed are made again: the rest stay as they are, where they are (`Row::key` says
            // what a row shows). With hundreds of items, making and laying out every row held the window up for a
            // third of a second and more, and a sync, an action or a search key redrew them all.
            let keys: Vec<String> = rows[..n].iter().map(|r| r.key(&m)).collect();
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
            for (i, (mut k, row)) in keys.into_iter().zip(&rows).enumerate() {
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
                for row in picked.iter().filter_map(|i| list.row_at_index(*i as i32)) {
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
                if let Some(row) = i.and_then(|i| list.row_at_index(i as i32)) {
                    list.select_row(Some(&row));
                }
            }
            *refs.borrow_mut() = rs.into_iter().map(|r| r.unwrap_or(ItemRef { account: String::new(), vault: String::new(), item: String::new() })).collect();
            let (title, sub) = match &filter {
                Filter::All => ("All items".to_string(), String::new()),
                Filter::Favorites => ("Favorites".into(), String::new()),
                Filter::Archive => ("Archive".into(), String::new()),
                Filter::Trash => ("Recently Deleted".into(), "Deleted items stay here for 30 days".into()),
                Filter::Watchtower => ("Watchtower".into(), String::new()),
                Filter::Vault(a, v) => (
                    m.vault(a, v).map(|v| v.name).unwrap_or_default(),
                    if m.accounts.borrow().len() > 1 { m.account(a).map(|a| account_label(&a.server, &a.username)).unwrap_or_default() } else { String::new() },
                ),
                Filter::Kind(k) => (kind_plural(k), String::new()),
                Filter::Tag(t) => (t.clone(), String::new()),
            };
            list_title.set_title(&title);
            let into = match &filter {
                Filter::Vault(a, v) if m.can_write(a, v) => format!("Import into {}…", if title.is_empty() { "Untitled vault" } else { &title }),
                _ => "Import…".into(),
            };
            add_import.set_tooltip_text(Some(&into));
            add_import.update_property(&[gtk::accessible::Property::Label(&into)]);
            list_title.set_subtitle(&sub);
            let searching = !m.query.borrow().is_empty();
            // An empty list (no search) takes the item pane's place too: there's nothing to show beside it.
            // Not while the search has the keyboard (Ctrl+F there): that stays until Escape or another list.
            // On screen and the window's focus, kept while another app has the keyboard (not just focused while hidden,
            // as it is on unlock).
            let typing = search_w.upgrade().is_some_and(|s| s.is_mapped() && s.root().and_then(|r| r.focus()).is_some_and(|f| f.is_ancestor(&s)));
            let span = items.is_empty() && !searching && filter != Filter::Watchtower && !typing;
            if span {
                empty.set_icon_name(Some("dialog-password-symbolic"));
                let (t, d) = empty_text(&filter);
                empty.set_title(t);
                empty.set_description(Some(d));
                empty_actions.set_visible(matches!(filter, Filter::All | Filter::Vault(..)));
                span_title.set_title(&title);
                span_title.set_subtitle(&sub);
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
            filling.set(false);
        }
    };

    let refresh: Rc<dyn Fn()> = {
        let (fs, fl, fd, pane) = (fill_sidebar.clone(), fill_list.clone(), fill_detail.clone(), pane.clone());
        Rc::new(move || {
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
            toggle.set_tooltip_text(Some("Vaults"));
            outer.bind_property("show-sidebar", &toggle, "active").bidirectional().sync_create().build();
            outer.bind_property("collapsed", &toggle, "visible").sync_create().build();
            let built = match p {
                Page::Inbox => crate::inbox::pane(&m, toggle.upcast()),
                Page::Sharing => crate::sharing::pane(&m, toggle.upcast()),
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
        sidebar_list.connect_row_activated(move |_, row| {
            if matches!(filters2.borrow().get(row.index() as usize), Some(Nav::Page(_)))
                && let Some(p) = page_host2.upgrade()
            {
                p.child_focus(gtk::DirectionType::TabForward);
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
                _ => return,
            };
            let was_page = m.page.get().is_some();
            if was_page {
                open(None);
            }
            if *m.filter.borrow() == f && !was_page {
                return;
            }
            let watchtower = f == Filter::Watchtower;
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
        adj.connect_value_changed(move |a| g(a));
        adj.connect_changed(move |a| grow(a));
        // Ctrl+A (the list's own, the search's, the window's): every row first, so a move or delete takes every match.
        let (mw, lim, mo) = (Rc::downgrade(model), limit.clone(), more.clone());
        list.connect_select_all(move |_| {
            if mo.get() {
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
        let (m, refs, l, chip2, outer_w) = (model.clone(), refs.clone(), list.downgrade(), chip.clone(), outer.downgrade());
        drag.connect_prepare(move |_, x, y| {
            let l = l.upgrade()?;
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
                [one] => m.items.borrow().iter().find(|i| ItemRef::of(i) == *one).map(|i| i.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| "Untitled".into()),
                _ => count(rs.len() as u64, "item", "items"),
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
        let (m, top) = (model.clone(), want_top.clone());
        search.connect_search_changed(move |s| {
            *m.query.borrow_mut() = s.text().to_string();
            // Cleared, the item found stays.
            top.set(!s.text().is_empty());
            m.requery();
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
    Home { root: bin.upcast(), search, refresh, open, find, list, model: model.clone(), inner }
}

/// The item pane's narrowest beside a list dragged wide (px).
const ITEM_MIN: f64 = 360.0;
/// The item list's rows drawn at a time (`fill_list`): screens' worth, few enough to add or take out in milliseconds.
const PAGE: usize = 60;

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
    s1.append(Some("New item"), Some("win.new-item"));
    s1.append(Some("Import…"), Some("win.import"));
    s1.append(Some("Select all"), Some("win.select-all"));
    s1.append(Some("Sync now"), Some("win.sync"));
    menu.append_section(None, &s1);
    let s2 = gtk::gio::Menu::new();
    s2.append(Some("Settings"), Some("win.settings"));
    s2.append(Some("Lock"), Some("win.lock"));
    menu.append_section(None, &s2);
    let s3 = gtk::gio::Menu::new();
    s3.append(Some("Send Feedback…"), Some("win.feedback"));
    s3.append(Some("Keyboard Shortcuts"), Some("win.show-help-overlay"));
    s3.append(Some("About Plaintext"), Some("win.about"));
    s3.append(Some("Quit"), Some("app.quit"));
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

/// An empty list's title and what to do about it.
fn empty_text(filter: &Filter) -> (&'static str, &'static str) {
    match filter {
        Filter::Favorites => ("No favorites yet", "Star an item to keep it here."),
        Filter::Archive => ("Nothing archived", "Archived items stay out of the way, but they're still here and in search."),
        Filter::Trash => ("Nothing deleted", "Deleted items stay here for 30 days."),
        _ => ("No items yet", "Add your first login, or import from 1Password or Bitwarden."),
    }
}

/// A search that found nothing: says so, and offers a new item with the search as its title.
fn nomatch_page(model: &Rc<Model>) -> adw::StatusPage {
    let s = status("system-search-symbolic", "No matches", "");
    let new = ui::pill("New item", true);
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
    let d = if offer { format!("Nothing in this list matches “{q}”. New item starts one with that title.") } else { format!("Nothing in this list matches “{q}”.") };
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
        "identity" => "Identities".into(),
        "wifi" => "Wi-Fi Networks".into(),
        k => format!("{}s", kind_name(k)),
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
        &format!("{} selected", count(refs.len() as u64, "item", "items")),
        "Ctrl+click adds or removes an item, and Shift+click selects a range. Escape goes back to one.",
    );
    let actions = hbox(10);
    actions.set_halign(gtk::Align::Center);
    let mv = ui::pill("Move to vault…", true);
    let (m, rs) = (model.clone(), refs.to_vec());
    mv.connect_clicked(move |b| move_dialog(b.upcast_ref(), &m, rs.clone()));
    let del = ui::pill("Delete", false);
    del.add_css_class("destructive-action");
    let (m, rs) = (model.clone(), refs.to_vec());
    del.connect_clicked(move |_| m.delete_many(rs.clone()));
    // Read-only vaults' items can be neither.
    let any = refs.iter().any(|r| model.can_write(&r.account, &r.vault));
    mv.set_sensitive(any);
    del.set_sensitive(any);
    actions.append(&mv);
    actions.append(&del);
    s.set_child(Some(&actions));
    in_pane(&s)
}

/// A row of the item list, as `fill_list` plans it.
enum Row {
    Heading(&'static str),
    Item(ItemSummary),
    /// In a Watchtower group: why it's there, and its button.
    Watch(ItemSummary, String, WatchAct),
}

impl Row {
    fn item(&self) -> Option<ItemRef> {
        match self {
            Row::Heading(_) => None,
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
                let button = if *act == WatchAct::None || !m.can_write(&s.account_id, &s.vault_id) { 0 } else { *act as u8 + 1 };
                format!("w\u{1f}{button}\u{1f}{}", item(s, sub))
            }
        }
    }

    fn make(&self, m: &Rc<Model>) -> gtk::ListBoxRow {
        match self {
            Row::Heading(text) => {
                let h = label(text, &["heading", "muted"]);
                h.set_margin_top(8);
                h.set_margin_start(6);
                let r = gtk::ListBoxRow::new();
                r.set_child(Some(&h));
                r.set_activatable(false);
                r.set_selectable(false);
                r
            }
            Row::Item(s) => item_row(m, s),
            Row::Watch(s, sub, act) => watch_row(m, s, sub, *act),
        }
    }
}

/// The line under an item's title in the list.
fn row_subtitle(model: &Model, s: &ItemSummary) -> String {
    let multi = model.accounts.borrow().len() > 1 || model.vaults.borrow().len() > 1;
    if s.trashed > 0 {
        format!("Deleted {}", date_text(s.trashed))
    } else if multi && *model.filter.borrow() == Filter::All && s.subtitle.is_empty() {
        s.vault_name.clone()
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
    let title = if s.title.is_empty() { "Untitled" } else { &s.title }.to_string();
    let t = label(&title, &["heading"]);
    t.set_ellipsize(pango::EllipsizeMode::End);
    t.set_wrap(false);
    v.append(&t);
    // A title cut short says itself in full on hover.
    row.set_has_tooltip(true);
    let tw = t.downgrade();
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
        star.update_property(&[gtk::accessible::Property::Label("Favorite")]);
        h.append(&star);
    }
    let r = ItemRef::of(s);
    // Shown on hover only, so the titles get the width otherwise (the copy shortcuts reach the selected item).
    let quick = hbox(0);
    quick.set_visible(false);
    for (show, icon, tip, which) in [
        (s.has_username, "avatar-default-symbolic", "Copy username", "username"),
        (s.has_password, "dialog-password-symbolic", "Copy password", "password"),
        (s.has_totp, "preferences-system-time-symbolic", "Copy one-time code", "totp"),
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
        s.set_title("This item is no longer here.");
        tv.set_content(Some(&s));
        return (tv.upcast(), "Item".into());
    };
    // An earlier version open (History): shown in its place while it's still kept.
    let open = model.open_version.borrow().clone();
    if let Some((_, at)) = open {
        match d.history.iter().position(|v| v.updated == at) {
            Some(i) => return (crate::history::version_page(model, r, &d, i), "Version".into()),
            None => *model.open_version.borrow_mut() = None,
        }
    }
    let title = if d.title.is_empty() { "Untitled".to_string() } else { d.title.clone() };
    let vault = model.vault(&r.account, &r.vault);
    let can_write = model.can_write(&r.account, &r.vault);
    let trashed = d.trashed > 0;
    let can_edit = can_write && !trashed;

    if trashed {
        if can_write {
            let restore = ui::button("Restore", &[]);
            ui::busy_for(&restore, model, &r.busy_key(), "restore", "Restoring");
            let (m, rr) = (model.clone(), r.clone());
            restore.connect_clicked(move |_| m.restore(&rr));
            header.pack_end(&restore);
            let purge = ui::button("Delete for good", &["destructive-action"]);
            ui::busy_for(&purge, model, &r.busy_key(), "purge", "Deleting");
            let (m, rr, t) = (model.clone(), r.clone(), title.clone());
            purge.connect_clicked(move |b| {
                let (m, rr) = (m.clone(), rr.clone());
                ui::confirm(
                    b,
                    &format!("Delete {t} for good?"),
                    "It's gone from every device, with its attachments and history. This can't be undone.",
                    "Delete for good",
                    move || m.delete_for_good(&rr),
                );
            });
            header.pack_end(&purge);
        }
    } else {
        let more = gtk::MenuButton::new();
        more.set_icon_name("view-more-symbolic");
        more.set_tooltip_text(Some("More actions"));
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
        if can_edit {
            let (m, rr) = (model.clone(), r.clone());
            let more2 = more.downgrade();
            add_action(
                "Move to vault…",
                &[],
                Box::new(move |_| {
                    if let Some(more) = more2.upgrade() {
                        move_dialog(more.upcast_ref(), &m, vec![rr.clone()])
                    }
                }),
            );
            let (m, rr, fav, arch) = (model.clone(), r.clone(), d.favorite, d.archived);
            add_action(if d.archived { "Unarchive" } else { "Archive" }, &[], Box::new(move |_| m.set_flags(&rr, fav, !arch)));
            let (m, rr, t) = (model.clone(), r.clone(), d.title.clone());
            add_action("Delete", &["error"], Box::new(move |_| m.delete(&rr, &t)));
        }
        pop.set_child(Some(&pv));
        more.set_popover(Some(&pop));
        if can_edit {
            header.pack_end(&more);
        }
        if can_edit {
            let edit = ui::icon_button("document-edit-symbolic", "Edit");
            edit.set_action_name(Some("win.edit"));
            header.pack_end(&edit);
        }
        let share = ui::icon_button("send-to-symbolic", "Share");
        let (m, rr, t) = (model.clone(), r.clone(), d.title.clone());
        share.connect_clicked(move |b| crate::sharing::share_item(b, &m, &rr, &t));
        header.pack_end(&share);
        let star = ui::icon_button(
            if d.favorite { "starred-symbolic" } else { "non-starred-symbolic" },
            if d.favorite { "Remove from Favorites" } else { "Add to Favorites" },
        );
        let (m, rr, fav, arch) = (model.clone(), r.clone(), d.favorite, d.archived);
        star.connect_clicked(move |_| m.set_flags(&rr, !fav, arch));
        header.pack_end(&star);
    }

    let body = vbox(12);
    let top = hbox(14);
    let brand = plaintext_ffi::item_brand(d.title.clone(), d.urls.clone());
    top.append(&crate::icons::tile(model, &d.title, &brand, &r.account, &crate::icons::host(model, r, &d.urls), 56, true));
    let tv2 = vbox(2);
    tv2.set_valign(gtk::Align::Center);
    let t = label(&title, &["title-2"]);
    t.set_selectable(true);
    tv2.append(&t);
    let mut info = vec![];
    if let Some(v) = &vault {
        info.push(v.name.clone());
    }
    info.push(kind_name(&d.kind));
    tv2.append(&label(&info.join(" · "), &["muted"]));
    top.append(&tv2);
    body.append(&top);
    if trashed {
        body.append(&label(&format!("Deleted {}. It's deleted for good 30 days after that.", date_text(d.trashed)), &["muted"]));
    }
    // Each note, and whether it can be dismissed (the two-factor one).
    let mut texts = vec![];
    if let Some(n) = model.breached.borrow().get(&r.key()) {
        texts.push((format!("This password appeared in {}. Change it.", count(*n, "data breach", "data breaches")), false));
    }
    if let Some(w) = model.watch.borrow().iter().find(|w| w.account_id == r.account && w.vault_id == r.vault && w.id == r.item) {
        texts.extend(w.findings.iter().map(|f| match f {
            Finding::Weak => ("This password is easy to guess. Change it.".to_string(), false),
            Finding::Reused => (format!("This password is reused in {} other {}. Change it.", w.reused_with, if w.reused_with == 1 { "item" } else { "items" }), false),
            Finding::Unsecured => ("This website address doesn't use https.".to_string(), false),
            Finding::NoTwoFactor => ("This site offers two-factor authentication. Add a one-time code.".to_string(), can_edit),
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
        for (text, dismissable) in texts {
            let l = label(&text, &["warning-note"]);
            if !dismissable {
                inner.append(&l);
                continue;
            }
            let line = hbox(8);
            l.set_hexpand(true);
            line.append(&l);
            let b = ui::button("Dismiss", &["flat"]);
            b.set_valign(gtk::Align::Center);
            b.set_tooltip_text(Some("Stop suggesting two-factor for this item, on every device"));
            let (m, rr, t) = (model.clone(), r.clone(), d.title.clone());
            b.connect_clicked(move |_| m.dismiss_two_factor(&rr, &t, true));
            line.append(&b);
            inner.append(&line);
        }
        notes.append(&inner);
        body.append(&notes);
    }
    fields(model, &d, &body);
    crate::files::attachments(model, r, &d, can_edit, &body);
    passkeys(model, r, can_edit, &body);
    if !d.password_history.is_empty() {
        let h = label("Password history", &["heading"]);
        h.set_margin_top(8);
        body.append(&h);
        let g = boxed_list();
        for p in &d.password_history {
            g.append(&ui::field_row(model, &date_text(p.changed), &p.password, true, true, true));
        }
        body.append(&g);
    }
    crate::history::section(model, r, &d, &body);
    let dates = label(&format!("Created {} · Updated {}", date_text(d.created), date_text(d.updated)), &["muted", "caption"]);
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
            g.append(&ui::field_row(model, "Username", &d.username, false, false, false));
        }
        if !d.password.is_empty() {
            g.append(&ui::field_row(model, "Password", &d.password, true, true, true));
        }
        if !d.totp.is_empty() {
            g.append(&ui::totp_row(model, &d.totp, "One-time code"));
        }
        for u in &d.urls {
            g.append(&ui::url_row(model, "Website", u));
        }
        body.append(&g);
    }
    for s in &d.sections {
        let fields: Vec<_> = s.fields.iter().filter(|f| !f.value.is_empty()).collect();
        if fields.is_empty() {
            continue;
        }
        if !s.title.is_empty() {
            let h = label(&s.title, &["heading"]);
            h.set_margin_top(8);
            body.append(&h);
        }
        let g = boxed_list();
        for f in fields {
            let l = if f.label.is_empty() { "Field" } else { &f.label };
            g.append(&match f.kind.as_str() {
                "otp" => ui::totp_row(model, &f.value, l),
                "url" => ui::url_row(model, l, &f.value),
                k => ui::field_row(model, l, &f.value, ui::concealed(k), ui::concealed(k) || k == "card_number", true),
            });
        }
        body.append(&g);
    }
    if !d.notes.is_empty() {
        let g = boxed_list();
        g.append(&ui::field_row(model, "Notes", &d.notes, d.conceal_notes, false, false));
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

/// The item's passkeys, each with Delete where the item can be edited. Sites and
/// user names come from websites and imports, so they're escaped.
fn passkeys(model: &Rc<Model>, r: &ItemRef, can_edit: bool, body: &gtk::Box) {
    let Ok(p) = model.core.item_passkeys(r.account.clone(), r.vault.clone(), r.item.clone()) else { return };
    if p.passkeys.is_empty() && p.unreadable == 0 {
        return;
    }
    let h = label("Passkeys", &["heading"]);
    h.set_margin_top(8);
    body.append(&h);
    if !p.passkeys.is_empty() {
        let g = boxed_list();
        for k in p.passkeys {
            let row = adw::ActionRow::new();
            row.set_title(&glib::markup_escape_text(&k.rp_id));
            let sub: Vec<String> = [k.user_name.clone(), if k.created > 0 { format!("Created {}", date_text(k.created)) } else { String::new() }].into_iter().filter(|s| !s.is_empty()).collect();
            row.set_subtitle(&glib::markup_escape_text(&sub.join(" · ")));
            row.add_prefix(&gtk::Image::from_icon_name("dialog-password-symbolic"));
            if can_edit {
                let rm = ui::icon_button("user-trash-symbolic", &format!("Delete the passkey for {}", k.rp_id));
                let (m, rr) = (model.clone(), r.clone());
                rm.connect_clicked(move |b| {
                    let (m, rr, id) = (m.clone(), rr.clone(), k.credential_id.clone());
                    ui::confirm(
                        b,
                        &format!("Delete the passkey for {}?", k.rp_id),
                        "You won't be able to sign in to that site with it on any of your devices. This can't be undone.",
                        "Delete",
                        move || {
                            let (rr, id) = (rr.clone(), id.clone());
                            m.act(move |c| c.remove_passkey(rr.account, rr.vault, rr.item, id), |m, _| m.toast("Passkey deleted"));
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
        body.append(&label(&if n == 1 { "1 passkey couldn't be imported.".to_string() } else { format!("{n} passkeys couldn't be imported.") }, &["muted"]));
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
    d.set_title("Move to vault");
    d.set_content_width(400);
    let body = vbox(12);
    if refs.len() > 1 {
        body.append(&label(&format!("Move {} to:", count(refs.len() as u64, "item", "items")), &["muted"]));
    }
    if targets.is_empty() {
        body.append(&label(if one.is_some() { "There's no other vault you can move it to." } else { "There's no vault you can move them to." }, &["muted"]));
    }
    let list = boxed_list();
    let multi = model.accounts.borrow().len() > 1;
    for v in targets {
        let row = adw::ActionRow::new();
        row.set_title(&glib::markup_escape_text(if v.name.is_empty() { "Untitled vault" } else { &v.name }));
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
    let (va, vi, name) = (to.account_id.clone(), to.id.clone(), to.name.clone());
    let (va2, vi2) = (va.clone(), vi.clone());
    let key = rr.busy_key();
    model.act_key(&key, "move", move |c| c.move_item(rr.account, rr.vault, rr.item, va2, vi2), move |m, nid| {
        *m.selected.borrow_mut() = Some(ItemRef { account: va, vault: vi, item: nid });
        m.reload();
        m.toast(&format!("Moved to {name}"));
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
        return model.toast("Still moving the last items");
    }
    let name = if to.name.is_empty() { "Untitled vault".to_string() } else { to.name.clone() };
    let d = adw::Dialog::new();
    d.set_title("Move to vault");
    d.set_content_width(400);
    let body = vbox(12);
    let status = label("", &[]);
    status.set_wrap(true);
    let bar = gtk::ProgressBar::new();
    body.append(&status);
    body.append(&bar);
    let failures = vbox(6);
    body.append(&failures);
    let button = ui::pill("Close", false);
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
    let titles: std::collections::HashMap<String, String> = model.items.borrow().iter().map(|i| (ItemRef::of(i).key(), if i.title.is_empty() { "Untitled".into() } else { i.title.clone() })).collect();
    let title = move |r: &ItemRef| titles.get(&r.key()).cloned().unwrap_or_else(|| "Untitled".into());
    let n = refs.len();
    let (mut skipped, mut failed, mut work) = (0u64, vec![], vec![]);
    for r in refs {
        if r.account == to.account_id && r.vault == to.id {
            skipped += 1;
        } else if !model.can_write(&r.account, &r.vault) {
            failed.push(format!("{}: you can only view its vault.", title(&r)));
        } else {
            work.push(r);
        }
    }
    let moving = count(work.len() as u64, "item", "items");
    // The step the core is at, read here every tenth of a second.
    let step = std::sync::Arc::new(std::sync::Mutex::new(MoveStep::Checking));
    let (st, s2, b2, nm, mv) = (step.clone(), status.clone(), bar.clone(), name.clone(), moving.clone());
    let ticking = glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
        match *st.lock().unwrap_or_else(|e| e.into_inner()) {
            MoveStep::Checking => s2.set_text(&format!("Checking {mv}…")),
            MoveStep::Files { done, total } => {
                s2.set_text(&format!("Re-encrypting attachments for {nm} ({} of {total})…", done + 1));
                b2.set_fraction(done as f64 / total.max(1) as f64);
                return glib::ControlFlow::Continue;
            }
            MoveStep::Copying => s2.set_text(&format!("Copying {mv} to {nm}…")),
            MoveStep::Removing => s2.set_text("Removing them from where they were…"),
        }
        b2.pulse();
        glib::ControlFlow::Continue
    });
    status.set_text(&format!("Checking {moving}…"));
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
                    failed.push(format!("{}: {}", title(r), crate::model::error_text(&x)));
                }
            }
        }
        m.release("items-move");
        // Locked meanwhile: the lock closed the dialog, and the banner says it after the unlock. The ones it had
        // already copied finish moving with the unlock's sync (`finish_moves`).
        if m.epoch() != e {
            if moved > 0 || cut > 0 {
                m.after_unlock(format!(
                    "Plaintext locked while moving {} to {name}, with {moved} moved. Any it had already copied there finish moving now; the rest stayed where they were.",
                    count(n as u64, "item", "items")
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
                m.toast(&format!("Moved {} to {name}", count(moved, "item", "items")));
            }
            if !failed.is_empty() {
                m.say(&format!("{} couldn't be moved to {name}: {}", count(failed.len() as u64, "item", "items"), failed.join("; ")));
            }
            return;
        }
        bar.set_fraction(1.0);
        let mut text = if moved == 0 && failed.is_empty() { format!("They were all in {name} already.") } else { format!("Moved {} to {name}.", count(moved, "item", "items")) };
        if skipped > 0 && (moved > 0 || !failed.is_empty()) {
            text.push_str(&format!(" {} already there.", if skipped == 1 { "1 item was".to_string() } else { format!("{skipped} items were") }));
        }
        if !failed.is_empty() {
            text.push_str(&format!(" {} couldn't be moved:", count(failed.len() as u64, "item", "items")));
        }
        status.set_text(&text);
        for f in failed {
            let l = label(&f, &["error"]);
            l.set_wrap(true);
            l.set_xalign(0.0);
            failures.append(&l);
        }
        button.set_label("Done");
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
    counts: Vec<(gtk::Label, gtk::Box)>,
    breach: adw::SwitchRow,
    status: gtk::Label,
    /// The running check's progress, under `status`.
    bar: gtk::ProgressBar,
    /// A check is running and `bar` follows it, a few times a second.
    ticking: Rc<std::cell::Cell<bool>>,
    retry: gtk::Button,
    fine: gtk::Label,
}

const STATS: [&str; 5] = ["Breached", "Weak", "Reused", "Unsecured", "No 2FA"];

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
            .map(|name| {
                let card = vbox(0);
                card.add_css_class("card");
                card.set_focusable(true);
                let n = label("", &["title-3"]);
                n.set_xalign(0.5);
                n.set_margin_top(8);
                let l = label(name, &["muted", "caption"]);
                l.set_xalign(0.5);
                l.set_margin_bottom(8);
                card.append(&n);
                card.append(&l);
                flow.insert(&card, -1);
                (n, card)
            })
            .collect();
        root.append(&flow);
        let list = boxed_list();
        let breach = adw::SwitchRow::new();
        breach.set_title("Check for breached passwords");
        breach.set_subtitle("Plaintext asks Have I Been Pwned about each password. Only the first 5 characters of its hash leave this computer, never the password.");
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
        let retry = ui::button("Try again", &["flat"]);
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
        let (sw, p, t) = (status.downgrade(), model.breach_progress.clone(), ticking.clone());
        bar.connect_map(move |bar| {
            if let Some(status) = sw.upgrade().filter(|_| bar.is_visible()) {
                breach_ticker(bar, &status, &p, &t);
            }
        });
        let fine = label("Nothing to fix. Nice.", &["accent", "heading"]);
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
        let ns = [known.then_some(breached), Some(with(Finding::Weak)), Some(with(Finding::Reused)), Some(with(Finding::Unsecured)), Some(with(Finding::NoTwoFactor))];
        for ((l, card), (n, name)) in self.counts.iter().zip(ns.iter().zip(STATS)) {
            l.set_text(&n.map_or("–".to_string(), |n| n.to_string()));
            if n.is_some_and(|n| n > 0) {
                l.add_css_class("warning");
            } else {
                l.remove_css_class("warning");
            }
            card.update_property(&[gtk::accessible::Property::Label(&format!("{name}: {}", n.map_or("not checked".to_string(), |n| n.to_string())))]);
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
    status.set_text(&if total == 0 { "Checking your passwords…".to_string() } else { format!("Checking {done} of {}", crate::model::count(total, "password", "passwords")) });
}

/// Watchtower found nothing, and the breach check (when on) has finished.
fn watch_fine(m: &Model) -> bool {
    let on = m.settings.borrow().breach_check;
    let breached = m.live_breaches().len();
    m.watch.borrow().is_empty() && breached == 0 && (!on || m.breach_checked.get())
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
            let t = label(title, &["heading"]);
            t.set_wrap(false);
            t.set_ellipsize(pango::EllipsizeMode::End);
            // Clear of the ✕.
            t.set_margin_end(28);
            v.append(&t);
            let l = label(sub, &["muted", "caption"]);
            l.set_wrap(false);
            l.set_ellipsize(pango::EllipsizeMode::End);
            v.append(&l);
            button.set_halign(gtk::Align::Start);
            button.set_margin_top(8);
            v.append(button);
            h.append(&v);
            let close = ui::icon_button("window-close-symbolic", &format!("Dismiss {title}"));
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
        let b = ui::button("Import…", &[]);
        b.set_action_name(Some("win.import"));
        let import = card("pt-import-symbolic", "Import your passwords", "From 1Password, Bitwarden or CSV.", &b, |s| s.imported = true);
        let b = ui::button("Get the extension", &[]);
        b.connect_clicked(|b| ui::open_url(b, "https://getplaintext.org/#get-extension"));
        let browser = card("pt-browser-symbolic", "Connect your browser", "Fills in logins and passkeys.", &b, |s| s.browser_dismissed = true);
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
#[derive(Clone, Copy, PartialEq)]
enum WatchAct {
    /// Nothing fixes it from here.
    None,
    /// A new password fixes it.
    Change,
    /// Stop showing the two-factor note, or show it again.
    Dismiss,
    ShowAgain,
}

/// Watchtower's lists, each item with the line saying why and its button, then the two-factor notes dismissed.
fn watch_groups(m: &Model, items: &[ItemSummary]) -> Vec<(&'static str, Vec<(ItemSummary, String, WatchAct)>)> {
    let (watch, dismissed) = (m.watch.borrow(), m.dismissed.borrow());
    let breached = m.breached.borrow();
    fn find<'a>(l: &'a [WatchItem], s: &ItemSummary, f: Finding) -> Option<&'a WatchItem> {
        l.iter().find(|w| w.account_id == s.account_id && w.vault_id == s.vault_id && w.id == s.id && w.findings.contains(&f))
    }
    let with = |f: Finding, act: WatchAct| -> Vec<(ItemSummary, String, WatchAct)> {
        items
            .iter()
            .filter_map(|s| {
                let w = find(&watch, s, f)?;
                let sub = if f == Finding::Reused { format!("Used in {}", count(w.reused_with, "other item", "other items")) } else { w.subtitle.clone() };
                Some((s.clone(), sub, act))
            })
            .collect()
    };
    let gone: Vec<_> = items
        .iter()
        .filter_map(|s| breached.get(&ItemRef::of(s).key()).map(|n| (s.clone(), format!("Seen in {}", count(*n, "breach", "breaches")), WatchAct::Change)))
        .collect();
    let off: Vec<_> = items.iter().filter_map(|s| find(&dismissed, s, Finding::NoTwoFactor).map(|w| (s.clone(), w.subtitle.clone(), WatchAct::ShowAgain))).collect();
    vec![
        ("Breached", gone),
        ("Weak passwords", with(Finding::Weak, WatchAct::Change)),
        ("Reused passwords", with(Finding::Reused, WatchAct::Change)),
        ("Unsecured websites", with(Finding::Unsecured, WatchAct::None)),
        ("Two-factor available", with(Finding::NoTwoFactor, WatchAct::Dismiss)),
        ("Dismissed", off),
    ]
}

/// An item in a Watchtower list: why it's there, and its button where the vault takes edits.
fn watch_row(model: &Rc<Model>, s: &ItemSummary, sub: &str, act: WatchAct) -> gtk::ListBoxRow {
    let mut shown = s.clone();
    shown.subtitle = sub.to_string();
    let row = item_row(model, &shown);
    if act == WatchAct::None || !model.can_write(&s.account_id, &s.vault_id) {
        return row;
    }
    let title = if s.title.is_empty() { "Untitled" } else { &s.title };
    let (m, r) = (model.clone(), ItemRef::of(s));
    let b = if act == WatchAct::Change {
        let b = ui::button("Change", &["flat"]);
        b.set_tooltip_text(Some(&format!("Change the password of {title}")));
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
    } else {
        let dismiss = act == WatchAct::Dismiss;
        let b = ui::button(if dismiss { "Dismiss" } else { "Show again" }, &["flat"]);
        b.set_tooltip_text(Some(&if dismiss { format!("Stop suggesting two-factor for {title}") } else { format!("Suggest two-factor for {title} again") }));
        let t = s.title.clone();
        b.connect_clicked(move |_| m.dismiss_two_factor(&r, &t, dismiss));
        b
    };
    b.set_valign(gtk::Align::Center);
    if let Some(h) = row.child().and_downcast::<gtk::Box>() {
        h.append(&b);
    }
    row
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
